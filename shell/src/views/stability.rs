//! "Nothing moves": the bar and every popup, in the
//! three styles, dark and light, and the four bar positions.
//!
//! * `hover_and_press_move_nothing`: hovering or pressing any interactive
//!   element only changes backgrounds and colors.
//! * `states_move_nothing`: a view built in two states (a toggle on and
//!   off, playing and paused, another clock or battery width, another
//!   theme) keeps every text, icon and image that is in both in place.
//!
//! Both run in `scripts/dev/cargo-prueba test`. The theme and style are pinned per test thread
//! (`theme::scoped`), so they do not leak into the tests running beside them.

use serde_json::{json, Value};

use super::pildora::popup_shots::{self as fixtures, CloneForShot};
use super::{BarPos, ShellApp, State};
use crate::settings::{self as cfg, Settings, Val};
use crate::theme::{self, ColorStyle, Theme};
use crate::ui::probe::{moved, Ink, Probe};
use crate::ui::{App, Screen};

const W: u32 = 1600;
const H: u32 = 1000;
const STYLES: [ColorStyle; 3] = [ColorStyle::Aylur, ColorStyle::Midnight, ColorStyle::Pildora];
const THEMES: [Theme; 2] = [Theme::Dark, Theme::Light];
const POSITIONS: [BarPos; 4] = [BarPos::Left, BarPos::Top, BarPos::Right, BarPos::Bottom];

/// Puts the thread's theme, style and settings back when the test ends.
pub(super) struct Pinned;

impl Pinned {
    pub(super) fn style(style: ColorStyle, th: Theme) -> Self {
        let mut s = Settings::builtin();
        s.set("bar.style", Val::Str(style.as_str().into())).unwrap();
        for m in ["bar.tools", "bar.tray"] {
            s.set(m, Val::Bool(true)).unwrap();
        }
        cfg::install(s);
        theme::scoped(Some((th, style)));
        Pinned
    }
    pub(super) fn theme(&self, style: ColorStyle, th: Theme) {
        theme::scoped(Some((th, style)));
    }
}

impl Drop for Pinned {
    fn drop(&mut self) {
        theme::scoped(None);
        cfg::install(Settings::builtin());
    }
}

/// The 12a's desktop plus everything the popups can show: networks,
/// devices, tray, ROG, wallpapers, monitors, layouts, a notification with
/// actions, the launcher's apps and the clipboard.
pub(super) fn rich_app() -> ShellApp {
    let mut app = super::pildora::shots::app_12a();
    let mut st = fixtures::sample(BarPos::Left, W, H);
    st = fixtures::with_net(&st, false);
    st = fixtures::with_rog(&st, false);
    st = fixtures::with_tray(&st);
    st = fixtures::with_walls(&st);
    st = fixtures::with_display(&st);
    st = fixtures::with_kbd(&st);
    for (k, v) in st.topics {
        // The 12a's own values win (clock, notification, volume...).
        app.st.topics.entry(k).or_insert(v);
    }
    // The keyboard popup's list, with the bar's short name.
    app.st.topics.insert(
        "keyboard",
        json!({"layout": "us", "short": "us", "caps": false, "num": false, "layouts": [
            {"index": 0, "code": "us", "name": "English (US)", "active": true},
            {"index": 1, "code": "latam", "name": "Español (Latinoamérica)", "active": false}]}),
    );
    let note = json!({"id": 9, "app_name": "Telegram", "app_icon": "", "summary": "Mensaje nuevo",
        "body": "¿Ya viste las fotos del viaje?", "actions": [{"index": "0", "label": "Responder"},
        {"index": "1", "label": "Marcar leído"}], "time": {"hour": "20", "minute": "47"}, "local": true});
    let notes = &mut app.st.topics.get_mut("notifications").unwrap();
    notes["notifications"].as_array_mut().unwrap().push(note.clone());
    notes["popups"].as_array_mut().unwrap().push(note);
    notes["count"] = json!(2);
    app.st.ui.insert("wallpapers_row", 0);
    app.st.ui.insert("wallpapers_col", 1);
    app
}

