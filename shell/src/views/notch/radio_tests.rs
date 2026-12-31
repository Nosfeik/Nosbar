//! The Wi-Fi and Bluetooth icons of the tray and their menus (the sound's:
//! sound_tests.rs).
//! `scripts/dev/cargo-prueba test --lib radio_shots -- --ignored --test-threads 1` writes
//! `target/visual/radios/`.

use serde_json::{json, Value};

use super::super::bar::item_box;
use super::super::{settings_p2 as p2, BarPos, Msg, ShellApp};
use super::widgets::nets::{self, List};
use super::{bar, bar_tray, frame, pop_tray, tray_own, Act, Pop, POP};
use crate::services::tray::Action;
use crate::settings::{self as cfg, Settings};
use crate::theme::{self, ColorStyle, Theme};
use crate::ui::{self, App, Effect, KeyPress, Kind, Screen};

pub(super) const SCREEN: Screen = Screen { width: 1400, height: 1000 };
const WIFI: &str = "nosbar/wifi";
const BLUETOOTH: &str = "nosbar/bluetooth";

pub(super) fn settings(set: &[(&str, &str)]) {
    let mut s = Settings::builtin();
    for (k, v) in [("notch.enabled", "on")].iter().chain(set) {
        s.set_cli(k, v).unwrap();
    }
    cfg::install(s);
}
pub(super) fn done() {
    theme::scoped(None);
    cfg::install(Settings::builtin());
}

fn networks() -> Value {
    let net = |ssid: &str, signal: i64, secure: bool, uuid: Option<&str>| {
        json!({"ssid": ssid, "signal": signal, "secure": secure, "active": uuid == Some("u1"), "saved": uuid.is_some(), "uuid": uuid, "auto": true})
    };
    json!({"available": true, "enabled": true, "connecting": false, "scanning": false, "busy": null, "error": null, "failed": null,
        "need_password": null, "networks": [
            net("Casa 5G", 89, true, Some("u1")), net("Oficina", 60, true, Some("u2")), net("Biblioteca", 44, false, None),
            net("Departamento 4", 38, true, None), net("Vecino con un nombre larguísimo que no cabe", 22, true, None)]})
}
pub(super) fn devices() -> Value {
    let dev = |address: &str, name: &str, icon: &str, paired: bool, connected: bool, battery: Option<i64>| {
        json!({"address": address, "name": name, "icon": icon, "paired": paired, "trusted": paired, "connected": connected, "battery": battery,
            "class": if paired { "paired" } else { "available" }, "unnamed": name.is_empty()})
    };
    json!({"available": true, "powered": true, "blocked": false, "discoverable": false, "alias": "laptop", "discovering": false, "busy": null,
        "doing": null, "error": null, "request": null, "devices": [
            dev("A1", "WH-1000XM6", "audio-headset", true, true, Some(70)), dev("A2", "MX Master 4", "input-mouse", true, false, None),
            dev("A3", "Teclado Keychron", "input-keyboard", false, false, None), dev("A4", "", "", false, false, None)]})
}

/// `n` programs in the tray, blueman's among them.
pub(super) fn app(n: usize) -> ShellApp {
    let mut a = ShellApp::new();
    a.bar_open = true;
    a.st.screen = SCREEN;
    a.on_topic("sys", &json!({"clock": {"hour": "10", "minutes": "47"}, "network": {"type": "wifi", "style": "high", "ssid": "Casa 5G"}}));
    a.on_topic("vpn", &json!({"busy": null, "error": null, "connections": []}));
    a.on_topic("tray", &programs(n));
    a.on_topic("wifi", &networks());
    a.on_topic("bluetooth", &devices());
    a
}
fn programs(n: usize) -> Value {
    let item = |i: usize| {
        let app = if i == 1 { "blueman".to_owned() } else { format!("app{i}") };
        json!({"id": app, "app": app, "service": format!(":1.{i}"), "path": "/", "title": app, "status": "Active", "icon": {}, "attention": false})
    };
    json!({"items": (0..n).map(item).collect::<Vec<_>>()})
}

