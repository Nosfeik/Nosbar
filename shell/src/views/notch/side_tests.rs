//! The side bar on short and tall monitors, and where its menus find it, in
//! every style.

use serde_json::{json, Value};

use super::super::bar::item_box;
use super::super::{bar_factor, left_dock, left_reserved, BarPos, Msg, ShellApp};
use super::side_shots::tray;
use super::{bar, instead, side, Act, Page, Place, Pop, NOTCH, POP};
use crate::settings::{self as cfg, Settings, Val};
use crate::theme::{scoped, ColorStyle, Theme};
use crate::ui::{self, tween, App, Element, Kind, Screen};

const SIDES: [BarPos; 2] = [BarPos::Left, BarPos::Right];
const STYLES: [ColorStyle; 4] = [ColorStyle::Nosbar, ColorStyle::Aylur, ColorStyle::Midnight, ColorStyle::Pildora];

pub(super) fn settings(style: ColorStyle, set: &[(&str, &str)]) {
    scoped(Some((Theme::Dark, style)));
    let mut s = Settings::builtin();
    s.set("bar.style", Val::Str(style.as_str().into())).unwrap();
    s.set("notch.enabled", Val::Str("on".into())).unwrap();
    for (k, v) in set {
        s.set_cli(k, v).unwrap();
    }
    cfg::install(s);
}
pub(super) fn done() {
    scoped(None);
    cfg::install(Settings::builtin());
}

/// A normal day, with music.
pub(super) fn app(pos: BarPos, icons: usize) -> ShellApp {
    let mut app = ShellApp::new();
    app.bar_open = true;
    app.st.pos = pos;
    let t = &mut app.st.topics;
    let ws: Vec<Value> = (1..=10).map(|n| json!({"id": n, "windows": u8::from(n < 4), "apps": []})).collect();
    t.insert("wm", json!({"workspaces": ws, "active": 2, "mode": "default"}));
    t.insert("sys", json!({"clock": {"hour": "20", "minutes": "49"}, "network": {"type": "wifi", "style": "high"},
        "battery": {"percent": 100, "status": "Charging", "on_ac": true}}));
    t.insert("weather", json!({"code": 0, "is_day": true}));
    t.insert("volume", json!({"level": 40, "icon": "x", "mute": {"state": "off"}}));
    t.insert("notifications", json!({"count": 2, "icon": "x", "dnd": {"enabled": false}}));
    t.insert("tray", tray(icons));
    t.insert("keyboard", json!({"layout": "us", "short": "US", "layouts": [{"name": "English", "active": true}, {"name": "Spanish"}]}));
    let player = json!({"name": "spotify", "title": "A title that is longer than the whole notch", "artist": "Someone", "status": "Playing", "length": 200, "icon": "x"});
    t.insert("media", json!({"preferred": player, "players": [player]}));
    app
}

fn view(app: &ShellApp, h: u32) -> Element<Msg> {
    let window = app.st.pos.window();
    tween::forget(window);
    App::view(app, window, Screen { width: left_dock() as u32, height: h })
}

/// The avatar is on the launcher or in the notch, never in both. The day is
/// in the middle of the top one either way; the side one has it for a face.
#[test]
fn the_photo_is_once_in_the_bar() {
    let avatar = format!("image:{}", super::super::bar::avatar_path().display());
    for pos in [BarPos::Left, BarPos::Top] {
        for (photo, on_launcher) in [("side", pos == BarPos::Left), ("always", true), ("off", false)] {
            settings(ColorStyle::Nosbar, &[("bar.position", pos.as_str()), ("notch.launcher_photo", photo)]);
            let mut app = app(pos, 0);
            app.st.topics.remove("media");
            let (el, (w, h)) = if pos == BarPos::Left {
                (view(&app, 1600), (left_dock(), 1600.0))
            } else {
                (bar::view(&app.st, Screen { width: 2560, height: 40 }), (2560.0, 40.0))
            };
            let ink = ui::probe::Probe::new().ink(&el, w, h);
            let faces: Vec<_> = ink.iter().filter(|i| i.what == avatar).map(|i| i.anchor.contains("launcher")).collect();
            assert_eq!(faces, [on_launcher], "{pos:?} {photo}");
            // The day it is, and its date after it.
            let (day, date) = bar::today_words();
            let said = |what: &str| ink.iter().find(|i| i.what == format!("text:{what}")).map(|i| i.rect);
            let words = said(&day).zip(said(&date));
            assert_eq!(words.is_some(), pos == BarPos::Top, "{pos:?} {photo}");
            if let Some(((x, ..), (x1, _, wide, _))) = words {
                assert!(x < x1, "{pos:?} {photo}: {day} at {x}, {date} at {x1}");
                let off = (x + x1 + wide) / 2.0 - w / 2.0;
                assert!(off.abs() < 2.0, "{pos:?} {photo}: {off}");
            }
            if pos == BarPos::Left {
                let short: String = day.chars().take(3).collect();
                let number = cfg::format_clock("%-d", &chrono::Local::now()).unwrap();
                // The workspaces have numbers too.
                let below = said(&short).is_some_and(|(x, y, w, h)| {
                    ink.iter().any(|i| i.what == format!("text:{number}") && (i.rect.1 - y - h).abs() < 3.0 && (i.rect.0 + i.rect.2 / 2.0 - x - w / 2.0).abs() < 1.0)
                });
                assert_eq!((said(&short).is_some(), below), (on_launcher, on_launcher), "{photo}");
            }
        }
    }
    done();
}

/// Any day, in both languages: across the bar, and as tall as the cover that
/// takes its place, so it touches neither the end of the notch nor its line.
#[test]
fn every_day_fits_in_the_notch() {
    settings(ColorStyle::Nosbar, &[]);
    for n in 1..=31 {
        let date = chrono::NaiveDate::from_ymd_opt(2026, 12, n).unwrap().and_hms_opt(12, 0, 0).unwrap().and_utc();
        for english in [true, false] {
            let say = |format: &str| cfg::format_clock_in(format, &date, english).unwrap();
            let (w, h) = ui::size_of(&side::day(&say("%A"), say("%-d")), 8192.0, 100.0);
            assert!(w <= side::WORD && h <= side::DISC, "{} {n}: {w}x{h}", say("%A"));
        }
    }
    done();
}

/// At rest, with the day or with the avatar. Where the player's buttons do
/// not fit, the cover comes in for the day and nothing else moves.
#[test]
fn the_notch_at_rest_fits_on_every_monitor() {
    for photo in ["always", "off"] {
        settings(ColorStyle::Nosbar, &[("notch.launcher_photo", photo)]);
        for pos in SIDES {
            for h in [600, 720, 768, 800, 900, 1000, 1080, 1280, 1600] {
                let case = format!("{photo} {pos:?} {h}");
                let mut app = app(pos, 9);
                let notch = |app: &ShellApp| {
                    let el = view(app, h);
                    let mut probe = ui::probe::Probe::new();
                    let r = probe.rect_of(&el, left_dock(), h as f32, "side/notch").unwrap_or_else(|| panic!("{case}: no notch"));
                    (r, probe.ink(&el, left_dock(), h as f32))
                };
                let ((.., music), _) = notch(&app);
                app.st.topics.remove("media");
                app.st.notch.bar = Default::default();
                let ((x, y, w, l), ink) = notch(&app);
                let day = photo == "always";
                assert!(if day { l == side::LEAST } else { l < side::LEAST }, "{case}: {l}");
                assert!(if h < 768 { music == side::LEAST } else { music > side::LEAST || h < 1280 }, "{case}: {music} with music");
                let inside: Vec<_> = ink.iter().filter(|i| i.rect.1 >= y && i.rect.1 + i.rect.3 <= y + l && i.anchor.contains("notch")).collect();
                assert_eq!(inside.iter().filter(|i| i.what.starts_with("text:")).count(), if day { 3 } else { 1 }, "{case}: {inside:?}");
                for i in inside {
                    let (ix, _, iw, _) = i.rect;
                    assert!(ix >= x && ix + iw <= x + w && (ix + iw / 2.0 - x - w / 2.0).abs() < 1.0, "{case}: {} {:?}", i.what, i.rect);
                }
            }
        }
    }
    done();
}

