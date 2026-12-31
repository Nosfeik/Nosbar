//! Captures of the side bar in both themes, a strip for each moment:
//! `scripts/dev/cargo-prueba test --lib side_shots -- --ignored --test-threads 1` writes
//! `target/notch/side-*.png`.

use serde_json::{json, Value};

use super::super::{left_dock, BarPos, Msg, ShellApp};
use super::bar_shots::{app, save, song, themes, COVER};
use super::{bar, Act, Page, Pop, NOTCH, POP};
use crate::settings::{self as cfg, Settings, Val};
use crate::theme::{self, ColorStyle};
use crate::ui::{self, Align, App, Color, Element, Screen};

pub(super) fn tray(n: usize) -> Value {
    let icon = |i: usize| ["telegram", "discord", "steam", "nm-applet", "spotify", "obs"][i % 6];
    let items: Vec<_> = (0..n)
        .map(|i| json!({"id": icon(i), "app": icon(i), "service": format!(":1.{i}"), "path": "/", "title": icon(i), "status": "Active", "icon": {}, "attention": i == 1}))
        .collect();
    json!({"items": items})
}

/// One monitor's bar, `h` tall.
fn strip(app: &mut ShellApp, pos: BarPos, h: u32) -> Element<Msg> {
    app.st.pos = pos;
    let window = pos.window();
    ui::tween::forget(window);
    let el = App::view(app, window, Screen { width: left_dock() as u32, height: h });
    ui::column(vec![el.expand(true)]).valign(Align::Start).with(|s| {
        s.width = Some(left_dock());
        s.height = Some(h as f32);
    })
}

#[test]
#[ignore = "changes the global theme; writes target/notch"]
fn side_shots() {
    let clock = |f: &str| {
        let mut s = cfg::with(Settings::clone);
        s.set("bar.clock_format", Val::Str(f.into())).unwrap();
        cfg::install(s);
    };
    themes(|t| {
        theme::set_style(ColorStyle::Nosbar);
        let mut app = app();
        app.st.topics.insert("tray", tray(3));
        let over = |app: &mut ShellApp, on| {
            let act = if on { bar::Act::Reach } else { bar::Act::Over };
            app.update_msg(Msg::Notch(Act::Bar(act(String::new(), on))));
        };
        let _ = strip(&mut app, BarPos::Left, 900);
        std::thread::sleep(std::time::Duration::from_millis(300));
        let sheet = |row: Vec<Element<Msg>>, name: &str, h: u32| {
            let w = row.len() as f32 * (left_dock() + 20.0);
            let back = Color::hex(if t == "dark" { 0x3c6b57 } else { 0xb9c4d6 });
            let el = ui::row(row).spacing(20.0).with(|s| s.background = Some(back));
            save(&format!("{name}-{t}"), el, w as u32, h, None);
        };
        let mut row = vec![strip(&mut app, BarPos::Left, 1000), strip(&mut app, BarPos::Right, 1000)];
        let mut tall = vec![strip(&mut app, BarPos::Left, 1600), strip(&mut app, BarPos::Right, 1600)];
        app.st.topics.insert("media", json!({"preferred": song(COVER), "players": []}));
        app.st.topics.insert("media_positions", json!({"spotify": {"position": 141}}));
        app.st.topics.insert("notifications", json!({"count": 3, "dnd": {"enabled": false}}));
        app.st.open.insert(POP);
        app.st.notch.pop = Some(Pop::Battery);
        row.push(strip(&mut app, BarPos::Left, 1000));
        tall.push(strip(&mut app, BarPos::Left, 1600));
        over(&mut app, true);
        tall.extend([strip(&mut app, BarPos::Left, 1600), strip(&mut app, BarPos::Right, 1600)]);
        tall.extend([strip(&mut app, BarPos::Left, 1080), strip(&mut app, BarPos::Right, 1080)]);
        app.st.notch.pop = Some(Pop::Clock);
        for h in [1000, 900, 800] {
            row.extend([strip(&mut app, BarPos::Left, h), strip(&mut app, BarPos::Right, h)]);
        }
        over(&mut app, false);
        app.st.open.clear();
        app.st.open.insert(NOTCH);
        app.st.notch.page = Some(Page::Launcher);
        app.st.topics.insert("tray", tray(9));
        app.st.topics.insert("recording", json!({"active": true, "elapsed": 754}));
        app.st.topics.insert("keyboard", json!({"short": "LA", "caps": true, "layouts": [{"name": "English"}, {"name": "Spanish", "active": true}]}));
        app.st.topics.insert("notifications", json!({"count": 3, "dnd": {"enabled": true}}));
        app.st.topics.insert("sys", json!({"battery": {"percent": 100, "status": "Full"}}));
        row.push(strip(&mut app, BarPos::Left, 1000));
        app.st.topics.insert("privacy", json!({"mic": ["Zoom"], "camera": true, "screen": true}));
        app.st.topics.insert("recording", json!({"active": true, "elapsed": 7540, "paused": true}));
        app.st.topics.insert("keyboard", json!({"short": "US", "caps": false, "layouts": [{"name": "English", "active": true}, {"name": "Spanish"}]}));
        clock("%a %d %b %H:%M:%S");
        app.st.open.clear();
        row.push(strip(&mut app, BarPos::Right, 1000));
        app.st.topics.insert("privacy", json!({}));
        app.st.topics.insert("recording", json!({"active": false, "countdown": 3}));
        app.st.topics.insert("keyboard", json!({"short": "US", "caps": true, "layouts": []}));
        app.st.topics.insert("tray", tray(1));
        clock("%A %d %B, %I:%M %p");
        row.push(strip(&mut app, BarPos::Left, 1000));
        clock("%I:%M %p");
        sheet(row, "side", 1000);
        sheet(tall, "side-tall", 1600);
    });
    theme::set_style(ColorStyle::Aylur);
    cfg::install(Settings::builtin());
}

