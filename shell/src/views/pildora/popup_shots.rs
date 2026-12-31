//! Review captures of the popups in the pildora style, dark and light,
//! over the 12a's desktop color (target/pildora/popups/):
//! `cd shell && ../scripts/dev/cargo-prueba test --lib pildora::popup_shots -- --ignored --test-threads=1`.
//! Changes the global theme and style: run alone.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use serde_json::json;

use super::super::{BarPos, Msg, State};
use crate::theme::{self, ColorStyle, Theme};
use crate::ui::{self, Element, Screen};

pub fn sample(pos: BarPos, w: u32, h: u32) -> State {
    let note = |id: i64, app: &str, summary: &str, body: &str, ago: i64| {
        json!({"id": id, "app_name": app, "summary": summary, "body": body,
               "timestamp": chrono::Local::now().timestamp() - ago, "actions": []})
    };
    State {
        pos,
        screen: Screen { width: w, height: h },
        topics: HashMap::from([
            (
                "sys",
                json!({"cpu": 12.0, "ram": 41.0, "ram_used": "6.4G", "ram_total": "15.5G",
                       "disk": 63.0, "disk_used": "301G", "disk_total": "476G",
                       "uptime": "1d 6:12",
                       "clock": {"hour": "08", "minutes": "49", "date": "Dec. 16. Wednesday"},
                       "network": {"type": "wifi", "ssid": "HomeNetwork5G", "style": "high", "icon": "x", "label": "HomeNetwork5G"},
                       "battery": {"percent": 80, "status": "Charging", "icon": "x"}}),
            ),
            ("weather", json!({"temp": 18, "feels_like": 17, "city": "Ciudad de México", "description": "Nublado", "icon": "x", "updated": 0})),
            ("volume", json!({"level": 55, "muted": false, "icon": "\u{f057e}", "mute": {"state": "off"}})),
            ("brightness", json!({"level": 100})),
            ("osd", json!({"kind": "volume"})),
            ("keyboard", json!({"layout": "us", "layouts": ["us", "latam"], "caps": true})),
            (
                "notifications",
                json!({"dnd": {"enabled": false}, "notifications": [
                    note(3, "Telegram", "Mensaje nuevo", "¿Ya viste las fotos del viaje? Hay dos que quedaron muy bien, las del mar.", 120),
                    note(2, "Archivos", "Copia terminada", "214 archivos en https://192.0.2.142", 3600),
                    note(1, "Spotify", "Una Canción Más", "Nube", 7200),
                ], "popups": []}),
            ),
            (
                "apps",
                json!([
                    {"name": "Blender", "description": "3D modeling", "desktop": "blender.desktop", "icon": "blender"},
                    {"name": "Firefox", "description": "Navegador web", "desktop": "firefox.desktop", "icon": "firefox"},
                    {"name": "kitty", "description": "Terminal", "desktop": "kitty.desktop", "icon": "kitty"},
                    {"name": "Visual Studio Code", "description": "Editor de código", "desktop": "code.desktop", "icon": "code"},
                    {"name": "Nautilus", "description": "Archivos", "desktop": "org.gnome.Nautilus.desktop", "icon": "org.gnome.Nautilus"},
                    {"name": "Obsidian", "description": "Notas", "desktop": "obsidian.desktop", "icon": "obsidian"},
                    {"name": "Spotify", "description": "Música", "desktop": "spotify.desktop", "icon": "spotify"},
                ]),
            ),
            (
                "clipboard",
                json!({"count": 4, "filter": "all", "items": [
                    {"id": 4, "kind": "URL", "icon": "\u{f0339}", "preview": "https://192.0.2.142/api/v1/users", "meta": "32 caracteres · 21:03", "pinned": true, "mono": true, "text": "https://192.0.2.142/api/v1/users"},
                    {"id": 3, "kind": "TXT", "icon": "\u{f09a8}", "preview": "Reporte de ventas de agosto", "meta": "27 caracteres · 20:59", "pinned": false, "mono": false, "text": "Reporte de ventas de agosto"},
                    {"id": 2, "kind": "HEX", "icon": "\u{f03d8}", "preview": "#8fb4ff", "meta": "7 caracteres · 20:50", "pinned": false, "mono": true, "text": "#8fb4ff"},
                    {"id": 1, "kind": "TXT", "icon": "\u{f09a8}", "preview": "rsync -a --progress fotos/ copia/fotos", "meta": "38 caracteres · 20:41", "pinned": false, "mono": true, "text": "rsync"},
                ]}),
            ),
        ]),
        open: HashSet::new(),
        launcher_query: String::new(),
        clipboard_query: String::new(),
        notch: Default::default(),
        ui: HashMap::new(),
    }
}

