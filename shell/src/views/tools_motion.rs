//! Transitions of the tool windows: launcher, clipboard, wallpapers,
//! display, keyboard and the capture bar. Like `QsShape` for quick
//! settings: after every change the app compares what each window shows
//! with what it showed and asks the engine for the transition that fits.
//! The views only name their elements (rows, the selection and active
//! boxes, the capture bar's parts).

use std::time::{Duration, Instant};

use serde_json::Value;

use super::{snip, BarPos, NavList, State, CLIPBOARD_LIST, LAUNCHER_LIST, WALLPAPER_GRID};
use crate::services::screenshot::snip::Kind;
use crate::ui::{Effect, Side, Transition};

const WINDOWS: [&str; 6] = ["app_launcher", "clipboard", "wallpapers", "display", "keyboard", snip::WINDOW];

/// Delay between rows that come in (filtering, opening).
const STAGGER: u32 = 18;
/// Moving the keyboard selection or the pointer's row: short, it follows
/// the keys.
const CURSOR_MS: u32 = 120;

/// What one window shows, as far as its transitions go.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Shape {
    open: bool,
    /// Ids of the rows that can show, in order.
    rows: Vec<String>,
    /// The chosen entry: active wallpaper, mode or layout, clipboard filter,
    /// photo or video.
    active: String,
    /// Where the keyboard or the pointer is, and small state (locks, the
    /// auto switch, audio toggles).
    cursor: String,
    /// A menu open inside the window (the capture modes).
    menu: bool,
}

/// The shapes as of the last change, one per window in `WINDOWS`, and when
/// each one opened.
#[derive(Debug, Default)]
pub(super) struct ToolsMotion {
    shapes: [Shape; WINDOWS.len()],
    opened: [Option<Instant>; WINDOWS.len()],
}

/// How long a window takes to open (the nudge's length).
fn opening() -> Duration {
    Duration::from_millis(Transition::fade().ms.into())
}

impl ToolsMotion {
    /// The transitions of what changed since the last call.
    pub fn effects(&mut self, st: &State) -> Vec<Effect> {
        let now = crate::ui::transition::now();
        let mut fx = Vec::new();
        for (i, window) in WINDOWS.iter().enumerate() {
            let new = shape(st, window);
            if new == self.shapes[i] {
                continue;
            }
            let old = std::mem::replace(&mut self.shapes[i], new);
            if !old.open {
                self.opened[i] = Some(now);
            }
            // What arrives while it opens (the list, the thumbnails, the
            // selection) rides the opening: cutting it short would freeze a
            // half-risen panel and crossfade all of it.
            let opening = self.opened[i].is_some_and(|t| now.saturating_duration_since(t) < opening());
            if old.open && self.shapes[i].open && opening {
                continue;
            }
            if !old.open && *window == snip::WINDOW && super::notch::capture::comes() {
                continue;
            }
            if let Some(transition) = transition(window, &old, &self.shapes[i], st.pos) {
                fx.push(Effect::Transition { window: (*window).into(), transition });
            }
        }
        fx
    }
}

