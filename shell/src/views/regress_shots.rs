//! Aylur and Midnight, to compare two versions pixel by pixel. Writes
//! `target/regress/<style>-<theme>-<pos>-<window>.png`; the same file runs
//! in a checkout of the other version, and `tools/compare_png.py` compares
//! both folders. Changes the global theme: run alone,
//! `scripts/dev/cargo-prueba test --lib regress_shots -- --ignored --test-threads 1`.

use std::collections::HashMap;

use serde_json::json;

use super::{BarPos, ShellApp};
use crate::settings::{self as cfg, Settings, Val};
use crate::theme::{self, ColorStyle, Theme};
use crate::ui::{self, App, Screen};

const W: u32 = 1600;
const H: u32 = 1000;

pub(super) fn app() -> ShellApp {
    let mut app = ShellApp::new();
    let ws: Vec<_> = [(1, "kitty"), (2, "Brave-browser"), (4, "thunderbird"), (5, "Spotify"), (6, "discord"), (8, "TelegramDesktop")]
        .iter()
        .map(|(id, class)| json!({"id": id, "windows": 1, "top": 0, "apps": [{"class": class, "instance": class, "title": class, "window": 0}]}))
        .collect();
    let note = |id: i64, app: &str, summary: &str, body: &str| {
        json!({"id": id, "app_name": app, "app_icon": "", "summary": summary, "body": body, "actions": [],
               "time": {"hour": "20", "minute": "4"}, "local": true})
    };
    let notes = vec![
        note(3, "Telegram", "Mensaje nuevo", "¿Ya viste las fotos del viaje?"),
        note(2, "Archivos", "Copia terminada", "214 archivos en https://192.0.2.142"),
    ];
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/wallpapers");
    let cover = dir.join("drawn-1.jpg").to_string_lossy().into_owned();
    let player = json!({"busName": "x", "name": "spotify", "icon": "", "artist": "Nube",
        "title": "Una Canción Más - 2019 Remasterizado", "cover": cover, "status": "Playing", "canNext": true,
        "canPrev": true, "canPlay": true, "volume": 70, "volumeWritable": true, "length": 296, "lengthStr": "4:56", "identity": "Spotify"});
    let item = |id: &str, icon: &str, title: &str| json!({"id": id, "service": format!(":1.{id}"), "path": "/StatusNotifierItem",
        "title": title, "status": "Active", "icon": {"name": icon}});
    let wp = |i: usize| json!({"index": i, "name": format!("drawn-{}.jpg", i + 1), "active": i == 4,
        "thumb": dir.join(format!("drawn-{}.jpg", i + 1)).to_string_lossy()});
    let mode = |i: i64, res: &str, cur: bool| json!({"index": i, "res": res, "w": "24px", "h": "15px", "current": cur});
    app.st.topics = HashMap::from([
        ("wm", json!({"workspaces": ws, "active": 2, "mode": "default"})),
        (
            "sys",
            json!({"cpu": 12.0, "ram": 41.0, "ram_used": "6.4G", "ram_total": "15.5G", "disk": 63.0,
                   "disk_used": "301G", "disk_total": "476G", "uptime": "1 d 6 h",
                   "clock": {"hour": "20", "minutes": "49", "date": "mié 16 dic", "panel": ""},
                   "network": {"type": "wifi", "style": "high", "icon": "", "label": "HomeNetwork5G", "ssid": "HomeNetwork5G"},
                   "battery": {"name": "BAT0", "percent": 80, "status": "Discharging", "icon": ""}}),
        ),
        ("volume", json!({"level": 55, "muted": false, "icon": "", "mute": {"state": "off", "icon": ""}})),
        ("brightness", json!({"level": 100})),
        ("keyboard", json!({"layout": "us", "short": "us", "caps": false, "num": false, "layouts": [
            {"index": 0, "code": "us", "name": "English (US)", "active": true},
            {"index": 1, "code": "latam", "name": "Español (Latinoamérica)", "active": false}]})),
        ("power", json!({"available": true, "profile": "performance", "profiles": ["power-saver", "balanced", "performance"]})),
        ("weather", json!({"city": "Ciudad de México", "temp": 18, "feels_like": 17, "code": 2, "is_day": false,
                           "description": "Nublado", "icon": "", "updated": 0})),
        ("nightlight", json!({"active": false})),
        ("bluetooth", json!({"available": true, "powered": false, "devices": []})),
        ("wifi", json!({"available": true, "enabled": true, "networks": []})),
        ("notifications", json!({"dnd": {"enabled": false, "state": "off", "icon": ""}, "count": 2, "icon": "",
                                 "notifications": notes, "popups": [notes[0].clone()]})),
        ("media", json!({"preferred": player, "players": [player]})),
        ("media_positions", json!({"spotify": {"position": 102, "positionStr": "1:42", "length": 296, "lengthStr": "4:56"}})),
        ("osd", json!({"kind": "volume"})),
        ("apps", json!([
            {"name": "Blender", "description": "3D modeling", "desktop": "blender.desktop", "icon": "blender"},
            {"name": "Firefox", "description": "Navegador web", "desktop": "firefox.desktop", "icon": "firefox"},
            {"name": "kitty", "description": "Terminal", "desktop": "kitty.desktop", "icon": "kitty"}])),
        ("clipboard", json!({"count": 2, "filter": "all", "items": [
            {"id": 2, "kind": "URL", "icon": "\u{f0339}", "preview": "https://192.0.2.142/api/v1/users", "meta": "32 caracteres · 21:03", "pinned": true, "mono": true, "text": "https://192.0.2.142/api/v1/users"},
            {"id": 1, "kind": "TXT", "icon": "\u{f09a8}", "preview": "Reporte de ventas de agosto", "meta": "27 caracteres · 20:59", "pinned": false, "mono": false, "text": "Reporte de ventas de agosto"}]})),
        ("tray", json!({"items": [item("1", "telegram", "Telegram"), item("2", "nm-applet", "Red"), item("3", "steam", "Steam")]})),
        ("tray_menu", json!({"key": ":1.1/StatusNotifierItem", "title": "Telegram", "root": {"id": 0, "children": [
            {"id": 1, "label": "_Abrir Telegram", "enabled": true, "visible": true},
            {"id": 2, "label": "No molestar", "enabled": true, "visible": true, "toggle": "checkmark", "checked": true},
            {"id": 4, "separator": true, "visible": true},
            {"id": 6, "label": "Salir", "enabled": true, "visible": true}]}})),
        ("wallpapers", json!({"dir": "~/.config/wallpapers", "rows": [[wp(0), wp(1), wp(2)], [wp(3), wp(4), wp(5)]]})),
        ("display", json!({"output": "eDP-1", "current": "2560x1600", "auto": {"available": true, "enabled": false},
                           "modes": [mode(0, "2560x1600", true), mode(1, "1920x1200", false)]})),
    ]);
    app
}

