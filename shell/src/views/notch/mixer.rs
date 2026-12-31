//! The apps that are playing, one row each however many streams they have:
//! their icon, how loud they are, what mutes them and where they sound. The
//! menu of the sound and the controls show it (one of the two is open).
//!
//! `sound.rs` says what plays (`audio_devices`). The rows keep the order they
//! came in, and one that stops stays a moment, for the silence between two
//! songs. While a level is dragged no row comes or goes: the one under the
//! pointer keeps its place.

use serde_json::Value;

use super::super::{Msg, State};
use super::hold::{percent, Hold};
use super::kit::{self as k, g};
use super::outputs::{self, Choice};
use super::pieces::{self as p, size, Is, Over};
use super::pour::Mouth;
use super::{frame, pop, pop_controls as controls, pop_sound, Act as Notch, Pop, POP};
use crate::settings as cfg;
use crate::settings::tr;
use crate::ui::{self, tween, Align, Color, Element, FontWeight, KeyPress, Pointer, PointerPhase, ScrollDir, Transition};

/// Of an app: its name over its level and its buttons, and what is under it.
const NAME: f32 = 20.0;
const TALL: f32 = NAME + size::MAIN;
pub const ROW: f32 = TALL + size::BETWEEN;
const ICON: f32 = 28.0;
/// Of the card, around its rows.
const INSET: f32 = size::BETWEEN;
/// Its level is only the track: what mutes it is a button at its end.
const TRACK: p::Track = p::Track::new().head(0.0);
/// Rows on screen before they scroll; with more the last one is cut.
const MOST: usize = 4;

/// Between two commands while a value moves.
const SEND: &str = "notch/mixer/send";
const SEND_MS: u64 = 40;
/// After this the service's own value counts again.
const SETTLE: &str = "notch/mixer/settle";
const SETTLE_MS: u64 = 900;
/// How long the row of an app that stopped stays.
const LINGER: &str = "notch/mixer/linger";
const LINGER_MS: u64 = 1200;

/// An app of the service: all of its streams.
#[derive(Clone, Debug, Default, PartialEq)]
struct App {
    id: String,
    name: String,
    /// The file of its icon.
    file: String,
    /// `7` or `7,9`, for the commands.
    streams: String,
    /// Percent of the loudest.
    volume: f64,
    /// All of them are.
    muted: bool,
    playing: bool,
    /// Where it sounds, as `outputs` wants it. Null = it can't be moved.
    place: Value,
    /// Its entries in the topic.
    at: Vec<String>,
}

#[derive(Default)]
struct Row {
    app: App,
    /// Its level (0..=1) while it is changed here; it is told percents.
    hold: Hold,
}

