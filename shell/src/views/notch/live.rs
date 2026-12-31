//! The closed notch beside the side bar: nothing stays on the top edge, so
//! it is only there while something goes on (a timer), over the windows and
//! as wide as what it says. Our own side bar says a recording and what uses
//! the microphone, the camera or the screen; the older styles leave it here,
//! but for the recording of pildora.

use serde_json::Value;

use super::super::{Msg, State};
use super::kit as k;
use super::{bar, bar_live, frame, Act as Notch, LIVE};
use crate::services::screenshot::record;
use crate::theme::{self, ColorStyle};
use crate::ui::transition::scaled_ms;
use crate::ui::{self, tween, Align, Edges, Element, Screen, Style};

const GONE: &str = "notch/live/gone";
/// How much of it is out of the edge, and its width.
const OUT: &str = "notch_live/out";
const WIDTH: &str = "notch_live/width";

#[derive(Default)]
pub struct Model {
    /// What it says; what it said last while it goes away.
    now: Option<Now>,
    leaving: bool,
}

struct Now {
    activity: Value,
    /// With the bars that don't say it.
    privacy: Option<Value>,
    recording: Value,
    /// The bar has it.
    recording_told: bool,
}

/// Its window is up.
pub fn shown(st: &State) -> bool {
    st.notch.live.now.is_some()
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    match name {
        record::TOPIC | "privacy" | "activity" => follow(st),
        _ => Vec::new(),
    }
}

/// Something started, changed or ended, or the bar moved.
pub fn follow(st: &mut State) -> Vec<Msg> {
    let now = Now {
        activity: st.topic("activity").clone(),
        privacy: (!theme::nosbar()).then(|| st.topic("privacy").clone()),
        recording: st.topic(record::TOPIC).clone(),
        recording_told: matches!(theme::style(), ColorStyle::Nosbar | ColorStyle::Pildora),
    };
    let m = &mut st.notch.live;
    if !super::aside() {
        // The top bar says it.
        *m = Model::default();
        tween::forget(LIVE);
        return vec![Msg::Disarm(GONE)];
    }
    if !parts(&now).is_empty() {
        let new = m.now.replace(now).is_none();
        if new {
            tween::forget(LIVE);
            tween::glide(OUT, 0.0, 1.0, k::MS);
        }
        return if std::mem::take(&mut m.leaving) { vec![Msg::Disarm(GONE)] } else { Vec::new() };
    }
    if m.now.is_none() || std::mem::replace(&mut m.leaving, true) {
        return Vec::new();
    }
    vec![Msg::Arm(GONE, u64::from(scaled_ms(k::MS)) + 30)]
}

pub fn timer(st: &mut State, _id: &'static str) -> Vec<Msg> {
    st.notch.live = Model::default();
    tween::forget(LIVE);
    Vec::new()
}

/// What the open notch and the notifications grow out of: this one, or the
/// edge of the screen.
pub fn size(st: &State) -> (f32, f32) {
    match &st.notch.live {
        Model { now: Some(now), leaving: false } => (width(now), bar::CLOSED.1),
        _ => (bar::CLOSED.0, 0.0),
    }
}

/// The pieces, each in its place.
fn parts(now: &Now) -> Vec<Element<Msg>> {
    let mut out: Vec<_> = bar::activities(&now.activity).into_iter().map(|e| e.with(|s| s.margin = Edges::vh(0.0, 6.0))).collect();
    let flat = |e: Element<Msg>| {
        e.valign(Align::Center).with(|s| {
            s.shadows.clear();
            s.padding = Edges::vh(0.0, s.padding.left.min(6.0));
        })
    };
    out.extend(bar_live::recording(&now.recording).filter(|_| !now.recording_told).map(flat));
    out.extend(now.privacy.as_ref().and_then(|p| bar_live::privacy(p, &now.recording)).map(|e| {
        let mut e = flat(e);
        // Its tint glides in the bar's window, which is not this one.
        e.on_hover = None;
        e.hover(Style { background: Some(k::common()), ..Style::new() })
    }));
    out
}