pub(super) fn apps(items: Vec<&Value>) -> Vec<&str> {
    items.into_iter().map(|i| i["app"].as_str().unwrap()).collect()
}
pub(super) fn click(a: &mut ShellApp, key: &str) {
    a.update_msg(Msg::Tray(key.into(), Action::Activate));
}
pub(super) fn tip(a: &ShellApp, app: &str) -> String {
    let all = a.st.topic("tray")["items"].as_array().unwrap();
    all.iter().find(|i| i["app"] == app).unwrap()["tip"].as_str().unwrap().to_owned()
}

#[test]
fn they_are_after_the_programs_and_bluemans_is_not_there() {
    settings(&[]);
    let mut a = app(3);
    assert_eq!(apps(bar_tray::split(&a.st).0), ["app0", "app2", "wifi", "bluetooth"]);
    // The programs' own room is the same as without them.
    a.on_topic("tray", &programs(10));
    let (shown, rest) = bar_tray::split(&a.st);
    assert_eq!(apps(shown), ["app0", "app2", "app3", "app4", "app5", "app6", "wifi", "bluetooth"]);
    assert_eq!(apps(rest), ["app7", "app8", "app9"]);
    // Without an adapter there is nothing to stand in for blueman's.
    a.on_topic("tray", &programs(3));
    a.on_topic("bluetooth", &json!({"available": false}));
    let mut shown = apps(bar_tray::split(&a.st).0);
    shown.sort_unstable();
    assert_eq!(shown, ["app0", "app2", "blueman", "wifi"]);
    a.on_topic("bluetooth", &devices());
    assert_eq!(apps(bar_tray::split(&a.st).0), ["app0", "app2", "wifi", "bluetooth"]);
    // A blocked one is an adapter too, though it may have left the bus.
    a.on_topic("bluetooth", &json!({"available": false, "blocked": true}));
    assert_eq!(apps(bar_tray::split(&a.st).0), ["app0", "app2", "wifi", "bluetooth"]);
    done();
}

#[test]
fn they_are_there_with_no_program() {
    settings(&[]);
    let a = app(0);
    assert_eq!(apps(bar_tray::split(&a.st).0), ["wifi", "bluetooth"]);
    done();
}

fn find<'a>(e: &'a ui::Element<Msg>, key: &str) -> Option<&'a ui::Element<Msg>> {
    let inside = match &e.kind {
        Kind::Box { children, .. } | Kind::Overlay { children } => &children[..],
        Kind::Scroll { child, .. } => std::slice::from_ref(&**child),
        _ => &[],
    };
    if e.key.as_deref() == Some(key) { Some(e) } else { inside.iter().find_map(|c| find(c, key)) }
}
pub(super) fn tooltip(a: &ShellApp, key: &str) -> Option<String> {
    let pill = bar_tray::view(&a.st, SCREEN).unwrap();
    find(&pill, &bar::key(&format!("tray-{key}"))).unwrap().tooltip.clone()
}

#[test]
fn each_icon_opens_and_closes_its_menu() {
    settings(&[]);
    let mut a = app(3);
    for (key, pop, list) in [(WIFI, Pop::Wifi, List::Wifi), (BLUETOOTH, Pop::Bluetooth, List::Bluetooth)] {
        click(&mut a, key);
        assert_eq!(super::pop(&a.st), Some(pop));
        assert_eq!(nets::shown(&a.st), Some(list));
        assert_eq!(tray_own::hung(&a.st, pop), Some(format!("tray-{key}")));
        // Its tooltip would cover it.
        assert_eq!((tooltip(&a, key), tooltip(&a, ":1.0/")), (None, Some("app0".into())));
        // The middle button and the wheel do nothing.
        a.update_msg(Msg::Tray(key.into(), Action::Secondary));
        a.update_msg(Msg::Tray(key.into(), Action::Scroll(120)));
        assert_eq!(super::pop(&a.st), Some(pop));
        click(&mut a, key);
        assert!(super::pop(&a.st).is_none() && nets::shown(&a.st).is_none());
    }
    done();
}