#[test]
fn it_fits_on_every_monitor() {
    let long = "%A %d %B %Y, week %V, %I:%M:%S %p";
    for format in ["%I:%M %p", "%H:%M", long] {
        settings(ColorStyle::Nosbar, &[("bar.clock_format", format)]);
        for pos in SIDES {
            for h in [600, 720, 768, 800, 900, 1000, 1080, 1280, 1600] {
                for (icons, busy, over) in [(0, false, false), (3, false, true), (9, false, false), (9, true, true)] {
                    let mut app = app(pos, icons);
                    if busy {
                        app.st.topics.insert("recording", json!({"active": true, "elapsed": 3700}));
                        app.st.topics.insert("privacy", json!({"mic": ["Zoom"], "camera": true, "screen": true}));
                        crowd(&mut app, "uc");
                        app.st.topics.insert("tunnel", json!({"links": [{"name": "tun0", "address": "192.168.200.244"}], "target": "dc01.corp.example.com"}));
                    }
                    app.st.notch.bar = Default::default();
                    let _ = app.update(Msg::Notch(Act::Bar(bar::Act::Reach(String::new(), over))));
                    let case = format!("{format} {pos:?} {h} tray {icons} busy {busy} over {over}");
                    let el = view(&app, h);
                    let mut probe = ui::probe::Probe::new();
                    let (ww, wh) = (left_dock(), h as f32);
                    let mut rect = |name: &str| probe.rect_of(&el, ww, wh, &format!("side/{name}")).filter(|r| r.3 > 0.0);
                    let names = [
                        "launcher", "workspaces", "overview", "notch", "recording", "privacy", "keyboard", "claude", "vpn", "presets", "tools", "updates", "tray-pill",
                        "controls", "battery", "clock", "power",
                    ];
                    let mut end = 0.0;
                    let mut shown = Vec::new();
                    for name in names {
                        let Some((x, y, w, l)) = rect(name) else { continue };
                        assert!(y >= end && y + l <= wh, "{case}: {name} at {y}, after {end}");
                        assert!(x >= 0.0 && x + w <= ww, "{case}: {name} {x} {w}");
                        if name == "notch" {
                            assert!(l >= side::LEAST - 1.0, "{case}: the notch, {l}");
                        } else {
                            assert_eq!(w, bar::PILL, "{case}: {name}");
                        }
                        end = y + l;
                        shown.push(name);
                    }
                    for always in ["launcher", "notch", "clock", "power"] {
                        assert!(shown.contains(&always), "{case}: no {always} in {shown:?}");
                    }
                    if h >= 1080 && !busy && format != long {
                        assert_eq!(shown.len(), if icons == 0 { 11 } else { 12 }, "{case}: {shown:?}");
                    }
                    // Nothing it says is cut by the window.
                    for i in probe.ink(&el, ww, wh) {
                        let (x, y, w, l) = i.rect;
                        assert!(x >= -0.5 && y >= -0.5 && x + w <= ww + 0.5 && y + l <= wh + 0.5, "{case}: {} {:?}", i.what, i.rect);
                    }
                }
            }
        }
    }
    done();
}

/// Where the menus hang from, in every style and size: the pieces are in the
/// bar's room, on its side of the screen.
#[test]
fn the_menus_find_every_piece() {
    let screen = Screen { width: 1920, height: 1200 };
    for style in STYLES {
        for size in cfg::SIZES {
            settings(style, &[("bar.size", size)]);
            for pos in SIDES {
                let app = app(pos, 3);
                let case = format!("{style:?} {size} {pos:?}");
                let names = ["launcher", "workspaces", "notch", "tray", "controls", "battery", "clock", "power", "keyboard"];
                let own = ["overview", "presets", "tools", "tray-:1.1/"];
                for name in names.into_iter().chain(own.into_iter().filter(|_| style == ColorStyle::Nosbar)) {
                    let (x, y, w, h) = item_box(&app.st, screen, name).unwrap_or_else(|| panic!("{case}: no {name}"));
                    let from = if pos == BarPos::Left { 0.0 } else { screen.width as f32 - left_reserved() };
                    assert!(x >= from - 1.0 && x + w <= from + left_reserved() + 1.0, "{case}: {name} {x}+{w}");
                    assert!(w >= 8.0 && h >= 8.0 && y >= 0.0 && y + h <= screen.height as f32, "{case}: {name} {y}+{h}");
                }
                // The power button is the last one, at the end of the bar.
                let (_, y, _, h) = item_box(&app.st, screen, "power").unwrap();
                assert!(y + h > screen.height as f32 - 24.0 * bar_factor(), "{case}: {y}+{h}");
            }
        }
    }
    done();
}

fn find<'a>(el: &'a Element<Msg>, key: &str) -> Option<&'a Element<Msg>> {
    if el.key.as_deref() == Some(key) {
        return Some(el);
    }
    match &el.kind {
        Kind::Box { children, .. } | Kind::Overlay { children } => children.iter().find_map(|c| find(c, key)),
        Kind::CenterBox { start, center, end, .. } => [start, center, end].into_iter().flatten().find_map(|c| find(c, key)),
        _ => None,
    }
}

/// Every style opens the menus of the notch, and what opened them is lit
/// only on the monitor where they are.
#[test]
fn each_piece_opens_its_menu_and_lights_up() {
    let places = [
        ("clock", Place::Pop(Pop::Clock)),
        ("tray", Place::Pop(Pop::Tray)),
        ("controls", Place::Pop(Pop::Controls)),
        ("battery", Place::Pop(Pop::Battery)),
        ("power", Place::Page(Page::Power)),
        ("notch", Place::Page(Page::Widgets)),
    ];
    for style in STYLES {
        settings(style, &[("notch.tray_hidden", "telegram")]);
        for (name, place) in places {
            let mut app = app(BarPos::Left, 3);
            let case = format!("{style:?} {name}");
            let look = |app: &ShellApp, out: &str| {
                let el = bar::on_output(out, || view(app, 1200));
                let png = ui::render_pixmap_scaled(el, (left_dock() / App::view_scale(app, "bar_left")).ceil() as u32, 1200, ui::scale::Scale::new(1.0));
                png.unwrap().data().to_vec()
            };
            let (rest, other) = (look(&app, "eDP-1"), look(&app, "HDMI-1"));
            let click = find(&view(&app, 1200), &format!("side/{name}")).and_then(|e| e.on_click.clone()).unwrap_or_else(|| panic!("{case}: no click"));
            let _ = app.update(click);
            let window = match place {
                Place::Page(p) => {
                    assert_eq!(super::page(&app.st), Some(p), "{case}");
                    NOTCH
                }
                Place::Pop(p) => {
                    assert_eq!(super::pop(&app.st), Some(p), "{case}");
                    POP
                }
                Place::Controls(_) | Place::Detail(_) => unreachable!("{case}: a page of a menu, no piece opens it"),
            };
            assert_eq!(app.st.open.iter().copied().collect::<Vec<_>>(), [window], "{case}: only the notch's");
            app.opened_on(window, "eDP-1");
            // The closed notch gives way to the open one, it isn't a button.
            if !(style == ColorStyle::Nosbar && name == "notch") {
                assert_ne!(look(&app, "eDP-1"), rest, "{case}: it lights up");
            }
            assert_eq!(look(&app, "HDMI-1"), other, "{case}: and not on the other monitor");
        }
    }
    done();
}

