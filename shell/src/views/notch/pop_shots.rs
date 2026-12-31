//! PNGs of the tray, the clock and the presets, dark and light. Changes the
//! global theme: run alone,
//! `scripts/dev/cargo-prueba test --profile prueba --lib pop_shots -- --ignored --test-threads 1`
//! (writes `target/visual/pops/`).

use super::super::ShellApp;
use super::{bar, frame, Pop, POP};
use crate::theme::{self, Theme};
use crate::ui::{self, Screen};
use chrono::Local;
use serde_json::{json, Value};

const SCREEN: Screen = Screen { width: 1400, height: 1000 };

fn icon(name: &str) -> Value {
    let dir = "/usr/share/icons/hicolor";
    let file = ["64x64", "48x48", "128x128", "256x256"].iter().map(|s| format!("{dir}/{s}/apps/{name}.png")).find(|p| std::path::Path::new(p).exists());
    json!({"dark": file, "light": file})
}
fn item(id: &str, picture: &str) -> Value {
    json!({"id": id, "app": id, "service": format!(":1.{id}"), "path": "/x", "title": id, "status": "Active",
        "icon": icon(picture), "attention": id == "Vesktop"})
}
fn entry(id: i64, label: &str, more: Value) -> Value {
    let mut v = json!({"id": id, "label": label, "enabled": true, "visible": true, "separator": false, "toggle": "",
        "checked": false, "submenu": false, "shortcut": "", "alert": false, "dark": null, "light": null, "children": []});
    v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    v
}
fn menu(key: &str) -> Value {
    let root = [
        entry(1, "Open Vesktop", json!({})),
        entry(2, "", json!({"separator": true})),
        entry(3, "_Mute", json!({"toggle": "checkmark", "checked": true, "shortcut": "Ctrl+Shift+M"})),
        entry(4, "Deafen", json!({"toggle": "checkmark"})),
        entry(5, "Status", json!({"submenu": true, "children": [
            entry(51, "Online", json!({"toggle": "radio", "checked": true})),
            entry(52, "Idle", json!({"toggle": "radio"})),
            entry(53, "Do not disturb", json!({"toggle": "radio"}))]})),
        entry(6, "Check for updates", json!({"enabled": false})),
        entry(7, "", json!({"separator": true})),
        entry(8, "Quit", json!({"shortcut": "Ctrl+Q"})),
    ];
    json!({"key": key, "title": "Vesktop", "seq": 1, "root": {"id": 0, "children": root}})
}

pub fn sample(app: &mut ShellApp) {
    let now = chrono::Utc::now().timestamp();
    let day0 = now - now.rem_euclid(86_400) + 6 * 3600;
    let day0 = if day0 > now { day0 - 86_400 } else { day0 };
    let codes = [3, 61, 2, 0, 0, 95, 80, 45];
    let hours: Vec<Value> = (0..36)
        .map(|i| json!({"at": now - now % 3600 + i * 3600, "temp": 21 - (i % 12), "code": codes[i as usize / 2 % 8], "is_day": (i / 6) % 2 == 0, "rain": 10}))
        .collect();
    let days: Vec<Value> = (0..7)
        .map(|i| json!({"at": day0 + i * 86_400, "code": codes[i as usize], "max": 24 - i % 4, "min": 8 + i % 3, "rain": i * 14,
            "sunrise": day0 + i * 86_400 + 7 * 3600, "sunset": day0 + i * 86_400 + 18 * 3600}))
        .collect();
    let local = |h: i64| Local::now().date_naive().and_hms_opt(h as u32, 0, 0).unwrap().and_local_timezone(Local).unwrap().timestamp();
    let t = &mut app.st.topics;
    t.insert("weather", json!({"city": "Ciudad de México", "temp": 21, "feels_like": 19, "code": 2, "is_day": true,
        "description": "Parcialmente nublado", "offset": -21600, "hours": hours, "days": days}));
    t.insert("timer", json!({"running": true, "mode": "focus", "fresh": false, "left": 1092, "total": 1500}));
    t.insert("agenda", json!([{"title": "Daily with the design team", "from": local(9), "to": local(10)},
        {"title": "Review: monthly plan", "from": local(16), "to": local(18)},
        {"title": "Report", "from": local(9) + 3 * 86_400, "to": local(10) + 3 * 86_400}]));
    t.insert("tray", json!({"items": [item("easyeffects", "com.github.wwmm.easyeffects"), item("Telegram", "org.telegram.desktop"),
        item("Vesktop", "vesktop"), item("steam", "steam"), item("blueman", "blueman")]}));
    t.insert("sys", json!({"clock": {"hour": "10", "minutes": "47"}, "battery": {"percent": 80}}));
    t.insert("tray_tree", menu(":1.Vesktop/x"));
    let book = crate::services::presets::Book { presets: crate::services::presets::factory(), active: Some("night".into()), ..Default::default() };
    t.insert("presets", serde_json::to_value(book).unwrap());
}