#[test]
fn a_right_click_is_the_switch() {
    settings(&[]);
    let mut a = app(3);
    let flip = |a: &mut ShellApp, key: &str| {
        let msgs = super::update(&mut a.st, Act::PopTray(pop_tray::Act::Menu(key.into())));
        assert!(a.st.open.is_empty());
        msgs.into_iter().filter_map(|m| if let Msg::Run(w) = m { Some(w.join(" ")) } else { None }).collect::<Vec<_>>()
    };
    assert_eq!(flip(&mut a, WIFI), ["wifi off"]);
    assert_eq!(flip(&mut a, BLUETOOTH), ["bluetooth off"]);
    a.on_topic("bluetooth", &json!({"available": true, "powered": false}));
    a.on_topic("wifi", &json!({"available": true, "enabled": false}));
    assert_eq!(flip(&mut a, WIFI), ["wifi on"]);
    assert_eq!(flip(&mut a, BLUETOOTH), ["bluetooth on"]);
    // A computer with nothing but its cable.
    a.on_topic("sys", &json!({"network": {"type": "wired"}}));
    a.on_topic("wifi", &json!({"available": false}));
    assert_eq!(flip(&mut a, WIFI), Vec::<String>::new());
    done();
}

#[test]
fn behind_the_arrow_they_hang_from_it() {
    settings(&[("notch.tray_hidden", "wifi|bluetooth")]);
    let mut a = app(3);
    let (shown, rest) = bar_tray::split(&a.st);
    assert_eq!((apps(shown), apps(rest)), (vec!["app0", "app2"], vec!["wifi", "bluetooth"]));
    assert_eq!(tray_own::hung(&a.st, Pop::Bluetooth).as_deref(), Some("tray"));
    // From the menu of the arrow it changes to theirs.
    super::update(&mut a.st, Act::Pop(Pop::Tray));
    a.st.open.insert(POP);
    click(&mut a, BLUETOOTH);
    assert_eq!(super::pop(&a.st), Some(Pop::Bluetooth));
    assert!(a.st.open.contains(POP));
    done();
}

#[test]
fn they_say_what_is_going_on() {
    settings(&[("general.language", "en")]);
    let mut a = app(0);
    assert_eq!((tip(&a, "wifi"), tip(&a, "bluetooth")), ("Casa 5G".into(), "WH-1000XM6 · 70%".into()));
    a.on_topic("vpn", &json!({"connections": [{"name": "Work", "uuid": "v", "active": true}, {"name": "Lab", "uuid": "w", "active": false}]}));
    assert_eq!(tip(&a, "wifi"), "Casa 5G · Work");
    let mut w = networks();
    w["connecting"] = json!(true);
    a.on_topic("wifi", &w);
    assert_eq!(tip(&a, "wifi"), "Connecting · Work");
    a.on_topic("vpn", &json!({"connections": []}));
    a.on_topic("wifi", &json!({"available": true, "enabled": false}));
    a.on_topic("bluetooth", &json!({"available": true, "powered": false}));
    assert_eq!((tip(&a, "wifi"), tip(&a, "bluetooth")), ("Wi-Fi off".into(), "Bluetooth off".into()));
    a.on_topic("wifi", &networks());
    a.on_topic("sys", &json!({"network": {"type": "none"}}));
    assert_eq!(tip(&a, "wifi"), "No connection");
    a.on_topic("sys", &json!({"network": {"type": "wired"}}));
    assert_eq!(tip(&a, "wifi"), "Ethernet");
    done();
}

/// Without the notch there are no menus of theirs, and blueman's is back.
#[test]
fn aylurs_own_tray_is_the_programs() {
    settings(&[]);
    let mut a = app(3);
    cfg::install(Settings::builtin());
    tray_own::bar_changed(&mut a.st);
    let mut all: Vec<String> = super::super::tray::items(&a.st).into_iter().map(|i| i.app).collect();
    all.sort_unstable();
    assert_eq!(all, ["app0", "app2", "blueman"]);
}

/// The fan of the icon only asks for time while something connects.
#[test]
fn nothing_moves_at_rest() {
    settings(&[]);
    let mut a = app(3);
    let step = |a: &mut ShellApp| a.on_timer("notch/tray_own/step").iter().any(|e| matches!(e, Effect::Timer { id: "notch/tray_own/step", .. }));
    let mut b = devices();
    (b["busy"], b["doing"]) = (json!("A2"), json!("connect"));
    a.on_topic("bluetooth", &b);
    assert!(step(&mut a) && step(&mut a));
    a.on_topic("bluetooth", &devices());
    assert!(!step(&mut a));
    done();
}

