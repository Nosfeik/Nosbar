//! The sound's icon of the tray and its menu.
//! `scripts/dev/cargo-prueba test --lib sound_shots -- --ignored --test-threads 1` writes
//! `target/visual/radios/`.

use serde_json::{json, Value};

use super::super::bar::item_box;
use super::super::{BarPos, Msg, ShellApp};
use super::kit::{g, ic};
use super::pieces::{self as p, size};
use super::pop_controls::{self as controls, Side};
use super::radio_tests::{app, apps, click, devices, done, settings, shot, tip, tooltip, SCREEN};
use super::widgets::nets;
use super::{bar_tray, frame, mixer, outputs, pop_sound, pop_tray, tray_own, Act, Pop, POP};
use crate::services::tray::Action;
use crate::theme::{self, Theme};
use crate::ui::{self, tween, App, Element, KeyPress, Kind, PointerPhase, Screen};

const SOUND: &str = "nosbar/sound";

pub fn device(name: &str, description: &str, kind: &str) -> Value {
    json!({"name": name, "description": description, "kind": kind, "bluetooth": name.starts_with("bluez"), "volume": 62, "muted": false})
}
pub fn laptop() -> Value {
    json!({"available": true, "default_sink": "ryzen", "default_source": "mic", "apps": [], "players": {},
        "sinks": [device("ryzen", "Bocinas", "speaker"), device("bluez_output.A1.1", "WH-1000XM6", "headphones"), device("hdmi", "LG UltraGear", "hdmi")],
        "sources": [device("mic", "Micrófono interno", "speaker"), device("usb", "USB Microphone", "speaker")]})
}
fn volume(name: &str, kind: &str, bluetooth: bool) -> Value {
    json!({"level": 40, "icon": "x", "muted": false, "output": {"id": name, "name": name, "kind": kind, "bluetooth": bluetooth}, "mute": {"state": "off", "level": 62}})
}
/// The radios' app, with sound.
pub fn sounds(n: usize) -> ShellApp {
    let mut a = app(n);
    a.on_topic("volume", &volume("Bocinas", "speaker", false));
    a.on_topic("audio_devices", &laptop());
    a
}
/// The same with the laptop's speakers and microphone alone.
fn alone() -> ShellApp {
    let mut a = sounds(0);
    let mut one = laptop();
    one["sinks"].as_array_mut().unwrap().truncate(1);
    one["sources"].as_array_mut().unwrap().truncate(1);
    a.on_topic("audio_devices", &one);
    a.on_topic("bluetooth", &json!({"available": true, "powered": true, "devices": []}));
    a
}
/// Two paired headphones that are not connected, and what else may be there.
fn paired() -> Value {
    let dev = |address: &str, name: &str, icon: &str| json!({"address": address, "name": name, "icon": icon, "paired": true, "connected": false});
    json!({"available": true, "powered": true, "busy": null, "doing": null, "error": null, "devices": [
        dev("B1", "WH-1000XM6", "audio-headset"), dev("B2", "JBL Flip 7", "audio-card"), dev("B3", "MX Master 4", "input-mouse")]})
}
fn icon(a: &ShellApp) -> Option<Value> {
    a.st.topic("tray")["items"].as_array().unwrap().iter().find(|i| i["app"] == "sound").map(|i| i["icon"].clone())
}
fn runs(msgs: Vec<Msg>) -> Vec<String> {
    msgs.into_iter().filter_map(|m| if let Msg::Run(w) = m { Some(w.join(" ")) } else { None }).collect()
}
fn height(a: &ShellApp, screen: Screen) -> f32 {
    tween::forget(POP);
    Pop::Sound.size(&a.st, screen).1
}

