//! Pictures of the page in its states, to look at while it is drawn:
//! `scripts/dev/cargo-prueba test notch::widgets::shots -- --ignored --test-threads 1` writes
//! `target/tablero/`.

use image::{Rgba, RgbaImage};
use serde_json::{json, Value};

use super::*;
use crate::services::media::clock;
use crate::theme::{self, Theme};
use crate::views::ShellApp;

pub const BUS: &str = "org.mpris.MediaPlayer2.spotifast";

/// A made-up cover: hills in the hue asked for.
pub fn cover(hue: [f32; 3]) -> RgbaImage {
    RgbaImage::from_fn(640, 640, |x, y| {
        let (u, v) = (x as f32 / 640.0, y as f32 / 640.0);
        let mut c = [0.95 - 0.5 * v, 0.55 - 0.2 * v, 0.35 + 0.4 * v];
        if (u - 0.62).hypot(v - 0.3) < 0.16 {
            c = [1.0, 0.93, 0.7];
        }
        for (i, base) in [0.52, 0.66, 0.8].into_iter().enumerate() {
            if v > base + 0.07 * (u * 7.0 + i as f32 * 2.1).sin() {
                let k = 0.62 - 0.2 * i as f32;
                c = hue.map(|h| h * k);
            }
        }
        Rgba([c[0], c[1], c[2], 1.0].map(|v| (v * 255.0) as u8))
    })
}

fn song() -> Value {
    json!({
        "busName": BUS, "name": "spotifast", "identity": "Spotifast", "title": "Luz de medianoche",
        "artist": "Los Ejemplos, Otra Banda", "cover": "/cover", "status": "Playing", "canNext": true, "canPrev": true,
        "canPlay": true, "shuffle": true, "loop": "None", "volume": 62.0, "volumeWritable": true, "length": 254.0,
        "canSeek": true, "canLike": true, "liked": true, "track": "/t/1", "appIcon": null,
    })
}

fn networks() -> Value {
    json!({"available": true, "enabled": true, "scanning": false, "busy": null, "error": null, "failed": null,
        "need_password": null, "networks": [
            {"ssid": "Casa 5G", "signal": 89, "secure": true, "active": true, "saved": true, "uuid": "u1"},
            {"ssid": "Oficina", "signal": 60, "secure": true, "active": false, "saved": true, "uuid": "u2"},
            {"ssid": "Biblioteca", "signal": 44, "secure": false, "active": false, "saved": false, "uuid": null},
            {"ssid": "Departamento 4", "signal": 38, "secure": true, "active": false, "saved": false, "uuid": null},
            {"ssid": "Vecino con un nombre larguísimo", "signal": 22, "secure": true, "active": false, "saved": false, "uuid": null},
            {"ssid": "Invitados-88", "signal": 12, "secure": true, "active": false, "saved": false, "uuid": null}]})
}

fn devices() -> Value {
    json!({"available": true, "powered": true, "discovering": false, "busy": null, "error": null, "request": null, "devices": [
        {"address": "A1", "name": "WH-1000XM4", "icon": "audio-headset", "paired": true, "connected": true, "battery": 74},
        {"address": "A2", "name": "MX Master 3", "icon": "input-mouse", "paired": true, "connected": false, "battery": null},
        {"address": "A3", "name": "Teclado K3", "icon": "input-keyboard", "paired": true, "connected": false, "battery": null},
        {"address": "A4", "name": "Phone 9", "icon": "phone", "paired": false, "connected": false, "battery": null}]})
}

pub fn app() -> ShellApp {
    let mut app = ShellApp::new();
    let st = &mut app.st;
    st.open.insert(NOTCH);
    st.notch.page = Some(super::super::Page::Widgets);
    let t = &mut st.topics;
    t.insert("wifi", networks());
    t.insert("bluetooth", devices());
    t.insert("nightlight", json!({"available": true, "active": false}));
    t.insert("caffeine", json!({"on": true}));
    t.insert("volume", json!({"level": 64, "muted": false, "mute": {"state": "on", "level": 38}}));
    t.insert("brightness", json!({"level": 72}));
    app
}