/// In a side bar the menus come out of the same icons; the other styles have
/// one for the network and the arrow for the rest.
#[test]
fn a_side_bar_has_them_too() {
    for style in [ColorStyle::Nosbar, ColorStyle::Aylur, ColorStyle::Midnight, ColorStyle::Pildora] {
        theme::scoped(Some((Theme::Dark, style)));
        for pos in [BarPos::Left, BarPos::Right] {
            settings(&[("bar.style", style.as_str()), ("bar.position", pos.as_str())]);
            let mut a = app(3);
            a.st.pos = pos;
            tray_own::bar_changed(&mut a.st);
            a.on_topic("volume", &json!({"level": 40, "muted": false, "output": {"name": "X", "kind": "speaker"}, "mute": {"state": "off"}}));
            for (pop, own) in [(Pop::Wifi, "network"), (Pop::Bluetooth, "tray"), (Pop::Sound, "tray")] {
                let at = tray_own::hung(&a.st, pop).unwrap();
                if style != ColorStyle::Nosbar {
                    assert_eq!(at, own, "{style:?}");
                }
                assert!(item_box(&a.st, Screen { width: 1920, height: 1200 }, &at).is_some(), "{style:?} {pos:?}: no {at}");
            }
        }
    }
    done();
}

/// The one open row: another closes it, a second click too, and Escape goes
/// back one step at a time before it closes the menu.
#[test]
fn a_row_opens_asks_and_goes_back() {
    settings(&[]);
    let mut a = app(3);
    click(&mut a, WIFI);
    let size = |a: &ShellApp| nets::menu_size(&a.st, List::Wifi, SCREEN).1;
    let closed = size(&a);
    let act = |a: &mut ShellApp, x: nets::Act| super::update(&mut a.st, Act::Nets(x));
    assert!(matches!(act(&mut a, nets::Act::More("wifi-Oficina".into()))[..], [Msg::Motion(POP, _), Msg::IntoView(POP, _)]));
    let open = size(&a);
    assert!(open > closed + 60.0, "{open} {closed}");
    act(&mut a, nets::Act::Sure(true));
    assert_eq!(size(&a), open, "the question takes the room of its button");
    // The question, the row and, with nothing else to go back from, the menu.
    for (back, leaves) in [(open, false), (closed, false), (closed, true)] {
        let out = super::key(&mut a.st, POP, KeyPress::Escape);
        assert_eq!((size(&a), out.iter().any(|m| matches!(m, Msg::Close(POP)))), (back, leaves));
    }
    act(&mut a, nets::Act::More("wifi-Oficina".into()));
    act(&mut a, nets::Act::More("wifi-Casa 5G".into()));
    // Connected, it can be let go too.
    assert!(size(&a) > open);
    act(&mut a, nets::Act::More("wifi-Casa 5G".into()));
    assert_eq!(size(&a), closed);
    done();
}

/// A row and its arrow are one box while the row has a fill: in the one in use
/// and under the pointer. At rest the arrow is a button by itself, whole.
#[test]
fn the_arrow_is_a_part_of_a_row_that_has_a_box() {
    use super::pieces::size;
    settings(&[]);
    let mut a = app(3);
    click(&mut a, WIFI);
    // The corners between a row and its arrow, and the fill of the arrow.
    let between = |a: &ShellApp, id: &str| {
        let view = nets::menu(&a.st, List::Wifi);
        let of = |key: &str| find(&view, key).unwrap().style.clone();
        let (row, arrow) = (of(id), of(&format!("more-{id}")));
        (row.radius.tr, arrow.radius.tl, arrow.background == Some(super::kit::accent()))
    };
    assert_eq!(between(&a, "wifi-Casa 5G"), (size::SEAM_R, size::SEAM_R, true));
    assert_eq!(between(&a, "wifi-Oficina"), (size::BOX_R, size::CELL_R, false));
    let mut over = |id: &str, on: bool| {
        super::update(&mut a.st, Act::Nets(nets::Act::At(id.into(), on)));
        between(&a, "wifi-Oficina")
    };
    assert_eq!(over("wifi-Oficina", true), (size::SEAM_R, size::SEAM_R, false));
    // It leaves another one: this one still has it.
    assert_eq!(over("wifi-Casa 5G", false), (size::SEAM_R, size::SEAM_R, false));
    assert_eq!(over("wifi-Oficina", false), (size::BOX_R, size::CELL_R, false));
    // Open or not it is in the same place of the tree, or the pointer that
    // opened it would light up something else.
    let place = |a: &ShellApp| {
        let view = nets::menu(&a.st, List::Wifi);
        let mut path = ui::under(&view, (nets::WIDTH, 700.0), (nets::WIDTH - 20.0, size::MAIN + size::BETWEEN + size::LEAST / 2.0)).unwrap();
        while ui::element_at(&view, &path).and_then(|e| e.key.as_deref()) != Some("more-wifi-Casa 5G") {
            path.pop().expect("the arrow of the first row");
        }
        path
    };
    let shut = place(&a);
    super::update(&mut a.st, Act::Nets(nets::Act::More("wifi-Casa 5G".into())));
    assert_eq!(place(&a), shut);
    // The right button opens it from any of the two.
    let view = nets::menu(&a.st, List::Wifi);
    assert!(["wifi-Oficina", "more-wifi-Oficina"].iter().all(|k| find(&view, k).unwrap().on_right_click.is_some()));
    done();
}

