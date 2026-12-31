//! The whole app fed with garbage. The release aborts on any panic, so no
//! topic, key, click or size may cause one, however odd it is.
//!
//! * `odd_topics_are_drawn` runs with the other tests: every topic full of
//!   odd values, drawn in every page and popup.
//! * `anything_goes` is the long one (`scripts/dev/basura`): it also clicks,
//!   types and runs commands, so it only runs shut in its own sandbox. The
//!   windows go through the steps of the engine too: their panels open, ride on
//!   one another and close (`ui::Stage`), and what changes in them plays.
//!   A step that never ends stops the run and says which one it was.

use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::{Page, Pop, BAR, NOTCH, POP};
use crate::garbage::{mangle, text, Rng};
use crate::settings::{self as cfg, Kind as K, Settings, Val};
use crate::theme::{self, ColorStyle, Theme};
use crate::ui::{self, element::Kind, transition, App, Chord, Drag, DragPhase, Element, KeyPress, Pointer, PointerPhase, Screen, ScrollDir};
use crate::views::{stability, BarPos, Msg, ShellApp};

/// Every topic with the values of a normal day.
pub(super) fn normal() -> BTreeMap<&'static str, Value> {
    let mut app = stability::rich_app();
    super::pop_shots::sample(&mut app);
    let mut all: BTreeMap<_, _> = app.st.topics.into_iter().collect();
    for (k, v) in super::widgets::shots::full(None).st.topics {
        all.insert(k, v);
    }
    let now = chrono::Utc::now().timestamp();
    let clip = |id: u32, kind: &str, more: Value| {
        let mut v = json!({"id": id, "type": kind, "pinned": id == 1, "title": null, "lines": 3, "bytes": 40, "preview": "x", "meta": "12:00", "text": "a\nb"});
        v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        v
    };
    let song = json!({"busName": "org.mpris.MediaPlayer2.x", "name": "x", "identity": "X", "title": "A song", "artist": "Someone", "cover": "/no",
        "status": "Playing", "canNext": true, "canPrev": true, "canPlay": true, "shuffle": true, "loop": "None", "volume": 62.0,
        "volumeWritable": true, "length": 254.0, "canSeek": true, "canLike": true, "liked": true, "track": "/t/1", "appIcon": null});
    let dev = |n: &str, bt: bool| json!({"name": n, "description": n, "volume": 33, "muted": false, "bluetooth": bt});
    let more = [
        ("clipboard", json!({"count": 6, "filter": "all", "query": "", "items": [
            clip(1, "text", json!({})), clip(2, "image", json!({"w": 640, "h": 480, "image": "/no.png", "thumb": "/no.png"})),
            clip(3, "files", json!({"files": 2, "preview": "a.txt, b.png"})), clip(4, "color", json!({"color": "#ff8fab", "preview": "#ff8fab"})),
            clip(5, "link", json!({"domain": "example.com", "preview": "https://example.com/a"})), clip(6, "text", json!({}))]})),
        ("apps", json!([{"name": "Zen", "desktop": "zen.desktop", "icon": "zen", "description": "Web"}, {"name": "kitty", "desktop": "kitty.desktop"}])),
        ("media", json!({"preferred": song, "players": [song], "playing": true, "app": {"class": "x", "icon": null}})),
        ("media_positions", json!({"org.mpris.MediaPlayer2.x": {"exact": 97.0, "position": 97, "at": 1.0, "playing": true, "rate": 1.0, "length": 254.0}, "x": {"position": 141}})),
        ("kanban", json!({"damaged": null, "board": {"todo": [{"text": "One", "color": "pink"}, "Two", {"text": "https://example.com/a", "color": "sky"}],
            "doing": [{"text": "Three", "color": "yellow"}], "done": ["Four"]}})),
        ("metrics", json!({"seq": 1, "host": {"user": "Me", "name": "Host", "os": "Arch Linux", "id": "arch"},
            "cpu": {"name": "AMD Ryzen", "pct": 12.4, "temp": 67.0, "threads": [62.0, 14.0, 33.0, 8.0]},
            "ram": {"used": 6.3e9, "total": 3.0e10, "pct": 21.0},
            "gpus": [{"name": "Radeon", "asleep": false, "pct": 76.0, "temp": 61.0, "watts": 25.2}, {"name": "RTX", "asleep": true}],
            "disks": [{"mount": "/", "model": "WD", "used": 5.0e11, "total": 9.5e11, "pct": 55.0, "temp": 41.0}],
            "net": {"iface": "wlan0", "rx": 1_840_000.0, "tx": 62_000.0}, "fans": [{"name": "cpu", "rpm": 3700}],
            "battery": {"pct": 78, "status": "Discharging", "watts": 18.4},
            "procs": [{"pid": 41231, "start": 1, "name": "zen", "cpu": 14.2, "mem": 2.1e9, "own": true}, {"pid": 811, "start": 1, "name": "kworker/u64:3", "cpu": 1.0, "mem": 0.0, "own": false}]})),
        ("audio_devices", json!({"available": true, "default_sink": "a", "default_source": "m", "sinks": [dev("a", false), dev("b", true)],
            "sources": [dev("m", false)], "apps": [{"index": 1, "app": "Spotify", "volume": 80, "muted": false}]})),
        ("activity", json!({"items": [{"id": "timer", "icon": "\u{e492}", "until": now * 1000 + 754_000, "tint": "pink"}, {"id": "copy", "icon": "x", "progress": 0.6, "tint": "green"}]})),
        ("privacy", json!({"mic": ["Zoom"], "camera": true, "screen": true, "recorded": true})),
        ("recording", json!({"active": true, "elapsed": 5, "paused": true, "countdown": 3, "project": true, "hidden": false, "marks": 3})),
        ("tunnel", json!({"links": [{"name": "tun0", "address": "10.10.14.7"}, {"name": "wg0", "address": "10.8.0.2"}], "target": "box.htb"})),
        ("claude", super::pop_claude::tests::sample()),
        ("tools", json!({"text": true})),
        ("updates", super::pop_updates::tests::sample(9)),
        ("snip", json!({"ready": true})),
        ("volume", json!({"level": 40, "muted": false, "icon": "x", "output": {"id": "a", "name": "a", "kind": "headphones", "bluetooth": true},
            "mute": {"state": "off", "icon": "x", "level": 60}})),
        ("osd", json!({"kind": "volume", "seq": 3})),
        ("lock_osd", json!({"kind": "caps", "on": true, "seq": 3})),
        ("leave", json!({"suspend": true, "hibernate": false})),
        ("shortcuts", super::keys::sample::shortcuts()),
        ("game", json!({"on": false})),
        ("idle", json!({"available": true})),
        ("sys", json!({"uptime": "1d 4:12", "cpu": 4, "ram": 30, "clock": {"hour": "21", "minutes": "57", "date": "mié 16 dic", "panel": ""},
            "network": {"type": "wifi", "style": "high", "icon": "", "label": "RED", "ssid": "RED"},
            "battery": {"name": "BAT0", "percent": 74, "status": "Discharging", "on_ac": false, "seconds_remaining": 11520, "watts": 14.2, "health": 93}})),
    ];
    all.extend(more);
    all
}