fn shot(app: &ShellApp, name: &str) {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/visual/pops");
    std::fs::create_dir_all(&out).unwrap();
    let light = theme::is_light();
    let wall = ui::Color::hex(if light { 0x9fc3b1 } else { 0x4a7a66 });
    let mut layers = vec![ui::spacer().with(|s| s.background = Some(wall)), bar::view(&app.st, SCREEN)];
    if app.st.open.contains(POP) {
        layers.push(frame::popup(&app.st, SCREEN));
    }
    let scale = ui::scale::Scale::new(2.0);
    let pm = ui::render_pixmap_scaled(ui::overlay(layers), SCREEN.width * 2, SCREEN.height * 2, scale).unwrap();
    pm.save_png(out.join(format!("{name}-{}.png", if light { "claro" } else { "oscuro" }))).unwrap();
}

#[test]
#[ignore = "changes the global theme; writes target/visual/pops"]
fn pop_shots() {
    let mut s = crate::settings::Settings::builtin();
    s.set_cli("general.language", "en").unwrap();
    s.set_cli("notch.enabled", "on").unwrap();
    s.set_cli("bar.clock_format", "%I:%M %p").unwrap();
    s.set_cli("notch.tray_hidden", "steam|blueman").unwrap();
    crate::settings::install(s);
    for t in [Theme::Dark, Theme::Light] {
        theme::set(t);
        let mut app = ShellApp::new();
        app.st.screen = SCREEN;
        sample(&mut app);
        let book: Vec<_> = super::topic(&mut app.st, "presets");
        drop(book);
        app.st.open.insert(POP);
        for (pop, name) in [(Pop::Clock, "reloj"), (Pop::Presets, "presets"), (Pop::Tray, "bandeja")] {
            app.st.open.remove(POP);
            app.st.notch.pop = Some(pop);
            super::update(&mut app.st, super::Act::Pop(pop));
            app.st.open.insert(POP);
            shot(&app, name);
        }
        super::update(&mut app.st, super::Act::PopTray(super::pop_tray::Act::Edit));
        shot(&app, "bandeja-lista");
        app.st.open.remove(POP);
        super::update(&mut app.st, super::Act::PopTray(super::pop_tray::Act::Menu(":1.Vesktop/x".into())));
        super::topic(&mut app.st, "tray_tree");
        app.st.open.insert(POP);
        shot(&app, "bandeja-menu");
        super::key(&mut app.st, POP, ui::KeyPress::Down);
        super::key(&mut app.st, POP, ui::KeyPress::Down);
        super::update(&mut app.st, super::Act::PopTray(super::pop_tray::Act::Enter(5)));
        super::key(&mut app.st, POP, ui::KeyPress::Down);
        shot(&app, "bandeja-submenu");
        app.st.open.remove(POP);
        super::update(&mut app.st, super::Act::Pop(Pop::Presets));
        super::update(&mut app.st, super::Act::PopPresets(super::pop_presets::Act::Edit("focus".into())));
        app.st.open.insert(POP);
        shot(&app, "presets-editar");
    }
    theme::set(Theme::Dark);
}