fn all<'a>(e: &'a Element<Msg>, out: &mut Vec<&'a Element<Msg>>) {
    out.push(e);
    match &e.kind {
        Kind::Box { children, .. } | Kind::Overlay { children } => children.iter().for_each(|c| all(c, out)),
        Kind::Scroll { child, .. } => all(child, out),
        _ => {}
    }
}
pub fn says(e: &Element<Msg>, what: &str) -> bool {
    let mut inside = Vec::new();
    all(e, &mut inside);
    inside.iter().any(|e| matches!(&e.kind, Kind::Text { text, .. } if text == what))
}
fn there(e: &Element<Msg>, key: &str) -> bool {
    let mut inside = Vec::new();
    all(e, &mut inside);
    inside.iter().any(|e| e.key.as_deref() == Some(key))
}
/// The rows of a side, each with whether it is the one in use.
pub fn rows(a: &ShellApp, side: Side) -> Vec<(String, bool)> {
    tween::forget(POP);
    let view = pop_sound::view(&a.st, SCREEN);
    let (mut inside, start) = (Vec::new(), format!("sound-{side:?}-"));
    all(&view, &mut inside);
    let rows = inside.into_iter().filter_map(|e| Some((e.key.as_deref()?.strip_prefix(start.as_str())?.to_owned(), says(e, g::CHECK))));
    rows.collect()
}
fn row(a: &ShellApp, key: &str) -> Element<Msg> {
    fn take(e: Element<Msg>, key: &str) -> Option<Element<Msg>> {
        if e.key.as_deref() == Some(key) {
            return Some(e);
        }
        match e.kind {
            Kind::Box { children, .. } | Kind::Overlay { children } => children.into_iter().find_map(|c| take(c, key)),
            Kind::Scroll { child, .. } => take(*child, key),
            _ => None,
        }
    }
    take(pop_sound::view(&a.st, SCREEN), key).unwrap_or_else(|| panic!("no {key}"))
}
/// A click on a row, and what it runs.
fn choose(a: &mut ShellApp, key: &str) -> Vec<String> {
    match row(a, key).on_click.unwrap() {
        Msg::Notch(act) => runs(super::update(&mut a.st, act)),
        Msg::Many(m) if m.is_empty() => Vec::new(),
        m => panic!("{m:?}"),
    }
}
fn list(of: &[(&str, bool)]) -> Vec<(String, bool)> {
    of.iter().map(|(n, on)| ((*n).to_owned(), *on)).collect()
}

#[test]
fn the_icon_says_what_it_sounds_on() {
    settings(&[("general.language", "en")]);
    let mut a = app(2);
    // Nothing is known yet, or there is nothing.
    assert_eq!(icon(&a), None);
    a.on_topic("volume", &json!({"level": 0, "muted": false, "output": null, "mute": {"state": "off", "level": null}}));
    assert_eq!(icon(&a), None);
    for (kind, bluetooth, glyph) in [
        ("speaker", false, g::SPEAKER_HIFI),
        ("headphones", false, g::HEADPHONES),
        ("headphones", true, g::HEADPHONES),
        ("bluetooth", true, g::BLUETOOTH),
        ("hdmi", false, ic::SOUND_SCREEN),
    ] {
        a.on_topic("volume", &volume("X", kind, bluetooth));
        let i = icon(&a).unwrap();
        assert_eq!((&i["glyph"], &i["dim"]), (&json!(glyph), &json!(false)), "{kind}");
        // Its own glyph says it already.
        assert_eq!(i["mark"] != "", bluetooth && kind != "bluetooth", "{kind}");
        assert_eq!(tip(&a, "sound"), "X · 40%");
    }
    // The speakers of the laptop, as in the lists.
    a.on_topic("volume", &volume("Speakers", "speaker", false));
    assert_eq!(icon(&a).unwrap()["glyph"], ic::SOUND_LAPTOP);
    // The lists know the name of a monitor.
    a.st.topics.insert("audio_devices", laptop());
    a.on_topic("volume", &volume("hdmi", "hdmi", false));
    assert_eq!(tip(&a, "sound"), "LG UltraGear · 40%");
    let mut v = volume("X", "headphones", true);
    v["muted"] = json!(true);
    a.on_topic("volume", &v);
    assert_eq!(icon(&a), Some(json!({"glyph": g::SPEAKER_X, "fan": false, "dim": true, "mark": "", "own": "sound", "is": 1})));
    assert_eq!(tip(&a, "sound"), "Muted");
    // With a microphone alone there is still a menu.
    a.on_topic("volume", &json!({"level": 0, "muted": false, "output": null, "mute": {"state": "off", "level": 50}}));
    assert_eq!((tip(&a, "sound").as_str(), icon(&a).unwrap()["dim"] == true), ("Sound", true));
    done();
}