/// What asks for something to be typed takes the keyboard, once.
#[test]
fn a_question_gets_the_keyboard() {
    settings(&[]);
    let mut a = app(3);
    let focus = |a: &mut ShellApp, topic: &str, v: &Value| {
        a.pending.clear();
        a.on_topic(topic, v);
        let f = a.pending.iter().find_map(|e| if let Effect::Focus { window, field, .. } = e { Some((window.clone(), field.clone())) } else { None });
        f
    };
    click(&mut a, WIFI);
    let mut w = networks();
    w["need_password"] = json!("Departamento 4");
    assert_eq!(focus(&mut a, "wifi", &w), Some((POP.into(), p2::PASSWORD.into())));
    assert_eq!(focus(&mut a, "wifi", &w), None);
    click(&mut a, BLUETOOTH);
    let mut b = devices();
    b["request"] = json!({"id": 7101, "kind": "pin", "name": "GPS", "address": "A9", "code": null});
    assert_eq!(focus(&mut a, "bluetooth", &b), Some((POP.into(), p2::BT_CODE.into())));
    done();
}

/// However many there are, a menu stays in the screen and its rows scroll.
#[test]
fn a_menu_has_its_most() {
    settings(&[]);
    let mut a = app(0);
    click(&mut a, WIFI);
    let mut w = networks();
    w["networks"] = (0..60).map(|n| json!({"ssid": format!("net {n}"), "signal": 60 - n, "secure": true})).collect();
    a.on_topic("wifi", &w);
    for height in [600, 768, 1600] {
        let (_, h) = nets::menu_size(&a.st, List::Wifi, Screen { width: 1366, height });
        assert!(h <= nets::TALL && h < height as f32 - 60.0, "{h} of {height}");
    }
    done();
}

/// The words of a row that turns on read at every moment of the way, over a pane of each side.
#[test]
fn a_row_that_turns_on_reads_all_the_way() {
    use super::pieces::{self as p, Is, Over};
    use crate::theme::{self, ColorStyle, Palette, Theme};
    theme::scoped_palette(Some(Palette::Glass));
    theme::set_notch_accent(theme::notch_palette("slate").unwrap());
    for (t, pane) in [(Theme::Dark, ui::Color::hex(0x0d1114)), (Theme::Light, ui::Color::hex(0xb8bdbe))] {
        theme::scoped(Some((t, ColorStyle::Nosbar)));
        for i in 0..=100 {
            let much = i as f32 / 100.0;
            let row = p::row(Over::Window, Is::On(much), 40.0, vec![p::row_name("Laboratorio")], Msg::Many(Vec::new()));
            let (ink, dye) = (row.style.color.unwrap(), row.style.background.filter(|c| c.a > 0).unwrap_or(pane));
            let reads = theme::contrast(ink, dye.mix(pane, much));
            assert!(reads >= 3.5, "{t:?}, {much}: {reads:.2}");
        }
    }
    theme::scoped(None);
    theme::scoped_palette(None);
}