/// Notifications of four apps: one alone, two of the same, one with a picture
/// and one too long.
fn notes() -> Value {
    let n = |id: i64, app: &str, title: &str, text: &str, actions: &[&str]| {
        let actions: Vec<Value> = actions.iter().enumerate().map(|(i, a)| json!({"index": i, "label": a})).collect();
        json!({"id": id, "app_name": app, "summary": title, "body": text, "urgency": "normal", "actions": actions,
            "timestamp": chrono::Local::now().timestamp() - id * 1300})
    };
    let mut shot = n(4, "Capturas", "Captura copiada", "265 × 396 en Capturas", &["Editar"]);
    shot["image"] = json!("/usr/share/pixmaps/archlinux-logo.png");
    let long = "Quedamos a las ocho en la entrada del metro. ".repeat(5);
    // The oldest first, as the service has them.
    let list = [n(5, "Mensajes", "Un título de verdad larguísimo que no cabe en su renglón", &long, &["Marcar todo como leído ahora", "Silenciar"]), shot,
        n(3, "Ada", "Ada", "¿Jugamos al rato?", &[]), n(2, "Ada", "Ada", "Ya llegué", &["Responder", "Leído"]), n(1, "Correo", "Factura de diciembre", "Ya está lista", &["Abrir"])];
    json!({"count": list.len(), "dnd": {"enabled": false, "active": false, "reason": ""}, "popups": [], "notifications": list})
}

/// Three outputs, with the player sent to the second.
pub fn outputs() -> Value {
    let sink = |name: &str, text: &str, kind: &str| json!({"name": name, "description": text, "kind": kind, "volume": 60, "bluetooth": false});
    json!({"available": true, "default_sink": "ryzen", "apps": [], "players": {BUS: {"output": "pods", "sink": "pods"}},
        "sinks": [sink("ryzen", crate::settings::tr("Bocinas", "Speakers"), "speaker"), sink("pods", "EarPods", "headphones"), sink("lg", "LG UltraGear", "hdmi")]})
}

/// Everything the page can have at once, with a song.
pub fn full(detail: Option<Detail>) -> ShellApp {
    let mut a = app();
    play(&mut a, song(), None);
    a.st.topics.get_mut("media").unwrap()["players"].as_array_mut().unwrap().push(second());
    let t = &mut a.st.topics;
    t.insert("notifications", notes());
    t.insert("sys", json!({"network": {"type": "wired", "iface": "enp5s0"}}));
    t.insert("vpn", vpns());
    t.insert("audio_devices", outputs());
    a.st.notch.widgets.detail = detail;
    a
}

fn vpns() -> Value {
    json!({"busy": null, "error": null, "connections": [
        {"name": "Laboratorio", "uuid": "v1", "type": "vpn", "active": true},
        {"name": "Casa", "uuid": "v2", "type": "wireguard", "active": false}]})
}

/// Another player, paused.
fn second() -> Value {
    json!({"busName": "org.mpris.MediaPlayer2.brave.instance1", "name": "brave", "identity": "Brave",
        "title": "Conferencia de kernel en vivo", "artist": "", "status": "Paused"})
}

fn play(app: &mut ShellApp, song: Value, art: Option<RgbaImage>) {
    let st = &mut app.st;
    let entry = json!({"exact": 97.0, "at": clock(), "playing": false, "rate": 1.0, "length": 254.0});
    st.topics.insert("media_positions", json!({BUS: entry}));
    st.topics.insert("media", json!({"preferred": song, "players": [song], "playing": true}));
    st.notch.widgets.player = Default::default();
    if let Some(img) = art {
        player::test_art(st, img);
    }
}

