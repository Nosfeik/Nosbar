//! The example of a shortcut under its row in Ajustes → Teclado: the little
//! desktop and the keys of the page, for the keys of that row alone.
//!
//! One row has it, the first until another one is picked. It goes and rests
//! as on the page, but only while it is in view: `follow` says when that is
//! worth a look, which is before each start (`ShellApp::example_fx`).

use std::cell::Cell;
use std::time::Duration;

use serde_json::Value;

use super::super::super::{settings, Msg, State};
use super::super::kit as k;
use super::caps::Cap;
use super::{data, msg, played, stage, transition, Act, STAGE_R};
use crate::ui::transition::{Motion, Transition};
use crate::ui::{self, Align, Edges, Element};

pub const LOOP: &str = "notch/keys/row";
/// The key of what is drawn.
pub const KEY: &str = "settings_sc_example";
/// The list stopped moving.
const SETTLE_MS: u64 = 150;

const STAGE: f32 = 320.0;
/// The least the keys take beside it.
const BESIDE: f32 = 200.0;

#[derive(Default)]
enum Open {
    #[default]
    First,
    Row(String),
    None,
}

#[derive(Default)]
pub struct Model {
    open: Open,
    /// The row that has it, and its place in the list.
    row: Option<(usize, Value)>,
    /// The page's, with only that one in it.
    one: super::Model,
    /// Its time to start again came.
    due: bool,
    /// Out of view: it waits for the list to move from here.
    asleep: Option<i64>,
}

/// What `follow` asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Next {
    Nothing,
    /// To see whether it is in view, and `start`.
    Look,
    /// The list is moving: the same, once it stops.
    Wait,
}

/// The rows of the topic by a name: in i3, their keys.
pub fn id(b: &Value) -> &str {
    b["id"].as_str().or(b["keys"].as_str()).unwrap_or("")
}

/// Which of the rows shown has the example.
pub fn which<'a>(st: &State, rows: impl Iterator<Item = &'a Value> + Clone) -> Option<usize> {
    let first = || rows.clone().position(data::works);
    match &st.notch.keys_row.open {
        Open::First => first(),
        Open::Row(open) => rows.clone().position(|b| id(b) == open && data::works(b)).or_else(first),
        Open::None => None,
    }
}

/// A click on a row: its example comes out under it, or goes if it was there.
pub fn click(b: &Value, open: bool) -> Msg {
    let id = id(b);
    let to = msg(Act::Row((!open).then(|| id.to_owned())));
    Msg::Many(vec![Msg::Motion(settings::WINDOW, Transition::fade()), Msg::Hold(settings::WINDOW, control(b), Box::new(to))])
}
/// The key of what is clicked.
pub fn control(b: &Value) -> String {
    format!("settings_sc_show_{}", id(b))
}

pub(super) fn set(st: &mut State, open: Option<String>) {
    st.notch.keys_row.open = open.map_or(Open::None, Open::Row);
}

/// Ajustes opens: the first one again.
pub fn reset(st: &mut State) {
    st.notch.keys_row.open = Open::First;
}

fn alone(b: &Value) -> super::Model {
    super::Model { entries: data::one(b).into_iter().collect(), ..super::Model::default() }
}

/// After every change. `row`: the one that has the example now, if Ajustes
/// is on that page.
pub fn follow(st: &mut State, row: Option<(usize, Value)>) -> Next {
    let at = settings::offset(st);
    let m = &mut st.notch.keys_row;
    if m.row != row {
        super::scenes::forget();
        m.one = row.as_ref().map(|(_, b)| alone(b)).unwrap_or_default();
        m.row = row;
        // Not in the middle of a word: once the search rests.
        return if settings::query().is_empty() { Next::Look } else { Next::Wait };
    }
    match m.asleep {
        _ if std::mem::take(&mut m.due) && m.row.is_some() => Next::Look,
        Some(was) if was != at => {
            m.asleep = Some(at);
            Next::Wait
        }
        _ => Next::Nothing,
    }
}