/// What lives in a page of a menu lights its button too.
#[test]
fn a_button_stays_lit_with_its_page_of_the_controls() {
    settings(ColorStyle::Aylur, &[]);
    let mut app = app(BarPos::Left, 3);
    let lit = |app: &ShellApp, window, out| bar::on_output(out, || side::shows(&app.st, window));
    let _ = app.update(Msg::Toggle("keyboard"));
    app.opened_on(POP, "eDP-1");
    assert!(lit(&app, "keyboard", "eDP-1") && !lit(&app, "keyboard", "HDMI-1") && !lit(&app, "display", "eDP-1"));
    let _ = app.update(Msg::Toggle("keyboard"));
    assert!(!lit(&app, "keyboard", "eDP-1"));
    done();
}

/// Without the notch the other styles are as they were.
#[test]
fn without_the_notch_nothing_changes() {
    for style in [ColorStyle::Aylur, ColorStyle::Pildora] {
        settings(style, &[("notch.enabled", "off")]);
        let mut app = app(BarPos::Left, 3);
        for window in ["calendar", "quicksettings", "powermenu"] {
            app.st.open.insert(window);
        }
        let el = view(&app, 1200);
        for name in ["clock", "tray", "controls", "battery", "power", "notch", "launcher"] {
            assert!(find(&el, &format!("side/{name}")).is_none(), "{style:?} {name}");
        }
        assert!(find(&el, super::super::tray::CHEVRON_KEY).is_some());
        assert!(instead("calendar").is_some() && side::shows(&app.st, "calendar"));
    }
    done();
}

/// The islands are "before" and "after" the notch from now on.
pub(super) fn name_islands(e: &mut Element<Msg>) -> bool {
    match &mut e.kind {
        Kind::CenterBox { start, end, .. } => {
            for (e, key) in [(start, "before"), (end, "after")] {
                e.as_mut().unwrap().key = Some(key.into());
            }
            true
        }
        Kind::Box { children, .. } | Kind::Overlay { children } => children.iter_mut().any(name_islands),
        _ => false,
    }
}

/// What the screen shows over the notch and under it, and where the notch is.
fn gaps(app: &ShellApp, h: u32) -> ([f32; 2], f32) {
    let mut el = side::view(&app.st, app.st.pos.window(), Screen { width: left_dock() as u32, height: h });
    assert!(name_islands(&mut el), "the notch is between two islands");
    let at = |key: &str| ui::locate(&el, left_dock(), h as f32, key).map(|(_, y, _, l)| (y, y + l)).unwrap();
    let (before, notch, after) = (at("before"), at("side/notch"), at("after"));
    ([notch.0 - before.1, after.0 - notch.1], (notch.0 + notch.1) / 2.0)
}

/// Whatever each island has, the notch is halfway between them, and there is
/// room for the joints at both sides.
#[test]
fn the_notch_leaves_the_same_on_both_sides() {
    let orders = ["launcher,workspaces,overview,presets,tools,notch,tray,controls,battery,clock,power", "notch,launcher,clock,power", "launcher,clock,power,notch"];
    let mut off_center = 0.0_f32;
    for order in orders {
        settings(ColorStyle::Nosbar, &[("notch.order", order), ("notch.place", "even")]);
        for pos in SIDES {
            for scale in ui::fit::SCALES {
                for h in [720, 900, 1080, 1200, 1600] {
                    for (icons, busy, music, new) in [(0, false, false, ""), (1, false, true, "c"), (3, false, true, "ucvt"), (5, false, false, "vt"), (9, true, true, "u")] {
                        let mut app = app(pos, icons);
                        crowd(&mut app, new);
                        if busy {
                            app.st.topics.insert("recording", json!({"active": true, "elapsed": 3700}));
                            app.st.topics.insert("privacy", json!({"mic": ["Zoom"], "camera": true, "screen": true}));
                        }
                        if !music {
                            app.st.topics.remove("media");
                        }
                        tween::forget(pos.window());
                        let ([over, under], at) = ui::scale::viewing(ui::scale::Scale::output(scale), || gaps(&app, h));
                        let case = format!("{order} {pos:?} x{scale:.2} {h} tray {icons} busy {busy} music {music} [{new}]: {over} and {under}");
                        assert!((over - under).abs() <= 1.01 / scale, "{case}");
                        assert!(over.min(under) >= 2.0 * super::frame::JOINT, "{case}");
                        off_center = off_center.max((at - h as f32 / 2.0).abs());
                    }
                }
            }
        }
    }
    assert!(off_center > 20.0, "the islands were never of different lengths");
    done();
}

/// Icons that come and go take the notch with them, always halfway; what
/// changes at once (one more workspace) finds it where it was, and it gets
/// there little by little.
#[test]
fn the_notch_goes_to_its_place_without_a_jump() {
    use std::time::{Duration, Instant};
    settings(ColorStyle::Nosbar, &[("workspaces.count", "4"), ("notch.place", "even")]);
    let (h, t0) = (1200, Instant::now());
    let mut app = app(BarPos::Left, 1);
    let window = app.st.pos.window();
    tween::forget(window);
    let full = ui::transition::motion() == ui::transition::Motion::Full;
    let at = |app: &ShellApp, ms: u64| {
        ui::transition::set_now(Some(t0 + Duration::from_millis(ms)));
        gaps(app, h)
    };
    let (_, mut was) = at(&app, 0);
    app.st.topics.insert("tray", tray(5));
    let from = was;
    for ms in (1000..=1300).step_by(8) {
        let ([over, under], now) = at(&app, ms);
        assert!((over - under).abs() <= 2.0, "{ms}: {over} and {under} while the tray grows");
        assert!(now <= was && (was - now <= 8.0 || !full), "{ms}: from {was} to {now}");
        was = now;
    }
    assert!(was < from - 40.0, "{from} to {was}");
    assert!(!tween::moving(window));

    let ws: Vec<Value> = (1..=6).map(|n| json!({"id": n, "windows": 1, "apps": []})).collect();
    app.st.topics.insert("wm", json!({"workspaces": ws, "active": 2, "mode": "default"}));
    let (_, now) = at(&app, 2000);
    assert!(now == was || !full, "it jumped from {was} to {now}");
    let mut steps = 0;
    for ms in (2000..=2300).step_by(8) {
        let (_, now) = at(&app, ms);
        assert!(now >= was, "{ms}: from {was} to {now}");
        steps += usize::from(now > was);
        was = now;
    }
    assert!(steps > 5 || !full, "{steps}");
    let ([over, under], _) = at(&app, 2300);
    assert!((over - under).abs() <= 1.0, "{over} and {under}");
    assert!(!tween::moving(window));
    ui::transition::set_now(None);
    tween::forget(window);
    done();
}