/// The windows to check with the bar at `pos`: (name, width, height).
fn windows(pos: BarPos) -> Vec<(&'static str, f32, f32)> {
    let bar = if pos.horizontal() { (W as f32, super::top_dock()) } else { (super::left_dock(), H as f32) };
    let mut out = vec![(pos.window(), bar.0, bar.1)];
    for name in super::POPUPS.iter().chain(&["notifications_popup", "osd", "lock_osd", super::snip::WINDOW]) {
        out.push((name, W as f32, H as f32));
    }
    out
}

fn view(app: &ShellApp, window: &str) -> crate::ui::Element<super::Msg> {
    App::view(app, window, Screen { width: W, height: H })
}

/// Positions a style draws: right and bottom fall back to left and top
/// outside pildora.
fn positions(style: ColorStyle) -> Vec<BarPos> {
    if style == ColorStyle::Pildora {
        POSITIONS.to_vec()
    } else {
        vec![BarPos::Left, BarPos::Top]
    }
}

#[test]
fn hover_and_press_move_nothing() {
    let mut probe = Probe::new();
    let mut found = Vec::new();
    let mut tried = 0;
    for style in STYLES {
        let pin = Pinned::style(style, Theme::Dark);
        let mut app = rich_app();
        for th in THEMES {
            pin.theme(style, th);
            for pos in positions(style) {
                app.st.pos = pos;
                for (window, w, h) in windows(pos) {
                    // The popups do not change with the bar's side beyond
                    // where they sit: one side per axis is enough for them.
                    if !window.starts_with("bar_") && matches!(pos, BarPos::Right | BarPos::Bottom) {
                        continue;
                    }
                    let el = view(&app, window);
                    tried += probe.interactive_count(&el, w, h);
                    for s in probe.interaction_shifts(&el, w, h) {
                        found.push(format!("{}/{}/{} {window}: {s}", style.as_str(), th.as_str(), pos.as_str()));
                    }
                }
            }
        }
        drop(pin);
    }
    assert!(tried > 500, "only {tried} interactive elements: the fixture lost its content");
    assert!(found.is_empty(), "{} shifts:\n{}", found.len(), found.join("\n"));
}

/// One change of state: what it does to the app and which windows show it.
struct Scenario {
    name: &'static str,
    windows: &'static [&'static str],
    change: fn(&mut State),
}

fn topic<'a>(st: &'a mut State, name: &'static str) -> &'a mut Value {
    st.topics.entry(name).or_insert_with(|| json!({}))
}

const BAR: &str = "<bar>";