/// A VPN that is on, as the row goes from a state to the next: its words are painted by
/// themselves there, and are the ones of the row at rest, with no glow around them.
#[test]
fn on_the_accent_a_word_that_moves_has_no_glow() {
    super::super::settings_glass::over_paper("ciudad", || {
        // One whose letters are dark: over the dark pane they would need the glow.
        crate::theme::set_notch_accent(crate::theme::notch_palette("slate").unwrap());
        let mut a = app(3);
        a.on_topic("vpn", &json!({"busy": null, "error": null, "connections": [{"name": "Laboratorio", "uuid": "a", "active": true}, {"name": "Trabajo", "uuid": "b", "active": false}]}));
        click(&mut a, WIFI);
        let mut w = ui::bench::Window::new((2560, 1600), 1.25);
        let ([whole, over], parts) = w.by_names(|| ui::tween::at_rest(|| App::view(&a, super::POP, SCREEN)));
        let words: Vec<_> = parts.iter().filter(|(name, _)| name.starts_with("vpn-") && name.ends_with("/name")).collect();
        assert_eq!(words.len(), 2, "{parts:?}");
        for (name, r) in words {
            let (x, y) = (r.x as usize - 6, r.y as usize - 4);
            let far = (y..r.bottom() as usize + 4).flat_map(|y| (x..x + 160).map(move |x| y * 2560 + x)).map(|i| {
                let (p, q) = (whole.pixels()[i], over.pixels()[i]);
                p.red().abs_diff(q.red()).max(p.green().abs_diff(q.green())).max(p.blue().abs_diff(q.blue()))
            });
            let far = far.max().unwrap();
            assert!(far <= 6, "{name}: {far} levels from the one at rest");
        }
    });
}

// ---------------------------------------------------------------- what they have to click

/// Every state of the menus of the networks, of the sound and of the
/// controls, with everything they can open.
pub(super) fn states(mut see: impl FnMut(&str, &ShellApp)) {
    use super::pop_controls::{Act as Controls, Detail, Side};
    let nets = |a: &mut ShellApp, x: nets::Act| drop(super::update(&mut a.st, Act::Nets(x)));
    let vpns = json!({"busy": null, "error": null, "connections": (0..4).map(|n| json!({"name": format!("vpn {n}"), "uuid": format!("v{n}"), "active": n == 0})).collect::<Vec<_>>()});

    let mut a = app(3);
    a.on_topic("vpn", &vpns);
    click(&mut a, WIFI);
    see("wifi", &a);
    nets(&mut a, nets::Act::At("wifi-Oficina".into(), true));
    see("wifi, the pointer on a row", &a);
    nets(&mut a, nets::Act::More("wifi-Casa 5G".into()));
    see("wifi, the one in use open", &a);
    nets(&mut a, nets::Act::More("wifi-Oficina".into()));
    nets(&mut a, nets::Act::Sure(true));
    see("wifi, forget?", &a);
    let mut w = networks();
    (w["need_password"], w["failed"], w["error"]) = (json!("Departamento 4"), json!("Oficina"), json!("Tardó"));
    a.on_topic("wifi", &w);
    see("wifi, the key", &a);
    w["busy"] = json!("Departamento 4");
    a.on_topic("wifi", &w);
    see("wifi, connecting", &a);
    a.on_topic("wifi", &json!({"available": true, "enabled": false}));
    see("wifi, off", &a);
    a.on_topic("sys", &json!({"network": {"type": "wired", "iface": "enp5s0"}}));
    a.on_topic("wifi", &json!({"available": false}));
    see("wifi, a cable", &a);

    let mut a = app(3);
    a.on_topic("audio_devices", &json!({"default_sink": "alsa", "sinks": [{"name": "alsa"}, {"name": "bluez_output.A1.1"}]}));
    click(&mut a, BLUETOOTH);
    see("bluetooth", &a);
    nets(&mut a, nets::Act::More("bt-A1".into()));
    see("bluetooth, one open", &a);
    let mut b = devices();
    for (kind, code) in [("confirm", json!("004821")), ("pin", Value::Null), ("show_passkey", json!("998877")), ("service", Value::Null)] {
        b["request"] = json!({"id": 1, "kind": kind, "name": "Teclado Keychron", "address": "A3", "code": code, "service": "Audio"});
        a.on_topic("bluetooth", &b);
        see(&format!("bluetooth, {kind}"), &a);
    }
    a.on_topic("bluetooth", &json!({"available": true, "powered": false}));
    see("bluetooth, off", &a);

    let mut a = super::sound_tests::sounds(3);
    let mut l = super::sound_tests::laptop();
    l["apps"] = super::sound_tests::playing(3);
    a.on_topic("audio_devices", &l);
    click(&mut a, "nosbar/sound");
    see("sound", &a);
    super::update(&mut a.st, Act::Mixer(super::mixer::Act::Route("app1".into())));
    see("sound, the outputs of an app", &a);
    super::update(&mut a.st, Act::Pop(Pop::Controls));
    a.st.open.insert(POP);
    a.on_topic("brightness", &json!({"level": 96}));
    super::pop_shots::laptop(&mut a);
    a.on_topic("audio_devices", &l);
    see("controls", &a);
    super::update(&mut a.st, Act::PopControls(Controls::Pick(Side::Output)));
    super::update(&mut a.st, Act::Mixer(super::mixer::Act::Route("app1".into())));
    see("controls, all that unfolds", &a);
    super::update(&mut a.st, Act::PopControls(Controls::Detail(Some(Detail::Display))));
    see("controls, the display", &a);
    let mut o = a.st.topic("outputs").clone();
    o["pending"] = json!({"seconds": 8, "failed": false});
    a.on_topic("outputs", &o);
    see("controls, keep it?", &a);
    super::update(&mut a.st, Act::PopControls(Controls::Detail(Some(Detail::Keyboard))));
    see("controls, the keyboard", &a);
}