#[test]
fn the_speakers_of_the_laptop_are_not_the_ones_plugged_in() {
    let icon = |name: &str, kind: &str| super::outputs::icon(&device("x", name, kind));
    assert_eq!((icon("Bocinas", "speaker"), icon("Speakers", "speaker")), (ic::SOUND_LAPTOP, ic::SOUND_LAPTOP));
    assert_eq!((icon("Logitech Z407", "speaker"), icon("LG UltraGear", "hdmi")), (g::SPEAKER_HIFI, ic::SOUND_SCREEN));
}

#[test]
fn it_is_beside_the_radios_and_goes_where_they_go() {
    settings(&[]);
    let mut a = sounds(3);
    assert_eq!(apps(bar_tray::split(&a.st).0), ["app0", "app2", "wifi", "bluetooth", "sound"]);
    // It takes no room from the programs'.
    let ours = |a: &ShellApp| bar_tray::split(&a.st).0.iter().filter(|i| tray_own::is(i)).count();
    let without = bar_tray::split(&a.st).0.len() - ours(&a);
    assert_eq!((without, ours(&a)), (2, 3));
    let items: Vec<Value> = (0..10).map(|i| json!({"app": format!("p{i}"), "service": format!(":1.{i}"), "path": "/", "status": "Active", "icon": {}})).collect();
    a.on_topic("tray", &json!({ "items": items }));
    assert_eq!((bar_tray::split(&a.st).0.len(), ours(&a)), (9, 3));
    settings(&[("notch.tray_order", "sound|app2|wifi"), ("notch.tray_hidden", "bluetooth")]);
    let a = sounds(3);
    let (shown, rest) = bar_tray::split(&a.st);
    assert_eq!((apps(shown), apps(rest)), (vec!["sound", "app2", "app0", "wifi"], vec!["bluetooth"]));
    settings(&[("notch.tray_hidden", "sound")]);
    let mut a = sounds(3);
    assert_eq!(apps(bar_tray::split(&a.st).1), ["sound"]);
    // From behind the arrow its menu hangs from it.
    assert_eq!(tray_own::hung(&a.st, Pop::Sound).as_deref(), Some("tray"));
    super::update(&mut a.st, Act::Pop(Pop::Tray));
    a.st.open.insert(POP);
    click(&mut a, SOUND);
    assert_eq!(super::pop(&a.st), Some(Pop::Sound));
    done();
}

#[test]
fn a_click_is_its_menu_the_wheel_the_volume_and_the_right_button_mutes() {
    settings(&[]);
    let mut a = sounds(3);
    click(&mut a, SOUND);
    assert_eq!(super::pop(&a.st), Some(Pop::Sound));
    assert_eq!(tray_own::hung(&a.st, Pop::Sound), Some(format!("tray-{SOUND}")));
    assert_eq!(tooltip(&a, SOUND), None);
    // To another one of ours and back.
    click(&mut a, "nosbar/bluetooth");
    assert_eq!(super::pop(&a.st), Some(Pop::Bluetooth));
    click(&mut a, SOUND);
    assert_eq!(super::pop(&a.st), Some(Pop::Sound));
    click(&mut a, SOUND);
    assert!(super::pop(&a.st).is_none());
    let mut on = |x: Action| runs(tray_own::click(&mut a.st, SOUND, &x).unwrap());
    assert_eq!((on(Action::Scroll(120)), on(Action::Scroll(-120))), (vec!["volume up".into()], vec!["volume down".into()]));
    assert!(on(Action::Secondary).is_empty());
    assert_eq!(runs(super::update(&mut a.st, Act::PopTray(pop_tray::Act::Menu(SOUND.into())))), ["volume mute-toggle"]);
    assert!(a.st.open.is_empty());
    done();
}