fn id(v: &Value, key: &str) -> String {
    match &v[key] {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Rows of a navigable list from its first one shown.
fn shown(st: &State, list: NavList) -> Vec<&Value> {
    let top = if list == WALLPAPER_GRID { super::wallpaper_cursor(st).2 } else { list.window_of(st).1 };
    list.rows(st).iter().skip(top).take(list.visible + 1).collect()
}

fn shape(st: &State, window: &str) -> Shape {
    if !st.open.contains(window) {
        return Shape::default();
    }
    let open = true;
    match window {
        "app_launcher" => Shape {
            open,
            rows: shown(st, LAUNCHER_LIST).iter().map(|a| id(a, "desktop")).collect(),
            cursor: LAUNCHER_LIST.selected(st).map(|a| id(a, "desktop")).unwrap_or_default(),
            ..Shape::default()
        },
        "clipboard" => {
            let data = st.topic("clipboard");
            Shape {
                open,
                // A pin changes the row and may move it.
                rows: shown(st, CLIPBOARD_LIST)
                    .iter()
                    .map(|i| format!("{}{}", id(i, "id"), if i["pinned"].as_bool() == Some(true) { "*" } else { "" }))
                    .collect(),
                active: format!("{} {}", id(data, "filter"), data["count"].as_u64().unwrap_or(0) == 0),
                cursor: format!(
                    "{} {}",
                    CLIPBOARD_LIST.selected(st).map(|i| id(i, "id")).unwrap_or_default(),
                    super::tools::clipboard_focus(st).map(|i| id(i, "id")).unwrap_or_default(),
                ),
                ..Shape::default()
            }
        }
        "wallpapers" => {
            let rows = shown(st, WALLPAPER_GRID);
            let cells = || rows.iter().filter_map(|r| r.as_array()).flatten();
            let (r, c, _) = super::wallpaper_cursor(st);
            Shape {
                open,
                rows: cells().map(|w| id(w, "index")).collect(),
                active: cells().find(|w| w["active"].as_bool() == Some(true)).map(|w| id(w, "index")).unwrap_or_default(),
                cursor: format!("{r} {c}"),
                ..Shape::default()
            }
        }
        "display" => {
            let data = st.topic("display");
            let modes = data["modes"].as_array().map(Vec::as_slice).unwrap_or(&[]);
            Shape {
                open,
                rows: modes.iter().map(|m| id(m, "res")).collect(),
                active: modes.iter().position(|m| m["current"].as_bool() == Some(true)).map(|i| i.to_string()).unwrap_or_default(),
                cursor: format!("{} {}", data["auto"]["available"], data["auto"]["enabled"]),
                ..Shape::default()
            }
        }
        "keyboard" => {
            let data = st.topic("keyboard");
            let layouts = data["layouts"].as_array().map(Vec::as_slice).unwrap_or(&[]);
            Shape {
                open,
                rows: layouts.iter().map(|l| id(l, "code")).collect(),
                active: layouts.iter().position(|l| l["active"].as_bool() == Some(true)).map(|i| i.to_string()).unwrap_or_default(),
                cursor: format!("{} {}", data["caps"], data["num"]),
                ..Shape::default()
            }
        }
        _ => {
            let c = snip::config(st);
            Shape {
                open,
                active: format!("{:?} {:?}", c.kind, c.mode),
                cursor: format!("{} {} {} {:?}", c.delay, c.cursor, c.adjust, (c.kind == Kind::Video).then_some(c.audio)),
                menu: snip::menu_open(st),
                ..Shape::default()
            }
        }
    }
}

/// Dialogs in the middle of the screen rise a little as they open and sink
/// back as they close (what picom did for them).
fn centered(window: &str) -> bool {
    matches!(window, "app_launcher" | "clipboard")
}

fn transition(window: &str, old: &Shape, new: &Shape, bar: BarPos) -> Option<Transition> {
    // From the bar's side (or the top edge, for the capture bar).
    let (toward, away) = match bar {
        _ if window == snip::WINDOW => (Side::Top, Side::Bottom),
        _ if centered(window) => (Side::Bottom, Side::Top),
        _ => bar.sides(),
    };
    let distance = if centered(window) { 16.0 } else { 24.0 };
    // Out of the bar it comes from behind its edge; the rest float in.
    let edge = |t: Transition| if centered(window) || window == snip::WINDOW { t.unclipped() } else { t };
    let t = match (old.open, new.open) {
        (false, true) => edge(Transition::nudge(toward, distance).stagger(STAGGER)),
        (true, false) => edge(Transition::nudge(away, distance).ms(160)),
        (false, false) => return None,
        // Filtered, scrolled, deleted, pinned: rows that stay move to their
        // place, new ones come in one after the other.
        (true, true) if old.rows != new.rows => Transition::fade().stagger(STAGGER),
        // The capture bar grows or shrinks with the audio buttons; its
        // menu opens and closes.
        (true, true) if window == snip::WINDOW && (old.active != new.active || old.menu != new.menu) => {
            Transition::fade().stagger(STAGGER).resize(snip::BAR_NAME)
        }
        // The active box slides to the new one.
        (true, true) if old.active != new.active => Transition::fade(),
        (true, true) => Transition::fade().ms(CURSOR_MS),
    };
    Some(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{self, App};
    use crate::views::{Msg, ShellApp};
    use serde_json::json;

    fn transitions(fx: &[Effect]) -> Vec<(String, Transition)> {
        fx.iter()
            .filter_map(|f| match f {
                Effect::Transition { window, transition } => Some((window.clone(), transition.clone())),
                _ => None,
            })
            .collect()
    }

    fn of(fx: &[Effect], window: &str) -> Option<Transition> {
        transitions(fx).into_iter().find(|(w, _)| w == window).map(|(_, t)| t)
    }

    /// Pin the clock `ms` after a fixed start (the opening lasts 200).
    fn at(ms: u64) {
        thread_local!(static T0: Instant = Instant::now());
        ui::transition::set_now(Some(T0.with(|t| *t) + Duration::from_millis(ms)));
    }

    fn apps(names: &[&str]) -> Value {
        json!(names
            .iter()
            .map(|n| json!({"name": n, "desktop": format!("{n}.desktop"), "icon": "", "description": ""}))
            .collect::<Vec<_>>())
    }

    #[test]
    fn the_launcher_rises_filters_with_moving_rows_and_sinks() {
        let mut app = ShellApp::new();
        app.bar_open = true;
        app.st.topics.insert("apps", apps(&["firefox", "files", "kitty"]));
        at(0);
        let fx = app.update(Msg::Toggle("app_launcher"));
        assert_eq!(of(&fx, "app_launcher"), Some(Transition::nudge(Side::Bottom, 16.0).stagger(STAGGER).unclipped()));
        // The fresh list right after: it rides the opening, no cut.
        at(40);
        app.on_topic("apps", &apps(&["firefox", "files", "kitty", "thunar"]));
        assert_eq!(of(&app.take_effects(), "app_launcher"), None);
        at(400);
        // Typing alone changes no rows: the text follows at once.
        let fx = app.update(Msg::Input("launcher", "fi".into()));
        assert_eq!(of(&fx, "app_launcher"), None);
        // The filtered list arrives: rows move, the rest come in.
        app.on_topic("apps", &apps(&["firefox", "files"]));
        assert_eq!(of(&app.take_effects(), "app_launcher"), Some(Transition::fade().stagger(STAGGER)));
        // The same list again: nothing.
        app.on_topic("apps", &apps(&["firefox", "files"]));
        assert_eq!(of(&app.take_effects(), "app_launcher"), None);
        // Down arrow: the selection box slides, short.
        let fx = app.on_key("app_launcher", ui::KeyPress::Down);
        assert_eq!(of(&fx, "app_launcher"), Some(Transition::fade().ms(CURSOR_MS)));
        let fx = app.on_key("app_launcher", ui::KeyPress::Escape);
        assert_eq!(of(&fx, "app_launcher"), Some(Transition::nudge(Side::Top, 16.0).ms(160).unclipped()));
        // Closed: nothing else moves there.
        app.on_topic("apps", &apps(&["kitty"]));
        assert_eq!(of(&app.take_effects(), "app_launcher"), None);
    }

    #[test]
    fn popups_by_the_bar_come_out_of_it_and_the_active_box_slides() {
        let mut app = ShellApp::new();
        app.bar_open = true;
        let kb = |active: usize, caps: bool| {
            json!({"layouts": [
                {"index": 0, "code": "us", "name": "English", "active": active == 0},
                {"index": 1, "code": "latam", "name": "Spanish", "active": active == 1},
            ], "caps": caps, "num": false})
        };
        app.st.topics.insert("keyboard", kb(0, false));
        at(0);
        let fx = app.update(Msg::Toggle("keyboard"));
        assert_eq!(of(&fx, "keyboard"), Some(Transition::nudge(Side::Left, 24.0).stagger(STAGGER)));
        at(400);
        app.on_topic("keyboard", &kb(1, false));
        assert_eq!(of(&app.take_effects(), "keyboard"), Some(Transition::fade()));
        app.on_topic("keyboard", &kb(1, true));
        assert_eq!(of(&app.take_effects(), "keyboard"), Some(Transition::fade().ms(CURSOR_MS)));
        let fx = app.update(Msg::Close("keyboard"));
        assert_eq!(of(&fx, "keyboard"), Some(Transition::nudge(Side::Right, 24.0).ms(160)));
        // With the bar on top they hang from it.
        app.st.pos = BarPos::Top;
        let fx = app.update(Msg::Toggle("display"));
        assert_eq!(of(&fx, "display"), Some(Transition::nudge(Side::Top, 24.0).stagger(STAGGER)));
        // Opening another popup closes this one: both animate.
        let fx = app.update(Msg::Toggle("wallpapers"));
        assert_eq!(of(&fx, "display"), Some(Transition::nudge(Side::Bottom, 24.0).ms(160)));
        assert_eq!(of(&fx, "wallpapers"), Some(Transition::nudge(Side::Top, 24.0).stagger(STAGGER)));
    }

    #[test]
    fn the_capture_bar_drops_in_and_stretches_for_video() {
        let mut app = ShellApp::new();
        app.bar_open = true;
        at(0);
        let (_, fx) = app.on_command(&["snip-open".to_string()]);
        assert_eq!(of(&fx, snip::WINDOW), Some(Transition::nudge(Side::Top, 24.0).stagger(STAGGER).unclipped()));
        at(400);
        let fx = app.update(Msg::Snip(snip::Act::Kind(Kind::Video)));
        let grow = Transition::fade().stagger(STAGGER).resize(snip::BAR_NAME);
        assert_eq!(of(&fx, snip::WINDOW), Some(grow.clone()));
        let fx = app.update(Msg::Snip(snip::Act::Menu));
        assert_eq!(of(&fx, snip::WINDOW), Some(grow));
        let (_, fx) = app.on_command(&["snip-close".to_string()]);
        assert_eq!(of(&fx, snip::WINDOW), Some(Transition::nudge(Side::Bottom, 24.0).ms(160).unclipped()));
    }

    fn names(el: &ui::Element<Msg>) -> Vec<String> {
        fn walk(el: &ui::Element<Msg>, out: &mut Vec<String>) {
            if let Some(n) = &el.transition {
                out.push(n.to_string());
            }
            if let ui::Kind::Box { children, .. } | ui::Kind::Overlay { children } = &el.kind {
                children.iter().for_each(|c| walk(c, out));
            }
            if let ui::Kind::Scroll { child, .. } = &el.kind {
                walk(child, out);
            }
        }
        let mut out = Vec::new();
        walk(el, &mut out);
        out
    }

    fn named<'a>(el: &'a ui::Element<Msg>, name: &str) -> Option<&'a ui::Element<Msg>> {
        if el.transition.as_deref() == Some(name) {
            return Some(el);
        }
        match &el.kind {
            ui::Kind::Box { children, .. } | ui::Kind::Overlay { children } => children.iter().find_map(|c| named(c, name)),
            ui::Kind::Scroll { child, .. } => named(child, name),
            _ => None,
        }
    }

    fn key_named(el: &mut ui::Element<Msg>, name: &str, key: &'static str) {
        if el.transition.as_deref() == Some(name) {
            el.key = Some(key.into());
        }
        match &mut el.kind {
            ui::Kind::Box { children, .. } | ui::Kind::Overlay { children } => {
                children.iter_mut().for_each(|c| key_named(c, name, key))
            }
            ui::Kind::Scroll { child, .. } => key_named(child, name, key),
            _ => {}
        }
    }

    /// The tool windows open with made-up data.
    fn fixture() -> ShellApp {
        let mut app = ShellApp::new();
        app.bar_open = true;
        let names = ["Firefox", "Files", "Kitty", "Terminal", "Thunar", "Discord", "Spotify", "Settings", "Editor", "Calc", "Maps"];
        app.st.topics.insert("apps", apps(&names));
        let items: Vec<Value> = (0..8)
            .map(|i| {
                json!({"id": 10 + i, "kind": "TXT", "icon": "󰉿", "preview": format!("entrada {i}"), "meta": "hace 1 min",
                       "pinned": i == 2, "mono": false, "image": null, "text": format!("entrada {i}")})
            })
            .collect();
        app.st.topics.insert("clipboard", json!({"count": 8, "filter": "all", "items": items}));
        let rows: Vec<Value> = (0..3)
            .map(|r| json!((0..3).map(|c| json!({"index": r * 3 + c, "name": "w", "thumb": "", "active": r * 3 + c == 4})).collect::<Vec<_>>()))
            .collect();
        app.st.topics.insert("wallpapers", json!({"dir": "/tmp", "count": 9, "rows": rows}));
        app.st.topics.insert("display", json!({"output": "eDP-1", "current": "2560x1600",
            "modes": [{"index": 0, "res": "2560x1600", "current": true, "w": "24px", "h": "15px"},
                      {"index": 1, "res": "1920x1200", "current": false, "w": "20px", "h": "12px"},
                      {"index": 2, "res": "1280x800", "current": false, "w": "16px", "h": "10px"}],
            "auto": {"available": true, "enabled": false}}));
        app.st.topics.insert("keyboard", json!({"layouts": [
            {"index": 0, "code": "us", "name": "English (US)", "active": true},
            {"index": 1, "code": "latam", "name": "Spanish (Latin American)", "active": false}], "caps": false, "num": true}));
        app
    }

    #[test]
    fn rows_and_the_moving_boxes_are_named_behind_and_over_the_rows() {
        let mut app = fixture();
        let launcher = super::super::tools::app_launcher(&app.st);
        let n = names(&launcher);
        // The selection box first (painted under the rows), then the rows
        // that can show: 7 in the viewport and 2 more.
        assert_eq!(n[0], "app-selection");
        assert_eq!(n[1..], ["Firefox", "Files", "Kitty", "Terminal", "Thunar", "Discord", "Spotify", "Settings", "Editor"]
            .map(|a| format!("app-{a}.desktop")));
        // It sits on the selected row: down one row of 57 px.
        app.on_key("app_launcher", ui::KeyPress::Down);
        let launcher = super::super::tools::app_launcher(&app.st);
        assert_eq!(named(&launcher, "app-selection").unwrap().style.margin.top, 5.0 + 57.0);
        // Scrolled two rows down: the one just above the viewport is laid
        // out there too (one row up), so it slides out instead of fading.
        for _ in 0..7 {
            app.on_key("app_launcher", ui::KeyPress::Down);
        }
        let scrolled = super::super::tools::app_launcher(&app.st);
        assert_eq!(names(&scrolled)[1..3], ["app-Files.desktop", "app-Kitty.desktop"]);
        assert_eq!(named(&scrolled, "app-Files.desktop").unwrap().style.margin.top, -57.0);
        assert_eq!(named(&scrolled, "app-Kitty.desktop").unwrap().style.margin.top, 0.0);
        let clipboard = super::super::tools::clipboard(&app.st);
        let n = names(&clipboard);
        assert_eq!(n[0], "clip-selection");
        assert_eq!(n[1..3], ["clip-10", "clip-11"]);
        let wp = super::super::tools::wallpapers(&app.st);
        let n = names(&wp);
        assert_eq!((n.first().unwrap().as_str(), n.last().unwrap().as_str()), ("wp-cursor", "wp-active"));
        assert_eq!(n.len(), 11);
        // Wallpaper 4 (second row, second column) and its ring land on the
        // same pixels at any scale: each length rounds on its own.
        for scale in [1.0, 1.25, 1.6, 2.0] {
            let mut el = super::super::tools::wallpapers(&app.st);
            key_named(&mut el, "wp-active", "ring");
            key_named(&mut el, "wp-4", "cell");
            crate::ui::scale::Scale::new(scale).element(&mut el);
            let (ring, cell) = (ui::locate(&el, 2000.0, 2000.0, "ring"), ui::locate(&el, 2000.0, 2000.0, "cell"));
            assert!(ring.is_some() && ring == cell, "{scale}: {ring:?} {cell:?}");
        }
        for (view, active, rows) in [
            (super::super::tools::display(&app.st), "display-active", vec!["display-0", "display-1", "display-2", "display-knob"]),
            (super::super::tools::keyboard(&app.st), "keyboard-active", vec!["keyboard-0", "keyboard-1"]),
        ] {
            let n = names(&view);
            assert_eq!(n[0], active);
            assert_eq!(n[1..], rows);
        }
    }

    #[test]
    fn the_capture_bar_names_every_part_and_the_pill_follows_the_kind() {
        let mut app = fixture();
        let screen = ui::Screen::default();
        let photo = snip::view(&app.st, screen);
        assert_eq!(names(&photo), ["snip_bar", "snip_kind", "snip_kind_pill", "snip_photo", "snip_video", "snip_mode", "snip_close"]);
        assert_eq!(named(&photo, "snip_kind_pill").unwrap().style.margin.left, 0.0);
        app.update(Msg::Snip(snip::Act::Kind(Kind::Video)));
        app.update(Msg::Snip(snip::Act::Menu));
        let video = snip::view(&app.st, screen);
        let n = names(&video);
        assert_eq!(n[5..11], ["snip_mode", "snip_divider_audio", "snip_system", "snip_mic", "snip_divider_close", "snip_close"]);
        assert_eq!(n[11], "snip_modes");
        assert!(named(&video, "snip_kind_pill").unwrap().style.margin.left > 0.0);
    }

    /// Frames of each transition side by side: `target/vt-tools/*.png`.
    /// `scripts/dev/cargo-prueba test --release --lib tools_motion::tests::review_frames -- --ignored`.
    #[test]
    #[ignore = "writes review PNGs"]
    fn review_frames() {
        use crate::ui::transition::preview;
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/vt-tools");
        std::fs::create_dir_all(&out).unwrap();
        let strip = |name: &str, old: Option<&ui::Element<Msg>>, new: &ui::Element<Msg>, w: u32, h: u32, t: Transition| {
            let ms = [0, 16, 33, 50, 80, 120, 200, 320];
            let frames = preview(old, new, w, h, &t, true, &ms);
            let mut pm = tiny_skia::Pixmap::new(w * frames.len() as u32, h).unwrap();
            pm.fill(tiny_skia::Color::from_rgba8(60, 60, 60, 255));
            for (i, f) in frames.iter().enumerate() {
                pm.draw_pixmap((i as u32 * w) as i32, 0, f.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
            }
            pm.save_png(out.join(format!("{name}.png"))).unwrap();
        };
        let mut app = fixture();
        let st = |app: &ShellApp| super::super::tools::app_launcher(&app.st);
        let a = st(&app);
        strip("launcher-open", None, &a, 700, 700, Transition::nudge(Side::Bottom, 16.0).stagger(STAGGER).unclipped());
        app.st.topics.insert("apps", apps(&["Terminal", "Firefox", "Files", "Foo"]));
        let b = st(&app);
        strip("launcher-filter", Some(&a), &b, 700, 700, Transition::fade().stagger(STAGGER));
        app.st.topics.insert("apps", apps(&["Firefox", "Files", "Kitty", "Terminal", "Thunar", "Discord", "Spotify", "Settings", "Editor", "Calc", "Maps"]));
        for _ in 0..7 {
            app.on_key("app_launcher", ui::KeyPress::Down);
        }
        let c = st(&app);
        app.on_key("app_launcher", ui::KeyPress::Down);
        let d = st(&app);
        strip("launcher-scroll", Some(&c), &d, 700, 700, Transition::fade().ms(CURSOR_MS));
        let d1 = d;
        app.on_key("app_launcher", ui::KeyPress::Up);
        app.on_key("app_launcher", ui::KeyPress::Up);
        let e = st(&app);
        strip("launcher-select", Some(&d1), &e, 700, 700, Transition::fade().ms(CURSOR_MS));

        let kb = super::super::tools::keyboard(&app.st);
        let mut k2 = app.st.topic("keyboard").clone();
        k2["layouts"][0]["active"] = json!(false);
        k2["layouts"][1]["active"] = json!(true);
        app.st.topics.insert("keyboard", k2);
        let kb2 = super::super::tools::keyboard(&app.st);
        strip("keyboard-switch", Some(&kb), &kb2, 520, 300, Transition::fade());

        let dp = super::super::tools::display(&app.st);
        let mut d2 = app.st.topic("display").clone();
        d2["modes"][0]["current"] = json!(false);
        d2["modes"][2]["current"] = json!(true);
        d2["auto"]["enabled"] = json!(true);
        app.st.topics.insert("display", d2);
        let dp2 = super::super::tools::display(&app.st);
        strip("display-switch", Some(&dp), &dp2, 520, 500, Transition::fade());

        let wp = super::super::tools::wallpapers(&app.st);
        crate::views::wallpaper_move(&mut app.st, 1, 1);
        let mut w2 = app.st.topic("wallpapers").clone();
        w2["rows"][1][1]["active"] = json!(false);
        w2["rows"][2][2]["active"] = json!(true);
        app.st.topics.insert("wallpapers", w2);
        let wp2 = super::super::tools::wallpapers(&app.st);
        strip("wallpapers-move", Some(&wp), &wp2, 760, 700, Transition::fade());

        let screen = ui::Screen::default();
        let s1 = snip::view(&app.st, screen);
        strip("snip-open", None, &s1, 700, 160, Transition::nudge(Side::Top, 24.0).unclipped());
        app.update(Msg::Snip(snip::Act::Kind(Kind::Video)));
        let s2 = snip::view(&app.st, screen);
        strip("snip-video", Some(&s1), &s2, 700, 160, Transition::fade().stagger(STAGGER).resize(snip::BAR_NAME));
        app.update(Msg::Snip(snip::Act::Menu));
        let s3 = snip::view(&app.st, screen);
        strip("snip-menu", Some(&s2), &s3, 700, 400, Transition::fade().stagger(STAGGER).resize(snip::BAR_NAME));
        app.update(Msg::Snip(snip::Act::Menu));
        app.update(Msg::Snip(snip::Act::Kind(Kind::Photo)));
        let s4 = snip::view(&app.st, screen);
        strip("snip-photo", Some(&s2), &s4, 700, 160, Transition::fade().stagger(STAGGER).resize(snip::BAR_NAME));
    }
}