/// Nothing to click is small in any of them, no name is cut at a scale that is
/// whole at 1x, and what they have fits in the height they ask for.
#[test]
fn everything_in_them_is_easy_to_click_at_any_scale() {
    use crate::ui::{fit, tween};
    use crate::views::focus::clicks;
    ui::transition::set_motion(ui::transition::Motion::Off);
    let mut found = Vec::new();
    for bar in ["top", "left"] {
        settings(&[("bar.position", bar), ("general.language", "es")]);
        states(|name, a| {
            let screen = Screen { width: 1920, height: 1200 };
            let size = (1920.0, 1200.0);
            let view = || tween::at_rest(|| App::view(a, POP, screen));
            for scale in [1.0].into_iter().chain(fit::SCALES).chain([1.6]) {
                found.extend(clicks::small(view, size, scale).into_iter().map(|t| format!("{bar} {scale:.2} {name}: small {t:?}")));
                found.extend(fit::worse(view, size, scale).into_iter().map(|w| format!("{bar} {scale:.2} {name}: {w}")));
            }
        });
    }
    done();
    assert!(found.is_empty(), "{} things:\n{}", found.len(), found.join("\n"));
}

/// The sizes of the design, in the px of the screen at 1.25.
#[test]
fn they_measure_what_was_drawn() {
    use crate::ui::{fit, tween};
    ui::transition::set_motion(ui::transition::Motion::Off);
    settings(&[("bar.position", "left"), ("general.language", "es")]);
    let mut seen = 0;
    states(|name, a| {
        let wanted: &[(&str, (f32, f32))] = match name {
            "wifi" => &[
                ("wifi-on", (257.0, 60.0)), ("wifi-scan", (60.0, 60.0)), ("wifi-Casa 5G", (333.0, 56.0)), ("more-wifi-Casa 5G", (56.0, 56.0)),
                ("wifi-Biblioteca", (393.0, 56.0)), ("wifi-Oficina", (333.0, 56.0)), ("more-wifi-Oficina", (56.0, 56.0)),
            ],
            "bluetooth" => &[("bluetooth-on", (257.0, 60.0)), ("bt-A1", (333.0, 56.0)), ("more-bt-A1", (56.0, 56.0)), ("bt-visible", (393.0, 60.0))],
            "sound" => &[("controls-Volume", (393.0, 60.0)), ("sound-Output-hdmi", (393.0, 56.0)), ("controls-Mic", (393.0, 60.0))],
            "controls" => &[
                ("controls-Volume", (357.0, 60.0)), ("controls-Output", (357.0, 56.0)), ("controls-Brightness", (357.0, 60.0)),
                ("controls-Display", (357.0, 56.0)), ("controls-Keyboard", (357.0, 56.0)),
            ],
            _ => return,
        };
        let screen = Screen { width: 2048, height: 1280 };
        for (key, size) in wanted {
            let at = fit::place(|| tween::at_rest(|| App::view(a, POP, screen)), (2048.0, 1280.0), 1.25, key);
            let at = at.unwrap_or_else(|| panic!("{name}: no {key}"));
            assert!((at.2 - size.0).abs() <= 1.0 && (at.3 - size.1).abs() <= 1.0, "{name} {key}: {at:?}, not {size:?}");
            seen += 1;
        }
    });
    done();
    assert_eq!(seen, 19);
}

