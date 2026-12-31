//! View transitions of the popups around the bar (calendar, media, power
//! menu, tray menu, ROG) and of quick settings' own controls (its Wi-Fi list
//! is `QsShape`'s). Like `QsShape`, each open window keeps a small summary of
//! what it shows; a change in it picks the transition:
//!
//! * open/close: out of the bar and back into it (calendar, media, tray
//!   menu); the centered dialogs (power menu, ROG) rise a little in place.
//! * calendar: the days slide by month (sideways) or year (up/down).
//! * media: a new track slides title and artist in (from the left after
//!   «previous») while the cover crossfades; players come and go staggered.
//! * power menu: buttons ↔ confirmation slide like pages.
//! * tray menu: a submenu slides in from the right, «back» from the left.
//! * ROG and the quick controls: crossfade, named parts move (FLIP).
//!
//! Values that move continuously (sliders, the calendar's meters) glide
//! with `ui::tween` instead.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{BarPos, Msg, State};
use crate::ui::{Effect, Side, Transition};

/// Windows whose transitions live here.
pub(super) const WINDOWS: [&str; 5] = ["calendar", "media", "powermenu", "tray_menu", "rog"];

/// A track change this soon after «previous» comes in from the left.
const BACK_HOLD: Duration = Duration::from_secs(5);

/// Names of the transition groups and elements (`Element::transition`).
pub(super) const CAL_DAYS: &str = "cal-days";
pub(super) const POWER_PAGE: &str = "power-page";
pub(super) const TRAY_PANEL: &str = "tray-menu-panel";
pub(super) const TRAY_PAGE: &str = "tray-menu-page";

pub(super) fn media_info(player: &str) -> String {
    format!("media-info-{player}")
}

/// Píldora's music card: a plain box (its content is named apart) that
/// grows or shrinks with the title instead of crossfading two cards.
pub(super) fn media_card(player: &str) -> String {
    format!("media-card-{player}")
}

#[derive(Clone, Debug, PartialEq)]
struct Player {
    name: String,
    /// Title, artist and cover.
    track: String,
    /// Play state, shuffle, loop, what can be pressed.
    controls: String,
    /// It shows its volume row (not the level: that one glides).
    volume: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Shape {
    Calendar { month: i64 },
    Media { players: Vec<Player> },
    Power { confirm: i64 },
    TrayMenu { key: String, root: i64, seq: i64 },
    /// The ROG dialog's discrete state (sliders glide on their own).
    Rog(String),
}

fn shape(window: &str, st: &State) -> Option<Shape> {
    if !st.open.contains(window) {
        return None;
    }
    Some(match window {
        "calendar" => Shape::Calendar { month: st.ui("calendar_month") },
        "media" => Shape::Media {
            players: st.topic("media")["players"]
                .as_array()
                .map(|ps| ps.iter().map(player).collect())
                .unwrap_or_default(),
        },
        "powermenu" => Shape::Power { confirm: st.ui("powermenu_confirm") },
        "tray_menu" => {
            let m = st.topic("tray_menu");
            Shape::TrayMenu {
                key: m["key"].as_str().unwrap_or("").to_owned(),
                root: m["root"]["id"].as_i64().unwrap_or(0),
                seq: m["seq"].as_i64().unwrap_or(0),
            }
        }
        _ => Shape::Rog(rog(st)),
    })
}

fn player(p: &Value) -> Player {
    let s = |k: &str| p[k].as_str().unwrap_or("");
    Player {
        name: s("name").to_owned(),
        track: format!("{}\n{}\n{}", s("title"), s("artist"), s("cover")),
        controls: format!(
            "{}|{}|{}|{}|{}|{}",
            s("status"),
            p["shuffle"],
            p["loop"],
            p["canPrev"],
            p["canNext"],
            p["canPlay"]
        ),
        volume: p["volumeWritable"] == true && p["volume"].as_f64().is_some_and(|v| v >= 0.0),
    }
}

fn rog(st: &State) -> String {
    let d = st.topic("rog");
    let fans: Vec<&Value> = d["fans"].as_array().map(|f| f.iter().map(|f| &f["enabled"]).collect()).unwrap_or_default();
    let mut ui: Vec<(&str, i64)> = st.ui.iter().filter(|(k, _)| k.starts_with("rog_")).map(|(k, v)| (*k, *v)).collect();
    ui.sort_unstable();
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{:?}|{}|{:?}",
        d["available"],
        d["profile"],
        d["profiles"],
        d["keyboard"]["brightness"],
        d["keyboard"]["colour"],
        d["attrs"]["panel_overdrive"]["value"],
        d["ppt_enabled"],
        fans,
        d["error"],
        ui
    )
}

