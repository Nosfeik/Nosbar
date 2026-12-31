//! Captures of the kit, the bar and its popups in both themes. They change
//! the global theme, so they run alone:
//! `scripts/dev/cargo-prueba test --lib bar_shots -- --ignored --test-threads 1`
//! (writes `target/notch/`).

use serde_json::json;

use super::kit::{self as k, g};
use super::super::settings::contrast;
use super::Msg;
use crate::settings::{self as cfg, Settings, Val};
use crate::theme::{self, Theme};
use crate::ui::{self, scale::Scale, Align, Color, Edges, Element, FontWeight, Screen};

const SCALE: f32 = 1.6;
pub(super) const COVER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/wallpapers/drawn-1.jpg");

pub(super) fn save(name: &str, el: Element<Msg>, w: u32, h: u32, pointer: Option<(f32, f32)>) {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/notch");
    let path = dir.join(format!("{name}.png"));
    ui::render_to_png_scaled(el, w, h, Scale::new(SCALE), pointer, &path).unwrap();
}

pub(super) fn themes(mut shot: impl FnMut(&str)) {
    for (t, name) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
        theme::set(t);
        shot(name);
    }
    theme::set(Theme::Dark);
}

fn on(back: Color, el: Element<Msg>) -> Element<Msg> {
    ui::column(vec![el.expand(true)]).with(|s| {
        s.background = Some(back);
        s.color = Some(k::text());
        s.font = Some(ui::Font::Condensed);
        s.font_size = Some(k::BODY);
        s.padding = Edges::all(24.0);
    })
}

/// Every piece of the kit on one sheet.
fn sheet() -> Element<Msg> {
    let msg = || Msg::BarToggle;
    let sliders = k::card(
        ui::column(vec![
            ui::row(vec![k::glyph(g::SPEAKER, k::ICON), k::slider(0.62, |_| Msg::BarToggle), k::bold("62%")]).spacing(12.0),
            ui::row(vec![k::glyph(g::MIC, k::ICON), k::slider(0.0, |_| Msg::BarToggle), k::bold("0%")]).spacing(12.0),
            ui::row(vec![k::glyph(g::SUN, k::ICON), k::slider(1.0, |_| Msg::BarToggle), k::bold("100%")]).spacing(12.0),
        ])
        .spacing(12.0),
        16.0,
    );
    let buttons = ui::row(vec![
        k::button(g::POWER, true, 48.0, msg()),
        k::button(g::POWER, false, 48.0, msg()),
        k::ghost(g::POWER, false, 48.0, msg()),
    ])
    .spacing(k::GAP);
    let item = |title: &str, sub: &str, on: bool| {
        let sub = k::label(sub.to_owned(), k::SMALL, FontWeight::Normal);
        k::row(
            vec![
                k::glyph(g::CLIPBOARD, k::BIG),
                ui::column(vec![k::bold(title.to_owned()), if on { sub } else { k::dim(sub) }]).valign(Align::Center),
            ],
            on,
            48.0,
            Msg::BarToggle,
        )
    };
    let long = (1..12).map(|i| k::body(format!("Line {i}"))).collect();
    let list = ui::column(vec![
        k::search("notch/launcher", "", g::MAGNIFIER, "Search"),
        item("Zen Browser", "Web", true),
        item("Obsidian", "Notes", false),
        k::card(k::scroll("kit", ui::column(long).spacing(4.0)).with(|s| s.height = Some(72.0)), 12.0),
    ])
    .spacing(4.0);
    let data = ui::column(vec![
        k::divider("System"),
        k::hline(),
        ui::row(
            [k::accent(), k::pink(), k::red(), k::green(), k::yellow(), k::sky(), k::text2(), k::text3()]
                .into_iter()
                .map(|c| k::bold("Color").with(|s| s.color = Some(c)))
                .collect(),
        )
        .spacing(12.0),
        k::meter(0.4, k::pink()),
        k::meter(1.0, k::sky()),
    ])
    .spacing(12.0);
    let left = ui::column(vec![sliders, buttons]).spacing(16.0).with(|s| s.width = Some(440.0));
    let right = ui::column(vec![list, data]).spacing(16.0).expand(true);
    ui::row(vec![left, right]).spacing(24.0)
}