/// The dashboard comes out of the notch wherever it is, and the bar is black
/// all along it.
#[test]
fn the_dashboard_follows_the_notch() {
    settings(ColorStyle::Nosbar, &[("bar.position", "left"), ("notch.place", "even")]);
    let screen = Screen { width: 1920, height: 1200 };
    let mut app = app(BarPos::Left, 0);
    app.st.open.insert(NOTCH);
    app.st.notch.page = Some(Page::Widgets);
    let mut seen = Vec::new();
    for icons in [0, 6] {
        app.st.topics.insert("tray", tray(icons));
        tween::forget(NOTCH);
        let (_, y, _, h) = item_box(&app.st, screen, "notch").unwrap();
        let el = super::frame::view(&app.st, screen);
        let shape = shape(&el).expect("the dashboard has a shape");
        assert_eq!((shape.home.y, shape.home.h, shape.home.w), (y, h, 0.0), "{icons}");
        assert!(shape.on_bar && shape.home.x == left_reserved(), "{icons}");
        let (_, from, _, long) = super::frame::panel(&app.st, screen);
        assert!(from >= super::union::CORNER && from + long <= 1200.0 - super::union::CORNER, "{icons}: {from} {long}");
        let [_, hang] = bar::standing("bar_left", || super::frame::hangs(&app.st, screen));
        assert_eq!(hang.unwrap(), super::frame::Hang { home: (y, y + h), takes: super::frame::Takes::Part((from, from + long)) });
        seen.push(y);
    }
    assert!(seen[0] > seen[1] + 40.0, "{seen:?}");
    tween::forget(NOTCH);
    done();
}
fn shape(el: &Element<Msg>) -> Option<&ui::shape::Shape> {
    match (&el.shape, &el.kind) {
        (Some(s), _) => Some(s),
        (_, Kind::Box { children, .. } | Kind::Overlay { children }) => children.iter().find_map(shape),
        _ => None,
    }
}

/// The pieces that come on their own: the updates, Claude's sessions, the VPN
/// and its target.
pub(super) fn crowd(app: &mut ShellApp, what: &str) {
    let t = &mut app.st.topics;
    if what.contains('u') {
        t.insert("updates", super::pop_updates::tests::sample(14));
    }
    if what.contains('c') {
        t.insert("claude", super::pop_claude::tests::sample());
    }
    if what.contains('v') {
        t.insert("tunnel", json!({"links": [{"name": "tun0", "address": "10.10.14.7"}], "target": if what.contains('t') { "10.10.11.5" } else { "" }}));
    }
}
const CROWDS: [&str; 7] = ["u", "c", "v", "vt", "uvt", "cvt", "ucvt"];
/// An order saved before any of those pieces was there.
const SAVED: [(&str, &str); 4] = [
    ("notch.place", "even"),
    ("notch.order", "launcher,workspaces,overview,presets,tools,notch,tray,controls,battery,clock,power"),
    ("notch.hidden", "overview"),
    ("bar.clock_format", "%I:%M %p"),
];

/// What is there every day keeps its place whatever comes: first goes what is
/// one key away, then what came, and none of it for nothing.
#[test]
fn what_comes_on_its_own_takes_no_place_from_what_is_always_there() {
    settings(ColorStyle::Nosbar, &SAVED);
    let every_day = ["launcher", "workspaces", "keyboard", "tray-pill", "controls", "battery", "clock", "power"];
    let (mut whole, mut cut) = (0, 0);
    for pos in [BarPos::Left, BarPos::Top] {
        let up = pos == BarPos::Left;
        for scale in [1.0].into_iter().chain(ui::fit::SCALES) {
            for long in if up { [900, 960, 1080, 1200, 1600] } else { [1366, 1536, 1600, 1920, 2560] } {
                for icons in [0, 3, 5] {
                    // The keys of what is in the bar with their lengths, and the room left.
                    let look = |new: &str| {
                        let mut app = app(pos, icons);
                        crowd(&mut app, new);
                        tween::forget(pos.window());
                        let screen = if up { Screen { width: 100, height: long } } else { Screen { width: long, height: 100 } };
                        let sides = || bar::sides(&app.st, screen);
                        let s = ui::scale::viewing(ui::scale::Scale::output(scale), || if up { bar::standing(pos.window(), sides) } else { sides() });
                        let name = |e: &Element<Msg>| e.key.as_deref().unwrap().trim_start_matches("side/").trim_start_matches("notch-pill-").to_owned();
                        let all: Vec<_> = s.left.iter().chain(&s.right).map(|(e, w)| (name(e), *w)).collect();
                        (all, s.notch)
                    };
                    let (alone, _) = look("");
                    for new in CROWDS {
                        let (all, notch) = look(new);
                        let case = format!("{pos:?} x{scale:.2} {long} tray {icons} [{new}]: {all:?}, of {alone:?}");
                        let long_of = |all: &[(String, f32)], name: &str| all.iter().find(|p| p.0 == name).map(|p| p.1);
                        for name in every_day {
                            assert_eq!(long_of(&all, name).is_some(), long_of(&alone, name).is_some(), "{name}, {case}");
                        }
                        assert_eq!(long_of(&all, "tray-pill"), long_of(&alone, "tray-pill"), "{case}");
                        // Where it was saved, and what came between the notch and the tray.
                        let order = ["launcher", "workspaces", "presets", "tools", "keyboard", "claude", "vpn", "updates", "tray-pill", "controls", "battery", "clock", "power"];
                        let at: Vec<_> = all.iter().map(|(n, _)| order.iter().position(|o| o == n).unwrap_or_else(|| panic!("{n}, {case}"))).collect();
                        assert!(at.is_sorted(), "{case}");
                        // Nothing is out that would fit.
                        if up {
                            let gone = ["presets", "tools"].iter().any(|n| long_of(&all, n).is_none());
                            assert!(!gone || notch - side::LEAST <= bar::PILL + bar::GAP + 1.0, "{notch}, {case}");
                        }
                        let came = new.chars().filter(|c| *c != 't').count();
                        let there = ["updates", "claude", "vpn"].iter().filter(|n| long_of(&all, n).is_some()).count();
                        if there == came { whole += 1 } else { cut += 1 }
                        // The laptop's: all of it is there.
                        if (long, scale) == (if up { 1200 } else { 1920 }, 4.0 / 3.0) && icons <= 3 {
                            assert_eq!(there, came, "{case}");
                        }
                    }
                }
            }
        }
    }
    assert!(whole > 100 && cut > 10, "{whole} and {cut}");
    done();
}