pub fn wait() -> Vec<Msg> {
    vec![Msg::Arm(LOOP, SETTLE_MS)]
}

/// It starts, or sleeps out of view.
pub fn start(st: &mut State, seen: bool) -> Vec<Msg> {
    let at = settings::offset(st);
    let m = &mut st.notch.keys_row;
    let again = m.one.start.is_some();
    let ms = super::begin(&mut m.one, again, seen && transition::motion() == Motion::Full);
    m.asleep = (m.row.is_some() && !seen).then_some(at);
    m.due = false;
    vec![ms.map_or(Msg::Disarm(LOOP), |ms| Msg::Arm(LOOP, ms))]
}

pub(super) fn timer(st: &mut State) -> Vec<Msg> {
    st.notch.keys_row.due = true;
    Vec::new()
}

/// Ajustes moves on its own (`App::animating`): not while it rests.
pub fn playing(st: &State) -> bool {
    let m = &st.notch.keys_row.one;
    st.open.contains(settings::WINDOW) && super::goes(m)
}

/// While only it moves (`App::still_for`).
pub fn still_for(st: &State) -> Option<Duration> {
    st.notch.keys_row.one.step_in().filter(|_| playing(st))
}
/// It alone, as `view` last had it.
pub fn part(st: &State) -> Option<Element<Msg>> {
    let (_, b) = st.notch.keys_row.row.as_ref()?;
    Some(view(st, b, ROOM.get()?))
}

thread_local! {
    /// The room it had in the last view of Ajustes.
    static ROOM: Cell<Option<f32>> = const { Cell::new(None) };
}