#[derive(Default)]
pub struct Model {
    rows: Vec<Row>,
    /// `SEND` is armed.
    waiting: bool,
    /// Something new was read since it opened.
    read: bool,
    /// The time of one that stopped came with a level under the pointer: it
    /// goes with the release.
    late: bool,
    /// The app whose outputs are unfolded.
    routing: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Act {
    Slide(String, Pointer),
    Wheel(String, ScrollDir),
    Mute(String),
    /// Where it can sound; again, it folds.
    Route(String),
    /// To one of `outputs::choices`.
    Send(String, String),
}

fn act(a: Act) -> Msg {
    Msg::Notch(Notch::Mixer(a))
}

fn run(words: &[&str]) -> Msg {
    Msg::Latest(std::iter::once("sound").chain(words.iter().copied()).map(str::to_owned).collect())
}

// ---------------------------------------------------------------- data

/// The apps of `audio_devices`, in its order.
fn apps(topic: &Value) -> Vec<App> {
    let mut out: Vec<App> = Vec::new();
    for (i, s) in k::items(&topic["apps"]).iter().enumerate() {
        let Some(index) = s["index"].as_u64() else { continue };
        let own = k::vstr(s, "app");
        let or = |key: &str| Some(k::vstr(s, key)).filter(|v| !v.is_empty());
        let id = or("id").map_or_else(|| own.to_lowercase(), str::to_owned);
        let (at, index) = (format!("/apps/{i}"), index.to_string());
        let (volume, muted, playing) = (s["volume"].as_f64().unwrap_or(0.0), k::vbool(s, "muted"), s["playing"] != false);
        let n = out.iter().position(|a| a.id == id).unwrap_or_else(|| {
            let name = or("name").unwrap_or(own).to_owned();
            out.push(App { id, name, file: k::vstr(s, "file").to_owned(), muted: true, ..App::default() });
            out.len() - 1
        });
        let a = &mut out[n];
        a.streams = if a.streams.is_empty() { index } else { format!("{},{index}", a.streams) };
        a.volume = a.volume.max(volume);
        a.muted &= muted;
        a.playing |= playing;
        if !k::vbool(s, "fixed") && a.place.is_null() {
            a.place = serde_json::json!({"output": s["output"], "sink": s["sink"]});
        }
        a.at.push(at);
    }
    out
}

impl Row {
    fn new(app: App) -> Self {
        Self { app, ..Self::default() }
    }
    /// 0..=1, or more for one that is louder than it can be made here.
    fn level(&self) -> f32 {
        self.hold.aim(self.app.volume as f32 / 100.0, false)
    }
    fn muted(&self) -> bool {
        self.app.muted && !self.hold.woke
    }
    fn due(&self) -> Option<i64> {
        self.hold.held.map(percent)
    }
    fn glide(&self) -> String {
        format!("{POP}/mixer/{}", self.app.id)
    }
    /// The value it does not have yet.
    fn send(&mut self) -> Option<Msg> {
        let due = self.due().filter(|_| !self.app.streams.is_empty());
        let v = self.hold.tell(due)?;
        Some(run(&["app-volume", &self.app.streams, &v.to_string()]))
    }
    /// A value the service confirms is let go.
    fn confirm(&mut self) {
        self.hold.confirm(Some(self.app.volume as f32 / 100.0), self.app.muted, self.due());
    }
}

impl Model {
    fn row(&mut self, id: &str) -> Option<&mut Row> {
        self.rows.iter_mut().find(|r| r.app.id == id)
    }

    fn grabbed(&self) -> bool {
        self.rows.iter().any(|r| r.hold.grab)
    }

    /// What the service says now. `drop`: the ones that stopped go too. True
    /// if one is waiting for it.
    fn adopt(&mut self, apps: Vec<App>, drop: bool) -> bool {
        let grabbed = self.grabbed();
        for r in &mut self.rows {
            match apps.iter().find(|a| a.id == r.app.id) {
                Some(a) => r.app = a.clone(),
                None => (r.app.playing, r.app.streams) = (false, String::new()),
            }
            r.confirm();
        }
        if !grabbed {
            if drop {
                self.rows.retain(|r| r.app.playing);
            }
            for a in apps.into_iter().filter(|a| a.playing) {
                if !self.rows.iter().any(|r| r.app.id == a.id) {
                    self.rows.push(Row::new(a));
                }
            }
        }
        self.rows.iter().any(|r| !r.app.playing)
    }

    /// The next command of each value on its way.
    fn flush(&mut self) -> Vec<Msg> {
        let mut out: Vec<Msg> = self.rows.iter_mut().filter_map(Row::send).collect();
        self.waiting = !out.is_empty();
        if self.waiting {
            out.push(Msg::Arm(SEND, SEND_MS));
        }
        out
    }

