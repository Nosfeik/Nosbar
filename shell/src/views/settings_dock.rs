//! Ajustes → Dock: what the desktop's dock (`services/dock.rs`) lets change,
//! by what it means. The page is there while there is a dock.

use serde_json::Value;

use super::notch::{dock, kit as k};
use super::settings::select;
use super::settings_look as look;
use super::{Msg, State};
use crate::services::dock as service;
use crate::settings::{self as cfg, tr, Settings, Val};
use crate::ui::{self, Align, Color, Element, Radius, Side};

/// Its place in `SECTIONS`.
pub const PAGE: usize = 15;

/// The page's rows, in groups (`settings::groups`).
pub const GROUPS: &[super::settings::Group] = &[
    (("", ""), &["dock_on", "dock_position", "dock_size", "dock_length", "dock_hide", "dock_push"]),
    (("Íconos", "Icons"), &["dock_running", "dock_launcher", "dock_trash", "dock_drives", "dock_indicator"]),
    (("Mouse", "Mouse"), &["dock_click", "dock_wheel"]),
];

/// Off, the page is only the switch that brings it back.
pub fn applies(id: &str, s: &Settings) -> bool {
    service::known()
        && match id {
            "dock_on" => true,
            _ if !s.b("dock.enabled") => false,
            // Always in sight there is nothing to push for.
            "dock_push" => s.s("dock.hide") != "never",
            "dock_length" => service::takes("dock.length"),
            _ => true,
        }
}

/// `dock.*` changed here: the dock's own settings follow.
pub fn apply(key: &str, s: &Settings) {
    if service::own() {
        // Which apps, the trash, the drives; the view has the rest.
        return crate::services::hypr::dock::follow();
    }
    if cfg::live() && service::takes(key) {
        service::set(service::theirs(key, s));
    }
}

/// The dock's settings changed, or were just read: `dock.*` show them.
pub fn mirror(value: &Value) {
    if service::busy() {
        return;
    }
    let mut s = cfg::current();
    for (key, v) in service::values(value) {
        s.mirror(key, v);
    }
    if s != cfg::current() {
        crate::bus::publish("settings", &s.to_json());
        cfg::install(s);
    }
}

/// The edges the bar leaves, as pictures. The one across from it is "auto":
/// there it follows the bar to its other places.
pub fn position(st: &State, s: &Settings) -> Element<Msg> {
    let choice = |edge: Side| match edge {
        _ if edge == dock::across(st.pos) => "auto",
        Side::Left => "left",
        Side::Right => "right",
        _ => "bottom",
    };
    let now = dock::side(st.pos, &s.s("dock.position"));
    let edges: Vec<(Side, &str, &str)> = [(Side::Bottom, "Abajo", "Bottom"), (Side::Left, "Izquierda", "Left"), (Side::Right, "Derecha", "Right")]
        .into_iter()
        .filter(|(edge, ..)| dock::side(st.pos, choice(*edge)) == *edge)
        .collect();
    if !look::on() {
        let options: Vec<_> = edges.iter().map(|(edge, es, en)| (choice(*edge), *es, *en)).collect();
        return select("dock.position", choice(now), &options);
    }
    let (n, room) = (edges.len(), super::settings::row_width(st));
    let cells = edges.into_iter().map(|(edge, es, en)| {
        let to = choice(edge);
        (to, tr(es, en), edge == now, Msg::Setting("dock.position", Val::Str(to.into())), {
            let width = look::picture_width(n, room);
            screen(look::hanging(st.pos, k::common_hover(), width), edge, edge == now, width)
        })
    });
    look::pictures("dock.position", cells.collect())
}

/// The small screen `back` and the dock on it.
pub(super) fn screen(back: Element<Msg>, edge: Side, on: bool, width: f32) -> Element<Msg> {
    let ink: Color = if on { k::text() } else { k::text2() };
    let (long, deep) = ((width * 0.42).round(), 10.0);
    let flat = matches!(edge, Side::Top | Side::Bottom);
    let shape = ui::row(vec![]).with(|s| {
        (s.width, s.height) = if flat { (Some(long), Some(deep)) } else { (Some(deep), Some((long * 0.7).round())) };
        s.radius = match edge {
            Side::Left => Radius { tl: 0.0, tr: 5.0, br: 5.0, bl: 0.0 },
            Side::Right => Radius { tl: 5.0, tr: 0.0, br: 0.0, bl: 5.0 },
            _ => Radius { tl: 5.0, tr: 5.0, br: 0.0, bl: 0.0 },
        };
        s.background = Some(ink);
    });
    let (x, y) = match edge {
        Side::Left => (Align::Start, Align::Center),
        Side::Right => (Align::End, Align::Center),
        _ => (Align::Center, Align::End),
    };
    ui::row(vec![ui::overlay(vec![back, shape.halign(x).valign(y)])]).halign(Align::Center)
}