#[test]
fn a_click_on_a_device_uses_it_at_once() {
    settings(&[]);
    let mut a = sounds(0);
    click(&mut a, SOUND);
    assert_eq!(rows(&a, Side::Output), list(&[("ryzen", true), ("bluez_output.A1.1", false), ("hdmi", false)]));
    assert_eq!(rows(&a, Side::Input), list(&[("mic", true), ("usb", false)]));
    for (key, side, ran) in [("sound-Output-hdmi", Side::Output, "sound output hdmi"), ("sound-Input-usb", Side::Input, "sound input usb")] {
        assert_eq!(choose(&mut a, key), [ran]);
        let now: Vec<_> = rows(&a, side).into_iter().filter(|r| r.1).map(|r| r.0).collect();
        assert_eq!(now, [key.rsplit('-').next().unwrap()], "the service has not said so yet");
        assert!(choose(&mut a, key).is_empty(), "again it does nothing");
    }
    done();
}

/// The box of the one in use slides, and it is not there twice at the end.
#[test]
fn the_mark_slides_to_the_next_one() {
    settings(&[]);
    let mut a = sounds(0);
    click(&mut a, SOUND);
    tween::forget(POP);
    let marks = |a: &ShellApp| {
        let view = pop_sound::view(&a.st, SCREEN);
        let mut inside = Vec::new();
        all(&view, &mut inside);
        inside.iter().filter(|e| e.style.background == Some(super::kit::accent())).count()
    };
    let before = marks(&a);
    choose(&mut a, "sound-Output-hdmi");
    assert_eq!(marks(&a), before);
    assert!(tween::moving(POP));
    tween::forget(POP);
    assert_eq!(marks(&a), before);
    done();
}

/// The levels are the ones of the controls: what is being set shows, and goes
/// out when the menu closes.
#[test]
fn its_levels_are_the_controls() {
    settings(&[]);
    let mut a = sounds(0);
    click(&mut a, SOUND);
    tween::forget(POP);
    let mut set = |phase: PointerPhase, v: f32| {
        let p = controls::hand(controls::Level::Volume.track(), phase, v);
        runs(super::update(&mut a.st, Act::PopControls(controls::Act::Slide(controls::Level::Volume, p))))
    };
    assert_eq!(set(PointerPhase::Down, 0.8), ["volume set 80"]);
    assert!(set(PointerPhase::Move, 0.7).is_empty());
    let level = |l| controls::percent(&a.st, l);
    assert_eq!((level(controls::Level::Volume), level(controls::Level::Mic)), (Some(70.0), Some(62.0)));
    assert_eq!(runs(Pop::Sound.closed(&mut a.st)), ["volume set 70"]);
    assert_eq!(controls::percent(&a.st, controls::Level::Volume), Some(40.0));
    done();
}