pub(crate) trait CloneForShot {
    fn clone_for_shot(&self) -> State;
}

impl CloneForShot for State {
    fn clone_for_shot(&self) -> State {
        State {
            pos: self.pos,
            screen: self.screen,
            topics: self.topics.clone(),
            open: self.open.clone(),
            launcher_query: self.launcher_query.clone(),
            clipboard_query: self.clipboard_query.clone(),
            notch: Default::default(),
            ui: self.ui.clone(),
        }
    }
}

pub fn out_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/pildora/popups")
}

/// The popup over the 12a's desktop color.
fn on_desktop(el: Element<Msg>) -> Element<Msg> {
    ui::overlay(vec![ui::spacer().with(|s| s.background = Some(theme::pl::backdrop())), el])
}

/// The network page in a card like the one `quicksettings` gives it.
fn wifi_card(st: &State) -> Element<Msg> {
    use super::tokens as t;
    let page = ui::column(super::wifi_menu::view(st)).spacing(14.0);
    super::widgets::card(page, ui::Edges::all(t::PANEL_PAD), 0.0)
        .with(|s| s.width = Some(t::PANEL_WIDTH))
        .halign(ui::Align::Center)
        .valign(ui::Align::Center)
}

pub(crate) fn with_net(st: &State, asking: bool) -> State {
    let mut st = st.clone_for_shot();
    st.topics.insert("wifi", json!({"available": true, "enabled": true, "scanning": false,
        "busy": null, "error": null, "failed": null, "need_password": if asking { json!("Oficina") } else { json!(null) },
        "networks": [
            {"ssid": "HomeNetwork5G", "signal": 89, "secure": true, "active": true, "saved": true, "uuid": "u1"},
            {"ssid": "Oficina", "signal": 60, "secure": true, "active": false, "saved": true, "uuid": "u2"},
            {"ssid": "Cafe libre", "signal": 40, "secure": false, "active": false, "saved": false, "uuid": null},
            {"ssid": "Vecino 5G", "signal": 20, "secure": true, "active": false, "saved": false, "uuid": null}]}));
    st.topics.insert("bluetooth", json!({"available": true, "powered": true, "busy": null, "devices": [
        {"address": "AA:01", "name": "WH-1000XM4", "icon": "audio-headphones", "paired": true, "connected": true, "battery": 70},
        {"address": "AA:02", "name": "Keychron K2", "icon": "input-keyboard", "paired": true, "connected": false, "battery": null}]}));
    st.topics.insert("audio_devices", json!({"available": true, "default_sink": "bt", "sinks": [
        {"name": "speakers", "description": "Bocinas", "bluetooth": false},
        {"name": "bt", "description": "WH-1000XM4", "bluetooth": true}]}));
    st.open.insert("quicksettings");
    st
}

/// asusd's topic as a ROG laptop reports it (PPT on or off).
pub fn rog_topic(ppt: bool) -> serde_json::Value {
    let attr = |v: i64, min: i64, max: i64| json!({"value": v, "min": min, "max": max, "step": 1});
    let fan = |name: &str, pwm: [i64; 8]| json!({"name": name, "temp": [30, 45, 55, 62, 68, 74, 80, 90], "pwm": pwm, "enabled": true});
    json!({"available": true, "model": "ROG Zephyrus G14", "profile": 1,
        "profiles": [{"id": 2}, {"id": 0}, {"id": 1}], "charge_limit": 80, "ppt_enabled": ppt,
        "keyboard": {"levels": [0, 1, 2, 3], "brightness": 2, "static_colour": true, "colour": [81, 164, 231]},
        "attrs": {"panel_overdrive": {"value": 1}, "gpu_mux_mode": {"value": 1}, "dgpu_disable": {"value": 0},
            "nv_dynamic_boost": attr(15, 5, 25), "nv_temp_target": attr(87, 75, 87), "nv_tgp": attr(100, 55, 115),
            "ppt_pl1_spl": attr(65, 15, 80), "ppt_pl2_sppt": attr(80, 25, 100), "ppt_pl3_fppt": attr(90, 25, 120)},
        "fans": [fan("CPU", [20, 40, 60, 90, 120, 160, 200, 255]), fan("GPU", [10, 30, 50, 80, 110, 150, 190, 240])]})
}

pub(crate) fn with_rog(st: &State, ppt: bool) -> State {
    let mut st = st.clone_for_shot();
    st.topics.insert("rog", rog_topic(ppt));
    st
}