#[test]
#[ignore = "changes the global theme; writes target/notch"]
fn bar_shots_kit() {
    themes(|t| {
        save(&format!("kit-{t}"), on(k::bg(), sheet()), 960, 520, Some((90.0, 90.0)));
        // Every color of text reads on every ground it goes on.
        let inks = [k::text(), k::text2(), k::accent_ink(), k::pink(), k::red(), k::green(), k::yellow(), k::sky()];
        for back in [k::bg(), k::pane()] {
            for ink in inks {
                assert!(contrast(ink, back) >= 4.5, "{t} {ink:?} on {back:?}: {:.2}", contrast(ink, back));
            }
        }
        for (ink, back) in [(k::text(), k::common()), (k::text(), k::common_hover()), (k::text2(), k::common()), (k::on_accent(), k::accent())] {
            assert!(contrast(ink, back) >= 4.5, "{t} {ink:?} on {back:?}: {:.2}", contrast(ink, back));
        }
    });
}

/// The bar with data of a normal day.
pub(super) fn app() -> super::super::ShellApp {
    let mut app = crate::views::pildora::shots::app_12a();
    let mut s = Settings::builtin();
    s.set("general.language", Val::Str("en".into())).unwrap();
    s.set("bar.clock_format", Val::Str("%I:%M %p".into())).unwrap();
    s.set("notch.enabled", Val::Str("on".into())).unwrap();
    cfg::install(s);
    let t = &mut app.st.topics;
    t.insert("sys", json!({"clock": {"hour": "21", "minutes": "57"}, "battery": {"percent": 29, "status": "Charging", "on_ac": true, "seconds_remaining": 2280}}));
    t.insert("weather", json!({"code": 0, "is_day": true, "temp": 21}));
    t.insert("notifications", json!({"count": 0, "dnd": {"enabled": false}}));
    t.insert("media", json!({"preferred": {}, "players": []}));
    app
}

pub(super) fn song(cover: &str) -> serde_json::Value {
    json!({"name": "spotify", "title": "Nothing Else Matters", "artist": "Metallica", "status": "Playing", "cover": cover,
           "canNext": true, "canPrev": true, "length": 388})
}

/// `window` over the wallpaper.
fn over(app: &super::super::ShellApp, window: &str, w: u32, h: u32) -> Element<Msg> {
    let el = ui::App::view(app, window, Screen { width: w, height: 1280 });
    let back = ui::column(vec![]).with(|s| s.background = Some(Color::hex(0x6fae8c)));
    ui::overlay(vec![back, ui::column(vec![el]).halign(Align::Fill).with(|s| s.height = Some(h as f32))])
}

#[test]
#[ignore = "changes the global theme; writes target/notch"]
fn bar_shots_bar() {
    themes(|t| {
        let mut app = app();
        // The launcher's icon is made on a thread.
        let _ = ui::App::view(&app, super::BAR, Screen { width: 2048, height: 1280 });
        std::thread::sleep(std::time::Duration::from_millis(300));
        let shot = |app: &super::super::ShellApp, name: &str, w: u32| {
            ui::tween::forget(super::BAR);
            save(&format!("bar-{name}-{t}"), over(app, super::BAR, w, 44), w, 44, None);
        };
        for w in [1024, 1280, 1600, 2048, 2560] {
            shot(&app, &w.to_string(), w);
        }
        for (n, code, day) in [("sky-a", 0, false), ("sky-b", 2, true), ("sky-c", 2, false), ("sky-d", 63, true), ("sky-e", 95, true), ("sky-f", 73, true), ("sky-g", 45, true)] {
            app.st.topics.insert("weather", json!({"code": code, "is_day": day}));
            shot(&app, n, 1600);
        }
        app.st.notch.pop = Some(super::Pop::Battery);
        app.st.open.insert(super::POP);
        app.st.topics.insert("media", json!({"preferred": song(COVER), "players": []}));
        app.st.topics.insert("media_positions", json!({"spotify": {"position": 141}}));
        app.st.topics.insert("notifications", json!({"count": 3, "dnd": {"enabled": false}}));
        shot(&app, "playing", 1600);
        app.st.open.clear();
        app.update_msg(Msg::Notch(super::Act::Bar(super::bar::Act::Reach(String::new(), true))));
        app.st.topics.insert("sys", json!({"battery": {"percent": 12, "status": "Discharging"}}));
        shot(&app, "over", 1600);
        app.update_msg(Msg::Notch(super::Act::Bar(super::bar::Act::Over(String::new(), false))));
        let until = chrono::Utc::now().timestamp_millis() + 754_000;
        app.st.topics.insert("activity", json!({"items": [
            {"id": "timer", "icon": "\u{e492}", "until": until, "tint": "pink"},
            {"id": "copy", "icon": g::CLIPBOARD, "progress": 0.6, "tint": "green"}]}));
        app.st.topics.insert("sys", json!({"battery": {"percent": 100, "status": "Full"}}));
        shot(&app, "busy", 1600);
    });
    cfg::install(Settings::builtin());
}

