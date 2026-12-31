//! Review captures of the pildora style with the 12a's data, written to
//! target/pildora/style/. They change the global style and theme, so run
//! them alone: `scripts/dev/cargo-prueba test --lib pildora_shots -- --ignored --test-threads 1`.

use serde_json::json;

use super::super::{BarPos, ShellApp};
use super::tokens as t;
use crate::settings::{self as cfg, Settings, Val};
use crate::theme::{self, ColorStyle, Theme};
use crate::ui::{self, Align, Screen};

fn out_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/pildora/style")
}

/// A cover for the music.
const COVER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/wallpapers/drawn-1.jpg");

/// The 12a's state: workspaces 1 2 4 5 6 8 (2 focused), Wi-Fi, music
/// playing, one notification.
pub(crate) fn app_12a() -> ShellApp {
    let mut app = ShellApp::new();
    let apps = [
        (1, "kitty", "kitty", "Notes"),
        (2, "Brave-browser", "brave-browser", "Brave"),
        (4, "thunderbird", "Mail", "Inbox"),
        (5, "Spotify", "spotify", "Spotify"),
        (6, "discord", "discord", "Discord"),
        (8, "TelegramDesktop", "telegram-desktop", "Telegram"),
    ];
    let ws: Vec<_> = apps
        .iter()
        .map(|(id, class, instance, title)| {
            json!({"id": id, "windows": 1, "top": 0,
                   "apps": [{"class": class, "instance": instance, "title": title, "window": 0}]})
        })
        .collect();
    app.st.topics.insert("wm", json!({"workspaces": ws, "active": 2, "mode": "default"}));
    // The focused app's icon, drawn now from the host's icon theme.
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/pildora-icons");
    let _ = std::fs::create_dir_all(&dir);
    let mut names = serde_json::Map::new();
    let mut icons = serde_json::Map::new();
    for (_, class, instance, _) in apps {
        let px = crate::ui::scale::global().times(super::super::bar_factor()).px(t::ICON).round() as u32;
        let (name, path) = crate::services::wsicons::draw_now(class, instance, px, None, &dir);
        let id = crate::services::wsicons::app_id(class, instance);
        names.insert(id.clone(), name.into());
        icons.insert(crate::services::wsicons::key(&id, px, None), path.into());
    }
    app.st.topics.insert("wsicons", json!({"names": names, "icons": icons}));
    app.st.topics.insert(
        "sys",
        json!({"uptime": "1d 6:12",
               "clock": {"hour": "20", "minutes": "49", "date": "mié 16 dic", "panel": ""},
               "network": {"type": "wifi", "style": "high", "icon": "", "label": "HomeNetwork5G", "ssid": "HomeNetwork5G"},
               "battery": {"name": "BAT0", "percent": 80, "status": "Not charging", "on_ac": true}}),
    );
    app.st.topics.insert(
        "volume",
        json!({"level": 55, "muted": false, "icon": "", "mute": {"state": "off", "icon": ""}}),
    );
    app.st.topics.insert("brightness", json!({"level": 100}));
    app.st.topics.insert("keyboard", json!({"layout": "us", "short": "us", "caps": false}));
    app.st.topics.insert(
        "power",
        json!({"available": true, "profile": "performance", "profiles": ["power-saver", "balanced", "performance"]}),
    );
    app.st.topics.insert(
        "weather",
        json!({"city": "Ciudad de México", "temp": 18, "code": 2, "is_day": false, "description": "Parcialmente nublado"}),
    );
    app.st.topics.insert("nightlight", json!({"active": false}));
    app.st.topics.insert("bluetooth", json!({"available": true, "powered": false, "devices": []}));
    app.st.topics.insert("wifi", json!({"available": true, "enabled": true, "networks": []}));
    let note = json!({"id": 7, "app_name": "Captura", "app_icon": "", "summary": "Captura copiada",
                      "body": "2435 × 1533 · ~/Pictures/Screenshots", "actions": [],
                      "time": {"hour": "20", "minute": "49"}, "local": true});
    app.st.topics.insert(
        "notifications",
        json!({"dnd": {"enabled": false, "state": "off", "icon": ""}, "count": 1, "icon": "",
               "notifications": [note.clone()], "popups": [note]}),
    );
    app.st.topics.insert(
        "media",
        json!({"preferred": {"busName": "x", "name": "spotify", "icon": "", "artist": "Nube",
                             "title": "Una Canción Más - 2019 Remasterizado", "cover": COVER,
                             "status": "Playing", "canNext": true, "canPrev": true, "canPlay": true,
                             "volume": 70, "volumeWritable": true, "length": 296, "lengthStr": "4:56", "identity": "Spotify"},
               "players": [{"busName": "x", "name": "spotify", "icon": "", "artist": "Nube",
                            "title": "Una Canción Más - 2019 Remasterizado", "cover": COVER,
                            "status": "Playing", "canNext": true, "canPrev": true, "canPlay": true,
                            "volume": 70, "volumeWritable": true, "length": 296, "lengthStr": "4:56", "identity": "Spotify"}]}),
    );
    app.st.topics.insert(
        "media_positions",
        json!({"spotify": {"position": 102, "positionStr": "1:42", "length": 296, "lengthStr": "4:56"}}),
    );
    app
}