    /// Put `v` on a row: on screen now and to the service in turns.
    fn put(&mut self, id: &str, v: f32) -> Vec<Msg> {
        let Some(r) = self.row(id) else { return Vec::new() };
        let v = v.clamp(0.0, 1.0);
        let from = r.level();
        let wakes = r.muted() && v > from;
        r.hold.put(v, from);
        let mut out = vec![Msg::Arm(SETTLE, SETTLE_MS)];
        if wakes {
            r.hold.woke = true;
            // First how loud, and in the same line: it isn't heard as it was.
            out.extend(r.send());
            out.push(run(&["app-mute", &r.app.streams, "off"]));
        }
        if !self.waiting {
            out.extend(self.flush());
        }
        out
    }
}

/// The choices of an app: none for one that can't be moved, or with a single
/// place.
fn routes(st: &State, app: &App) -> Vec<Choice> {
    let choices = if app.place.is_null() { Vec::new() } else { outputs::choices(st) };
    if choices.len() > 1 { choices } else { Vec::new() }
}

// ---------------------------------------------------------------- what happens

fn model(st: &State) -> &Model {
    &st.notch.mixer
}

/// One of the two popups with it is on screen.
fn shown(st: &State) -> bool {
    matches!(pop(st), Some(Pop::Sound | Pop::Controls))
}

fn adopt(st: &mut State, drop: bool) -> Vec<Msg> {
    let apps = apps(st.topic("audio_devices"));
    if st.notch.mixer.adopt(apps, drop) { vec![Msg::Arm(LINGER, LINGER_MS)] } else { Vec::new() }
}

/// The rows changed outside of a topic: the popup goes with them.
fn moved(st: &mut State) -> Vec<Msg> {
    if pop(st) == Some(Pop::Sound) { pop_sound::moved(st) } else { Vec::new() }
}

/// The popup that shows it opens.
pub fn opened(st: &mut State) {
    st.notch.mixer = Model::default();
    adopt(st, true);
}

pub fn closed(st: &mut State) -> Vec<Msg> {
    let unsent = st.notch.mixer.rows.iter_mut().filter_map(Row::send).collect();
    st.notch.mixer = Model::default();
    unsent
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    if name != "audio_devices" || !shown(st) {
        return Vec::new();
    }
    // What it opened with may be from a while ago.
    let first = !std::mem::replace(&mut st.notch.mixer.read, true);
    adopt(st, first)
}

fn slide(st: &mut State, id: &str, p: Pointer) -> Vec<Msg> {
    let step = cfg::with(|s| s.get("sound.volume_step").as_float()).unwrap_or(5.0) as f32 / 100.0;
    let m = &mut st.notch.mixer;
    let Some(r) = m.row(id) else { return Vec::new() };
    let to = match (p.phase, r.hold.grab) {
        (PointerPhase::Down, _) if p.button == 1 => {
            let (at, aim) = (TRACK.at(&p), r.level().clamp(0.0, 1.0));
            let seen = tween::shown(&r.glide()).unwrap_or(aim);
            // On its ghost it is taken where it is.
            r.hold.down(at.value, (seen, aim), at.on_ghost(seen))
        }
        (PointerPhase::Move, true) => r.hold.moved(TRACK.at(&p).value),
        (PointerPhase::Up, true) => {
            r.hold.up();
            let mut out: Vec<Msg> = r.send().into_iter().collect();
            out.push(Msg::Arm(SETTLE, SETTLE_MS));
            // What came or went meanwhile, all in one move.
            let late = std::mem::take(&mut st.notch.mixer.late);
            out.extend(adopt(st, late));
            out.extend(moved(st));
            return out;
        }
        (PointerPhase::Leave, true) => {
            r.hold.up();
            None
        }
        (PointerPhase::Scroll(dir), _) => Some(r.level() + if dir == ScrollDir::Up { step } else { -step }),
        _ => None,
    };
    to.map(|v| m.put(id, v)).unwrap_or_default()
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    match act {
        Act::Slide(id, p) => slide(st, &id, p),
        Act::Wheel(id, dir) => slide(st, &id, Pointer { phase: PointerPhase::Scroll(dir), x: 0.0, y: 0.0, w: 1.0, h: 1.0, button: 0, mods: 0 }),
        Act::Mute(id) => {
            let Some(r) = st.notch.mixer.row(&id) else { return Vec::new() };
            // On screen at once: the service takes a moment to read it all.
            let on = !r.muted();
            (r.app.muted, r.hold.woke) = (on, false);
            vec![run(&["app-mute", &r.app.streams, if on { "on" } else { "off" }])]
        }
        Act::Route(id) => {
            let routing = &mut st.notch.mixer.routing;
            *routing = Some(id).filter(|i| routing.as_ref() != Some(i));
            super::pour::fades(POP)
        }
        Act::Send(id, to) => {
            let Some(r) = st.notch.mixer.row(&id) else { return Vec::new() };
            let (at, streams) = (r.app.at.clone(), r.app.streams.clone());
            let sent = outputs::send(st, &at, &streams, &to);
            adopt(st, false);
            vec![sent]
        }
    }
}

pub fn timer(st: &mut State, id: &str) -> Vec<Msg> {
    match id {
        SEND => return st.notch.mixer.flush(),
        SETTLE => {
            st.notch.mixer.rows.iter_mut().for_each(|r| r.hold.settle());
        }
        LINGER if model(st).grabbed() => st.notch.mixer.late = true,
        LINGER if shown(st) => {
            adopt(st, true);
            return moved(st);
        }
        _ => {}
    }
    Vec::new()
}

/// Escape folds the outputs. None = there are none unfolded.
pub fn key(st: &mut State, key: &KeyPress) -> Option<Vec<Msg>> {
    (*key == KeyPress::Escape && st.notch.mixer.routing.take().is_some()).then(Vec::new)
}

/// What is on it, to tell when it changes.
pub fn shape(st: &State) -> String {
    model(st).rows.iter().map(|r| format!("{}\n{}\n{}\n", r.app.id, r.app.name, routes(st, &r.app).len())).collect()
}

// ---------------------------------------------------------------- view

/// How open the outputs of an app are.
fn unfolded(st: &State, app: &App) -> f32 {
    super::pour::open(&format!("{}/mixer-{}", k::FOLDS, app.id), model(st).routing.as_ref() == Some(&app.id))
}

/// How tall `n` rows are, one under the other: with a part of one, cut there.
fn rows_tall(n: f32) -> f32 {
    let (tall, gap) = (ui::whole(NAME) + ui::whole(size::MAIN), ui::whole(size::BETWEEN));
    n * (tall + gap) - if n.fract() == 0.0 { gap } else { n.fract() * gap }
}

/// The height of its card, whole, and the part of it that glides: the outputs
/// that unfold. Nothing without apps.
pub fn tall(st: &State) -> (f32, f32) {
    let rows = &model(st).rows;
    if rows.is_empty() {
        return (0.0, 0.0);
    }
    let fold = rows.iter().map(|r| routes(st, &r.app).len() as f32 * unfolded(st, &r.app)).sum::<f32>() * controls::step();
    let n = if rows.len() > MOST { MOST as f32 + 0.5 } else { rows.len() as f32 };
    (2.0 * ui::whole(INSET) + ui::whole(rows_tall(n)) + fold, fold)
}

/// The least it can be seen in: a row, and a half of the next one.
pub fn least(st: &State) -> f32 {
    tall(st).0.min(2.0 * ui::whole(INSET) + rows_tall(1.5))
}

/// The card with the apps, `height` tall; what does not fit scrolls.
pub fn card(st: &State, height: f32, width: f32) -> Element<Msg> {
    let rows = &model(st).rows;
    let fold = tall(st).1;
    let scrolls = 2.0 * ui::whole(INSET) + rows_tall(rows.len() as f32) + fold > height + 0.5;
    let list = ui::column(rows.iter().map(|r| row(st, r, scrolls, width - 2.0 * INSET)).collect()).rows().spacing(size::BETWEEN);
    let list = ui::scroll_bar("notch/mixer", list, Color::TRANSPARENT, k::line()).expand(true);
    k::card(list, INSET).with(|s| s.height = Some(height))
}

fn picture(file: &str) -> Element<Msg> {
    let e = if file.starts_with('/') {
        let file = crate::services::tray_icon::seen(file, crate::theme::is_light());
        ui::image(file, false)
    } else {
        k::glyph(g::APP_WINDOW, ICON - 4.0)
    };
    e.halign(Align::Center).valign(Align::Center).with(|s| (s.width, s.height) = (Some(ICON), Some(ICON)))
}

/// `scrolls`: the wheel over the name moves the list, and only over the level
/// it moves the level. `width`: of the row.
fn row(st: &State, r: &Row, scrolls: bool, width: f32) -> Element<Msg> {
    let (id, level, muted) = (&r.app.id, r.level(), r.muted());
    let to = level.clamp(0.0, 1.0);
    let v = r.hold.shown(&r.glide(), to);
    let line = |t: &str| k::label(t, size::SMALL, FontWeight::Bold).valign(Align::Center);
    let says = ui::row(vec![line(&r.app.name).expand(true), line(&format!("{}%", percent(level)))]).spacing(size::AIR).with(|s| {
        // Over what is clicked, with its first and last letters inside of it.
        (s.height, s.padding.left, s.padding.right) = (Some(NAME), 2.0, 2.0);
    });
    let on = id.clone();
    let slider = p::level(p::Level { value: Some(v), look: r.hold.eyes(&r.glide(), to - v), silent: muted, loud: level > 1.0, ..p::Level::new(TRACK) })
        .key(format!("mixer-{id}"))
        // The keyboard's: the pointer's go to `on_pointer`.
        .on_click(act(Act::Mute(id.clone())))
        .on_pointer(move |p| act(Act::Slide(on.clone(), p)));
    let tip = if muted { tr("Activar", "Unmute") } else { tr("Silenciar", "Mute") };
    let button = |icon: &str, key: String, tip: &str, msg: Msg| p::button(Over::Card, Is::Plain, icon, msg).key(key).tooltip(tip);
    let mute = controls::speaker(muted, f64::from(level) * 100.0);
    let mut parts = vec![slider.expand(true), button(mute, format!("mixer-mute-{id}"), tip, act(Act::Mute(id.clone())))];

    let choices = routes(st, &r.app);
    let open = if choices.is_empty() { 0.0 } else { unfolded(st, &r.app) };
    if !choices.is_empty() {
        let place = outputs::sounds_on(st, &r.app.place);
        parts.push(button(outputs::icon(place), format!("mixer-route-{id}"), k::vstr(place, "description"), act(Act::Route(id.clone()))));
    }
    let main = ui::column(vec![says, ui::row(parts).spacing(size::BETWEEN)]);
    let main = ui::row(vec![picture(&r.app.file), main.expand(true)]).spacing(size::AIR).with(|s| {
        (s.height, s.padding.left) = (Some(TALL), size::AIR - INSET);
    });
    let on = id.clone();
    let main = if scrolls { main } else { main.on_scroll(move |d| act(Act::Wheel(on.clone(), d))) };
    // In a column folded too: what the pointer is on keeps its place.
    let mut out = vec![main];
    if open > 0.0 {
        let at = Some(outputs::chosen(&r.app.place, &choices));
        let glide = format!("{POP}/mark/mixer-{id}");
        out.push(controls::unfold(st, (&glide, &format!("mixer-{id}-")), open, Mouth::before(0.0, size::MAIN, width), width, &choices, at, |c| act(Act::Send(id.clone(), c.to.clone()))));
    }
    let key = format!("mixer-row-{id}");
    ui::column(out).key(key.clone()).transition(key)
}

/// For a popup that changes its shape with it.
pub fn motion() -> Msg {
    Msg::Motion(POP, Transition::fade().resize(frame::POP_CARD))
}

#[cfg(test)]
mod tests {
    use super::super::super::ShellApp;
    use super::*;
    use crate::ui::Kind;
    use serde_json::json;