#[test]
fn it_grows_with_its_devices_and_stays_in_the_screen() {
    settings(&[]);
    let mut a = sounds(0);
    click(&mut a, SOUND);
    let first = height(&a, SCREEN);
    // The same lists again are no change.
    assert!(pop_sound::topic(&mut a.st, "audio_devices").is_empty());
    let mut more = laptop();
    more["sinks"].as_array_mut().unwrap().push(device("pods", "EarPods", "headphones"));
    a.st.topics.insert("audio_devices", more.clone());
    assert!(matches!(pop_sound::topic(&mut a.st, "audio_devices")[..], [Msg::Motion(POP, _)]));
    assert_eq!(height(&a, SCREEN), first + controls::step());
    // With many on both sides each has its half, and scrolls.
    let many = |n: usize| (0..n).map(|i| device(&format!("d{i}"), &format!("Device {i}"), "speaker")).collect::<Vec<_>>();
    for (outs, ins) in [(30, 30), (30, 1), (1, 30)] {
        (more["sinks"], more["sources"]) = (json!(many(outs)), json!(many(ins)));
        (more["default_sink"], more["default_source"]) = (json!("d0"), json!("d0"));
        a.on_topic("audio_devices", &more);
        for tall in [600, 768, 1600] {
            let screen = Screen { width: 1366, height: tall };
            let h = height(&a, screen);
            assert!(h <= nets::TALL && h < tall as f32 - 60.0, "{h} of {tall}");
            let view = pop_sound::view(&a.st, screen);
            let boxes = ui::boxes(&view, nets::WIDTH, h, &[&[2], &[4]]);
            let (out, input) = (boxes[0], boxes[1]);
            // Nothing goes past the end, and a single one is whole.
            assert!(input.1 + input.3 <= h + 0.5 && out.1 + out.3 < input.1, "{out:?} {input:?} {h}");
            assert!(input.3 >= nets::ROW && out.3 >= nets::ROW, "{outs} {ins}");
        }
    }
    done();
}

#[test]
fn with_one_of_each_or_with_none() {
    settings(&[("general.language", "en")]);
    let mut a = alone();
    click(&mut a, SOUND);
    assert_eq!((rows(&a, Side::Output), rows(&a, Side::Input)), (list(&[("ryzen", true)]), list(&[("mic", true)])));
    // The controls have it too, folded.
    let (choices, at) = outputs::all(&a.st);
    assert_eq!((choices.len(), at), (1, Some(0)));
    // No microphone: no level of it either.
    let both = height(&a, SCREEN);
    let mut one = a.st.topic("audio_devices").clone();
    (one["sources"], one["default_source"]) = (json!([]), json!(""));
    a.on_topic("audio_devices", &one);
    assert!(rows(&a, Side::Input).is_empty() && height(&a, SCREEN) == both - 2.0 * size::BETWEEN - size::MAIN - nets::ROW);
    // Nothing at all.
    one["sinks"] = json!([]);
    a.on_topic("audio_devices", &one);
    a.on_topic("volume", &json!({"level": 0, "muted": false, "output": null, "mute": {"state": "off", "level": null}}));
    assert!(says(&pop_sound::view(&a.st, SCREEN), "No devices"));
    // Before the first reading there is the level alone.
    a.on_topic("volume", &volume("X", "speaker", false));
    a.st.topics.remove("audio_devices");
    let view = pop_sound::view(&a.st, SCREEN);
    assert!(there(&view, "controls-Volume") && !says(&view, "No devices"));
    done();
}

#[test]
fn the_controls_show_the_only_output() {
    settings(&[]);
    let mut a = alone();
    super::update(&mut a.st, Act::Pop(Pop::Controls));
    a.st.open.insert(POP);
    let keys = |a: &ShellApp| {
        tween::forget(POP);
        let view = Pop::Controls.view(&a.st, SCREEN);
        let mut inside = Vec::new();
        all(&view, &mut inside);
        inside.iter().filter_map(|e| e.key.as_deref()).filter(|k| k.starts_with("controls-Output") || k.starts_with("controls-Input")).map(str::to_owned).collect::<Vec<_>>()
    };
    // A single microphone is still not there.
    assert_eq!(keys(&a), ["controls-Output"]);
    super::update(&mut a.st, Act::PopControls(controls::Act::Pick(Side::Output)));
    assert_eq!(keys(&a), ["controls-Output", "controls-Output-ryzen"]);
    a.on_topic("bluetooth", &paired());
    assert_eq!(keys(&a)[1..], ["controls-Output-ryzen", "controls-Output-bluetooth:B1", "controls-Output-bluetooth:B2"]);
    done();
}