/// Settings nobody would pick together, all of them valid.
fn odd_settings(r: &mut Rng) -> Settings {
    let mut s = Settings::builtin();
    for d in cfg::DEFS {
        if !r.one_in(3) {
            continue;
        }
        let v = match d.kind {
            K::Bool | K::Auto => Val::Bool(r.one_in(2)),
            K::Int(a, b) => Val::Int(*r.pick(&[a, b, (a + b) / 2])),
            K::Float(a, b) => Val::Float(*r.pick(&[a, b, (a + b) / 2.0])),
            K::Choice(all) => Val::Str((*r.pick(all)).into()),
            K::Text => Val::Str(text(r)),
            K::Clock => Val::Str((*r.pick(&["%H:%M", "%I:%M %p", "%H:%M:%S\n%A %e", "%s", "é%%"])).into()),
            K::Color => Val::Str("#000000".into()),
            K::Theme => Val::Str((*r.pick(&["nosbar", "midnight", "nobody-has-it"])).into()),
            K::Order(_) => continue,
        };
        let _ = s.set(d.key, v);
    }
    let _ = s.set("notch.enabled", Val::Str((*r.pick(&["on", "on", "on", "off"])).into()));
    s
}

fn windows(app: &ShellApp) -> Vec<String> {
    let mut out: Vec<String> = App::windows(app).into_iter().map(|w| w.name).collect();
    if out.is_empty() {
        out.push(BAR.into());
    }
    out
}