/// What the quick controls show (not the Wi-Fi list), for `QsShape`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct QsControls {
    /// States of the tiles and the speaker glyph.
    tiles: String,
    /// Notification ids in order, the group shown open and the grouping.
    notes: Vec<i64>,
    group: i64,
    grouped: bool,
    brightness: bool,
}

impl QsControls {
    /// Only the notification list changed (ids in order, and whether a
    /// group opened or closed): `osd_motion::bell_list` animates it.
    pub(super) fn notes_change<'a>(&'a self, new: &'a Self) -> Option<(&'a [i64], &'a [i64], bool)> {
        (self.tiles == new.tiles && self.grouped == new.grouped && self.brightness == new.brightness)
            .then_some((&self.notes[..], &new.notes[..], self.group != new.group))
    }
}

/// The pills of Píldora's panel toggles: plain boxes (`widgets::toggle`).
pub(super) const QS_PILLS: [&str; 6] =
    ["qs_network-pill", "qs_bluetooth-pill", "qs_theme-pill", "qs_night-pill", "qs_dnd-pill", "qs_mic-pill"];

/// A tile flipped: a crossfade where the pills grow or shrink as boxes.
pub(super) fn qs_tiles() -> Transition {
    QS_PILLS.iter().fold(Transition::fade().stagger(20), |t, pill| t.resize(*pill))
}

pub(super) fn qs_controls(st: &State) -> QsControls {
    let notes = st.topic("notifications");
    let volume = st.topic("volume");
    let net = &st.topic("sys")["network"];
    QsControls {
        tiles: format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}",
            net["type"],
            net["ssid"],
            super::wifi_menu::radio_off(st),
            notes["dnd"],
            volume["mute"]["state"],
            volume["muted"],
            crate::theme::is_light(),
            st.topic("bluetooth")["powered"],
            st.topic("nightlight")["active"]
        ),
        notes: notes["notifications"]
            .as_array()
            .map(|l| l.iter().filter_map(|n| n["id"].as_i64()).collect())
            .unwrap_or_default(),
        group: st.ui("quicksettings_group"),
        grouped: crate::settings::with(|s| s.get("notifications.group").as_bool().unwrap_or(false)),
        brightness: st.topic("brightness")["level"].is_number(),
    }
}

/// The popups as of the last change.
#[derive(Default)]
pub(super) struct Popups {
    shapes: HashMap<&'static str, Shape>,
    /// The player whose «previous» was pressed last, and when.
    back: Option<(String, Instant)>,
}

impl Popups {
    /// Remember what a click asked for (the direction of the next track).
    pub(super) fn note(&mut self, msg: &Msg) {
        match msg {
            Msg::Run(a) if a.len() == 3 && a[0] == "player" && a[2] == "prev" => {
                self.back = Some((a[1].clone(), Instant::now()));
            }
            Msg::Run(a) if a.len() == 3 && a[0] == "player" && a[2] == "next" => self.back = None,
            Msg::Many(msgs) => msgs.iter().for_each(|m| self.note(m)),
            _ => {}
        }
    }

    /// The transitions of what changed since the last call.
    pub(super) fn effects(&mut self, st: &State) -> Vec<Effect> {
        let mut fx = Vec::new();
        for window in WINDOWS {
            let new = shape(window, st);
            let old = match &new {
                Some(s) => self.shapes.insert(window, s.clone()),
                None => self.shapes.remove(window),
            };
            if old == new {
                continue;
            }
            if let Some(transition) = self.transition(window, old.as_ref(), new.as_ref(), st.pos) {
                fx.push(Effect::Transition { window: window.into(), transition });
            }
        }
        fx
    }