/// The page in the box of the design at 1.25, in both places and themes: what
/// `sistema/shots/s-inicio-*.png` show without the tabs nor the bar.
fn save(app: &mut ShellApp, name: &str) {
    use crate::views::notch::pieces::{self as p, size};
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/tablero");
    std::fs::create_dir_all(&out).unwrap();
    let scale = ui::scale::Scale::new(1.25);
    for (theme, word) in [(Theme::Dark, "oscuro"), (Theme::Light, "claro")] {
        theme::set(theme);
        for (upright, place, (w, h)) in [(false, "", (1128, 436)), (true, "-lado", (600, 717))] {
            ui::tween::forget("notch");
            tests::designed(&mut app.st, upright, |st| {
                let page = ui::scale::viewing(scale, || {
                    let page = view(st, Screen { width: 1600, height: 1000 });
                    let tabs = ui::spacer().expand(false).with(|s| s.height = Some(size::MAIN));
                    let parts = if upright { vec![tabs, page.expand(true)] } else { vec![page.expand(true)] };
                    p::window(Some(if upright { Side::Left } else { Side::Top }), parts)
                });
                ui::render_to_png_scaled(page, w, h, scale, None, &out.join(format!("{name}-{word}{place}.png"))).unwrap();
            });
        }
    }
    theme::set(Theme::Dark);
}

#[test]
#[ignore = "changes the global theme; writes target/tablero"]
fn widgets_shots() {
    let mut a = app();
    save(&mut a, "sin-reproductor");
    a.st.topics.insert("media", json!({"preferred": {}, "players": [], "app": {"id": "x.desktop", "name": "Spotifast"}}));
    save(&mut a, "silencio");
    a.st.topics.insert("notifications", notes());
    a.st.topics.insert("audio_devices", outputs());
    let mut short = song();
    (short["title"], short["artist"]) = (json!("Faint"), json!("Linkin Park"));
    play(&mut a, short, Some(cover([0.25, 0.75, 0.55])));
    save(&mut a, "inicio");
    let face = |to: &str| {
        let mut s = crate::settings::Settings::builtin();
        s.set("notch.slider", crate::settings::Val::Str(to.into())).unwrap();
        crate::settings::install(s);
    };
    face("line");
    save(&mut a, "linea");
    face("fill");
    a.st.notch.widgets.player.hover = true;
    player::pointer(&mut a.st, Pointer { phase: ui::PointerPhase::Move, x: 9.0, y: 9.0, w: 398.0, h: 26.0, button: 0, mods: 0 });
    save(&mut a, "avance");
    for app in ["Ada", "Mensajes", "Correo"] {
        a.st.notch.note.list.unfold(app);
        save(&mut a, &format!("abierto-{app}"));
        a.st.notch.note.list.unfold(app);
    }
    let mut critical = notes();
    let last = critical["notifications"][4].as_object_mut().unwrap();
    last.insert("urgency".into(), json!("critical"));
    a.st.topics.insert("notifications", critical);
    a.st.topics.get_mut("notifications").unwrap()["dnd"] = json!({"enabled": true, "active": true, "reason": "manual"});
    let mut other = song();
    (other["liked"], other["volumeWritable"], other["shuffle"]) = (json!(false), json!(false), json!(false));
    other["title"] = json!("Una canción con un título que no cabe en su lugar");
    play(&mut a, other, Some(RgbaImage::from_pixel(300, 300, Rgba([245, 245, 240, 255]))));
    a.st.topics.get_mut("media").unwrap()["players"].as_array_mut().unwrap().push(second());
    save(&mut a, "critica");
    for (level, muted) in [(0, false), (50, true), (100, false)] {
        a.st.topics.insert("volume", json!({"level": level, "muted": muted, "mute": {"state": "off", "level": 100 - level}}));
        a.st.topics.insert("brightness", json!({"level": level}));
        save(&mut a, &format!("niveles-{level}"));
    }

    let mut a = full(Some(Detail::Output));
    save(&mut a, "salidas");
    a.st.notch.widgets.detail = Some(Detail::Players);
    save(&mut a, "reproductores");
    let mut s = crate::settings::Settings::builtin();
    s.set("display.night_light", crate::settings::Val::Str("schedule".into())).unwrap();
    crate::settings::install(s);
    a.st.notch.widgets.detail = Some(Detail::Night);
    save(&mut a, "noche");
    crate::settings::install(crate::settings::Settings::builtin());
    a.st.topics.get_mut("wifi").unwrap()["need_password"] = json!("Biblioteca");
    a.st.notch.widgets.detail = Some(Detail::Wifi);
    save(&mut a, "wifi-clave");
    a.st.topics.get_mut("wifi").unwrap()["need_password"] = Value::Null;
    save(&mut a, "red");
    nets::update(&mut a.st, nets::Act::More("wifi-Oficina".into()));
    save(&mut a, "red-olvidar");
    a.st.topics.get_mut("wifi").unwrap()["available"] = json!(false);
    save(&mut a, "solo-cable");
    a.st.notch.widgets.detail = Some(Detail::Bluetooth);
    save(&mut a, "bluetooth");
    a.st.topics.get_mut("bluetooth").unwrap()["request"] =
        json!({"id": 1, "kind": "confirm", "name": "Phone 9", "address": "A4", "code": "482913"});
    save(&mut a, "bluetooth-codigo");
    a.st.notch.widgets.detail = None;
    a.st.topics.insert("bluetooth", json!({"available": false}));
    a.st.topics.remove("brightness");
    save(&mut a, "sin-bt-ni-brillo");
}