/// The two popups under their pills.
#[test]
#[ignore = "changes the global theme; writes target/notch"]
fn bar_shots_pops() {
    themes(|t| {
        let mut app = app();
        let shot = |app: &mut super::super::ShellApp, name: &str, pop: super::Pop, h: u32| {
            app.st.notch.pop = Some(pop);
            app.st.open.insert(super::POP);
            ui::tween::forget(super::BAR);
            ui::tween::forget(super::POP);
            let (w, screen) = (900, Screen { width: 900, height: 1280 });
            let back = ui::column(vec![]).with(|s| s.background = Some(Color::hex(0x6fae8c)));
            let layer = |win: &str, h: f32| ui::column(vec![ui::App::view(app, win, screen)]).valign(Align::Start).with(|s| s.height = Some(h));
            let el = ui::overlay(vec![back, layer(super::BAR, 44.0), layer(super::POP, h as f32)]);
            save(&format!("pop-{name}-{t}"), el, w, h, None);
        };
        app.st.topics.insert("power", json!({"available": true, "profile": "balanced", "profiles": ["power-saver", "balanced", "performance"]}));
        shot(&mut app, "battery", super::Pop::Battery, 180);
        for (n, percent, status) in [("a", 48, "Charging"), ("b", 62, "Charging"), ("c", 97, "Charging"), ("d", 9, "Discharging")] {
            app.st.topics.insert("sys", json!({"battery": {"percent": percent, "status": status}}));
            app.st.open.clear();
            ui::tween::forget(super::BAR);
            save(&format!("cell-{n}-{t}"), over(&app, super::BAR, 1600, 44), 1600, 44, None);
        }
        app.st.topics.insert("sys", json!({"clock": {"hour": "21", "minutes": "57"},
            "battery": {"percent": 74, "status": "Discharging", "on_ac": false, "seconds_remaining": 11520, "watts": 14.2, "health": 93}}));
        shot(&mut app, "battery-full", super::Pop::Battery, 200);
        app.st.topics.insert("volume", json!({"level": 45, "muted": false, "mute": {"state": "off"}}));
        app.st.topics.insert("brightness", json!({"level": 80}));
        let dev = |n: &str, d: &str, bt: bool| json!({"name": n, "description": d, "volume": 33, "muted": false, "bluetooth": bt});
        app.st.topics.insert("audio_devices", json!({"available": true, "default_sink": "a", "default_source": "m",
            "sinks": [dev("a", "Ryzen HD Audio Controller Analog Stereo", false), dev("b", "WH-1000XM4", true)],
            "sources": [dev("m", "Internal microphone", false)],
            "apps": [{"index": 1, "app": "Spotify", "volume": 80, "muted": false}, {"index": 2, "app": "Zen Browser", "volume": 100, "muted": true}]}));
        shot(&mut app, "controls", super::Pop::Controls, 420);
        app.st.topics.insert("volume", json!({"level": 45, "muted": true, "mute": {"state": "on"}}));
        app.update_msg(Msg::Notch(super::Act::PopControls(super::pop_controls::Act::Pick(super::pop_controls::Side::Output))));
        shot(&mut app, "controls-open", super::Pop::Controls, 480);
    });
    cfg::install(Settings::builtin());
}