/// One that comes or goes finds the notch where it was, and it gets halfway
/// again little by little, also when others leave their place to it.
#[test]
fn the_notch_glides_when_a_piece_comes() {
    use std::time::{Duration, Instant};
    settings(ColorStyle::Nosbar, &SAVED);
    let t0 = Instant::now();
    let mut app = app(BarPos::Left, 3);
    let window = app.st.pos.window();
    tween::forget(window);
    let full = ui::transition::motion() == ui::transition::Motion::Full;
    let at = |app: &ShellApp, ms: u64| {
        ui::transition::set_now(Some(t0 + Duration::from_millis(ms)));
        gaps(app, 1200)
    };
    let (_, mut was) = at(&app, 0);
    let mut start = 1000;
    for new in ["c", "vt", "u", "-v", "-c", "-u"] {
        let from = was;
        match new {
            "-v" => drop(app.st.topics.remove("tunnel")),
            "-c" => drop(app.st.topics.remove("claude")),
            "-u" => drop(app.st.topics.remove("updates")),
            _ => crowd(&mut app, new),
        }
        for ms in (start..=start + 400).step_by(8) {
            let (_, now) = at(&app, ms);
            assert!((was - now).abs() <= 9.0 || !full, "[{new}] {ms}: from {was} to {now}");
            was = now;
        }
        let ([over, under], now) = at(&app, start + 400);
        assert!((over - under).abs() <= 1.0, "[{new}] {over} and {under}");
        assert!((now - from).abs() > 15.0, "[{new}] from {from} to {now}");
        assert!(!tween::moving(window), "[{new}]");
        start += 1000;
    }
    ui::transition::set_now(None);
    tween::forget(window);
    done();
}

/// The bar on a screen `long` along it, as it is now: how long each side is,
/// the two gaps, the middle of the notch, and where each piece is.
struct Look {
    sides: [f32; 2],
    gaps: [f32; 2],
    middle: f32,
    pieces: Vec<(String, f32, f32)>,
}
impl Look {
    fn of(app: &ShellApp, long: u32) -> Self {
        let up = app.st.pos != BarPos::Top;
        let (w, h) = if up { (left_dock(), long as f32) } else { (long as f32, super::ZONE) };
        let screen = Screen { width: w as u32, height: h as u32 };
        let mut el = if up { side::view(&app.st, app.st.pos.window(), screen) } else { bar::view(&app.st, screen) };
        assert!(name_islands(&mut el));
        let at = |key: &str| ui::locate(&el, w, h, key).map(|(x, y, w, h)| if up { (y, h) } else { (x, w) });
        let (before, after) = (at("before").unwrap(), at("after").unwrap());
        let notch = at(if up { "side/notch" } else { bar::CLOSED_KEY }).unwrap();
        let names = ["launcher", "workspaces", "presets", "tools", "keyboard", "claude", "vpn", "updates", "tray-pill", "controls", "battery", "clock", "power"];
        let key = |name: &str| if up { format!("side/{name}") } else { format!("notch-pill-{name}") };
        Self {
            sides: [before.1, after.1],
            gaps: [notch.0 - before.0 - before.1, after.0 - notch.0 - notch.1],
            middle: notch.0 + notch.1 / 2.0,
            pieces: names.iter().filter_map(|n| at(&key(n)).map(|(at, long)| ((*n).to_owned(), at, long))).collect(),
        }
    }
    fn even(&self, px: f32) -> bool {
        (self.sides[0] - self.sides[1]).abs() <= px && (self.gaps[0] - self.gaps[1]).abs() <= px
    }
    fn piece(&self, name: &str) -> Option<(f32, f32)> {
        self.pieces.iter().find(|p| p.0 == name).map(|p| (p.1, p.2))
    }
}
const ORDER: (&str, &str) = ("notch.order", "launcher,workspaces,presets,tools,notch,updates,tray,controls,battery,clock,power");
const TURNED: (&str, &str) = ("notch.order", "power,clock,battery,controls,tray,updates,notch,tools,presets,workspaces,launcher");
const BARS: [(BarPos, [u32; 4]); 3] = [(BarPos::Left, [900, 1080, 1200, 1600]), (BarPos::Right, [900, 1080, 1200, 1600]), (BarPos::Top, [1366, 1600, 1920, 2560])];

/// Both sides are as long as each other and the notch in the middle, whatever
/// is on each. Without room for that the gaps are the least there may be, and
/// still the same. And no fewer pieces are there than with the sides as they come.
#[test]
fn the_bar_is_the_same_on_both_sides_of_its_notch() {
    let (mut exact, mut short) = (0, 0);
    for order in [ORDER, TURNED] {
        for tuck in ["true", "false"] {
            for (pos, longs) in BARS {
                for scale in ui::fit::SCALES.into_iter().chain([1.0]) {
                    for long in longs {
                        for (icons, music, new) in [(0, false, ""), (3, false, "uc"), (3, true, "ucvt"), (5, true, "v"), (9, false, "u")] {
                            let look = |place: &str| {
                                settings(ColorStyle::Nosbar, &[order, ("notch.tuck", tuck), ("notch.place", place), ("bar.clock_format", "%I:%M %p")]);
                                let mut app = app(pos, icons);
                                crowd(&mut app, new);
                                if !music {
                                    app.st.topics.remove("media");
                                }
                                tween::forget(pos.window());
                                tween::forget(super::BAR);
                                ui::scale::viewing(ui::scale::Scale::output(scale), || Look::of(&app, long))
                            };
                            let now = look("sym");
                            let case = format!("{pos:?} {} tuck {tuck} x{scale:.2} {long} tray {icons} [{new}]: {:?} {:?}", order.1, now.sides, now.gaps);
                            let px = 1.01 / scale;
                            assert!((now.gaps[0] - now.gaps[1]).abs() <= px, "{case}");
                            assert!(now.gaps[0].min(now.gaps[1]) >= 2.0 * super::frame::JOINT, "{case}");
                            if now.even(px) {
                                assert!((now.middle - long as f32 / 2.0).abs() <= px, "{case}");
                                exact += 1;
                            } else {
                                // A pixel for each thing that rounds on its own.
                                assert!(now.gaps[0] <= 36.0 + 14.0 / scale, "{case}");
                                short += 1;
                            }
                            let had = look("even").pieces;
                            assert!(now.pieces.len() >= had.len(), "{:?} of {had:?}, {case}", now.pieces);
                        }
                    }
                }
            }
        }
    }
    assert!(exact > short && short > 0, "{exact} and {short}");
    done();
}

/// The laptop's bars at 4/3 with what they have every day: all even, on top
/// and on the side.
#[test]
fn the_bars_of_the_laptop_are_even() {
    settings(ColorStyle::Nosbar, &[ORDER, ("bar.clock_format", "%I:%M %p")]);
    for (pos, long) in [(BarPos::Left, 1200), (BarPos::Top, 1920)] {
        let mut app = app(pos, 3);
        app.st.topics.remove("media");
        crowd(&mut app, "uc");
        tween::forget(pos.window());
        tween::forget(super::BAR);
        let now = ui::scale::viewing(ui::scale::Scale::output(4.0 / 3.0), || Look::of(&app, long));
        assert!(now.even(0.76) && now.gaps[0] > 60.0, "{pos:?}: {:?} {:?}", now.sides, now.gaps);
    }
    done();
}