    fn transition(&self, window: &str, old: Option<&Shape>, new: Option<&Shape>, bar: BarPos) -> Option<Transition> {
        let (old, new) = match (old, new) {
            (None, None) => return None,
            (None, Some(new)) => return Some(open(window, bar, new)),
            (Some(_), None) => return Some(close(window, bar)),
            (Some(o), Some(n)) => (o, n),
        };
        Some(match (old, new) {
            (Shape::Calendar { month: a }, Shape::Calendar { month: b }) => {
                let d = b - a;
                let side = match (d % 12 == 0, d > 0) {
                    (true, true) => Side::Bottom,
                    (true, false) => Side::Top,
                    (false, true) => Side::Right,
                    (false, false) => Side::Left,
                };
                Transition::slide(side).on(CAL_DAYS).through()
            }
            (Shape::Media { players: a }, Shape::Media { players: b }) => {
                let names = |p: &[Player]| p.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
                if names(a) != names(b) {
                    return Some(Transition::fade().stagger(30));
                }
                match a.iter().zip(b).find(|(o, n)| o.track != n.track) {
                    Some((_, p)) => {
                        let back = self
                            .back
                            .as_ref()
                            .is_some_and(|(name, at)| *name == p.name && at.elapsed() < BACK_HOLD);
                        Transition::nudge(if back { Side::Left } else { Side::Right }, 24.0)
                            .on(media_info(&p.name))
                            .resize(media_card(&p.name))
                            .through()
                    }
                    // The volume row comes or goes: Píldora's card grows or
                    // shrinks as a box instead of jumping.
                    None => a
                        .iter()
                        .zip(b)
                        .filter(|(o, n)| o.volume != n.volume)
                        .fold(Transition::fade(), |t, (_, p)| t.resize(media_card(&p.name))),
                }
            }
            (Shape::Power { confirm: a }, Shape::Power { confirm: b }) => match (*a, *b) {
                (0, _) => Transition::slide(Side::Right).on(POWER_PAGE),
                (_, 0) => Transition::slide(Side::Left).on(POWER_PAGE),
                _ => Transition::fade(),
            },
            (Shape::TrayMenu { key: ka, root: a, .. }, Shape::TrayMenu { key: kb, root: b, .. }) => {
                // The panel grows or shrinks to the new menu as a box.
                if ka != kb || a == b {
                    Transition::fade().resize(TRAY_PANEL)
                } else if *b == 0 {
                    Transition::slide(Side::Left).on(TRAY_PAGE).resize(TRAY_PANEL)
                } else {
                    Transition::slide(Side::Right).on(TRAY_PAGE).resize(TRAY_PANEL)
                }
            }
            _ => Transition::fade().stagger(20),
        })
    }
}

/// Sides of the bar: where popups come from and go back to.
fn bar_sides(bar: BarPos) -> (Side, Side) {
    bar.sides()
}

fn centered(window: &str) -> bool {
    matches!(window, "powermenu" | "rog")
}

fn open(window: &str, bar: BarPos, shape: &Shape) -> Transition {
    if centered(window) {
        // Not tied to the bar: it rises a little in place.
        return Transition::nudge(Side::Bottom, 16.0);
    }
    let t = Transition::nudge(bar_sides(bar).0, 24.0);
    match shape {
        Shape::Media { .. } => t.stagger(30),
        _ => t,
    }
}