pub(crate) fn with_tray(st: &State) -> State {
    let mut st = st.clone_for_shot();
    let item = |id: &str, icon: &str, title: &str| json!({"id": id, "service": format!(":1.{id}"), "path": "/StatusNotifierItem",
        "title": title, "status": "Active", "icon": {"name": icon}});
    st.topics.insert("tray", json!({"items": [
        item("1", "telegram", "Telegram"), item("2", "nm-applet", "Red"), item("3", "steam", "Steam"),
        item("4", "discord", "Discord"), item("5", "obs", "OBS"), item("6", "spotify", "Spotify")]}));
    st.topics.insert("tray_menu", json!({"key": ":1.1/StatusNotifierItem", "title": "Telegram", "root": {"id": 0, "children": [
        {"id": 1, "label": "_Abrir Telegram", "enabled": true, "visible": true},
        {"id": 2, "label": "No molestar", "enabled": true, "visible": true, "toggle": "checkmark", "checked": true},
        {"id": 3, "label": "Cuentas", "enabled": true, "visible": true, "submenu": true},
        {"id": 4, "separator": true, "visible": true},
        {"id": 5, "label": "Silenciado", "enabled": false, "visible": true},
        {"id": 6, "label": "Salir", "enabled": true, "visible": true}]}}));
    st
}

pub(crate) fn with_walls(st: &State) -> State {
    let mut st = st.clone_for_shot();
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/wallpapers");
    let wp = |i: usize| json!({"index": i, "name": format!("drawn-{}.jpg", i + 1), "active": i == 4,
        "thumb": dir.join(format!("drawn-{}.jpg", i + 1)).to_string_lossy()});
    st.topics.insert("wallpapers", json!({"dir": "~/.config/wallpapers", "rows": [
        [wp(0), wp(1), wp(2)], [wp(3), wp(4), wp(5)], [wp(6), wp(0), wp(1)]]}));
    st.ui.insert("wallpapers_row", 0);
    st.ui.insert("wallpapers_col", 1);
    st
}

pub(crate) fn with_display(st: &State) -> State {
    let mut st = st.clone_for_shot();
    let m = |i: i64, res: &str, w: i64, h: i64, cur: bool| json!({"index": i, "res": res, "w": format!("{w}px"), "h": format!("{h}px"), "current": cur});
    st.topics.insert("display", json!({"output": "eDP-1", "current": "2560x1600", "auto": {"available": true, "enabled": false}, "modes": [
        m(0, "2560x1600", 24, 15, true), m(1, "1920x1200", 22, 14, false), m(2, "1920x1080", 24, 13, false), m(3, "1280x800", 18, 11, false)]}));
    st
}

pub(crate) fn with_kbd(st: &State) -> State {
    let mut st = st.clone_for_shot();
    st.topics.insert("keyboard", json!({"caps": true, "num": false, "layouts": [
        {"index": 0, "code": "us", "name": "English (US)", "active": true},
        {"index": 1, "code": "latam", "name": "Español (Latinoamérica)", "active": false}]}));
    st
}