/// What the elements on screen can send.
fn messages(el: &Element<Msg>, r: &mut Rng, out: &mut Vec<Msg>) {
    out.extend(el.on_click.iter().chain(&el.on_right_click).chain(&el.on_middle_click).cloned());
    let dir = |r: &mut Rng| if r.one_in(2) { ScrollDir::Up } else { ScrollDir::Down };
    if let Some(f) = &el.on_scroll {
        out.push(f(dir(r)));
    }
    if let Some(f) = &el.on_hover {
        out.push(f(r.one_in(2)));
    }
    let side = |r: &mut Rng| *r.pick(&[0.0, 1.0, 40.0, 300.0, 5000.0]);
    let at = |r: &mut Rng| *r.pick(&[-5000.0, -1.0, 0.0, 0.5, 20.0, 299.9, 5000.0]);
    if let Some(f) = &el.on_drag {
        out.push(f(Drag { phase: *r.pick(&[DragPhase::Start, DragPhase::Move, DragPhase::End]), x: at(r), y: at(r), at: (at(r), at(r)) }));
    }
    if let Some(f) = &el.on_pointer {
        let phase = *r.pick(&[
            PointerPhase::Down,
            PointerPhase::Move,
            PointerPhase::Up,
            PointerPhase::Leave,
            PointerPhase::Scroll(ScrollDir::Up),
            PointerPhase::Scroll(ScrollDir::Down),
            PointerPhase::Pan(0.0, 90.0),
            PointerPhase::Pinch(0.0),
        ]);
        out.push(f(Pointer { phase, x: at(r), y: at(r), w: side(r), h: side(r), button: r.below(4) as u8, mods: r.below(16) as u16 }));
    }
    match &el.kind {
        Kind::Box { children, .. } | Kind::Overlay { children } => children.iter().for_each(|c| messages(c, r, out)),
        Kind::CenterBox { start, center, end, .. } => {
            [start, center, end].into_iter().flatten().for_each(|c| messages(c, r, out));
        }
        Kind::Ring { child: Some(c), .. } | Kind::Scroll { child: c, .. } => messages(c, r, out),
        Kind::Slider { on_change: Some(f), .. } => out.push(f(*r.pick(&[0.0, 1.0, 0.333]))),
        Kind::Input { on_change, on_submit, .. } => {
            out.push(on_change(text(r)));
            out.extend(on_submit.clone());
        }
        Kind::TextArea { on_change, .. } => out.push(on_change.clone()),
        _ => {}
    }
}

fn key(r: &mut Rng) -> KeyPress {
    use KeyPress as P;
    match r.below(16) {
        0 => P::Escape,
        1 => P::Enter,
        2 => P::Tab,
        3 => P::BackTab,
        4 | 5 => P::Up,
        6 | 7 => P::Down,
        8 => P::Left,
        9 => P::Right,
        10 => P::Home,
        11 => P::End,
        12 => P::Backspace,
        13 => P::Delete,
        14 => P::Char(text(r)),
        _ => P::Char((*r.pick(&[" ", "a", "n", "j", "k", "/", "1", "9", "+", "-", "é"])).into()),
    }
}