/// Paired and not connected: there, pale, and a click connects it and sends
/// everything to it. While it connects its arrows turn, and if it can't it
/// says why and can be tried again.
#[test]
fn paired_headphones_are_connected_from_here() {
    settings(&[("general.language", "en")]);
    let mut a = alone();
    click(&mut a, SOUND);
    let (before, key) = (height(&a, SCREEN), "sound-Output-bluetooth:B1");
    a.on_topic("bluetooth", &paired());
    // The mouse makes no sound.
    assert_eq!(rows(&a, Side::Output), list(&[("ryzen", true), ("bluetooth:B1", false), ("bluetooth:B2", false)]));
    assert_eq!(height(&a, SCREEN), before + 2.0 * controls::step());
    let pale = |a: &ShellApp| {
        let e = row(a, key);
        let mut inside = Vec::new();
        all(&e, &mut inside);
        inside.iter().any(|e| e.style.color == Some(p::dim()))
    };
    assert!(pale(&a));
    assert_eq!(choose(&mut a, key), ["sound output bluetooth:B1"]);
    assert_eq!(rows(&a, Side::Output)[0], ("ryzen".into(), true), "it sounds where it did meanwhile");
    // On its way.
    let mut b = paired();
    (b["busy"], b["doing"]) = (json!("B1"), json!("connect"));
    a.on_topic("bluetooth", &b);
    assert!(outputs::coming(&a.st) && !pale(&a) && choose(&mut a, key).is_empty());
    assert!(tween::moving(POP), "its arrows turn in this window");
    // Connected, but the sound has not got there yet.
    b["devices"][0]["connected"] = json!(true);
    a.on_topic("bluetooth", &b);
    assert_eq!(rows(&a, Side::Output).len(), 3);
    // It could not be.
    (b["busy"], b["doing"], b["error"]) = (Value::Null, Value::Null, json!({"address": "B1", "code": "page_timeout"}));
    b["devices"][0]["connected"] = json!(false);
    a.on_topic("bluetooth", &b);
    assert!(!outputs::coming(&a.st) && says(&row(&a, key), "Not responding") && pale(&a));
    assert_eq!(choose(&mut a, key), ["sound output bluetooth:B1"]);
    b["error"] = Value::Null;
    a.on_topic("bluetooth", &b);
    assert!(!says(&row(&a, key), "Not responding"));
    // It could: it is one more output, and the one in use.
    b["devices"][0]["connected"] = json!(true);
    a.on_topic("bluetooth", &b);
    let mut now = a.st.topic("audio_devices").clone();
    now["sinks"].as_array_mut().unwrap().push(device("bluez_output.B1.1", "WH-1000XM6", "headphones"));
    now["default_sink"] = json!("bluez_output.B1.1");
    a.on_topic("audio_devices", &now);
    assert_eq!(rows(&a, Side::Output), list(&[("ryzen", false), ("bluez_output.B1.1", true), ("bluetooth:B2", false)]));
    // With the radio off there is nothing to connect.
    (b["powered"], b["devices"][0]["connected"]) = (json!(false), json!(false));
    a.on_topic("bluetooth", &b);
    assert_eq!(rows(&a, Side::Output).len(), 2);
    done();
}

#[test]
fn the_two_ports_of_a_card_can_be_chosen() {
    settings(&[]);
    let mut a = alone();
    let mut two = a.st.topic("audio_devices").clone();
    two["sinks"] = json!([device("ryzen#speaker", "Bocinas", "speaker"), device("ryzen#jack", "Audífonos", "headphones")]);
    two["default_sink"] = json!("ryzen#speaker");
    a.on_topic("audio_devices", &two);
    click(&mut a, SOUND);
    assert_eq!(rows(&a, Side::Output), list(&[("ryzen#speaker", true), ("ryzen#jack", false)]));
    assert_eq!(choose(&mut a, "sound-Output-ryzen#jack"), ["sound output ryzen#jack"]);
    assert_eq!(rows(&a, Side::Output), list(&[("ryzen#speaker", false), ("ryzen#jack", true)]));
    done();
}