#[test]
#[ignore = "changes the global theme; writes target/regress"]
fn regress_shots() {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/regress");
    std::fs::create_dir_all(&out).unwrap();
    let mut app = app();
    let windows = [
        "quicksettings",
        "media",
        "calendar",
        "powermenu",
        "notifications_popup",
        "osd",
        "lock_osd",
        "app_launcher",
        "clipboard",
        "wallpapers",
        "display",
        "keyboard",
        "systray",
        "tray_menu",
    ];
    for style in [ColorStyle::Aylur, ColorStyle::Midnight] {
        let mut s = Settings::builtin();
        s.set("bar.style", Val::Str(style.as_str().into())).unwrap();
        cfg::install(s);
        theme::set_style(style);
        for th in [Theme::Dark, Theme::Light] {
            theme::set(th);
            for pos in [BarPos::Left, BarPos::Top] {
                app.st.pos = pos;
                let bar = pos.window();
                let (bw, bh) = if pos == BarPos::Left { (super::left_dock() as u32, H) } else { (W, super::top_dock() as u32) };
                let tag = format!("{}-{}-{}", style.as_str(), th.as_str(), pos.as_str());
                let el = App::view(&app, bar, Screen { width: W, height: H });
                ui::render_to_png(&el, bw, bh, &out.join(format!("{tag}-bar.png"))).unwrap();
                for w in windows {
                    let el = App::view(&app, w, Screen { width: W, height: H });
                    ui::render_to_png(&el, W, H, &out.join(format!("{tag}-{w}.png"))).unwrap();
                }
            }
        }
    }
    theme::set(Theme::Dark);
    theme::set_style(ColorStyle::Aylur);
    cfg::install(Settings::builtin());
}