fn command(r: &mut Rng) -> Vec<String> {
    // Every page and popup there is, and the lists that open inside one.
    let page = |r: &mut Rng| match r.below(Page::ALL.len() + 4) {
        0 => "wifi",
        1 => "bluetooth",
        2 => "night",
        3 => Page::Widgets.name(),
        i => Page::ALL[i - 4].name(),
    };
    let pop = |r: &mut Rng| r.pick(Pop::ALL).name();
    let word = match r.below(12) {
        0..=3 => vec!["notch", page(r)],
        4 => vec!["notch", "toggle", page(r)],
        5 => vec!["notch", pop(r)],
        6 => vec!["notch", *r.pick(&["dash", "close", "dashboard"])],
        7 => vec!["toggle", *r.pick(crate::views::POPUPS)],
        8 => vec!["bar", "position", *r.pick(&["left", "top", "right", "bottom"])],
        9 => vec!["close-all"],
        10 => vec!["theme", *r.pick(&["dark", "light", "toggle"])],
        _ => return (0..r.below(5)).map(|_| if r.one_in(2) { page(r).to_owned() } else { text(r) }).collect(),
    };
    word.into_iter().map(str::to_owned).collect()
}

const TIMERS: &[&str] = &["osd", "lock_osd", "clock_tick", "theme_auto"];

const SCREENS: &[(u32, u32)] = &[(1, 1), (320, 200), (720, 1280), (1024, 600), (1600, 1000), (2048, 1280), (5120, 1440)];

struct Run {
    app: ShellApp,
    normal: BTreeMap<&'static str, Value>,
    r: Rng,
    /// Timers the app armed, to go off later.
    armed: Vec<&'static str>,
    /// How the next change of each window animates.
    asked: Vec<(String, transition::Transition)>,
    /// The clock of the views: it goes on with each step.
    now: Instant,
    stage: ui::Stage,
    /// The screen of the stage: panels don't go from one to another.
    on: (Screen, ui::scale::Scale),
    /// What was on screen, and how many times.
    seen: BTreeMap<String, u32>,
}

impl Run {
    fn new(seed: u64) -> Self {
        let mut r = Rng::new(seed);
        cfg::install(odd_settings(&mut r));
        let mut app = ShellApp::new();
        app.bar_open = true;
        app.st.pos = *r.pick(&[BarPos::Top, BarPos::Top, BarPos::Left, BarPos::Right, BarPos::Bottom]);
        let normal = normal();
        for (k, v) in &normal {
            app.st.topics.insert(k, v.clone());
        }
        transition::set_motion(*r.pick(&[transition::Motion::Full, transition::Motion::Full, transition::Motion::Reduced, transition::Motion::Off]));
        let (width, height) = *r.pick(SCREENS);
        let on = (Screen { width, height }, ui::scale::Scale::new(*r.pick(&[1.0, 1.25, 1.6, 2.0])));
        let (armed, asked, seen) = Default::default();
        Self { app, normal, r, armed, asked, now: Instant::now(), stage: Default::default(), on, seen }
    }

    fn effects(&mut self, fx: Vec<ui::Effect>) {
        for e in fx {
            match e {
                ui::Effect::Timer { id, .. } => self.armed.push(id),
                ui::Effect::Transition { window, transition } => {
                    self.asked.retain(|(w, _)| *w != window);
                    self.asked.push((window, transition));
                }
                _ => {}
            }
        }
    }