// ---------------------------------------------------------------- pictures

pub(super) fn shot(app: &ShellApp, name: &str) {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/visual/radios");
    std::fs::create_dir_all(&out).unwrap();
    let light = theme::is_light();
    let wall = ui::Color::hex(if light { 0x9fc3b1 } else { 0x4a7a66 });
    ui::tween::forget("notch");
    let scale = ui::scale::Scale::new(1.6);
    let layers = ui::scale::viewing(scale, || {
        let mut layers = vec![ui::spacer().with(|s| s.background = Some(wall)), bar::view(&app.st, SCREEN)];
        if app.st.open.contains(POP) {
            layers.push(frame::popup(&app.st, SCREEN));
        }
        layers
    });
    let px = |v: u32| (v as f32 * 1.6) as u32;
    let pm = ui::render_pixmap_scaled(ui::overlay(layers), px(SCREEN.width), px(SCREEN.height), scale).unwrap();
    pm.save_png(out.join(format!("{name}-{}.png", if light { "claro" } else { "oscuro" }))).unwrap();
}

#[test]
#[ignore = "changes the global theme; writes target/visual/radios"]
fn radio_shots() {
    settings(&[("general.language", "es")]);
    for t in [Theme::Dark, Theme::Light] {
        theme::set(t);
        let mut a = app(3);
        let nets = |a: &mut ShellApp, x: nets::Act| drop(super::update(&mut a.st, Act::Nets(x)));
        click(&mut a, WIFI);
        shot(&a, "wifi");
        nets(&mut a, nets::Act::More("wifi-Oficina".into()));
        nets(&mut a, nets::Act::Sure(true));
        a.on_topic("vpn", &json!({"busy": null, "error": null, "connections": [
            {"name": "Laboratorio", "uuid": "v1", "active": true}, {"name": "Casa", "uuid": "v2", "active": false}]}));
        shot(&a, "wifi-olvidar");
        nets(&mut a, nets::Act::More("wifi-Casa 5G".into()));
        let mut w = networks();
        w["need_password"] = json!("Departamento 4");
        (w["failed"], w["error"]) = (json!("Oficina"), json!("Tardó demasiado"));
        a.on_topic("wifi", &w);
        shot(&a, "wifi-clave");
        for (name, w, net) in [
            ("apagado", json!({"available": true, "enabled": false}), json!({"type": "none"})),
            ("cable", json!({"available": false}), json!({"type": "wired", "iface": "enp5s0"})),
            ("sin-red", networks(), json!({"type": "none"})),
        ] {
            a.on_topic("wifi", &w);
            a.on_topic("sys", &json!({"network": net}));
            shot(&a, &format!("wifi-{name}"));
        }
        let mut a = app(3);
        click(&mut a, BLUETOOTH);
        shot(&a, "bt");
        a.on_topic("audio_devices", &json!({"default_sink": "alsa", "sinks": [{"name": "alsa"}, {"name": "bluez_output.A1.1"}]}));
        nets(&mut a, nets::Act::More("bt-A1".into()));
        let mut b = devices();
        (b["busy"], b["doing"], b["discoverable"]) = (json!("A3"), json!("pair"), json!(true));
        a.on_topic("bluetooth", &b);
        shot(&a, "bt-abierto");
        nets(&mut a, nets::Act::More("bt-A1".into()));
        b["error"] = json!({"address": "A2", "code": "page_timeout"});
        for (kind, code) in [("confirm", json!("004821")), ("pin", Value::Null), ("show_passkey", json!("998877")), ("service", Value::Null)] {
            b["request"] = json!({"id": 1, "kind": kind, "name": "Teclado Keychron", "address": "A3", "code": code, "service": "Audio"});
            a.on_topic("bluetooth", &b);
            shot(&a, &format!("bt-{kind}"));
        }
        for (name, b) in [
            ("apagado", json!({"available": true, "powered": false})),
            ("bloqueado", json!({"available": false, "blocked": true})),
            ("sin-nada", json!({"available": true, "powered": true, "devices": []})),
            ("sin-adaptador", json!({"available": false})),
        ] {
            a.on_topic("bluetooth", &b);
            shot(&a, &format!("bt-{name}"));
        }
    }
    theme::set(Theme::Dark);
    done();
}