/// Its states for `pages_glass`.
pub fn in_glass() -> Vec<(String, ShellApp)> {
    let covered = |level: i64, muted: bool| {
        let mut a = full(None);
        play(&mut a, song(), Some(cover([0.25, 0.75, 0.55])));
        a.st.topics.insert("volume", json!({"level": level, "muted": muted, "mute": {"state": "on", "level": 38}}));
        a
    };
    let mut out = vec![("dash-full".to_owned(), full(None)), ("dash-cover".into(), covered(64, false)), ("dash-cover-over100".into(), covered(130, false)), ("dash-cover-muted".into(), covered(40, true))];
    let mut a = app();
    a.st.topics.insert("media", json!({"preferred": {}, "players": [], "app": {"id": "x.desktop", "name": "Spotifast"}}));
    out.push(("dash-none".into(), a));
    let mut a = full(None);
    a.st.notch.note.list.unfold("Ada");
    out.push(("dash-group".into(), a));
    let mut a = full(None);
    let mut critical = notes();
    critical["notifications"][4]["urgency"] = json!("critical");
    critical["dnd"] = json!({"enabled": true, "active": true, "reason": "manual"});
    a.st.topics.insert("notifications", critical);
    out.push(("dash-critical".into(), a));
    let mut a = full(None);
    a.st.topics.insert("bluetooth", json!({"available": false}));
    a.st.topics.get_mut("wifi").unwrap()["available"] = json!(false);
    a.st.topics.remove("brightness");
    out.push(("dash-less".into(), a));
    for (d, name) in [(Detail::Wifi, "wifi"), (Detail::Bluetooth, "bluetooth"), (Detail::Night, "night"), (Detail::Output, "output"), (Detail::Players, "players")] {
        out.push((format!("dash-{name}"), full(Some(d))));
    }
    let mut a = full(Some(Detail::Wifi));
    a.st.topics.get_mut("wifi").unwrap()["need_password"] = json!("Biblioteca");
    a.st.topics.get_mut("wifi").unwrap()["error"] = json!("Wrong password");
    out.push(("dash-wifi-password".into(), a));
    let mut a = full(Some(Detail::Wifi));
    nets::update(&mut a.st, nets::Act::More("wifi-Oficina".into()));
    out.push(("dash-wifi-forget".into(), a));
    let mut a = full(Some(Detail::Bluetooth));
    a.st.topics.get_mut("bluetooth").unwrap()["request"] = json!({"id": 1, "kind": "confirm", "name": "Phone 9", "address": "A4", "code": "482913"});
    out.push(("dash-bluetooth-code".into(), a));
    out
}