    fn topic(&mut self, odds: usize) -> &'static str {
        let names: Vec<_> = self.normal.keys().copied().collect();
        let name = *self.r.pick(&names);
        let mut v = self.normal[name].clone();
        mangle(&mut v, &mut self.r, odds);
        App::on_topic(&mut self.app, name, &v);
        let fx = App::take_effects(&mut self.app);
        self.effects(fx);
        name
    }

    fn look(&mut self) {
        theme::scoped(Some((
            *self.r.pick(&[Theme::Dark, Theme::Light]),
            *self.r.pick(&[ColorStyle::Pildora, ColorStyle::Pildora, ColorStyle::Aylur, ColorStyle::Midnight]),
        )));
    }

    /// `name` is on screen: what there is in it is noted for the end.
    fn view(&mut self, name: &str, screen: Screen, scale: ui::scale::Scale) -> Element<Msg> {
        let (st, side) = (&self.app.st, self.app.st.pos.as_str());
        let what = match name {
            NOTCH => super::page(st).map(Page::name),
            POP => super::pop(st).map(Pop::name),
            _ => None,
        };
        *self.seen.entry(format!("{name} {} {side}", what.unwrap_or("-"))).or_default() += 1;
        ui::scale::viewing(scale, || App::view(&self.app, name, screen))
    }

    fn draw(&mut self) -> String {
        let (width, height) = *self.r.pick(SCREENS);
        let screen = Screen { width, height };
        let open = windows(&self.app);
        let name = self.r.pick(&open).clone();
        self.look();
        let scale = ui::scale::Scale::new(*self.r.pick(&[1.0, 1.25, 2.0]));
        let el = self.view(&name, screen, scale);
        if let Some(odd) = ui::scale::viewing(scale, || ui::unsound(&el, width as f32, height as f32)) {
            panic!("a box of {name} has no place: {odd}");
        }
        // Small sizes: what is laid out is the same and it draws faster.
        let _ = ui::render_pixmap_scaled(el, width.min(1100), height.min(500), scale);
        name
    }

    /// Everything open goes to the stage, as after any change, and some frames
    /// go by. One in some times until nothing moves: each panel is in its place.
    fn play(&mut self) -> String {
        let (screen, scale) = self.on;
        let open = windows(&self.app);
        self.look();
        self.stage.keep(&open);
        for name in &open {
            let el = self.view(name, screen, scale);
            self.stage.view(name, el, screen, scale, self.now);
        }
        let whole = self.r.one_in(6) && screen.width <= 1600;
        let steps: &[u64] = self.r.pick(&[&[0, 8][..], &[0, 60, 90], &[4, 30, 200, 300], &[0, 100, 500, 1000, 3000]]);
        let mut moving = true;
        for ms in steps {
            self.now += Duration::from_millis(*ms);
            moving = self.stage.frame(screen, scale, whole, self.now);
        }
        if *steps.last().unwrap() >= 3000 {
            // The panel first and what rides on it with it.
            let still = !moving || !self.stage.frame(screen, scale, whole, self.now);
            assert!(still || self.stage.glides(), "something moves for ever");
            if screen.width >= 720 && screen.height >= 600 {
                self.stage.settled().unwrap();
            }
        }
        if self.r.one_in(12) {
            self.stage.close(self.now);
            for ms in [0, 50, 90, 400] {
                self.now += Duration::from_millis(ms);
                self.stage.frame(screen, scale, whole, self.now);
            }
            self.stage = Default::default();
        }
        open.join(" ")
    }

    /// A change of a window, with the transition the app asks for: from what
    /// it had before some steps to what it has after.
    fn change(&mut self) -> String {
        let (w, h) = *self.r.pick(&[(320, 200), (1024, 440), (720, 500)]);
        let screen = Screen { width: w, height: h };
        let open = windows(&self.app);
        let name = self.r.pick(&open).clone();
        self.look();
        let scale = ui::scale::Scale::new(1.0);
        let before = self.view(&name, screen, scale);
        self.asked.clear();
        let mut how = String::new();
        for _ in 0..1 + self.r.below(3) {
            how += &self.act();
            how.push(' ');
        }
        let after = if windows(&self.app).contains(&name) { self.view(&name, screen, scale) } else { ui::spacer() };
        let asked = self.asked.iter().find(|(w, _)| *w == name).map(|(_, t)| t.clone());
        let side = *self.r.pick(&[ui::Side::Left, ui::Side::Right, ui::Side::Top, ui::Side::Bottom]);
        let t = asked.unwrap_or_else(|| match self.r.below(3) {
            0 => transition::Transition::fade(),
            1 => transition::Transition::slide(side),
            _ => transition::Transition::nudge(side, 24.0),
        });
        let from = (!self.r.one_in(4)).then_some(&before);
        let shown = self.r.one_in(2);
        if self.r.one_in(3) {
            transition::preview_interrupted(&before, &after, &before, w, h, &t, shown, *self.r.pick(&[0, 40, 170]), &[0, 60, 400]);
        } else {
            transition::preview(from, &after, w, h, &t, shown, &[0, 16, 110, 400]);
        }
        format!("change {name} {} by {how}", t.label())
    }

    fn step(&mut self) -> String {
        self.now += Duration::from_millis(*self.r.pick(&[0, 1, 16, 200, 5000]));
        transition::set_now(Some(self.now));
        match self.r.below(24) {
            0..=17 => self.act(),
            18 | 19 => format!("draw {}", self.draw()),
            20 | 21 => format!("play {}", self.play()),
            22 => self.change(),
            _ => {
                // One topic after another with nothing drawn in between.
                for _ in 0..self.r.below(12) {
                    self.topic(6);
                }
                "topics".into()
            }
        }
    }

    /// Something happens to the app.
    fn act(&mut self) -> String {
        match self.r.below(18) {
            0..=6 => format!("topic {}", self.topic(12)),
            7..=9 => {
                let args = command(&mut self.r);
                let (_, fx) = App::on_command(&mut self.app, &args);
                self.effects(fx);
                format!("command {args:.200?}")
            }
            10..=12 => {
                let open = windows(&self.app);
                let (w, k) = (self.r.pick(&open).clone(), key(&mut self.r));
                let mods = *self.r.pick(&[0, 0, 1, 4, 5, 8, 0x40]);
                let sym = *self.r.pick(&[0, 0x61, 0x6e, Chord::F2, Chord::DELETE, 0xffff_ffff]);
                let chord = Chord { key: &k, sym, mods, field: None, end: self.r.one_in(2) };
                let fx = App::on_chord(&mut self.app, &w, chord).unwrap_or_default();
                self.effects(fx);
                let what = format!("key {k:.60?} {w}");
                let fx = match self.r.below(12) {
                    0 => App::on_escape(&mut self.app, &w),
                    1 => App::on_outside_click(&mut self.app, &w),
                    2 => {
                        App::opened_on(&mut self.app, &w, self.r.pick(&["", "eDP-1", "é"]));
                        App::on_press(&mut self.app, &w);
                        App::on_key(&mut self.app, &w, k)
                    }
                    _ => App::on_key(&mut self.app, &w, k),
                };
                self.effects(fx);
                what
            }
            13..=16 => {
                let open = windows(&self.app);
                let w = self.r.pick(&open).clone();
                let (width, height) = *self.r.pick(SCREENS);
                let el = App::view(&self.app, &w, Screen { width, height });
                let mut all = Vec::new();
                messages(&el, &mut self.r, &mut all);
                let what = format!("click {w}");
                for _ in 0..self.r.below(6) {
                    if all.is_empty() {
                        break;
                    }
                    let msg = all.swap_remove(self.r.below(all.len()));
                    let fx = App::update(&mut self.app, msg);
                    self.effects(fx);
                }
                what
            }
            _ => {
                let id = self.armed.pop().unwrap_or(*self.r.pick(TIMERS));
                let fx = App::on_timer(&mut self.app, id);
                self.effects(fx);
                format!("timer {id}")
            }
        }
    }
}