    fn stream(i: u64, id: &str, volume: u32) -> Value {
        json!({"index": i, "app": id, "id": id, "name": id.to_uppercase(), "file": "", "volume": volume, "muted": false,
            "playing": true, "fixed": false, "output": null, "sink": "a"})
    }
    fn sounds(apps: &[Value]) -> Value {
        let sink = |n: &str| json!({"name": n, "description": n, "volume": 40, "kind": "speaker"});
        json!({"default_sink": "a", "sinks": [sink("a"), sink("b")], "apps": apps})
    }
    /// The menu of the sound, open with these.
    fn open(list: &[Value]) -> ShellApp {
        let mut app = ShellApp::new();
        app.st.topics.insert("volume", json!({"level": 40, "muted": false, "output": {"id": "a"}}));
        app.st.topics.insert("audio_devices", sounds(list));
        super::super::update(&mut app.st, Notch::Pop(Pop::Sound));
        app.st.open.insert(POP);
        app
    }
    /// The service read it all again.
    fn read(st: &mut State, list: &[Value]) -> Vec<Msg> {
        st.topics.insert("audio_devices", sounds(list));
        super::super::topic(st, "audio_devices")
    }
    fn rows(st: &State) -> Vec<&str> {
        model(st).rows.iter().map(|r| r.app.id.as_str()).collect()
    }
    /// The pointer on the level of `id`, where it says `v`.
    fn hand(st: &mut State, id: &str, phase: PointerPhase, v: f32) -> Vec<Msg> {
        update(st, Act::Slide(id.into(), controls::hand(TRACK, phase, v)))
    }
    fn sent(out: &[Msg]) -> Vec<String> {
        out.iter().filter_map(|m| if let Msg::Latest(w) | Msg::Run(w) = m { Some(w.join(" ")) } else { None }).collect()
    }
    fn armed(out: &[Msg], id: &str) -> bool {
        out.iter().any(|m| matches!(m, Msg::Arm(i, _) if *i == id))
    }
    fn moves(out: &[Msg]) -> usize {
        out.iter().filter(|m| matches!(m, Msg::Motion(POP, _))).count()
    }