/// A laptop with a second monitor, for the battery and the controls.
pub fn laptop(app: &mut ShellApp) {
    let t = &mut app.st.topics;
    t.insert("sys", json!({"clock": {"hour": "10", "minutes": "47"},
        "battery": {"percent": 78, "status": "Discharging", "seconds_remaining": 15_900, "watts": 14.2, "health": 97, "on_ac": false}}));
    t.insert("rog", super::rog::sample(true));
    t.insert("volume", json!({"level": 62, "muted": false}));
    t.insert("brightness", json!({"level": 70}));
    t.insert("nightlight", json!({"active": true}));
    let dev = |n: &str| json!({"name": n, "description": n, "volume": 45});
    t.insert("audio_devices", json!({"default_sink": "Ryzen HD Audio Speaker", "sinks": [dev("Ryzen HD Audio Speaker"), dev("Sony WH-1000XM4")],
        "default_source": "Mic", "sources": [dev("Mic")],
        "apps": [{"index": 1, "app": "Spotify", "volume": 80}, {"index": 2, "app": "Zen", "volume": 55, "muted": true}]}));
    let res = |r: &str, rates: Value| json!({"res": r, "rates": rates, "scales": []});
    t.insert("outputs", json!({"gnome": true, "pending": null, "error": null, "outputs": [
        {"name": "eDP-1", "primary": true, "enabled": true, "mode": "2560x1600", "rate": 240.0, "scale": 1.0, "scales": [1.0, 1.25, 1.5, 1.6, 2.0], "sink": false,
            "resolutions": [res("2560x1600", json!([60.0, 240.0])), res("1920x1200", json!([60.0])), res("1920x1080", json!([60.0])),
                res("1680x1050", json!([60.0])), res("1280x800", json!([60.0])), res("1024x768", json!([60.0]))]},
        {"name": "HDMI-1", "primary": false, "enabled": true, "mode": "1920x1080", "rate": 60.0, "scale": 1.0, "scales": [1.0], "sink": false,
            "resolutions": [res("1920x1080", json!([60.0]))]}]}));
    t.insert("keyboard", json!({"layout": "us", "short": "us", "caps": true, "num": false,
        "layouts": [{"index": 0, "code": "us", "active": true}, {"index": 1, "code": "latam", "active": false}]}));
}

/// The battery, the controls and their pages, and the tray of a bar without
/// icons.
#[test]
#[ignore = "changes the global theme; writes target/visual/pops"]
fn pop_shots_of_the_laptop() {
    use super::pop_controls::{Act as Controls, Detail};
    let setup = |pos: &str| {
        let mut s = crate::settings::Settings::builtin();
        s.set_cli("general.language", "en").unwrap();
        s.set_cli("notch.enabled", "on").unwrap();
        s.set_cli("bar.position", pos).unwrap();
        crate::settings::install(s);
    };
    for t in [Theme::Dark, Theme::Light] {
        setup("top");
        theme::set(t);
        let mut app = ShellApp::new();
        app.st.screen = SCREEN;
        sample(&mut app);
        laptop(&mut app);
        for (pop, name) in [(Pop::Battery, "bateria"), (Pop::Controls, "controles")] {
            app.st.open.remove(POP);
            super::update(&mut app.st, super::Act::Pop(pop));
            app.st.open.insert(POP);
            shot(&app, name);
        }
        ui::tween::forget("notch_pop");
        super::update(&mut app.st, super::Act::PopControls(Controls::Detail(Some(Detail::Display))));
        shot(&app, "controles-pantalla");
        app.st.topics.get_mut("outputs").unwrap()["pending"] = json!({"seconds": 8, "failed": false});
        ui::tween::forget("notch_pop");
        shot(&app, "controles-conservar");
        ui::tween::forget("notch_pop");
        super::update(&mut app.st, super::Act::PopControls(Controls::Detail(Some(Detail::Keyboard))));
        app.st.topics.get_mut("outputs").unwrap()["pending"] = Value::Null;
        shot(&app, "controles-teclado");
        setup("left");
        app.st.open.remove(POP);
        super::update(&mut app.st, super::Act::Pop(Pop::Tray));
        app.st.open.insert(POP);
        shot(&app, "bandeja-lateral");
    }
    theme::set(Theme::Dark);
}