/// What the longer side keeps comes out with the pointer on it: towards the
/// notch, that stays where it is, as the other side does; and never what the
/// pointer is on goes away from under it. It goes back a while after.
#[test]
fn the_longer_side_opens_under_the_pointer() {
    use bar::Act as On;
    let act = |app: &mut ShellApp, a: On| bar::update(&mut app.st, a);
    let armed = |out: &[Msg], what: &str| out.iter().any(|m| matches!(m, Msg::Arm(id, _) if *id == what));
    let end = String::new;
    for (order, far) in [(ORDER, true), (TURNED, false)] {
        for (pos, long) in [(BarPos::Left, 1200), (BarPos::Top, 1920)] {
            settings(ColorStyle::Nosbar, &[order, ("bar.clock_format", "%I:%M %p")]);
            let mut app = app(pos, 3);
            app.st.topics.remove("media");
            if far {
                crowd(&mut app, "uv");
            } else {
                app.st.topics.remove("keyboard");
                crowd(&mut app, "u");
            }
            let look = |app: &ShellApp| {
                tween::forget(pos.window());
                tween::forget(super::BAR);
                Look::of(app, long)
            };
            let rest = look(&app);
            let wide = usize::from(far);
            // The end of a piece that is nearer the corner.
            let edge = |l: &Look, name: &str| l.piece(name).map(|(at, long)| if far { at + long } else { at }).unwrap();
            let mut was = look(&app);
            for name in ["updates", "tray", "battery", "clock"] {
                let key = if name == "tray" { "tray-pill" } else { name };
                act(&mut app, On::Side(far, end(), true));
                let out = act(&mut app, On::On(name, end()));
                if name == "updates" {
                    assert!(armed(&out, "notch/bar/widen"), "not when it only goes by");
                    assert_eq!(look(&app).sides, rest.sides);
                    assert!(bar::timer(&mut app.st, "notch/bar/widen").is_empty());
                }
                let now = look(&app);
                let case = format!("{pos:?} {} at {name}: {:?} after {:?}, {:?} {:?}", order.1, now.sides, was.sides, now.pieces, now.gaps);
                assert!(now.sides[wide] >= was.sides[wide], "{case}");
                assert_eq!((now.sides[1 - wide], now.middle), (rest.sides[1 - wide], rest.middle), "{case}");
                assert!((edge(&now, key) - edge(&was, key)).abs() < 0.01, "{name} went from under the pointer, {case}");
                assert!(now.gaps[wide] >= 2.0 * super::frame::JOINT, "{case}");
                was = now;
            }
            assert!(was.sides[wide] > rest.sides[wide] + 20.0, "{pos:?} {}: {:?} from {:?}", order.1, was.sides, rest.sides);

            // Not with a popup of it open, but once that is closed.
            app.st.notch.pop = Some(Pop::Clock);
            app.st.open.insert(POP);
            assert!(armed(&act(&mut app, On::Side(far, end(), false)), "notch/bar/fold"));
            bar::timer(&mut app.st, "notch/bar/fold");
            assert_eq!(look(&app).sides, was.sides);
            assert!(armed(&super::window_closed(&mut app.st, POP), "notch/bar/fold"));
            app.st.open.clear();
            // Nor if the pointer is back.
            act(&mut app, On::Side(far, end(), true));
            bar::timer(&mut app.st, "notch/bar/fold");
            assert_eq!(look(&app).sides, was.sides);
            assert!(armed(&act(&mut app, On::Side(far, end(), false)), "notch/bar/fold"));
            bar::timer(&mut app.st, "notch/bar/fold");
            assert_eq!(look(&app).sides, rest.sides);

            // The one that keeps nothing doesn't change, and without the
            // switch none does.
            act(&mut app, On::Side(!far, end(), true));
            act(&mut app, On::On("tools", end()));
            bar::timer(&mut app.st, "notch/bar/widen");
            assert_eq!(look(&app).sides, rest.sides);
            settings(ColorStyle::Nosbar, &[order, ("notch.tuck", "false"), ("bar.clock_format", "%I:%M %p")]);
            assert!(act(&mut app, On::On("clock", end())).is_empty());
            assert_eq!(look(&app).pieces.len(), rest.pieces.len());
        }
    }
    done();
}

/// However little room there is, the pointer takes nothing away: each piece is
/// at least as long as it was. And with some to spare, all that fits is out.
#[test]
fn opening_takes_nothing_away() {
    for (pos, long) in [(BarPos::Left, 1200), (BarPos::Left, 1080), (BarPos::Top, 2560), (BarPos::Top, 1920), (BarPos::Top, 1280)] {
        for crowded in CROWDS {
            for (icons, plays) in [(0, false), (3, false), (3, true), (6, true)] {
                settings(ColorStyle::Nosbar, &[ORDER, ("bar.clock_format", "%I:%M %p")]);
                let mut app = app(pos, icons);
                if !plays {
                    app.st.topics.remove("media");
                }
                crowd(&mut app, crowded);
                let look = |app: &ShellApp| {
                    tween::forget(pos.window());
                    tween::forget(super::BAR);
                    Look::of(app, long)
                };
                let rest = look(&app);
                bar::unfold(&mut app.st, true);
                let open = look(&app);
                let case = format!("{pos:?} {long} {crowded} {icons} {plays}: {:?} from {:?}, {:?}", open.sides, rest.sides, open.gaps);
                assert_eq!(open.pieces.len(), rest.pieces.len(), "{case}");
                for (name, _, was) in &rest.pieces {
                    assert!(open.piece(name).unwrap().1 >= was - 0.01, "{case}: {name} was {was}");
                }
                assert!(open.gaps[1] >= (2.0 * super::frame::JOINT).min(rest.gaps[1]) - 0.01, "{case}");
                if (pos, long, crowded, icons) == (BarPos::Top, 2560, "ucvt", 3) {
                    let more = |name| open.piece(name).unwrap().1 > rest.piece(name).unwrap().1;
                    assert!(["updates", "claude", "tray-pill", "battery", "clock"].into_iter().all(more), "{case}");
                }
            }
        }
    }
    done();
}

/// Pieces that come and go: both sides get longer or shorter together, the
/// gaps are one as wide as the other, and the notch stays in the middle.
#[test]
fn both_sides_change_together() {
    use std::time::{Duration, Instant};
    settings(ColorStyle::Nosbar, &[ORDER, ("notch.tuck", "false"), ("bar.clock_format", "%I:%M %p")]);
    for (pos, long) in [(BarPos::Left, 2000), (BarPos::Top, 2560)] {
        let t0 = Instant::now();
        let mut app = app(pos, 3);
        app.st.topics.remove("media");
        tween::forget(pos.window());
        tween::forget(super::BAR);
        let at = |app: &ShellApp, ms: u64| {
            ui::transition::set_now(Some(t0 + Duration::from_millis(ms)));
            Look::of(app, long)
        };
        let mut was = at(&app, 0);
        let mut start = 1000;
        for new in ["u", "c", "v", "tray", "-v", "-c", "-u"] {
            let from = was.sides;
            match new {
                "-v" => drop(app.st.topics.remove("tunnel")),
                "-c" => drop(app.st.topics.remove("claude")),
                "-u" => drop(app.st.topics.remove("updates")),
                "tray" => drop(app.st.topics.insert("tray", tray(5))),
                _ => crowd(&mut app, new),
            }
            for ms in (start..=start + 400).step_by(8) {
                let now = at(&app, ms);
                let case = format!("{pos:?} [{new}] {ms}: {:?} {:?} was {:?}", now.sides, now.gaps, was.sides);
                assert!(now.even(2.0) && (now.middle - long as f32 / 2.0).abs() <= 0.51, "{case}");
                assert!((now.sides[1] - was.sides[1]).abs() <= 16.0 || ui::transition::motion() != ui::transition::Motion::Full, "{case} after {:?}", was.sides);
                was = now;
            }
            assert!((was.sides[1] - from[1]).abs() > 15.0, "{pos:?} [{new}] {from:?} to {:?}", was.sides);
            assert!(!tween::moving(pos.window()) && !tween::moving(super::BAR), "{pos:?} [{new}]");
            start += 1000;
        }
        ui::transition::set_now(None);
    }
    tween::forget(super::BAR);
    done();
}