/// Which step is going on and since when: one that never ends would hang the
/// run without a word.
static STEP: Mutex<Option<(u64, u64, Instant)>> = Mutex::new(None);
const FOREVER: Duration = Duration::from_secs(60);

fn watch() {
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_secs(1));
        if let Some((seed, n, since)) = *STEP.lock().unwrap() {
            if since.elapsed() > FOREVER {
                eprintln!("HANGS seed {seed} step {n}: more than {FOREVER:?}");
                std::process::abort();
            }
        }
    });
}

/// Places that panicked, with how it got there.
static FOUND: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

#[test]
#[ignore = "clicks and runs everything: only inside scripts/dev/basura"]
fn anything_goes() {
    // It presses "shut down" sooner or later.
    assert!(std::env::var_os("NOSBAR_BASURA").is_some(), "run it with scripts/dev/basura");
    let env = |k: &str, d: u64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    let (from, runs, steps) = (env("SEMILLA", 1), env("VUELTAS", 40), env("PASOS", 400));
    std::panic::set_hook(Box::new(|i| {
        let what = i.payload().downcast_ref::<String>().cloned().or_else(|| i.payload().downcast_ref::<&str>().map(|s| s.to_string()));
        let what = what.unwrap_or_default();
        // The echo of an earlier one.
        if what.contains("PoisonError") {
            return;
        }
        let at = i.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let trace = std::backtrace::Backtrace::force_capture().to_string();
        let ours: Vec<&str> = trace.lines().filter(|l| l.contains("at ./src") && !l.contains("garbage")).take(6).map(str::trim).collect();
        FOUND.lock().unwrap().entry(at).or_insert(format!("{what:.300}\n      {}", ours.join("\n      ")));
    }));
    watch();
    let mut slow: BTreeMap<String, Duration> = BTreeMap::new();
    let mut seen: BTreeMap<String, u32> = BTreeMap::new();
    let mut last = 0;
    for seed in from..from + runs {
        let mut run = Run::new(seed);
        for n in 0..steps {
            let at = Instant::now();
            *STEP.lock().unwrap() = Some((seed, n, at));
            let what = catch_unwind(AssertUnwindSafe(|| run.step()));
            let took = at.elapsed();
            if took > Duration::from_millis(400) {
                let what = what.as_ref().map_or("?".to_owned(), |w| w.chars().take(80).collect());
                let old = slow.entry(what).or_default();
                *old = took.max(*old);
            }
            let now = FOUND.lock().unwrap().len();
            if now > last {
                last = now;
                eprintln!("seed {seed} step {n}: {now} so far");
            }
        }
        run.seen.into_iter().for_each(|(what, times)| *seen.entry(what).or_default() += times);
    }
    *STEP.lock().unwrap() = None;
    transition::set_now(None);
    let _ = std::panic::take_hook();
    eprintln!("on GNOME: {}; seen, by window, page and side of the bar:", crate::session::is_gnome());
    for (what, times) in &seen {
        eprintln!("SEEN {times:6} {what}");
    }
    for (what, took) in &slow {
        eprintln!("slow {took:?}: {what}");
    }
    let found = FOUND.lock().unwrap();
    for (at, what) in found.iter() {
        eprintln!("PANIC {at}: {what}");
    }
    assert!(found.is_empty(), "{} places panic", found.len());
}