/// The other styles with each menu of the notch open:
/// `target/notch/side-<style>-*.png`.
#[test]
#[ignore = "changes the global theme; writes target/notch"]
fn side_shots_styles() {
    themes(|t| {
        for style in [ColorStyle::Aylur, ColorStyle::Midnight, ColorStyle::Pildora] {
            theme::set_style(style);
            let mut app = app();
            app.st.topics.insert("tray", tray(3));
            app.st.topics.insert("volume", json!({"level": 40, "icon": "", "mute": {"state": "off"}}));
            app.st.topics.insert("sys", json!({"clock": {"hour": "21", "minutes": "57"}, "network": {"type": "wifi", "style": "high"},
                "battery": {"percent": 64, "status": "Discharging"}}));
            let mut player = song(COVER);
            player["icon"] = "\u{f1bc}".into();
            app.st.topics.insert("media", json!({"preferred": player, "players": [player]}));
            let mut row = vec![strip(&mut app, BarPos::Left, 1000), strip(&mut app, BarPos::Right, 1000)];
            app.st.open.insert(POP);
            for pop in [Pop::Clock, Pop::Tray, Pop::Controls, Pop::Battery] {
                app.st.notch.pop = Some(pop);
                row.push(strip(&mut app, BarPos::Left, 1000));
            }
            app.st.open = [NOTCH].into();
            for page in [Page::Widgets, Page::Power, Page::Clipboard] {
                app.st.notch.page = Some(page);
                row.push(strip(&mut app, BarPos::Left, 1000));
            }
            let w = row.len() as f32 * (left_dock() + 20.0);
            let back = Color::hex(if t == "dark" { 0x3c6b57 } else { 0xb9c4d6 });
            save(&format!("side-{}-{t}", style.as_str()), ui::row(row).spacing(20.0).with(|s| s.background = Some(back)), w as u32, 1000, None);
        }
    });
    theme::set_style(ColorStyle::Aylur);
    cfg::install(Settings::builtin());
}