#[cfg(test)]
mod tests {
    use super::super::settings as page;
    use super::*;

    fn rows(st: &State) -> Vec<&'static str> {
        page::rows(st, PAGE)
    }

    #[test]
    fn the_page_comes_with_a_dock() {
        assert_eq!(page::SECTIONS[PAGE].id, "dock");
        let all: Vec<_> = page::ENTRIES.iter().filter(|e| e.section == PAGE).map(|e| e.id).collect();
        let mut s = Settings::builtin();
        s.set_cli("notch.enabled", "on").unwrap();
        cfg::install(s.clone());
        let app = super::super::ShellApp::new();
        assert!(rows(&app.st).is_empty() && !page::search("dock").is_empty());
        assert_eq!(page::nav_place(PAGE), 0, "not in the list");
        page::set_query("dock".into());
        assert_eq!(page::page(&app.st), page::Page::Search(vec![]), "nor found");
        service::PRETEND.set(true);
        let page::Page::Search(found) = page::page(&app.st) else { panic!() };
        assert_eq!(found.len(), all.len(), "the name of the page finds them all: {found:?}");
        page::set_query(String::new());
        assert_eq!(page::nav_place(PAGE), 1, "beside the bar");
        assert_eq!(rows(&app.st), all, "in groups, each one once");

        // Until the next login the extension may be the one from before.
        service::OLD.set(true);
        assert!(!rows(&app.st).contains(&"dock_length") && rows(&app.st).len() == all.len() - 1);
        service::OLD.set(false);

        // Out of the way there is nothing to set but bringing it back.
        s.set_cli("dock.hide", "never").unwrap();
        cfg::install(s.clone());
        assert!(!rows(&app.st).contains(&"dock_push"));
        s.set_cli("dock.enabled", "off").unwrap();
        cfg::install(s);
        assert_eq!(rows(&app.st), ["dock_on"]);

        // The words people use.
        for (q, id) in [("tamaño", "dock_size"), ("icon size", "dock_size"), ("autohide", "dock_hide"), ("papelera", "dock_trash"), ("minimize", "dock_click")] {
            assert!(page::search(q).iter().any(|e| e.id == id), "{q}");
        }
        service::PRETEND.set(false);
        cfg::install(Settings::builtin());
    }

    /// One more category, and the last one is still in sight on a laptop at
    /// 1.6 (1600×1000).
    #[test]
    fn every_category_is_in_sight_with_it() {
        use super::super::{BarPos, ShellApp};
        let mut s = Settings::builtin();
        s.set_cli("notch.enabled", "on").unwrap();
        cfg::install(s);
        service::PRETEND.set(true);
        for pos in [BarPos::Left, BarPos::Top] {
            let mut app = ShellApp::new();
            let screen = ui::Screen { width: 1600, height: 1000 };
            (app.st.screen, app.st.pos) = (screen, pos);
            let el = page::view_on(&app.st, screen);
            let mut probe = ui::probe::Probe::new();
            let panel = probe.rect_of(&el, 1600.0, 1000.0, "settings_panel").unwrap();
            let last = probe.rect_of(&el, 1600.0, 1000.0, "settings_nav_general").unwrap();
            assert!(last.1 + last.3 <= panel.1 + panel.3 - k::PAD, "{last:?} in {panel:?}");
        }
        service::PRETEND.set(false);
        cfg::install(Settings::builtin());
    }

    /// GNOME's button that pins it moves the page, and the file keeps what it
    /// had for the other sessions.
    #[test]
    fn the_dock_is_followed() {
        let mut s = Settings::builtin();
        s.set_cli("dock.icon_size", "56").unwrap();
        cfg::install(s);
        mirror(&serde_json::json!({"dock.icon_size": 40.0, "dock.hide": "never", "dock.click": "other"}));
        cfg::with(|s| {
            assert_eq!((s.get("dock.icon_size"), s.s("dock.hide")), (Val::Float(40.0), "never".into()));
            assert!(s.to_toml().contains("icon_size = 56") && !s.to_toml().contains("hide"), "{}", s.to_toml());
        });
        // Its reset gives the page's defaults, wherever they are kept.
        let mut s = cfg::current();
        s.set_cli("dock.position", "left").unwrap();
        page::reset("dock", &mut s).unwrap();
        assert_eq!((s.s("dock.hide"), s.s("dock.click"), s.s("dock.position")), ("always".into(), "cycle".into(), "auto".into()));
        cfg::install(Settings::builtin());
    }
}