/// Nor while its pill gets longer: they are at the end there is.
#[test]
fn what_waits_shows_while_the_side_opens() {
    use std::time::{Duration, Instant};
    settings(ColorStyle::Nosbar, &[ORDER, ("bar.clock_format", "%I:%M %p")]);
    let t0 = Instant::now();
    let mut app = app(BarPos::Top, 3);
    app.st.topics.remove("media");
    crowd(&mut app, "uc");
    tween::forget(super::BAR);
    let waits = ui::texts(&super::pop_claude::pill(&app.st, 0.0).unwrap(), 200.0, 36.0).pop().unwrap().0;
    // How far the end of it is from the next pill, which is drawn over it.
    let clear = |app: &ShellApp, ms: u64| {
        ui::transition::set_now(Some(t0 + Duration::from_millis(ms)));
        let el = bar::view(&app.st, Screen { width: 1920, height: 36 });
        let at = |key| ui::locate(&el, 1920.0, super::ZONE, key).unwrap();
        let ((x, _, w, _), next) = (at("notch-pill-claude"), at("notch-pill-updates").0);
        let badge = ui::texts(&el, 1920.0, super::ZONE).into_iter().rfind(|(t, r)| *t == waits && r.0 >= x && r.0 < x + w).unwrap().1;
        (next - badge.0 - badge.2, w)
    };
    // And the hour, with the forecast before it, stays where it was.
    let hour = |app: &ShellApp| {
        let el = bar::view(&app.st, Screen { width: 1920, height: 36 });
        ui::texts(&el, 1920.0, super::ZONE).into_iter().rfind(|(t, _)| t.ends_with('M')).unwrap().1.0
    };
    let ((space, rest), at) = (clear(&app, 0), hour(&app));
    bar::unfold(&mut app.st, true);
    for ms in (1000..=1400).step_by(8) {
        let now = clear(&app, ms).0;
        assert!(now >= space - 1.0, "{ms}: {now} of {space}");
        assert!((hour(&app) - at).abs() <= 1.0, "{ms}: {} from {at}", hour(&app));
    }
    assert!(clear(&app, 1400).1 > rest + 5.0);
    ui::transition::set_now(None);
    tween::forget(super::BAR);
    done();
}

/// While a side opens and while it closes, nothing of it is over anything else
/// nor cut, and there is no hole where something was: what goes gets smaller or
/// paler as the rest comes nearer.
#[test]
fn what_is_kept_comes_and_goes_in_its_place() {
    use std::time::{Duration, Instant};
    for (pos, long, crowded) in [(BarPos::Top, 2560, "ucvt"), (BarPos::Top, 2560, "uv"), (BarPos::Top, 1920, "uc"), (BarPos::Left, 1600, "ucvt"), (BarPos::Left, 1200, "u")] {
        settings(ColorStyle::Nosbar, &[ORDER, ("bar.clock_format", "%I:%M %p")]);
        let t0 = Instant::now();
        let mut app = app(pos, 3);
        app.st.topics.remove("media");
        app.st.topics.get_mut("sys").unwrap()["battery"]["status"] = json!("Discharging");
        crowd(&mut app, crowded);
        tween::forget(pos.window());
        tween::forget(super::BAR);
        let up = pos != BarPos::Top;
        let (w, h) = if up { (left_dock(), long as f32) } else { (long as f32, super::ZONE) };
        type Mark = (String, [f32; 2], [f32; 2]);
        // What shows after the notch: from where to where along the bar and
        // across it.
        let look = |app: &ShellApp, ms: u64| {
            ui::transition::set_now(Some(t0 + Duration::from_millis(ms)));
            let screen = Screen { width: w as u32, height: h as u32 };
            let el = if up { side::view(&app.st, pos.window(), screen) } else { bar::view(&app.st, screen) };
            let mut all: Vec<Mark> = ui::marks(&el, w, h)
                .into_iter()
                .filter(|m| m.2 > 0.05)
                .map(|(t, (x, y, w, h), _)| if up { (t, [y, y + h], [x, x + w]) } else { (t, [x, x + w], [y, y + h]) })
                .filter(|m| m.1[0] > long as f32 * 0.6)
                .collect();
            all.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]));
            // The two halves of a signal.
            all.dedup_by(|b, a| a.1 == b.1 && a.2 == b.2);
            all
        };
        let hole = |all: &[Mark]| {
            let mut end = all[0].1[1];
            let gaps = all.iter().map(|m| {
                let gap = m.1[0] - end;
                end = end.max(m.1[1]);
                gap
            });
            gaps.fold(0.0, f32::max)
        };
        let over = |a: [f32; 2], b: [f32; 2]| a[1].min(b[1]) - a[0].max(b[0]) > 1.6;
        let rest = look(&app, 0);
        bar::unfold(&mut app.st, true);
        look(&app, 1000);
        let open = look(&app, 1400);
        assert!(open.len() > rest.len(), "{pos:?} {long} {crowded}");
        let most = hole(&rest).max(hole(&open)) + 16.0;
        for (from, opens) in [(2000, false), (3000, true)] {
            if opens { bar::unfold(&mut app.st, true) } else { drop(bar::timer(&mut app.st, "notch/bar/fold")) }
            let mut seen = Vec::new();
            for ms in (from..=from + 400).step_by(4) {
                let all = look(&app, ms);
                for (i, a) in all.iter().enumerate() {
                    let hit = all[i + 1..].iter().find(|b| over(a.1, b.1) && over(a.2, b.2));
                    assert!(hit.is_none(), "{pos:?} {long} {crowded} opens {opens} {ms}: {a:?} and {hit:?}");
                }
                assert!(hole(&all) <= most, "{pos:?} {long} {crowded} opens {opens} {ms}: {} of {most} in {all:?}", hole(&all));
                seen.push(all.len());
            }
            // Not from one frame to the next.
            assert!(seen.iter().filter(|n| **n != rest.len() && **n != open.len()).count() > 3, "{pos:?} {long} {crowded} {seen:?}");
            assert!(!tween::moving(pos.window()) && !tween::moving(super::BAR));
        }
        ui::transition::set_now(None);
        tween::forget(pos.window());
        tween::forget(super::BAR);
    }
    done();
}