/// Under the row, `room` wide: the keys beside the desktop, or under it.
pub fn view(st: &State, b: &Value, room: f32) -> Element<Msg> {
    ROOM.set(Some(room));
    let own = &st.notch.keys_row;
    let still;
    let m = if own.row.as_ref().is_some_and(|(_, row)| row == b) {
        &own.one
    } else {
        still = alone(b);
        &still
    };
    let Some(e) = m.entries.first() else { return ui::row(vec![]) };
    let wide = STAGE.min(room);
    let mut parts = vec![stage(st, m, 0, wide, STAGE_R)];
    let beside = room - wide - k::GAP >= BESIDE;
    if b["keys"].as_str().is_some_and(|keys| !keys.is_empty()) {
        let way = &e.ways[0];
        let space = if beside { room - wide - k::GAP } else { room };
        let size = super::caps::fits(Cap::Solid, way, space, true, &[48.0, 40.0, 34.0, 28.0, 24.0]).unwrap_or(20.0);
        parts.push(ui::row(vec![played(Cap::Solid, m, 0, way, size, true).halign(Align::Center).expand(true)]).expand(true));
    }
    let all = if beside { ui::row(parts) } else { ui::column(parts) };
    all.spacing(k::GAP).key(KEY).with(|s| s.margin = Edges::trbl(6.0, 0.0, 14.0, 4.0))
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use std::time::Instant;

    use super::super::scenes::{Kind, Scene};
    use super::super::{sample, scenes};
    use super::*;
    use crate::settings::{self as cfg, Settings, Val};
    use crate::ui::{App, Effect, Screen, ScrollDir};
    use crate::views::notch::{Act as Notch, Page};
    use crate::views::{settings_p3, ShellApp};

    const TALL: Screen = Screen { width: 2560, height: 1600 };
    const LOW: Screen = Screen { width: 1280, height: 720 };

    fn install(overview: bool) {
        let mut s = Settings::builtin();
        s.set("notch.enabled", Val::Str("on".into())).unwrap();
        s.set("windows.overview", Val::Bool(overview)).unwrap();
        cfg::install(s);
    }
    fn app(screen: Screen) -> ShellApp {
        install(false);
        let mut app = ShellApp::new();
        app.st.screen = screen;
        app.st.topics.insert("shortcuts", sample::shortcuts());
        app
    }
    /// On the page of the keyboard. What it asks for.
    fn open(app: &mut ShellApp) -> Vec<Effect> {
        app.update(Msg::Show(settings::WINDOW));
        let page = settings::SECTIONS.iter().position(|s| s.id == "keyboard").unwrap();
        app.update(Msg::SetUi(settings::SECTION_KEY, page as i64))
    }
    fn row(app: &ShellApp) -> Option<String> {
        settings_p3::example(&app.st).map(|(_, b)| id(&b).to_owned())
    }
    fn bind(id: &str, keys: &str) -> Value {
        json!({"id": id, "keys": keys, "command": id, "es": null, "mode": "default"})
    }
    /// Where it is once the list gets where the wheel sent it.
    fn place(app: &ShellApp, key: &str) -> Option<(f32, f32, f32, f32)> {
        ui::tween::at_rest(|| shown(app, key))
    }
    /// Where it is now.
    fn shown(app: &ShellApp, key: &str) -> Option<(f32, f32, f32, f32)> {
        let s = app.st.screen;
        ui::locate(&app.view(settings::WINDOW, s), s.width as f32, s.height as f32, key)
    }
    fn timer_of(fx: &[Effect]) -> Option<u64> {
        fx.iter().rev().find_map(|f| if let Effect::Timer { id: LOOP, ms } = f { Some(*ms) } else { None })
    }
    fn tick(app: &mut ShellApp) -> Vec<Effect> {
        app.update(Msg::Notch(Notch::Timer(LOOP)))
    }
    fn wheel(app: &mut ShellApp, dir: ScrollDir, times: usize) -> Vec<Effect> {
        fn list(e: &Element<Msg>) -> Option<&Element<Msg>> {
            if e.on_scroll.is_some() {
                return Some(e);
            }
            (0..ui::child_count(e)).find_map(|i| list(ui::child_at(e, i)?))
        }
        let msg = list(&app.view(settings::WINDOW, app.st.screen)).unwrap().on_scroll.as_ref().unwrap()(dir);
        (0..times).flat_map(|_| app.update(msg.clone())).collect()
    }

    #[test]
    fn a_row_shows_what_its_own_keys_do() {
        install(false);
        let scene = |id: &str| data::one(&bind(id, "Super+J")).map(|e| e.scene);
        assert_eq!(scene("nuestros/lanzador"), Some(Scene::Notch(Kind::Launcher)));
        // Of a series, its number.
        assert_eq!(scene("wm/switch-to-workspace-7"), Some(Scene::Go { to: 7, take: false }));
        assert_eq!(scene("wm/move-to-workspace-2"), Some(Scene::Go { to: 2, take: true }));
        // Of the ones that go to both sides, its side.
        for (id, at) in [("wm/switch-to-workspace-left", 0), ("wm/switch-to-workspace-right", 1), ("nuestros/mosaico-foco-abajo", 3), ("medios/volume-up-static", 1)] {
            let e = data::one(&bind(id, "Super+J")).unwrap();
            let acts = scenes::script(e.scene, &e.ways[0]).acts;
            assert!(acts.iter().all(|a| a.0 == at), "{id}: {acts:?}");
        }
        // Every one of a session has something to see, with keys or without.
        for b in sample::shortcuts()["bindings"].as_array().unwrap() {
            let e = data::one(b);
            assert_eq!(e.is_some(), data::works(b), "{b}");
            assert!(e.is_none_or(|e| !e.ways.is_empty() && !e.ways[0].keys.is_empty()), "{b}");
        }
        // Pressing these does nothing.
        assert_eq!(scene("wm/switch-to-workspace-up"), None);
        assert_eq!((scene("shell/toggle-overview"), scene("shell/toggle-application-view")), (None, Some(Scene::Notch(Kind::Launcher))));
        install(true);
        assert_eq!((scene("shell/toggle-overview"), scene("shell/toggle-application-view")), (Some(Scene::Overview), Some(Scene::Apps)));
        // A command of i3, and one of a mode that is not the usual one.
        let i3 = |mode: &str| json!({"keys": "Super+3", "command": "workspace number 3", "mode": mode});
        assert_eq!(data::one(&i3("default")).unwrap().scene, Scene::Go { to: 3, take: false });
        assert!(data::one(&i3("resize")).is_none());
        cfg::install(Settings::builtin());
    }

    #[test]
    fn the_first_one_has_it_until_another_is_clicked() {
        let mut app = app(TALL);
        assert!(row(&app).is_none());
        open(&mut app);
        let all = app.st.topics["shortcuts"]["bindings"].as_array().unwrap().clone();
        let first = id(&all[0]).to_owned();
        assert_eq!(row(&app).as_ref(), Some(&first));
        assert!(place(&app, KEY).unwrap().1 > place(&app, &control(&all[0])).unwrap().1);
        // Another one: under that, and only there.
        app.update(click(&all[4], false));
        assert_eq!(row(&app).as_deref(), Some(id(&all[4])));
        let (at, next) = (place(&app, KEY).unwrap(), place(&app, &control(&all[5])).unwrap());
        assert!(at.1 > place(&app, &control(&all[4])).unwrap().1 && at.1 + at.3 <= next.1);
        // The search leaves it out: the first it finds.
        app.update(Msg::Input(settings_p3::SHORTCUTS_SEARCH, "web browser".into()));
        assert_eq!(row(&app).as_deref(), Some("personal/custom0/"));
        app.update(Msg::Input(settings_p3::SHORTCUTS_SEARCH, String::new()));
        assert_eq!(row(&app).as_deref(), Some(id(&all[4])));
        // Again on it, none; and the first when Ajustes opens the next time.
        app.update(click(&all[4], true));
        assert!(row(&app).is_none() && place(&app, KEY).is_none() && !playing(&app.st));
        app.update(Msg::Close(settings::WINDOW));
        open(&mut app);
        assert_eq!(row(&app), Some(first));
        cfg::install(Settings::builtin());
    }

    /// What closes over it doesn't take it from under the pointer.
    #[test]
    fn a_click_leaves_the_row_where_it_was() {
        let mut app = app(TALL);
        open(&mut app);
        let all = app.st.topics["shortcuts"]["bindings"].as_array().unwrap().clone();
        wheel(&mut app, ScrollDir::Down, 12);
        let list = place(&app, settings::LIST).unwrap();
        let end = list.1 + list.3;
        // Some with room under them.
        let top = all.iter().position(|b| place(&app, &control(b)).is_some_and(|r| r.1 > list.1 + 60.0)).unwrap();
        for (i, open) in [(top + 1, false), (top + 3, false), (top, false), (top, true)] {
            let was = place(&app, &control(&all[i])).unwrap().1;
            app.update(click(&all[i], open));
            // At once: it does not go away and come back.
            let now = shown(&app, &control(&all[i])).unwrap().1;
            assert!((was - now).abs() < 1.5, "{i}: {was} {now}");
        }
        // One at the bottom goes up as far as its example needs.
        let low = all.iter().rfind(|b| place(&app, &control(b)).is_some_and(|r| r.1 + r.3 < end)).unwrap();
        app.update(click(low, false));
        let example = place(&app, KEY).unwrap();
        assert!(example.1 > list.1 && example.1 + example.3 <= end + 0.5, "{example:?} in {list:?}");
        cfg::install(Settings::builtin());
    }

    #[test]
    fn it_goes_only_while_it_is_in_view() {
        transition::set_motion(Motion::Full);
        let t0 = Instant::now();
        let after = |ms: u64| transition::set_now(Some(t0 + Duration::from_millis(ms)));
        after(0);
        let mut app = app(TALL);
        let long = timer_of(&open(&mut app)).expect("it starts with the page");
        assert!(app.animating(settings::WINDOW) && !app.animating(crate::views::notch::NOTCH));
        // Done, it rests until the timer.
        after(long - 200);
        assert!(!playing(&app.st));
        assert!(timer_of(&tick(&mut app)).is_none() && playing(&app.st) && app.st.notch.keys_row.one.again);
        // Twice, and then it stays: a page that is only open paints nothing.
        after(2 * long + 100);
        assert!(!playing(&app.st) && !app.animating(settings::WINDOW));
        // Out of view it is let go: no timer, and nothing to paint.
        wheel(&mut app, ScrollDir::Down, 30);
        after(3 * long);
        assert!(timer_of(&tick(&mut app)).is_none() && !playing(&app.st));
        assert!(timer_of(&app.update(Msg::Many(Vec::new()))).is_none());
        // Back, it goes once the list stops.
        assert_eq!(timer_of(&wheel(&mut app, ScrollDir::Up, 30)), Some(SETTLE_MS));
        assert!(!playing(&app.st));
        assert!(timer_of(&tick(&mut app)).is_some_and(|ms| ms > SETTLE_MS) && playing(&app.st));
        // On another page or closed there is nothing left of it.
        let gone = |fx: Vec<Effect>| fx.iter().any(|f| matches!(f, Effect::CancelTimer(LOOP)));
        assert!(gone(app.update(Msg::SetUi(settings::SECTION_KEY, 0))) && !playing(&app.st));
        open(&mut app);
        assert!(playing(&app.st));
        assert!(gone(app.update(Msg::Close(settings::WINDOW))) && !playing(&app.st));
        // Without animations it is the frame that says it.
        transition::set_motion(Motion::Off);
        assert!(timer_of(&open(&mut app)).is_none() && !playing(&app.st) && place(&app, KEY).is_some());
        transition::set_motion(Motion::Full);
        transition::set_now(None);
        cfg::install(Settings::builtin());
    }

    #[test]
    fn other_keys_show_at_once() {
        transition::set_motion(Motion::Full);
        let mut app = app(TALL);
        open(&mut app);
        let mut topic = app.st.topics["shortcuts"].clone();
        topic["bindings"][0]["keys"] = "Super+Alt+J".into();
        app.st.notch.keys_row.one.start = None;
        app.on_topic("shortcuts", &topic);
        let m = &app.st.notch.keys_row.one;
        assert_eq!(m.entries[0].combos[0], data::Combo { mods: data::SUPER | data::ALT, key: "J".into(), at: 0 });
        assert!(m.start.is_some());
        cfg::install(Settings::builtin());
    }

    #[test]
    fn the_page_goes_to_the_row_with_its_example() {
        let mut app = app(LOW);
        // The sample has its names in Spanish.
        crate::i18n::install(false);
        app.update(Msg::Notch(Notch::Open(Page::Keys)));
        let i = app.st.notch.keys.entries.iter().position(|e| e.id == "nuestros/notas").unwrap();
        app.update(msg(Act::Change(i)));
        assert_eq!(row(&app).as_deref(), Some("nuestros/notas"));
        cfg::install(Settings::builtin());
    }

    /// What the engine puts in the view by itself is what the view would have.
    #[test]
    fn the_example_alone_is_the_one_of_its_row() {
        let t0 = Instant::now();
        transition::set_now(Some(t0));
        transition::set_motion(Motion::Full);
        let mut app = app(TALL);
        open(&mut app);
        let hash = |e: &Element<Msg>| ui::frame_hash(e, &Default::default(), 100, 100);
        let mut old = app.view(settings::WINDOW, TALL);
        for ms in [100, 400, 900] {
            transition::set_now(Some(t0 + Duration::from_millis(ms)));
            assert!(app.still_for(settings::WINDOW).is_some_and(|d| d <= Duration::from_millis(16)));
            *ui::keyed_mut(&mut old, KEY).unwrap() = app.moving_part(settings::WINDOW).unwrap();
            assert_eq!(hash(&old), hash(&app.view(settings::WINDOW, TALL)), "at {ms}");
        }
        transition::set_now(None);
        cfg::install(Settings::builtin());
    }
}
