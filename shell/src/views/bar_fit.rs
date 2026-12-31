//! The bar on short and narrow monitors, in every style: what is left out
//! is only what does not fit.
use super::*;
use crate::theme::{scoped, ColorStyle, Theme};
use serde_json::json;

/// 10 workspaces, three tray icons, a battery and the usual indicators;
/// `lean`: no tray and no battery (a VM).
fn app(pos: BarPos, lean: bool) -> ShellApp {
    let mut app = ShellApp::new();
    app.st.pos = pos;
    let ws: Vec<_> = (1..=10).map(|i| json!({"id": i, "windows": if i == 1 { 1 } else { 0 }, "apps": []})).collect();
    app.st.topics.insert("wm", json!({"workspaces": ws, "active": 1, "mode": "default"}));
    if !lean {
        let item = |id: &str| json!({"id": id, "service": id, "path": "/", "title": id, "status": "Active", "icon": {"name": "nm-applet"}});
        app.st.topics.insert("tray", json!({"items": [item("a"), item("b"), item("c")]}));
    }
    let battery = if lean { json!(null) } else { json!({"name": "BAT0", "percent": 80, "status": "Discharging", "on_ac": false}) };
    app.st.topics.insert(
        "sys",
        json!({"clock": {"hour": "20", "minutes": "49", "date": "mié 16 dic", "panel": "20:49  |  Dec. 16. Wednesday"},
               "network": {"type": "wifi", "style": "high", "icon": "\u{f05a9}", "label": "wifi", "ssid": "wifi"},
               "battery": battery}),
    );
    app.st.topics.insert("volume", json!({"level": 55, "muted": false, "icon": "\u{f057e}", "mute": {"state": "off", "icon": ""}}));
    app.st.topics.insert("keyboard", json!({"layout": "us", "short": "us", "caps": false}));
    app.st.topics.insert("notifications", json!({"dnd": {"enabled": false}, "count": 1, "icon": "\u{f009a}", "notifications": [], "popups": []}));
    app
}

/// What the bar shows of `bar::DROPS`, the gear, the network indicator
/// (quick settings) and the focused workspace, and whether its texts and icons
/// all sit inside the window without running into each other.
fn laid_out(app: &ShellApp, pos: BarPos, w: u32, h: u32) -> (Vec<&'static str>, Result<(), String>) {
    let window = if pos.horizontal() { "bar_top" } else { "bar_left" };
    let el = app.view(window, Screen { width: w, height: h });
    let (ww, wh) = if pos.horizontal() { (w as f32, 120.0) } else { (120.0, h as f32) };
    let mut probe = ui::probe::Probe::new();
    let shown = bar::DROPS.iter().copied().chain(["bar-gear", "bar_network", "bar_ws_1"]).filter(|k| probe.rect_of(&el, ww, wh, k).is_some_and(|r| r.2 > 0.0 && r.3 > 0.0)).collect();
    let inks = probe.ink(&el, ww, wh);
    let check = || {
        for (a, i) in inks.iter().enumerate() {
            let (x, y, iw, ih) = i.rect;
            if x < -0.5 || y < -0.5 || x + iw > ww + 0.5 || y + ih > wh + 0.5 {
                return Err(format!("{} at {:?} out of {ww}x{wh}", i.what, i.rect));
            }
            for j in &inks[a + 1..] {
                let (x2, y2, w2, h2) = j.rect;
                // The avatar's picture goes over its fallback glyph.
                let avatar = i.what.starts_with("image:") || j.what.starts_with("image:");
                if !avatar && x < x2 + w2 - 1.0 && x2 < x + iw - 1.0 && y < y2 + h2 - 1.0 && y2 < y + ih - 1.0 {
                    return Err(format!("{} {:?} over {} {:?}", i.what, i.rect, j.what, j.rect));
                }
            }
        }
        Ok(())
    };
    (shown, check())
}

/// The avatar is there: its picture or, without one, its glyph.
fn has_avatar(app: &ShellApp, pos: BarPos, w: u32, h: u32) -> bool {
    let window = if pos.horizontal() { "bar_top" } else { "bar_left" };
    let el = app.view(window, Screen { width: w, height: h });
    let (ww, wh) = if pos.horizontal() { (w as f32, 120.0) } else { (120.0, h as f32) };
    let mut probe = ui::probe::Probe::new();
    probe.rect_of(&el, ww, wh, "pl_bar_avatar").is_some()
        || probe.ink(&el, ww, wh).iter().any(|i| i.what.starts_with("image:") && i.what.contains("avatar"))
}

/// How far the clock's middle is from the bar's middle, along the bar.
fn clock_off_center(app: &ShellApp, pos: BarPos, w: u32, h: u32) -> Option<f32> {
    let window = if pos.horizontal() { "bar_top" } else { "bar_left" };
    let el = app.view(window, Screen { width: w, height: h });
    let (ww, wh) = if pos.horizontal() { (w as f32, 120.0) } else { (120.0, h as f32) };
    let r = ui::probe::Probe::new().rect_of(&el, ww, wh, "bar-clock")?;
    Some(if pos.horizontal() { r.0 + r.2 / 2.0 - ww / 2.0 } else { r.1 + r.3 / 2.0 - wh / 2.0 })
}