/// The windows of `app` as they would sit on a `w`x`h` screen, over the
/// 12a's backdrop.
pub(crate) fn scene(app: &ShellApp, w: u32, h: u32, windows: &[&str]) -> ui::Element<super::super::Msg> {
    let screen = Screen { width: w, height: h };
    let mut layers = vec![ui::row(vec![]).with(|s| s.background = Some(t::backdrop()))];
    let dock = t::DOCK;
    for name in windows {
        let el = super::view(&app.st, name, screen);
        layers.push(match *name {
            "bar_left" => ui::row(vec![el]).with(|s| s.width = Some(dock)).halign(Align::Start),
            "bar_right" => ui::row(vec![el]).with(|s| s.width = Some(dock)).halign(Align::End),
            "bar_top" => ui::column(vec![el]).with(|s| s.height = Some(dock)).valign(Align::Start),
            "bar_bottom" => ui::column(vec![el]).with(|s| s.height = Some(dock)).valign(Align::End),
            _ => el,
        });
    }
    ui::overlay(layers)
}

fn settings_12a() -> Settings {
    let mut s = Settings::builtin();
    s.set("bar.style", Val::Str("pildora".into())).unwrap();
    // The 12a has no tool buttons and no tray on the bar.
    s.set("bar.tools", Val::Bool(false)).unwrap();
    s.set("bar.tray", Val::Bool(false)).unwrap();
    s
}

#[test]
#[ignore = "writes review PNGs"]
fn pildora_shots() {
    let out = out_dir();
    std::fs::create_dir_all(&out).unwrap();
    cfg::install(settings_12a());
    theme::set_style(ColorStyle::Pildora);
    theme::set_accent("mono");
    let mut app = app_12a();
    app.st.open.insert("quicksettings");
    app.st.open.insert("media");
    let positions: &[(BarPos, &str, u32, u32)] = &[
        (BarPos::Left, "bar_left", 1088, 1000),
        (BarPos::Right, "bar_right", 1088, 1000),
        (BarPos::Top, "bar_top", 1400, 860),
        (BarPos::Bottom, "bar_bottom", 1400, 860),
    ];
    // The 12a's panel has no list under the footer: the notification is
    // only a toast there. The panel alone shows the list.
    let with_list = app.st.topics["notifications"].clone();
    let mut toast_only = with_list.clone();
    toast_only["notifications"] = json!([]);
    for theme_ in [Theme::Dark, Theme::Light] {
        theme::set(theme_);
        app.st.topics.insert("notifications", toast_only.clone());
        for &(pos, bar, w, h) in positions {
            app.st.pos = pos;
            let tag = format!("{}-{}", pos.as_str(), theme_.as_str());
            let el = scene(&app, w, h, &[bar, "quicksettings", "media", "notifications_popup"]);
            ui::render_to_png(&el, w, h, &out.join(format!("escena-{tag}.png"))).unwrap();
        }
        // Each window alone (left bar), for a closer look.
        app.st.pos = BarPos::Left;
        app.st.topics.insert("notifications", with_list.clone());
        let th = theme_.as_str();
        for (name, file, w, h) in [
            ("bar_left", "barra-izquierda", 160, 1000),
            ("quicksettings", "panel", 480, 720),
            ("media", "musica", 480, 1000),
            ("notifications_popup", "notificacion", 1088, 180),
        ] {
            let el = scene(&app, w, h, &[name]);
            ui::render_to_png(&el, w, h, &out.join(format!("{file}-{th}.png"))).unwrap();
        }
    }
    // The Wi-Fi list in the panel's place.
    theme::set(Theme::Dark);
    app.st.pos = BarPos::Left;
    app.st.topics.insert(
        "wifi",
        json!({"available": true, "enabled": true, "scanning": false, "networks": [
            {"ssid": "HomeNetwork5G", "signal": 66, "security": "WPA2", "secure": true, "active": true, "saved": true},
            {"ssid": "Invitados-2G", "signal": 40, "security": "WPA2", "secure": true, "active": false, "saved": false}],
            "saved": []}),
    );
    app.st.ui.insert(super::super::wifi_menu::OPEN, 1);
    let el = scene(&app, 480, 720, &["quicksettings"]);
    ui::render_to_png(&el, 480, 720, &out.join("panel-wifi-dark.png")).unwrap();
    theme::set(Theme::Dark);
    theme::set_style(ColorStyle::Aylur);
    cfg::install(Settings::builtin());
}