fn close(window: &str, bar: BarPos) -> Transition {
    if centered(window) {
        return Transition::nudge(Side::Top, 16.0).ms(160);
    }
    Transition::nudge(bar_sides(bar).1, 24.0).ms(160)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::App;
    use crate::views::ShellApp;
    use serde_json::json;

    fn transition(fx: &[Effect], window: &str) -> Option<Transition> {
        fx.iter().find_map(|f| match f {
            Effect::Transition { window: w, transition } if w == window => Some(transition.clone()),
            _ => None,
        })
    }

    fn app() -> ShellApp {
        let mut app = ShellApp::new();
        app.bar_open = true;
        app
    }

    #[test]
    fn popups_come_out_of_the_bar_and_go_back_into_it() {
        let mut app = app();
        for (window, from) in [("calendar", Side::Left), ("media", Side::Left), ("tray_menu", Side::Left)] {
            let fx = app.update(Msg::Toggle(window));
            let t = transition(&fx, window).unwrap();
            assert_eq!(t.kind, Transition::nudge(from, 24.0).kind, "{window}");
            let fx = app.update(Msg::Toggle(window));
            assert_eq!(transition(&fx, window), Some(Transition::nudge(Side::Right, 24.0).ms(160)), "{window}");
        }
        // The centered dialogs rise in place and sink when they close.
        // (ROG opens by hand: its `before_open` reads asusd.)
        for window in ["powermenu", "rog"] {
            app.st.open.clear();
            app.st.open.insert(window);
            let fx = app.with_motion(Vec::new());
            assert_eq!(transition(&fx, window), Some(Transition::nudge(Side::Bottom, 16.0)));
            let fx = app.on_escape(window);
            assert_eq!(transition(&fx, window), Some(Transition::nudge(Side::Top, 16.0).ms(160)));
        }
        // From the top bar: down from it. Opening another popup closes this one.
        app.st.pos = BarPos::Top;
        let fx = app.update(Msg::Toggle("calendar"));
        assert_eq!(transition(&fx, "calendar"), Some(Transition::nudge(Side::Top, 24.0)));
        let fx = app.update(Msg::Toggle("media"));
        assert_eq!(transition(&fx, "calendar"), Some(Transition::nudge(Side::Bottom, 24.0).ms(160)));
        assert_eq!(transition(&fx, "media"), Some(Transition::nudge(Side::Top, 24.0).stagger(30)));
        // Nothing changed: nothing to play.
        assert!(app.update(Msg::SetUi("media_x", 1)).is_empty());
    }

    #[test]
    fn calendar_days_slide_by_month_and_year() {
        let mut app = app();
        app.update(Msg::Toggle("calendar"));
        let go = |app: &mut ShellApp, to: i64| transition(&app.update(Msg::SetUi("calendar_month", to)), "calendar");
        assert_eq!(go(&mut app, 1), Some(Transition::slide(Side::Right).on(CAL_DAYS).through()));
        assert_eq!(go(&mut app, 0), Some(Transition::slide(Side::Left).on(CAL_DAYS).through()));
        assert_eq!(go(&mut app, 12), Some(Transition::slide(Side::Bottom).on(CAL_DAYS).through()));
        assert_eq!(go(&mut app, 0), Some(Transition::slide(Side::Top).on(CAL_DAYS).through()));
        assert_eq!(go(&mut app, 0), None);
    }

    fn media(title: &str, status: &str) -> Value {
        json!({"players": [{"name": "spotify", "title": title, "artist": "A", "cover": "", "status": status,
            "canPrev": true, "canNext": true, "canPlay": true}]})
    }

    #[test]
    fn a_new_track_slides_in_by_direction_and_the_rest_fades() {
        let mut app = app();
        app.on_topic("media", &media("Uno", "Playing"));
        app.update(Msg::Toggle("media"));
        app.take_effects();
        let info = || media_info("spotify");
        // Next (or a track ending): from the right. (`note` is what `update`
        // calls; the real message would run the command.)
        let cmd = |c: &str| Msg::Many(vec![Msg::Run(vec!["player".into(), "spotify".into(), c.into()])]);
        app.popups.note(&cmd("next"));
        app.on_topic("media", &media("Dos", "Playing"));
        let card = || media_card("spotify");
        assert_eq!(transition(&app.take_effects(), "media"), Some(Transition::nudge(Side::Right, 24.0).on(info()).resize(card()).through()));
        // Previous: from the left.
        app.popups.note(&cmd("prev"));
        app.on_topic("media", &media("Uno", "Playing"));
        assert_eq!(transition(&app.take_effects(), "media"), Some(Transition::nudge(Side::Left, 24.0).on(info()).resize(card()).through()));
        // Paused: the glyph crossfades. The position does not animate.
        app.on_topic("media", &media("Uno", "Paused"));
        assert_eq!(transition(&app.take_effects(), "media"), Some(Transition::fade()));
        app.on_topic("media_positions", &json!({"spotify": {"position": 12}}));
        assert_eq!(transition(&app.take_effects(), "media"), None);
        // The volume row comes: the card grows as a box. Its level glides
        // by itself.
        let with_volume = |v: i64| {
            let mut m = media("Uno", "Paused");
            m["players"][0]["volume"] = json!(v);
            m["players"][0]["volumeWritable"] = json!(true);
            m
        };
        app.on_topic("media", &with_volume(70));
        assert_eq!(transition(&app.take_effects(), "media"), Some(Transition::fade().resize(card())));
        app.on_topic("media", &with_volume(40));
        assert_eq!(transition(&app.take_effects(), "media"), None);
        app.on_topic("media", &media("Uno", "Paused"));
        assert_eq!(transition(&app.take_effects(), "media"), Some(Transition::fade().resize(card())));
        // A second player: cards come in staggered.
        let mut two = media("Uno", "Paused");
        two["players"].as_array_mut().unwrap().push(json!({"name": "mpv", "title": "x"}));
        app.on_topic("media", &two);
        assert_eq!(transition(&app.take_effects(), "media"), Some(Transition::fade().stagger(30)));
    }

    #[test]
    fn power_confirmation_and_tray_submenus_slide_like_pages() {
        let mut app = app();
        app.update(Msg::Toggle("powermenu"));
        let fx = app.update(Msg::SetUi("powermenu_confirm", 3));
        assert_eq!(transition(&fx, "powermenu"), Some(Transition::slide(Side::Right).on(POWER_PAGE)));
        let fx = app.update(Msg::SetUi("powermenu_confirm", 0));
        assert_eq!(transition(&fx, "powermenu"), Some(Transition::slide(Side::Left).on(POWER_PAGE)));

        let menu = |root: i64, seq: i64| json!({"key": ":1.5/I", "title": "A", "seq": seq, "root": {"id": root, "children": []}});
        app.on_topic("tray_menu", &menu(0, 1));
        let fx = app.take_effects();
        assert_eq!(transition(&fx, "tray_menu"), Some(Transition::nudge(Side::Left, 24.0)));
        app.on_topic("tray_menu", &menu(7, 2));
        let page = |side| Some(Transition::slide(side).on(TRAY_PAGE).resize(TRAY_PANEL));
        assert_eq!(transition(&app.take_effects(), "tray_menu"), page(Side::Right));
        app.on_topic("tray_menu", &menu(0, 3));
        assert_eq!(transition(&app.take_effects(), "tray_menu"), page(Side::Left));
        app.on_topic("tray_menu", &menu(0, 4));
        assert_eq!(transition(&app.take_effects(), "tray_menu"), Some(Transition::fade().resize(TRAY_PANEL)));
    }

    #[test]
    fn rog_and_the_quick_controls_crossfade_their_changes() {
        let mut app = app();
        let rog = |app: &mut ShellApp, v: Value| {
            app.st.topics.insert("rog", v);
            transition(&app.with_motion(Vec::new()), "rog")
        };
        rog(&mut app, json!({"available": true, "profile": 0, "ppt_enabled": false}));
        app.st.open.insert("rog");
        app.with_motion(Vec::new());
        let t = rog(&mut app, json!({"available": true, "profile": 1, "ppt_enabled": false}));
        assert_eq!(t, Some(Transition::fade().stagger(20)));
        // A slider value is not part of the shape: it glides instead.
        let t = rog(&mut app, json!({"available": true, "profile": 1, "ppt_enabled": false, "charge_limit": 80}));
        assert_eq!(t, None);
        app.st.open.remove("rog");
        app.with_motion(Vec::new());

        let qs = |fx: &[Effect]| transition(fx, "quicksettings");
        app.update(Msg::Toggle("quicksettings"));
        let note = |id: i64| json!({"id": id, "summary": "s", "app_name": "a"});
        app.on_topic("notifications", &json!({"dnd": {"enabled": false}, "notifications": [note(1)]}));
        assert_eq!(qs(&app.take_effects()), Some(qs_tiles()));
        app.on_topic("notifications", &json!({"dnd": {"enabled": true}, "notifications": [note(1)]}));
        assert_eq!(qs(&app.take_effects()), Some(qs_tiles()));
        app.on_topic("volume", &json!({"level": 30}));
        app.take_effects();
        app.on_topic("volume", &json!({"level": 60}));
        assert_eq!(qs(&app.take_effects()), None);
        // Hovering a card changes nothing that animates.
        assert_eq!(qs(&app.update(Msg::SetUi("quicksettings_hover", 1))), None);
    }

    fn names<M>(el: &crate::ui::Element<M>, out: &mut Vec<String>) {
        if let Some(n) = &el.transition {
            out.push(n.to_string());
        }
        match &el.kind {
            crate::ui::Kind::Box { children, .. } | crate::ui::Kind::Overlay { children } => {
                children.iter().for_each(|c| names(c, out))
            }
            crate::ui::Kind::Scroll { child, .. } => names(child, out),
            _ => {}
        }
    }

    fn named(el: &crate::ui::Element<Msg>) -> Vec<String> {
        let mut out = Vec::new();
        names(el, &mut out);
        out
    }

    #[test]
    fn views_name_what_their_transitions_move() {
        use crate::views::popups;
        let mut app = app();
        app.st.topics.insert("sys", json!({"cpu": 10, "ram": 20, "disk": 30, "clock": {"hour": "10", "minutes": "05"}}));
        let named_calendar = named(&popups::calendar(&app.st));
        assert_eq!((&*named_calendar[1], &*named_calendar[3]), ("cal-month-next", CAL_DAYS));
        assert!(named_calendar[0].starts_with("cal-month-") && named_calendar[2].starts_with("cal-year-"));
        app.st.topics.insert("media", media("Uno", "Playing"));
        assert_eq!(named(&popups::media(&app.st)), ["media-player-spotify", "media-info-spotify"]);
        assert_eq!(named(&popups::powermenu(&app.st)), [POWER_PAGE]);
        app.st.ui.insert("powermenu_confirm", 3);
        assert_eq!(named(&popups::powermenu(&app.st)), [POWER_PAGE]);
        app.st.topics.insert("tray_menu", json!({"key": "k", "title": "A", "root": {"id": 0, "children": []}}));
        let screen = crate::ui::Screen { width: 1600, height: 1000 };
        assert_eq!(named(&crate::views::tray::menu(&app.st, screen)), [TRAY_PANEL, TRAY_PAGE]);
        let note = |id: i64| json!({"id": id, "summary": "s", "app_name": "a", "body": "b"});
        app.st.topics.insert("notifications", json!({"notifications": [note(3), note(4)]}));
        assert_eq!(named(&popups::quicksettings(&app.st)), ["qs-page", "qs-notes", "qs-note-4", "qs-note-3"]);
        app.st.topics.insert("notifications", json!({"notifications": []}));
        assert_eq!(named(&popups::quicksettings(&app.st)), ["qs-page", "qs-notes", "qs-empty"]);
    }

    #[test]
    fn the_power_confirmation_keeps_the_panel_size() {
        use crate::views::popups;
        let mut app = app();
        let size = |app: &ShellApp| {
            let mut el = popups::powermenu(&app.st);
            fn page(el: &mut crate::ui::Element<Msg>) -> Option<&mut crate::ui::Element<Msg>> {
                if el.transition.as_deref() == Some(POWER_PAGE) {
                    return Some(el);
                }
                match &mut el.kind {
                    crate::ui::Kind::Box { children, .. } => children.iter_mut().find_map(page),
                    _ => None,
                }
            }
            let p = page(&mut el).unwrap();
            p.key = Some("page".into());
            crate::ui::locate(&el, 1600.0, 1000.0, "page").map(|r| (r.2.round(), r.3.round()))
        };
        let buttons = size(&app).unwrap();
        for i in 3..=5 {
            app.st.ui.insert("powermenu_confirm", i);
            assert_eq!(size(&app), Some(buttons), "{i}");
        }
        assert!(buttons.0 > 600.0 && buttons.1 > 150.0, "{buttons:?}");
    }

    /// Frames of these transitions on the real views: `target/vt-popups/*.png`.
    /// `scripts/dev/cargo-prueba test --release --lib popup_motion::tests::transition_frames -- --ignored`.
    #[test]
    #[ignore = "writes review PNGs"]
    fn transition_frames() {
        use crate::ui::transition::preview;
        use crate::views::popups;
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/vt-popups");
        std::fs::create_dir_all(&out).unwrap();
        let mut app = app();
        app.st.topics.insert(
            "sys",
            json!({"cpu": 12, "ram": 41, "disk": 56, "ram_used": "6G", "ram_total": "15G",
                "disk_used": "260G", "disk_total": "468G", "uptime": "3h 2m", "clock": {"hour": "10", "minutes": "05"}}),
        );
        let ms = [0u64, 40, 80, 120, 200, 400];
        let save = |name: &str, old: Option<&crate::ui::Element<Msg>>, new: &crate::ui::Element<Msg>, w: u32, h: u32, t: Transition| {
            for (pm, m) in preview(old, new, w, h, &t, true, &ms).iter().zip(ms) {
                pm.save_png(out.join(format!("{name}-{m:03}.png"))).unwrap();
            }
        };
        let cal0 = popups::calendar(&app.st);
        app.st.ui.insert("calendar_month", 1);
        let cal1 = popups::calendar(&app.st);
        app.st.ui.insert("calendar_month", 13);
        let cal13 = popups::calendar(&app.st);
        save("calendar-open", None, &cal0, 560, 900, Transition::nudge(Side::Left, 24.0));
        save("calendar-month", Some(&cal0), &cal1, 560, 900, Transition::slide(Side::Right).on(CAL_DAYS).through());
        save("calendar-year", Some(&cal1), &cal13, 560, 900, Transition::slide(Side::Bottom).on(CAL_DAYS).through());

        let covers = out.join("covers");
        std::fs::create_dir_all(&covers).unwrap();
        let mut players = Vec::new();
        for (i, c) in [[220u8, 90, 60, 255], [40, 120, 220, 255]].iter().enumerate() {
            let mut pm = tiny_skia::Pixmap::new(200, 200).unwrap();
            pm.fill(tiny_skia::Color::from_rgba8(c[0], c[1], c[2], c[3]));
            let f = covers.join(format!("c{i}.png"));
            pm.save_png(&f).unwrap();
            let mut m = media(["Midnight City", "Instant Crush"][i], "Playing");
            m["players"][0]["cover"] = json!(f.to_string_lossy());
            m["players"][0]["length"] = json!(240);
            m["players"][0]["volume"] = json!(60);
            players.push(m);
        }
        app.st.topics.insert("media", players[0].clone());
        let m0 = popups::media(&app.st);
        app.st.topics.insert("media", players[1].clone());
        let m1 = popups::media(&app.st);
        save("media-next", Some(&m0), &m1, 700, 600, Transition::nudge(Side::Right, 24.0).on(media_info("spotify")).through());

        let note = |id: i64, app: &str, s: &str| json!({"id": id, "summary": s, "app_name": app, "body": "Un mensaje para revisar"});
        app.st.topics.insert("notifications", json!({"dnd": {"enabled": false}, "notifications": [note(1, "Telegram", "Hola")]}));
        let q1 = popups::quicksettings(&app.st);
        app.st.topics.insert(
            "notifications",
            json!({"dnd": {"enabled": true}, "notifications": [note(2, "Firefox", "Descarga lista"), note(1, "Telegram", "Hola")]}),
        );
        let q2 = popups::quicksettings(&app.st);
        save("qs-note", Some(&q1), &q2, 560, 900, Transition::fade().stagger(20));
        save("qs-dismiss", Some(&q2), &q1, 560, 900, Transition::fade().stagger(20));

        let p0 = popups::powermenu(&app.st);
        app.st.ui.insert("powermenu_confirm", 3);
        let p1 = popups::powermenu(&app.st);
        save("power-confirm", Some(&p0), &p1, 1400, 700, Transition::slide(Side::Right).on(POWER_PAGE));
        save("power-open", None, &p0, 1400, 700, Transition::nudge(Side::Bottom, 16.0));

        let screen = crate::ui::Screen { width: 900, height: 900 };
        let item = |id: i64, label: &str| json!({"id": id, "label": label, "children": []});
        app.st.topics.insert(
            "tray_menu",
            json!({"key": "k", "title": "Fake app", "root": {"id": 0, "children": [item(1, "Open window"),
                {"id": 2, "label": "Preferences", "submenu": true, "children": []}, item(3, "Quit")]}}),
        );
        let t0 = crate::views::tray::menu(&app.st, screen);
        app.st.topics.insert(
            "tray_menu",
            json!({"key": "k", "title": "Fake app", "root": {"id": 2, "children": [item(21, "General"),
                item(22, "Notifications"), item(23, "Appearance"), item(24, "Shortcuts"), item(25, "About")]}}),
        );
        let t1 = crate::views::tray::menu(&app.st, screen);
        save("tray-submenu", Some(&t0), &t1, 900, 900, Transition::slide(Side::Right).on(TRAY_PAGE).resize(TRAY_PANEL));
        save("tray-back", Some(&t1), &t0, 900, 900, Transition::slide(Side::Left).on(TRAY_PAGE).resize(TRAY_PANEL));
    }
}