    #[test]
    fn the_streams_of_an_app_are_one_row() {
        let mut list = [stream(7, "fox", 80), stream(8, "owl", 30), stream(9, "fox", 50), stream(10, "still", 100)];
        (list[2]["muted"], list[3]["fixed"]) = (json!(true), json!(true));
        let all = apps(&sounds(&list));
        let seen: Vec<_> = all.iter().map(|a| (a.name.as_str(), a.streams.as_str(), a.volume, a.muted)).collect();
        assert_eq!(seen, [("FOX", "7,9", 80.0, false), ("OWL", "8", 30.0, false), ("STILL", "10", 100.0, false)]);
        assert_eq!(all[0].at, ["/apps/0", "/apps/2"]);
        assert!(all[0].place["sink"] == "a" && all[2].place.is_null());
        // Silent when all of it is.
        list[0]["muted"] = json!(true);
        assert!(apps(&sounds(&list))[0].muted);
        // One that says nothing but its name.
        let bare = apps(&sounds(&[json!({"index": 3, "app": "Heron", "volume": 10}), json!({"app": "no index"})]));
        assert_eq!((bare.len(), bare[0].id.as_str(), bare[0].name.as_str(), bare[0].playing), (1, "heron", "Heron", true));
        assert!(apps(&Value::Null).is_empty());
    }