fn scenarios() -> Vec<Scenario> {
    vec![
        // What changes on its own while nobody looks: the clock, the
        // battery, the volume, the network.
        Scenario {
            name: "clock 12:59",
            windows: &[BAR],
            change: |st| {
                topic(st, "sys")["clock"]["hour"] = json!("12");
                topic(st, "sys")["clock"]["minutes"] = json!("59");
            },
        },
        Scenario {
            name: "clock 01:11",
            windows: &[BAR],
            change: |st| {
                topic(st, "sys")["clock"]["hour"] = json!("13");
                topic(st, "sys")["clock"]["minutes"] = json!("11");
            },
        },
        Scenario { name: "battery 100", windows: &[BAR, "quicksettings"], change: |st| topic(st, "sys")["battery"]["percent"] = json!(100) },
        Scenario { name: "battery 5", windows: &[BAR, "quicksettings"], change: |st| topic(st, "sys")["battery"]["percent"] = json!(5) },
        Scenario {
            name: "battery charging",
            windows: &[BAR, "quicksettings"],
            change: |st| topic(st, "sys")["battery"]["status"] = json!("Charging"),
        },
        Scenario {
            name: "volume 100",
            windows: &[BAR, "quicksettings", "osd"],
            change: |st| topic(st, "volume")["level"] = json!(100),
        },
        Scenario { name: "volume 7", windows: &[BAR, "quicksettings", "osd"], change: |st| topic(st, "volume")["level"] = json!(7) },
        Scenario { name: "muted", windows: &[BAR, "quicksettings", "osd"], change: |st| topic(st, "volume")["muted"] = json!(true) },
        Scenario {
            name: "weak wifi",
            windows: &[BAR, "quicksettings"],
            change: |st| topic(st, "sys")["network"]["style"] = json!("low"),
        },
        Scenario {
            name: "no notifications",
            windows: &[BAR],
            change: |st| {
                let n = topic(st, "notifications");
                n["count"] = json!(0);
                n["notifications"] = json!([]);
            },
        },
        // What a click turns on or off.
        Scenario {
            name: "workspace 4",
            windows: &[BAR],
            change: |st| topic(st, "wm")["active"] = json!(4),
        },
        Scenario {
            name: "workspace 3 (empty)",
            windows: &[BAR],
            change: |st| topic(st, "wm")["active"] = json!(3),
        },
        Scenario {
            name: "panel open",
            windows: &[BAR],
            change: |st| {
                st.open.insert("quicksettings");
            },
        },
        Scenario {
            name: "music open",
            windows: &[BAR],
            change: |st| {
                st.open.insert("media");
            },
        },
        Scenario { name: "caps lock", windows: &[BAR], change: |st| topic(st, "keyboard")["caps"] = json!(true) },
        Scenario { name: "wifi off", windows: &["quicksettings"], change: |st| topic(st, "wifi")["enabled"] = json!(false) },
        Scenario {
            name: "bluetooth on",
            windows: &["quicksettings"],
            change: |st| topic(st, "bluetooth")["powered"] = json!(!topic(st, "bluetooth")["powered"].as_bool().unwrap_or(false)),
        },
        Scenario { name: "night light on", windows: &["quicksettings"], change: |st| topic(st, "nightlight")["active"] = json!(true) },
        Scenario {
            name: "do not disturb",
            windows: &["quicksettings", BAR],
            change: |st| {
                let n = topic(st, "notifications");
                n["dnd"] = json!({"enabled": true, "state": "on", "icon": ""});
            },
        },
        Scenario { name: "mic muted", windows: &["quicksettings"], change: |st| topic(st, "volume")["mute"]["state"] = json!("on") },
        Scenario { name: "profile saver", windows: &["quicksettings"], change: |st| topic(st, "power")["profile"] = json!("power-saver") },
        Scenario {
            name: "note hovered",
            windows: &["quicksettings", "notifications_popup"],
            change: |st| {
                st.ui.insert("quicksettings_hover", 7);
                st.ui.insert("notifications_popup_hover", 7);
            },
        },
        Scenario {
            name: "paused",
            windows: &["media", BAR],
            change: |st| {
                topic(st, "media")["preferred"]["status"] = json!("Paused");
                topic(st, "media")["players"][0]["status"] = json!("Paused");
            },
        },
        Scenario {
            name: "no previous track",
            windows: &["media"],
            change: |st| {
                topic(st, "media")["preferred"]["canPrev"] = json!(false);
                topic(st, "media")["players"][0]["canPrev"] = json!(false);
            },
        },
        Scenario {
            name: "track at 0:05",
            windows: &["media"],
            change: |st| topic(st, "media_positions")["spotify"] = json!({"position": 5, "positionStr": "0:05", "length": 296, "lengthStr": "4:56"}),
        },
    ]
}

/// What a scenario moved in one window of one style, theme and position.
fn compare(probe: &mut Probe, app: &mut ShellApp, window: &str, w: f32, h: f32, change: fn(&mut State)) -> Vec<String> {
    let before = probe.ink(&view(app, window), w, h);
    let saved = app.st.clone_for_shot();
    change(&mut app.st);
    let after = probe.ink(&view(app, window), w, h);
    app.st = saved;
    // The focused workspace's mark moves to the new one: that is the point.
    let keep = |i: &&Ink| i.anchor != "ws-active";
    let before: Vec<Ink> = before.iter().filter(keep).cloned().collect();
    let after: Vec<Ink> = after.iter().filter(keep).cloned().collect();
    moved(&before, &after, 0.01)
}