/// The apps that play, with invented names.
pub fn playing(n: usize) -> Value {
    let one = |i: usize| {
        json!({"index": i, "app": format!("App {i}"), "id": format!("app{i}"), "name": format!("App {i}"), "file": "", "volume": 20 * (i % 6), "muted": i == 2,
            "playing": true, "fixed": false, "output": null, "sink": "ryzen"})
    };
    json!((0..n).map(one).collect::<Vec<_>>())
}

/// Under the devices, which stay as they were, and never past the screen.
#[test]
fn the_apps_that_play_are_under_the_devices() {
    settings(&[("general.language", "en")]);
    let mut a = sounds(0);
    click(&mut a, SOUND);
    let alone = height(&a, SCREEN);
    let with = |a: &mut ShellApp, n: usize| {
        let mut l = a.st.topic("audio_devices").clone();
        l["apps"] = playing(n);
        a.on_topic("audio_devices", &l);
    };
    with(&mut a, 1);
    assert_eq!(height(&a, SCREEN), alone + size::BETWEEN + 2.0 * size::BETWEEN + mixer::ROW - size::BETWEEN);
    let view = pop_sound::view(&a.st, SCREEN);
    assert!(says(&view, "App 0") && says(&view, "0%"));
    let boxes = |a: &ShellApp, screen: Screen| {
        let h = height(a, screen);
        let view = pop_sound::view(&a.st, screen);
        let inside = ui::boxes(&view, nets::WIDTH, h, &[&[2], &[4], &[5]]);
        (h, inside)
    };
    let before = boxes(&a, SCREEN).1;
    with(&mut a, 3);
    assert_eq!(boxes(&a, SCREEN).1[..2], before[..2], "the devices do not move");
    // With devices and apps to spare all of them have a part.
    let many = (0..30).map(|i| device(&format!("d{i}"), &format!("Device {i}"), "speaker")).collect::<Vec<_>>();
    let mut l = a.st.topic("audio_devices").clone();
    (l["sinks"], l["sources"], l["default_sink"], l["default_source"]) = (json!(many), json!(many), json!("d0"), json!("d0"));
    a.on_topic("audio_devices", &l);
    with(&mut a, 30);
    for tall in [600, 768, 1200, 1600] {
        let screen = Screen { width: 1366, height: tall };
        let (h, b) = boxes(&a, screen);
        assert!(h < tall as f32 - 60.0, "{h} of {tall}");
        let (input, apps) = (b[1], b[2]);
        assert!(input.1 + input.3 < apps.1 && apps.1 + apps.3 <= h + 0.5, "{b:?} {h}");
        assert!(b[0].3 >= nets::ROW && input.3 >= nets::ROW && apps.3 >= mixer::ROW, "{b:?}");
    }
    // Nothing plays, or it is turned off: it is not there.
    let mut a = sounds(0);
    click(&mut a, SOUND);
    assert_eq!(height(&a, SCREEN), alone);
    settings(&[("general.language", "en"), ("sound.menu_apps", "off")]);
    with(&mut a, 2);
    assert!(height(&a, SCREEN) == alone && !says(&pop_sound::view(&a.st, SCREEN), "App 0"));
    done();
}