#[test]
fn odd_topics_are_drawn() {
    let mut r = Rng::new(7);
    let normal = normal();
    let mut s = Settings::builtin();
    s.set("notch.enabled", Val::Str("on".into())).unwrap();
    cfg::install(s);
    theme::scoped(Some((Theme::Dark, ColorStyle::Pildora)));
    let screen = Screen { width: 1100, height: 440 };
    for odds in [0, 1, 3, 9, 30] {
        let mut app = ShellApp::new();
        app.bar_open = true;
        app.st.pos = BarPos::Top;
        app.st.open.extend([NOTCH, POP]);
        for (name, v) in &normal {
            let mut v = v.clone();
            mangle(&mut v, &mut r, odds);
            App::on_topic(&mut app, name, &v);
        }
        for i in 0..Page::ALL.len().max(Pop::ALL.len()) {
            app.st.notch.page = Some(Page::ALL[i % Page::ALL.len()]);
            app.st.notch.pop = Some(Pop::ALL[i % Pop::ALL.len()]);
            for w in [NOTCH, POP, BAR, super::REC] {
                let el = App::view(&app, w, screen);
                assert_eq!(ui::unsound(&el, 1100.0, 440.0), None, "{w} {i}");
                ui::render_pixmap_scaled(el, 1100, 440, ui::scale::Scale::new(1.0)).unwrap();
            }
        }
    }
    theme::scoped(None);
    cfg::install(Settings::builtin());
}