    #[test]
    fn only_what_plays_has_a_row_and_a_paused_stream_goes_along() {
        let mut list = [stream(7, "fox", 80), stream(8, "owl", 30), stream(9, "fox", 50)];
        (list[1]["playing"], list[2]["playing"]) = (json!(false), json!(false));
        let mut app = open(&list);
        assert_eq!(rows(&app.st), ["fox"]);
        assert_eq!(sent(&update(&mut app.st, Act::Mute("fox".into()))), ["sound app-mute 7,9 on"]);
        // On screen before the service says so, and back.
        assert!(app.st.notch.mixer.rows[0].muted());
        assert_eq!(sent(&update(&mut app.st, Act::Mute("fox".into()))), ["sound app-mute 7,9 off"]);
    }

    #[test]
    fn a_drag_moves_them_all_in_turns_and_ends_on_its_last_value() {
        let mut app = open(&[stream(7, "fox", 100), stream(9, "fox", 100)]);
        let st = &mut app.st;
        assert_eq!(sent(&hand(st, "fox", PointerPhase::Down, 0.5)), ["sound app-volume 7,9 50"]);
        for v in [0.55, 0.6, 0.65] {
            assert!(sent(&hand(st, "fox", PointerPhase::Move, v)).is_empty());
        }
        assert_eq!(sent(&timer(st, SEND)), ["sound app-volume 7,9 65"]);
        hand(st, "fox", PointerPhase::Move, 0.7);
        assert_eq!(sent(&hand(st, "fox", PointerPhase::Up, 0.7)), ["sound app-volume 7,9 70"]);
        // What it was a moment ago does not take it back.
        read(st, &[stream(7, "fox", 50), stream(9, "fox", 50)]);
        assert_eq!(percent(model(st).rows[0].level()), 70);
        read(st, &[stream(7, "fox", 70), stream(9, "fox", 70)]);
        assert!(model(st).rows[0].hold.held.is_none());
        // Moved from elsewhere.
        read(st, &[stream(7, "fox", 20), stream(9, "fox", 20)]);
        assert_eq!(percent(model(st).rows[0].level()), 20);
        // If the service never says it, what it says counts.
        timer(st, SEND);
        hand(st, "fox", PointerPhase::Down, 0.9);
        hand(st, "fox", PointerPhase::Up, 0.9);
        timer(st, SETTLE);
        assert_eq!(percent(model(st).rows[0].level()), 20);
    }