/// Every capture: (file name, window view, width, height).
type Shot = (&'static str, Box<dyn Fn(&State) -> Element<Msg>>, u32, u32);

fn shots() -> Vec<Shot> {
    let scr = |w: u32, h: u32| Screen { width: w, height: h };
    vec![
        ("calendar", Box::new(move |st: &State| super::calendar::view(st, scr(560, 760))), 560, 760),
        ("app_launcher", Box::new(move |st: &State| super::app_launcher::view(st, scr(760, 640))), 760, 640),
        (
            "app_launcher-busqueda",
            Box::new(move |st: &State| {
                let mut st = st.clone_for_shot();
                st.launcher_query = "fire".into();
                st.topics.insert("apps", json!([{"name": "Firefox", "description": "Navegador web", "desktop": "firefox.desktop", "icon": "firefox"}]));
                st.ui.insert("app_launcher_sel", 0);
                super::app_launcher::view(&st, scr(760, 640))
            }),
            760,
            640,
        ),
        ("powermenu", Box::new(move |st: &State| super::powermenu::view(st, scr(760, 360))), 760, 360),
        (
            "powermenu-confirmar",
            Box::new(move |st: &State| {
                let mut st = st.clone_for_shot();
                st.ui.insert("powermenu_confirm", 5);
                super::powermenu::view(&st, scr(760, 360))
            }),
            760,
            360,
        ),
        ("osd-volumen", Box::new(|st: &State| super::osd::volume(st)), 240, 300),
        (
            "osd-silencio",
            Box::new(|st: &State| {
                let mut st = st.clone_for_shot();
                st.topics.insert("volume", json!({"level": 30, "muted": true}));
                super::osd::volume(&st)
            }),
            240,
            300,
        ),
        (
            "osd-perfil",
            Box::new(|st: &State| {
                let mut st = st.clone_for_shot();
                st.topics.insert("osd", json!({"kind": "profile"}));
                st.topics.insert("rog", json!({"profile": 0}));
                super::osd::volume(&st)
            }),
            520,
            160,
        ),
        ("wifi", Box::new(|st: &State| wifi_card(&with_net(st, false))), 480, 720),
        ("wifi-contrasena", Box::new(|st: &State| wifi_card(&with_net(st, true))), 480, 720),
        ("systray", Box::new(move |st: &State| super::tray_menu::popup(&with_tray(st), scr(420, 400))), 420, 400),
        ("tray_menu", Box::new(move |st: &State| super::tray_menu::menu(&with_tray(st), scr(420, 400))), 420, 400),
        ("clipboard", Box::new(move |st: &State| super::clipboard::view(st, scr(980, 640))), 980, 640),
        ("wallpapers", Box::new(move |st: &State| super::wallpapers::view(&with_walls(st), scr(800, 600))), 800, 600),
        ("display", Box::new(move |st: &State| super::display::view(&with_display(st), scr(560, 520))), 560, 520),
        ("keyboard", Box::new(move |st: &State| super::keyboard::view(&with_kbd(st), scr(560, 400))), 560, 400),
        ("recorte", Box::new(move |st: &State| super::snip::view(st, scr(640, 120))), 640, 120),
        (
            "recorte-video",
            Box::new(move |st: &State| {
                let mut st = st.clone_for_shot();
                st.ui.insert("snip_kind", 1);
                st.ui.insert("snip_menu", 1);
                super::snip::view(&st, scr(640, 300))
            }),
            640,
            300,
        ),
        ("rog", Box::new(move |st: &State| super::rog::view(&with_rog(st, false), scr(1000, 700))), 1000, 700),
        (
            "rog-ppt",
            Box::new(move |st: &State| {
                super::rog::view(&with_rog(st, true), scr(1000, 1000))
            }),
            1000,
            1000,
        ),
        (
            "rog-curva",
            Box::new(move |st: &State| {
                let mut st = with_rog(st, false);
                st.ui.insert("rog_cpu_editor", 1);
                super::rog::view(&st, scr(1000, 1060))
            }),
            1000,
            1060,
        ),
        ("ajustes", Box::new(move |st: &State| super::settings::view(st, scr(1280, 860))), 1280, 860),
        ("osd-mayusculas", Box::new(|st: &State| super::osd::lock(st)), 420, 140),
    ]
}

#[test]
#[ignore = "changes the global theme; writes target/pildora/popups"]
fn render_popups() {
    let out = out_dir();
    std::fs::create_dir_all(&out).unwrap();
    theme::set_style(ColorStyle::Pildora);
    for (tag, th) in [("oscuro", Theme::Dark), ("claro", Theme::Light)] {
        theme::set(th);
        for (name, view, w, h) in shots() {
            let st = sample(BarPos::Left, w, h);
            let path = out.join(format!("{name}-{tag}.png"));
            ui::render_to_png(&on_desktop(view(&st)), w, h, &path).unwrap();
        }
    }
    theme::set(Theme::Dark);
    theme::set_style(ColorStyle::Aylur);
}

/// The tray popup and an item's menu beside the bar's chevron, with the
/// bar in each of its four places (`tray-<pos>.png`, `tray_menu-<pos>.png`).
#[test]
#[ignore = "changes the global theme; writes target/pildora/popups"]
fn render_tray_positions() {
    use crate::settings::{self as cfg, Settings, Val};
    let out = out_dir();
    std::fs::create_dir_all(&out).unwrap();
    let mut s = Settings::builtin();
    s.set("bar.style", Val::Str("pildora".into())).unwrap();
    s.set("bar.tray", Val::Bool(true)).unwrap();
    cfg::install(s);
    theme::set_style(ColorStyle::Pildora);
    theme::set(Theme::Dark);
    let mut app = super::shots::app_12a();
    let tray = with_tray(&app.st);
    for k in ["tray", "tray_menu"] {
        app.st.topics.insert(k, tray.topics[k].clone());
    }
    for (pos, bar, w, h) in [
        (BarPos::Left, "bar_left", 1088, 1000),
        (BarPos::Right, "bar_right", 1088, 1000),
        (BarPos::Top, "bar_top", 1400, 860),
        (BarPos::Bottom, "bar_bottom", 1400, 860),
    ] {
        app.st.pos = pos;
        for (window, file) in [(super::super::tray::POPUP, "tray"), ("tray_menu", "tray_menu")] {
            let el = super::shots::scene(&app, w, h, &[bar, window]);
            ui::render_to_png(&el, w, h, &out.join(format!("{file}-{}.png", pos.as_str()))).unwrap();
        }
    }
    theme::set_style(ColorStyle::Aylur);
    cfg::install(Settings::builtin());
}