/// A long name loses its middle, not the end that tells it apart, and its
/// tooltip has all of it.
#[test]
fn long_names_fit_and_can_be_told_apart() {
    settings(&[]);
    let mut a = sounds(0);
    click(&mut a, SOUND);
    let long = |n: u8| format!("Rembrandt Radeon High Definition Audio Controller Digital Stereo (HDMI {n})");
    let mut l = laptop();
    l["sinks"] = json!([device("h1", &long(1), "hdmi"), device("h2", &long(2), "hdmi"), device("pods", "EarPods", "headphones")]);
    a.on_topic("audio_devices", &l);
    assert_eq!((row(&a, "sound-Output-h2").tooltip, row(&a, "sound-Output-pods").tooltip), (Some(long(2)), None));
    let e = row(&a, "sound-Output-h1");
    let mut inside = Vec::new();
    all(&e, &mut inside);
    assert!(inside.iter().any(|e| matches!(&e.kind, Kind::Text { text, ellipsize: ui::Ellipsize::Middle, .. } if *text == long(1))));
    done();
}

/// Beside a side bar it comes out of its icon too.
#[test]
fn a_side_bar_has_it_too() {
    for (pos, side) in [(BarPos::Left, "left"), (BarPos::Right, "right")] {
        theme::scoped(Some((Theme::Dark, theme::ColorStyle::Nosbar)));
        settings(&[("bar.style", "ambxst"), ("bar.position", side)]);
        let mut a = sounds(2);
        a.st.pos = pos;
        tray_own::bar_changed(&mut a.st);
        click(&mut a, SOUND);
        let screen = Screen { width: 1920, height: 1200 };
        let at = tray_own::hung(&a.st, Pop::Sound).unwrap();
        assert_eq!(at, format!("tray-{SOUND}"));
        let (x, ..) = item_box(&a.st, screen, &at).unwrap();
        assert_eq!(x < 960.0, pos == BarPos::Left);
        assert!(says(&frame::popup(&a.st, screen), "WH-1000XM6"));
    }
    done();
}

#[test]
fn escape_closes_it() {
    settings(&[]);
    let mut a = sounds(0);
    click(&mut a, SOUND);
    assert!(matches!(super::key(&mut a.st, POP, KeyPress::Escape)[..], [Msg::Close(POP)]));
    done();
}

#[test]
#[ignore = "changes the global theme; writes target/visual/radios"]
fn sound_shots() {
    settings(&[("general.language", "es")]);
    for t in [Theme::Dark, Theme::Light] {
        theme::set(t);
        let mut a = sounds(3);
        a.on_topic("bluetooth", &devices());
        shot(&a, "sonido-barra");
        click(&mut a, SOUND);
        shot(&a, "sonido");
        a.on_topic("volume", &volume("WH-1000XM6", "headphones", true));
        let mut l = laptop();
        l["default_sink"] = json!("bluez_output.A1.1");
        a.on_topic("audio_devices", &l);
        shot(&a, "sonido-audifonos");
        let mut v = volume("WH-1000XM6", "headphones", true);
        (v["muted"], v["mute"]["state"]) = (json!(true), json!("on"));
        a.on_topic("volume", &v);
        shot(&a, "sonido-mudo");
        for n in [1, 3, 7] {
            l["apps"] = playing(n);
            a.on_topic("audio_devices", &l);
            shot(&a, &format!("sonido-apps-{n}"));
        }
        l["apps"] = json!([]);
        a.on_topic("volume", &volume("X", "hdmi", false));
        let long = |n: usize| device(&format!("h{n}"), &format!("Rembrandt Radeon High Definition Audio Controller Digital Stereo (HDMI {n})"), "hdmi");
        l["sinks"] = json!((1..=9).map(long).collect::<Vec<_>>());
        l["default_sink"] = json!("h2");
        a.on_topic("audio_devices", &l);
        shot(&a, "sonido-muchos");
        let mut a = alone();
        click(&mut a, SOUND);
        shot(&a, "sonido-uno");
        a.on_topic("bluetooth", &paired());
        shot(&a, "sonido-emparejados");
        let mut b = paired();
        (b["busy"], b["doing"], b["error"]) = (json!("B1"), json!("connect"), json!({"address": "B2", "code": "page_timeout"}));
        a.on_topic("bluetooth", &b);
        shot(&a, "sonido-conectando");
    }
    theme::set(Theme::Dark);
    done();
}