/// Changes that add or remove a piece of the bar instead of changing one:
/// what comes after it makes room, gliding (the bar's fade transition
/// moves named parts to their new place). Aylur and Midnight show the caps
/// lock as one more indicator; pildora lights up the layout's badge.
fn adds_a_piece(style: ColorStyle, scenario: &str) -> bool {
    style != ColorStyle::Pildora && scenario == "caps lock"
}

#[test]
fn states_move_nothing() {
    let mut probe = Probe::new();
    let mut found = Vec::new();
    for style in STYLES {
        let pin = Pinned::style(style, Theme::Dark);
        let mut app = rich_app();
        for th in THEMES {
            pin.theme(style, th);
            for pos in positions(style) {
                app.st.pos = pos;
                let all = windows(pos);
                for sc in scenarios() {
                    if adds_a_piece(style, sc.name) {
                        continue;
                    }
                    for &want in sc.windows {
                        let window = if want == BAR { pos.window() } else { want };
                        let (_, w, h) = *all.iter().find(|(n, _, _)| *n == window).unwrap();
                        for m in compare(&mut probe, &mut app, window, w, h, sc.change) {
                            found.push(format!("{}/{}/{} {window} «{}»: {m}", style.as_str(), th.as_str(), pos.as_str(), sc.name));
                        }
                    }
                }
            }
        }
        // Dark to light: the same boxes.
        for pos in positions(style) {
            app.st.pos = pos;
            for (window, w, h) in windows(pos) {
                pin.theme(style, Theme::Dark);
                let dark = probe.ink(&view(&app, window), w, h);
                pin.theme(style, Theme::Light);
                let light = probe.ink(&view(&app, window), w, h);
                for m in moved(&dark, &light, 0.01) {
                    found.push(format!("{}/{} {window} «light»: {m}", style.as_str(), pos.as_str()));
                }
            }
        }
        drop(pin);
    }
    assert!(found.is_empty(), "{} moved:\n{}", found.len(), found.join("\n"));
}

/// Nerd Font glyphs (U+F000..U+F8FF and the planes above) left in the
/// texts of `el`: under pildora every icon is Phosphor (U+E000..U+EFFF),
/// but the workspace indicators, drawn as in the other styles
/// (`Font::Nerd`).
fn nerd_glyphs<M>(el: &crate::ui::Element<M>, out: &mut Vec<String>) {
    use crate::ui::Kind;
    if !el.visible {
        return;
    }
    if let Kind::Text { text, .. } = &el.kind {
        if el.style.font == Some(crate::ui::Font::Nerd) {
            return;
        }
        // From U+100000 on they are the shell's own (`ui/icons.rs`).
        if text.chars().any(|c| ('\u{f000}'..='\u{f8ff}').contains(&c) || (0xf0000..0x100000).contains(&(c as u32))) {
            out.push(format!("{text:?} {:?}", el.key.as_deref().or(el.transition.as_deref())));
        }
    }
    match &el.kind {
        Kind::Box { children, .. } | Kind::Overlay { children } => children.iter().for_each(|c| nerd_glyphs(c, out)),
        Kind::CenterBox { start, center, end, .. } => [start, center, end].into_iter().flatten().for_each(|c| nerd_glyphs(c, out)),
        Kind::Scroll { child, .. } => nerd_glyphs(child, out),
        Kind::Ring { child: Some(c), .. } => nerd_glyphs(c, out),
        _ => {}
    }
}

#[test]
fn pildora_draws_phosphor_only() {
    let pin = Pinned::style(ColorStyle::Pildora, Theme::Dark);
    let mut app = rich_app();
    app.st.topics.insert(crate::services::screenshot::record::TOPIC, json!({"active": true, "elapsed": 75}));
    let mut found = Vec::new();
    for pos in POSITIONS {
        app.st.pos = pos;
        for (window, _, _) in windows(pos) {
            let mut out = Vec::new();
            nerd_glyphs(&view(&app, window), &mut out);
            found.extend(out.into_iter().map(|g| format!("{} {window}: {g}", pos.as_str())));
        }
    }
    drop(pin);
    found.dedup();
    assert!(found.is_empty(), "{} Nerd Font glyphs:\n{}", found.len(), found.join("\n"));
}