#[test]
#[ignore = "debug"]
fn pildora_debug_anchor() {
    cfg::install(settings_12a());
    theme::set_style(ColorStyle::Pildora);
    let app = app_12a();
    let screen = Screen { width: 1088, height: 1000 };
    eprintln!("anchor {:?}", super::widgets::bar_anchor(&app.st, screen, "pl_bar_media"));
    eprintln!("avatar {:?}", super::widgets::bar_anchor(&app.st, screen, "pl_bar_avatar"));
    let cards = super::media::cards(&app.st);
    eprintln!("cards {:?}", ui::locate(&cards, 2000.0, 4000.0, "pl_media_cards"));
    theme::set_style(ColorStyle::Aylur);
}

/// Windows still delegated to the other styles' views, with the pildora
/// palette and fonts (Nerd Font glyphs must still show through fallback).
#[test]
#[ignore = "writes review PNGs"]
fn pildora_delegated_shots() {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/pildora-delegated");
    std::fs::create_dir_all(&out).unwrap();
    cfg::install(settings_12a());
    theme::set_style(ColorStyle::Pildora);
    theme::set(Theme::Dark);
    let mut app = app_12a();
    for name in ["calendar", "powermenu", "settings"] {
        app.st.open.insert(name);
        let el = scene(&app, 1400, 900, &["bar_left", name]);
        ui::render_to_png(&el, 1400, 900, &out.join(format!("{name}.png"))).unwrap();
    }
    theme::set_style(ColorStyle::Aylur);
    cfg::install(Settings::builtin());
}

/// The bar with the defaults (10 workspaces, tools, tray) on short and
/// narrow screens, with the focused workspace empty: it must fit whole.
#[test]
#[ignore = "writes review PNGs"]
fn pildora_fit_shots() {
    let out = out_dir();
    std::fs::create_dir_all(&out).unwrap();
    let mut s = Settings::builtin();
    s.set("bar.style", Val::Str("pildora".into())).unwrap();
    cfg::install(s);
    theme::set_style(ColorStyle::Pildora);
    let mut app = app_12a();
    let ws: Vec<_> = (1..=10)
        .map(|i| if i == 1 {
            json!({"id": 1, "windows": 1, "top": 0, "apps": [{"class": "kitty", "instance": "kitty", "title": "Notes", "window": 0}]})
        } else {
            json!({"id": i, "windows": 0, "apps": []})
        })
        .collect();
    app.st.topics.insert("wm", json!({"workspaces": ws, "active": 2, "mode": "default"}));
    for theme_ in [Theme::Dark, Theme::Light] {
        theme::set(theme_);
        let th = theme_.as_str();
        for (pos, bar, w, h) in [
            (BarPos::Left, "bar_left", 200, 1000),
            (BarPos::Left, "bar_left", 200, 900),
            (BarPos::Left, "bar_left", 200, 700),
            (BarPos::Right, "bar_right", 200, 1000),
            (BarPos::Top, "bar_top", 1280, 120),
            (BarPos::Top, "bar_top", 1600, 120),
            (BarPos::Bottom, "bar_bottom", 1280, 120),
        ] {
            app.st.pos = pos;
            let el = scene(&app, w, h, &[bar]);
            let file = format!("ajuste-{}-{}x{h}-{th}.png", pos.as_str(), if pos.horizontal() { w } else { 1600 });
            ui::render_to_png(&el, w, h, &out.join(file)).unwrap();
        }
    }
    theme::set(Theme::Dark);
    theme::set_style(ColorStyle::Aylur);
    cfg::install(Settings::builtin());
}