    /// By its knob it is taken without moving it, and the wheel takes the
    /// step of Ajustes; the popup closes with the last value said.
    #[test]
    fn the_knob_is_taken_where_it_is() {
        let mut app = open(&[stream(7, "fox", 40)]);
        let st = &mut app.st;
        assert!(sent(&hand(st, "fox", PointerPhase::Down, 0.42)).is_empty());
        assert_eq!(sent(&hand(st, "fox", PointerPhase::Move, 0.52)), ["sound app-volume 7 50"]);
        hand(st, "fox", PointerPhase::Up, 0.52);
        timer(st, SEND);
        assert_eq!(sent(&update(st, Act::Wheel("fox".into(), ScrollDir::Up))), ["sound app-volume 7 55"]);
        assert!(sent(&hand(st, "fox", PointerPhase::Scroll(ScrollDir::Up), 0.0)).is_empty());
        assert_eq!(sent(&closed(st)), ["sound app-volume 7 60"]);
        // Past the ends.
        let mut app = open(&[stream(7, "fox", 40)]);
        hand(&mut app.st, "fox", PointerPhase::Down, 0.9);
        hand(&mut app.st, "fox", PointerPhase::Move, 7.0);
        assert_eq!(model(&app.st).rows[0].level(), 1.0);
        // The release that never came, of a button that is not down.
        hand(&mut app.st, "fox", PointerPhase::Leave, 0.0);
        assert!(!model(&app.st).grabbed());
    }

    #[test]
    fn raising_a_muted_app_unmutes_it() {
        let quiet = |v: u32| {
            let mut s = stream(7, "fox", v);
            s["muted"] = json!(true);
            s
        };
        let mut app = open(&[quiet(40)]);
        let st = &mut app.st;
        // Lower, it is still muted.
        assert_eq!(sent(&update(st, Act::Wheel("fox".into(), ScrollDir::Down))), ["sound app-volume 7 35"]);
        timer(st, SEND);
        assert_eq!(sent(&hand(st, "fox", PointerPhase::Down, 0.8)), ["sound app-volume 7 80", "sound app-mute 7 off"]);
        timer(st, SEND);
        assert_eq!(sent(&hand(st, "fox", PointerPhase::Move, 0.9)), ["sound app-volume 7 90"], "once");
        hand(st, "fox", PointerPhase::Up, 0.9);
        read(st, &[quiet(90)]);
        assert!(!model(st).rows[0].muted(), "before the service says so");
        read(st, &[stream(7, "fox", 90)]);
        read(st, &[quiet(90)]);
        assert!(model(st).rows[0].muted(), "muted a moment later");
    }

    /// One that stops stays for the silence between two songs, and what comes
    /// goes to the end: nothing over it moves.
    #[test]
    fn rows_come_at_the_end_and_go_a_moment_later() {
        let (fox, owl, elk) = (stream(7, "fox", 80), stream(8, "owl", 30), stream(9, "elk", 50));
        let mut app = open(&[fox.clone(), owl.clone()]);
        let st = &mut app.st;
        let out = read(st, &[elk.clone(), fox.clone(), owl.clone()]);
        assert_eq!((rows(st), moves(&out)), (vec!["fox", "owl", "elk"], 1));
        let out = read(st, &[elk.clone(), owl.clone()]);
        assert_eq!((rows(st), moves(&out), armed(&out, LINGER)), (vec!["fox", "owl", "elk"], 0, true));
        // Another song of the same one.
        read(st, &[elk.clone(), owl.clone(), stream(12, "fox", 80)]);
        assert_eq!(moves(&timer(st, LINGER)), 0);
        assert_eq!(model(st).rows[0].app.streams, "12");
        let mut paused = stream(12, "fox", 80);
        paused["playing"] = json!(false);
        assert!(armed(&read(st, &[paused.clone(), elk.clone(), owl.clone()]), LINGER));
        assert_eq!((moves(&timer(st, LINGER)), rows(st)), (1, vec!["owl", "elk"]));
        // Nothing is left to wait for.
        assert!(!armed(&read(st, &[paused, elk, owl]), LINGER));
        read(st, &[]);
        timer(st, LINGER);
        assert!(rows(st).is_empty() && tall(st) == (0.0, 0.0));
    }

    /// What it opens with may be old: the first reading takes out what is no
    /// longer there without waiting.
    #[test]
    fn the_first_reading_does_not_wait() {
        let mut app = open(&[stream(7, "fox", 80), stream(8, "owl", 30)]);
        let out = read(&mut app.st, &[stream(8, "owl", 30)]);
        assert_eq!((rows(&app.st), armed(&out, LINGER)), (vec!["owl"], false));
    }