/// Halfway, a pill is as long as its share of the way from its short form to
/// the whole one: it neither jumps at the ends nor goes under the next.
#[test]
fn a_pill_halfway_is_as_long_as_its_room() {
    use std::time::{Duration, Instant};
    for (pos, long, crowded) in [(BarPos::Top, 2560, "ucvt"), (BarPos::Top, 2560, "uv"), (BarPos::Left, 1600, "ucvt")] {
        settings(ColorStyle::Nosbar, &[ORDER, ("bar.clock_format", "%I:%M %p")]);
        let t0 = Instant::now();
        let mut app = app(pos, 3);
        app.st.topics.remove("media");
        crowd(&mut app, crowded);
        tween::forget(pos.window());
        tween::forget(super::BAR);
        let at = |app: &ShellApp, ms: u64| {
            ui::transition::set_now(Some(t0 + Duration::from_millis(ms)));
            Look::of(app, long)
        };
        let short = at(&app, 0);
        bar::unfold(&mut app.st, true);
        at(&app, 1000);
        let steps: Vec<Look> = (1008..=1400).step_by(8).map(|ms| at(&app, ms)).collect();
        let whole = steps.last().unwrap();
        for name in ["claude", "vpn", "updates", "tray-pill", "battery", "clock"] {
            let (Some((_, a)), Some((_, b))) = (short.piece(name), whole.piece(name)) else { continue };
            let share = |l: &Look| (l.piece("tray-pill").unwrap().1 - short.piece("tray-pill").unwrap().1) / (whole.piece("tray-pill").unwrap().1 - short.piece("tray-pill").unwrap().1);
            for l in &steps {
                let (now, due) = (l.piece(name).unwrap().1, a + (b - a) * share(l));
                assert!((now - due).abs() <= 3.0, "{pos:?} {crowded} {name}: {now} and not {due}, from {a} to {b}");
            }
        }
        ui::transition::set_now(None);
        tween::forget(pos.window());
        tween::forget(super::BAR);
    }
    done();
}

/// An open page takes the room of both: what still fits of each ends at the
/// same distance from it.
#[test]
fn both_sides_are_the_same_beside_a_page() {
    for (order, width) in [(ORDER, 1920), (TURNED, 1920), (ORDER, 1706)] {
        settings(ColorStyle::Nosbar, &[order, ("bar.clock_format", "%I:%M %p")]);
        let screen = Screen { width, height: 1200 };
        let mut app = app(BarPos::Top, 3);
        app.st.topics.remove("media");
        app.st.screen = screen;
        crowd(&mut app, "ucv");
        app.st.open.insert(NOTCH);
        app.st.notch.page = Some(Page::Widgets);
        tween::forget(super::BAR);
        tween::forget(NOTCH);
        let el = bar::view(&app.st, screen);
        // What is drawn of each: nothing of one that doesn't fit whole.
        let ends = |e: &Element<Msg>| match &e.kind {
            Kind::CenterBox { start, end, .. } => [start, end].map(|e| ui::width_of(e.as_ref().unwrap(), 8192.0, super::ZONE)),
            _ => panic!("not the bar"),
        };
        fn bar_of(e: &Element<Msg>) -> Option<&Element<Msg>> {
            match &e.kind {
                Kind::CenterBox { .. } => Some(e),
                Kind::Box { children, .. } | Kind::Overlay { children } => children.iter().find_map(bar_of),
                _ => None,
            }
        }
        let [left, right] = ends(bar_of(&el).unwrap());
        assert!(left > 100.0 && (left - right).abs() <= 0.76, "{} {width}: {left} and {right}", order.1);
    }
    done();
}

/// How many of Claude's wait is said whatever the bar keeps; and what keeps
/// its number still opens the same, with it in its tooltip.
#[test]
fn what_waits_is_never_kept() {
    settings(ColorStyle::Nosbar, &[ORDER]);
    let mut app = app(BarPos::Top, 0);
    crowd(&mut app, "uc");
    let texts = |e: &Element<Msg>| ui::texts(e, 200.0, 36.0).into_iter().map(|(t, _)| t).collect::<Vec<_>>();
    let (whole, short) = (super::pop_claude::pill(&app.st, 1.0).unwrap(), super::pop_claude::pill(&app.st, 0.0).unwrap());
    let waits = texts(&whole).last().cloned().unwrap();
    assert_eq!(texts(&short).last(), Some(&waits));
    assert_eq!(texts(&short).len() + 1, texts(&whole).len());
    assert!(short.on_click.is_some() && short.tooltip == whole.tooltip);
    done();
}

/// What comes out of the notch of the top bar does so where it is, whole on
/// the screen, also when the sides leave it away from the middle.
#[test]
fn what_hangs_from_the_top_notch_goes_with_it() {
    for (place, icons) in [("sym", 6), ("even", 0), ("even", 6), ("center", 6)] {
        settings(ColorStyle::Nosbar, &[("notch.place", place), ("bar.position", "top")]);
        for width in [1280, 1600, 1920, 2560] {
            let screen = Screen { width, height: 1200 };
            let mut app = app(BarPos::Top, icons);
            app.st.screen = screen;
            let sw = width as f32;
            tween::forget(super::BAR);
            tween::forget(NOTCH);
            let (x, _, w, _) = ui::locate(&bar::view(&app.st, screen), sw, super::ZONE, bar::CLOSED_KEY).unwrap();
            let middle = super::frame::middle(&app.st, screen);
            assert!((middle - x - w / 2.0).abs() <= 0.51, "{place} {width}: {middle} and {x} + {w} / 2");
            assert!(place == "even" || width == 1280 || (middle - sw / 2.0).abs() < 0.01, "{place} {width}: {middle}");
            app.st.open.insert(NOTCH);
            for p in Page::ALL {
                app.st.notch.page = Some(*p);
                tween::forget(NOTCH);
                let case = format!("{place} {width} {}", p.name());
                let el = super::frame::view(&app.st, screen);
                let home = shape(&el).unwrap().home;
                assert!((home.x - x).abs() <= 0.51 && (home.w - w).abs() <= 0.51, "{case}: out of {home:?}, the notch is at {x} {w}");
                let (from, wide) = super::frame::span(&app.st, screen, *p);
                assert!(from >= 0.0 && from + wide <= sw && from <= x && from + wide >= x + w, "{case}: {from} {wide} over {x} {w}");
            }
        }
    }
    done();
}

/// What the bars look like with nothing open, in a file (`NOSBAR_BARS`): to
/// compare two versions, byte for byte.
#[test]
#[ignore = "writes a file"]
fn bars_at_rest() {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut out = String::new();
    for (theme, name) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
        for (pos, longs) in BARS {
            for long in longs {
                for (icons, music, new) in [(0, false, ""), (3, true, "uc"), (9, true, "ucvt")] {
                    for scale in ui::fit::SCALES.into_iter().chain([1.0, 4.0 / 3.0, 2.0]) {
                        settings(ColorStyle::Nosbar, &[("bar.position", pos.as_str())]);
                        scoped(Some((theme, ColorStyle::Nosbar)));
                        let mut app = app(pos, icons);
                        crowd(&mut app, new);
                        if !music {
                            app.st.topics.remove("media");
                        }
                        tween::forget(pos.window());
                        tween::forget(super::BAR);
                        let (w, h) = if pos == BarPos::Top { (long, super::ZONE as u32 + 12) } else { (left_dock() as u32, long) };
                        let window = if pos == BarPos::Top { super::BAR } else { pos.window() };
                        let scaled = ui::scale::Scale::output(scale);
                        let el = ui::scale::viewing(scaled, || App::view(&app, window, Screen { width: w, height: h }));
                        let png = ui::render_pixmap_scaled(el, w, h, scaled).unwrap();
                        let mut hash = DefaultHasher::new();
                        png.data().hash(&mut hash);
                        out += &format!("{name} {pos:?} {long} {icons} {new} x{scale:.3} {}x{} {:016x}\n", png.width(), png.height(), hash.finish());
                    }
                }
            }
        }
    }
    std::fs::write(std::env::var("NOSBAR_BARS").expect("a file"), out).unwrap();
    done();
}