/// Every style, 400 to 1080 px tall and 640 to 1280 wide: nothing goes
/// past the edge or over something else; what is left out goes in `DROPS`
/// order; the gear, the avatar, the indicators and the focused workspace
/// always stay (without the gear there is no way back to Ajustes); at 768 px tall Pantalla
/// stays too, and from 800 (or 1024 wide) every tool does. When nothing
/// reaches it, the clock sits in the middle of the bar (pildora too).
#[test]
fn the_bar_drops_only_what_does_not_fit() {
    for style in [ColorStyle::Aylur, ColorStyle::Midnight, ColorStyle::Pildora] {
        scoped(Some((Theme::Dark, style)));
        let mut s = cfg::Settings::builtin();
        s.set("bar.style", cfg::Val::Str(style.as_str().into())).unwrap();
        cfg::install(s);
        for (pos, w, h) in [
            (BarPos::Left, 1024, 400),
            (BarPos::Left, 640, 480),
            (BarPos::Left, 1024, 600),
            (BarPos::Left, 1024, 720),
            (BarPos::Left, 1024, 768),
            (BarPos::Left, 1280, 800),
            (BarPos::Left, 1440, 900),
            (BarPos::Left, 1920, 1080),
            (BarPos::Top, 640, 400),
            (BarPos::Top, 640, 480),
            (BarPos::Top, 768, 1024),
            (BarPos::Top, 1024, 768),
            (BarPos::Top, 1280, 800),
            (BarPos::Top, 1920, 1080),
        ] {
            for lean in [false, true] {
                let case = format!("{style:?} {pos:?} {w}x{h}{}", if lean { " lean" } else { "" });
                let app = app(pos, lean);
                let (shown, fits) = laid_out(&app, pos, w, h);
                fits.unwrap_or_else(|e| panic!("{case}: {e}"));
                for always in ["bar-gear", "bar_network", "bar_ws_1"] {
                    assert!(shown.contains(&always), "{case}: no {always}, {shown:?}");
                }
                assert!(has_avatar(&app, pos, w, h), "{case}: no avatar");
                // Left out: a first stretch of what can go, never one past
                // a shown one (no music here; the a. m. has no box).
                let order: Vec<&str> = bar::DROPS
                    .iter()
                    .copied()
                    .filter(|k| !matches!(*k, "bar-media" | "bar-meridiem"))
                    .filter(|k| pos.horizontal() || *k != "bar-date")
                    .filter(|k| !lean || *k != "bar-tray")
                    .collect();
                let kept: Vec<bool> = order.iter().map(|k| shown.contains(k)).collect();
                assert!(kept.windows(2).all(|p| p[1] || !p[0]), "{case}: {shown:?}");
                let along = if pos.horizontal() { w } else { h };
                if along >= 768 {
                    assert!(shown.contains(&"bar-tool-display"), "{case}: {shown:?}");
                }
                let middle = if pos.horizontal() { style == ColorStyle::Pildora && w >= 1280 } else { h >= 1080 };
                if middle {
                    let off = clock_off_center(&app, pos, w, h).unwrap_or(f32::MAX);
                    assert!(off.abs() <= 1.0, "{case}: clock {off} px off the middle");
                }
                if (pos.horizontal() && w >= 1024) || (!pos.horizontal() && h >= 800) || (lean && h == 768) {
                    let tools = order.iter().filter(|k| k.starts_with("bar-tool"));
                    assert!(tools.clone().all(|k| shown.contains(k)), "{case}: {shown:?}");
                }
            }
        }
    }
    scoped(None);
    cfg::install(cfg::Settings::builtin());
}

/// The workspaces that go are empty ones, the farthest from the focused
/// one first; the focused one and any with windows stay.
#[test]
fn the_bar_lets_go_of_the_farthest_empty_workspaces() {
    cfg::install(cfg::Settings::builtin());
    let mut app = app(BarPos::Left, false);
    let ws: Vec<_> = (1..=10).map(|i| json!({"id": i, "windows": if i == 1 || i == 9 { 1 } else { 0 }, "apps": []})).collect();
    app.st.topics.insert("wm", json!({"workspaces": ws, "active": 5, "mode": "default"}));
    let ids = |hide| -> Vec<i64> { bar::shown_workspaces(&app.st, hide).iter().map(|w| w["id"].as_i64().unwrap()).collect() };
    assert_eq!(bar::hideable_workspaces(&app.st), 7);
    assert_eq!(ids(0), (1..=10).collect::<Vec<_>>());
    assert_eq!(ids(2), vec![1, 2, 3, 4, 5, 6, 7, 9]);
    assert_eq!(ids(7), vec![1, 5, 9]);
    assert_eq!(ids(20), vec![1, 5, 9]);
}

/// The tray opens on the chevron of the bar on its own monitor: a short
/// second monitor leaves out more than the session's.
#[test]
fn the_tray_opens_on_the_chevron_of_its_monitor() {
    scoped(Some((Theme::Dark, ColorStyle::Aylur)));
    let mut s = cfg::Settings::builtin();
    s.set("bar.style", cfg::Val::Str("aylur".into())).unwrap();
    cfg::install(s);
    let mut app = app(BarPos::Left, false);
    app.st.screen = Screen { width: 1920, height: 1080 };
    let small = Screen { width: 1024, height: 600 };
    let f = bar_factor();
    let bar = bar::vertical_on(&app.st, small);
    let (_, cy, _, ch) = ui::locate(&bar, LEFT_DOCK as f32, small.height as f32 / f, tray::CHEVRON_KEY).expect("the chevron");
    let session = bar::vertical_on(&app.st, app.st.screen);
    let (_, sy, _, sh) = ui::locate(&session, LEFT_DOCK as f32, 1080.0 / f, tray::CHEVRON_KEY).expect("the chevron");
    assert!(((cy + ch / 2.0) - (sy + sh / 2.0)).abs() > 1.0, "the two bars put it in the same place: no test");
    let (_, y, _, h) = tray::popup_box(&app.st, small);
    let at = ((cy + ch / 2.0) * f - h / 2.0).clamp(0.0, (small.height as f32 - h).max(0.0)).round();
    assert_eq!(y, at);
    scoped(None);
    cfg::install(cfg::Settings::builtin());
}