    #[test]
    fn no_row_comes_or_goes_under_a_drag() {
        let (fox, owl, elk) = (stream(7, "fox", 80), stream(8, "owl", 30), stream(9, "elk", 50));
        let mut app = open(&[fox.clone(), owl.clone()]);
        let st = &mut app.st;
        read(st, &[fox.clone(), owl.clone()]);
        hand(st, "owl", PointerPhase::Down, 0.6);
        let before = pop_sound::size(st, ui::Screen { width: 1600, height: 1000 });
        let out = read(st, &[owl.clone(), elk.clone()]);
        assert_eq!((rows(st), moves(&out)), (vec!["fox", "owl"], 0));
        assert!(moves(&timer(st, LINGER)) == 0 && rows(st) == ["fox", "owl"]);
        assert_eq!(pop_sound::size(st, ui::Screen { width: 1600, height: 1000 }), before);
        // Let go: the new one comes and the other one goes, in one move.
        let out = hand(st, "owl", PointerPhase::Up, 0.6);
        assert_eq!((rows(st), moves(&out), armed(&out, LINGER)), (vec!["owl", "elk"], 1, false));
        // One that stopped just now has its time.
        hand(st, "owl", PointerPhase::Down, 0.6);
        read(st, &[owl]);
        let out = hand(st, "owl", PointerPhase::Up, 0.6);
        assert_eq!((rows(st), moves(&out), armed(&out, LINGER)), (vec!["owl", "elk"], 0, true));
        assert_eq!((moves(&timer(st, LINGER)), rows(st)), (1, vec!["owl"]));
    }

    #[test]
    fn an_app_unfolds_where_it_can_sound() {
        let mut still = stream(9, "still", 50);
        still["fixed"] = json!(true);
        let mut app = open(&[stream(7, "fox", 50), stream(8, "fox", 50), still]);
        let st = &mut app.st;
        let height = |st: &State| tween::at_rest(|| tall(st).0);
        let folded = height(st);
        // The default one and the two devices.
        update(st, Act::Route("fox".into()));
        assert_eq!(height(st), folded + 3.0 * controls::step());
        assert_eq!(sent(&update(st, Act::Send("fox".into(), "b".into()))), ["sound app-output 7,8 b"]);
        let sinks: Vec<_> = k::items(&st.topic("audio_devices")["apps"]).iter().map(|a| k::vstr(a, "sink").to_owned()).collect();
        assert_eq!(sinks, ["b", "b", "a"]);
        assert_eq!(model(st).rows[0].app.place["output"], "b", "the service has not said so yet");
        assert!(pop_sound::key(st, &KeyPress::Escape).is_some());
        assert_eq!(height(st), folded);
        assert!(pop_sound::key(st, &KeyPress::Escape).is_none());
        // Nowhere to go: it can't be moved, or there is one device.
        update(st, Act::Route("still".into()));
        assert_eq!(height(st), folded);
        update(st, Act::Route("fox".into()));
        st.topics.get_mut("audio_devices").unwrap()["sinks"] = json!([{"name": "a", "description": "a"}]);
        assert_eq!(height(st), folded);
    }

    /// Four whole rows, and a half of the fifth: there are more.
    #[test]
    fn many_apps_scroll() {
        let many = |n: u64| (0..n).map(|i| stream(i, &format!("app{i}"), 50)).collect::<Vec<_>>();
        let tall = |n: u64| tall(&open(&many(n)).st).0;
        let of = |n: f32| 2.0 * INSET + n * ROW;
        assert_eq!([tall(1), tall(4)], [of(1.0) - size::BETWEEN, of(4.0) - size::BETWEEN]);
        assert_eq!([tall(5), tall(40)], [of(4.0) + TALL / 2.0; 2]);
        for (n, wheel) in [(4, true), (5, false)] {
            let app = open(&many(n));
            let e = row(&app.st, &model(&app.st).rows[0], n > 4, 300.0);
            let Kind::Box { children, .. } = &e.kind else { panic!() };
            // Over the name the wheel moves the list when there is more.
            assert_eq!(children[0].on_scroll.is_some(), wheel);
        }
    }
}