fn row(now: &Now) -> Element<Msg> {
    let mut out = Vec::new();
    for e in parts(now) {
        if !out.is_empty() {
            out.push(bar::sep());
        }
        out.push(e);
    }
    ui::row(out).spacing(4.0)
}

/// Text as it ticks must not move it.
fn width(now: &Now) -> f32 {
    let w = ui::width_of(&row(now), 8192.0, bar::CLOSED.1) + 2.0 * PAD;
    tween::value(WIDTH, ((w / 8.0).ceil() * 8.0).min(MOST), k::MS)
}
const PAD: f32 = 8.0;
/// No activity gets it past the edges of the smallest screen.
const MOST: f32 = 800.0;

/// The `notch_live` window.
pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    let m = &st.notch.live;
    let Some(now) = &m.now else {
        return ui::spacer();
    };
    bar::point(st);
    let h = bar::CLOSED.1;
    let out = tween::value(OUT, f32::from(!m.leaving), k::MS);
    let e = frame::hanging(row(now).halign(Align::Center), width(now), h, h / 2.0, Edges::vh(0.0, PAD))
        .on_click(Msg::Notch(Notch::Dash))
        .on_right_click(bar::settings())
        .on_scroll(|d| Msg::Notch(Notch::Bar(bar::Act::Wheel(d))))
        .key(bar::CLOSED_KEY);
    // It slides out of the edge, whole.
    ui::column(vec![e.with(|s| s.margin.top = h * (out - 1.0))])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{self as cfg, Settings, Val};
    use crate::theme::Theme;
    use serde_json::json;

    fn beside(pos: &str) -> State {
        let mut s = Settings::builtin();
        s.set("notch.enabled", Val::Str("on".into())).unwrap();
        s.set("bar.position", Val::Str(pos.into())).unwrap();
        cfg::install(s);
        theme::scoped(Some((Theme::Dark, ColorStyle::Aylur)));
        crate::views::ShellApp::new().st
    }
    fn say(st: &mut State, name: &'static str, v: Value) -> Vec<Msg> {
        st.topics.insert(name, v);
        topic(st, name)
    }
    fn timer(until: i64) -> Value {
        json!({"items": [{"id": "timer", "icon": "\u{e2b2}", "until": until, "tint": "pink"}]})
    }
    fn arms(msgs: &[Msg]) -> bool {
        matches!(msgs, [Msg::Arm(GONE, _)])
    }

    #[test]
    fn it_is_there_only_while_something_goes_on() {
        let mut st = beside("left");
        let nothing = (bar::CLOSED.0, 0.0);
        say(&mut st, "privacy", json!({"mic": null, "camera": false}));
        assert!(!shown(&st) && size(&st) == nothing);
        let now = chrono::Utc::now().timestamp_millis();
        assert!(say(&mut st, "activity", timer(now + 60_000)).is_empty());
        assert!(shown(&st) && size(&st).1 == bar::CLOSED.1);
        // On its way out it still says what it said, and nothing starts there.
        assert!(arms(&say(&mut st, "activity", json!({"items": []}))));
        assert!(shown(&st) && size(&st) == nothing);
        assert!(!parts(st.notch.live.now.as_ref().unwrap()).is_empty());
        assert!(say(&mut st, "privacy", json!({})).is_empty(), "armed once");
        // Something else meanwhile: it stays.
        let camera = json!({"camera": true});
        assert!(matches!(say(&mut st, "privacy", camera.clone())[..], [Msg::Disarm(GONE)]));
        assert!(size(&st).1 > 0.0);
        // Nor do the older ones say a recording, except pildora.
        assert!(arms(&say(&mut st, "privacy", json!({}))));
        assert!(matches!(say(&mut st, record::TOPIC, json!({"active": true, "elapsed": 1}))[..], [Msg::Disarm(GONE)]));
        theme::scoped(Some((Theme::Dark, ColorStyle::Pildora)));
        assert!(arms(&follow(&mut st)));
        assert!(matches!(say(&mut st, "privacy", camera)[..], [Msg::Disarm(GONE)]));
        // Our own bar says all of it.
        theme::scoped(Some((Theme::Dark, ColorStyle::Nosbar)));
        assert!(arms(&follow(&mut st)));
        assert!(say(&mut st, record::TOPIC, json!({"active": true, "elapsed": 1})).is_empty());
        assert!(size(&st) == nothing);
        super::timer(&mut st, GONE);
        assert!(!shown(&st) && !tween::moving(LIVE));
    }

    #[test]
    fn a_long_text_does_not_take_it_out_of_the_screen() {
        let mut st = beside("left");
        say(&mut st, "activity", json!({"items": [{"id": "a", "icon": "x", "text": "too long ".repeat(400)}]}));
        assert_eq!(size(&st).0, MOST);
        let (w, _) = ui::size_of(&view(&st, Screen { width: 1024, height: 768 }), 1024.0, 768.0);
        assert!(w <= 1024.0, "{w}");
    }

    #[test]
    fn the_top_bar_says_it_itself() {
        let mut st = beside("top");
        say(&mut st, "activity", timer(chrono::Utc::now().timestamp_millis() + 60_000));
        assert!(!shown(&st));
        // It shows up with the bar on a side, and leaves with it.
        beside("right");
        follow(&mut st);
        assert!(shown(&st));
        beside("top");
        follow(&mut st);
        assert!(!shown(&st) && !tween::moving(LIVE));
    }

    #[test]
    fn its_window_takes_no_room_and_a_bar_that_moves_leaves_nothing_open() {
        use crate::ui::{App, WindowKind};
        use crate::views::{BarPos, ShellApp};
        beside("left");
        let mut app = ShellApp::new();
        app.open_bar(BarPos::Left);
        let live = |app: &ShellApp| app.windows().into_iter().find(|w| w.name == LIVE).map(|w| w.kind);
        assert!(live(&app).is_none());
        app.on_topic("activity", &timer(chrono::Utc::now().timestamp_millis() + 60_000));
        assert!(matches!(live(&app), Some(WindowKind::Dock { zone: 0, .. })));
        for window in [super::super::NOTCH, super::super::POP] {
            app.set_open(window, true);
            app.open_bar(BarPos::Right);
            assert!(app.st.open.is_empty() && live(&app).is_some());
        }
        beside("top");
        app.open_bar(BarPos::Top);
        assert!(live(&app).is_none() && !shown(&app.st));
    }

    /// `scripts/dev/cargo-prueba test --lib live_shots -- --ignored --test-threads 1`
    /// (writes `target/notch/live-*.png`).
    #[test]
    #[ignore = "changes the global theme; writes target/notch"]
    fn live_shots() {
        let now = chrono::Utc::now().timestamp_millis();
        let used = json!({"mic": ["Zoom"], "camera": true, "screen": false, "recorded": false});
        let cases = [
            ("timer", vec![("activity", timer(now + 1_499_000))]),
            ("privacy", vec![("privacy", used.clone())]),
            ("recording", vec![("recording", json!({"active": true, "elapsed": 75}))]),
            ("all", vec![("activity", timer(now + 1_499_000)), ("privacy", used)]),
        ];
        for (t, name) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
            theme::set(t);
            let rows = cases.iter().map(|(_, topics)| {
                let mut st = beside("left");
                theme::scoped(Some((t, ColorStyle::Aylur)));
                for (topic, v) in topics {
                    say(&mut st, topic, v.clone());
                }
                tween::forget(LIVE);
                let e = view(&st, Screen { width: 480, height: 64 });
                ui::scroll("sheet", ui::column(vec![e])).with(|s| {
                    s.height = Some(64.0);
                    s.background = Some(crate::ui::Color::hex(if t == Theme::Light { 0xb9c4d6 } else { 0x4a5262 }));
                    s.margin.bottom = 2.0;
                })
            });
            let sheet = ui::column(rows.collect());
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("target/notch/live-{name}.png"));
            ui::render_to_png_scaled(sheet, 480, 440, ui::scale::Scale::new(2.0), None, &path).unwrap();
        }
        theme::scoped(None);
        theme::set(Theme::Dark);
    }
}
