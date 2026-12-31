//! Captures of what must not move and of some pildora pieces. Each one
//! stacks the states of one change, cropped to the part that matters.
//! Changes the global theme: run alone,
//! `scripts/dev/cargo-prueba test --lib visual_shots -- --ignored --test-threads 1`
//! (writes `target/visual/`).

use serde_json::json;
use tiny_skia::Pixmap;

use super::{BarPos, ShellApp};
use crate::settings::{self as cfg, Settings, Val};
use crate::theme::{self, ColorStyle, Theme};
use crate::ui::{self, App, Screen};

const W: u32 = 1600;
const H: u32 = 1000;

fn render(app: &ShellApp, window: &str, w: u32, h: u32) -> Pixmap {
    let el = App::view(app, window, Screen { width: W, height: H });
    let backdrop = ui::overlay(vec![ui::spacer().with(|s| s.background = Some(ui::Color::hex(0x3a3d44))), el]);
    ui::render_pixmap_scaled(backdrop, w, h, ui::scale::Scale::default()).unwrap()
}

/// The states one under the other, each cropped to `(x, y, w, h)`, 6 px apart.
fn stack(states: &[Pixmap], (x, y, w, h): (u32, u32, u32, u32)) -> Pixmap {
    let n = states.len() as u32;
    let mut out = Pixmap::new(w, n * h + (n - 1) * 6).unwrap();
    out.fill(tiny_skia::Color::from_rgba8(0xff, 0x00, 0xff, 255));
    for (i, pm) in states.iter().enumerate() {
        let crop = pm.clone_rect(tiny_skia::IntRect::from_xywh(x as i32, y as i32, w, h).unwrap()).unwrap();
        out.draw_pixmap(0, (i as u32 * (h + 6)) as i32, crop.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
    }
    out
}

fn style(app: &mut ShellApp, style: ColorStyle) {
    let mut s = Settings::builtin();
    s.set("bar.style", Val::Str(style.as_str().into())).unwrap();
    cfg::install(s);
    theme::set_style(style);
    theme::set(Theme::Dark);
    app.st.pos = BarPos::Left;
}

#[test]
#[ignore = "changes the global theme; writes target/visual"]
fn visual_shots() {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/visual");
    std::fs::create_dir_all(&out).unwrap();
    let save = |name: &str, pm: Pixmap| pm.save_png(out.join(format!("{name}.png"))).unwrap();
    let mut app = super::regress_shots::app();

    // Pildora panel: Wi-Fi on, then off (the rows under it used to jump).
    style(&mut app, ColorStyle::Pildora);
    app.st.open.insert("quicksettings");
    let on = render(&app, "quicksettings", 560, 760);
    let sys = app.st.topics["sys"].clone();
    app.st.topics.get_mut("sys").unwrap()["network"] = json!({"type": "none"});
    app.st.topics.insert("wifi", json!({"available": true, "enabled": false, "networks": []}));
    let off = render(&app, "quicksettings", 560, 760);
    app.st.topics.insert("sys", sys.clone());
    app.st.topics.insert("wifi", json!({"available": true, "enabled": true, "networks": []}));
    let (a, b) = (on.clone(), off.clone());
    let mut side = Pixmap::new(2 * 480 + 6, 640).unwrap();
    side.fill(tiny_skia::Color::from_rgba8(0xff, 0x00, 0xff, 255));
    for (i, pm) in [a, b].iter().enumerate() {
        let crop = pm.clone_rect(tiny_skia::IntRect::from_xywh(70, 0, 480, 640).unwrap()).unwrap();
        side.draw_pixmap(i as i32 * 486, 0, crop.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
    }
    save("panel-wifi", side);
    app.st.open.clear();

    // Pildora top bar: 08:49 and 80 %, then 01:11 and 100 % (the end of
    // the bar used to shift).
    app.st.pos = BarPos::Top;
    let a = render(&app, "bar_top", W, 80);
    app.st.topics.get_mut("sys").unwrap()["clock"] = json!({"hour": "13", "minutes": "11"});
    app.st.topics.get_mut("sys").unwrap()["battery"]["percent"] = json!(100);
    let b = render(&app, "bar_top", W, 80);
    save("barra-arriba-reloj", stack(&[a, b], (900, 0, 700, 80)));
    app.st.topics.insert("sys", sys.clone());

    // Pildora bars with the tray and a recording.
    let item = |id: &str, icon: &str| json!({"id": id, "service": format!(":1.{id}"), "path": "/StatusNotifierItem",
        "title": id, "status": "Active", "icon": {"name": icon}});
    app.st.topics.insert("tray", json!({"items": [item("1", "telegram"), item("2", "nm-applet")]}));
    app.st.topics.insert("recording", json!({"active": true, "elapsed": 135}));
    app.st.pos = BarPos::Left;
    let left = render(&app, "bar_left", 80, H);
    app.st.open.insert("systray");
    let left_open = render(&app, "bar_left", 80, H);
    app.st.open.clear();
    let mut both = Pixmap::new(2 * 80 + 6, H).unwrap();
    both.fill(tiny_skia::Color::from_rgba8(0xff, 0x00, 0xff, 255));
    for (i, pm) in [left, left_open].iter().enumerate() {
        both.draw_pixmap(i as i32 * 86, 0, pm.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
    }
    save("barra-izquierda-bandeja-grabacion", both);
    app.st.pos = BarPos::Top;
    let top = render(&app, "bar_top", W, 80);
    save("barra-arriba-bandeja-grabacion", stack(&[top], (0, 0, W, 80)));
    app.st.topics.remove("tray");
    app.st.topics.remove("recording");

    // Aylur and Midnight top bar: 80 % then 100 % (the indicators before
    // the battery used to shift).
    for st in [ColorStyle::Aylur, ColorStyle::Midnight] {
        style(&mut app, st);
        app.st.pos = BarPos::Top;
        let h = super::top_dock() as u32;
        let a = render(&app, "bar_top", W, h);
        app.st.topics.get_mut("sys").unwrap()["battery"]["percent"] = json!(100);
        let b = render(&app, "bar_top", W, h);
        app.st.topics.insert("sys", sys.clone());
        save(&format!("{}-arriba-bateria", st.as_str()), stack(&[a, b], (1100, 0, 500, h)));
    }

    theme::set(Theme::Dark);
    theme::set_style(ColorStyle::Aylur);
    cfg::install(Settings::builtin());
}

fn side_by_side(states: &[Pixmap]) -> Pixmap {
    let w: u32 = states.iter().map(Pixmap::width).sum::<u32>() + 6 * (states.len() as u32 - 1);
    let h = states.iter().map(Pixmap::height).max().unwrap();
    let mut out = Pixmap::new(w, h).unwrap();
    out.fill(tiny_skia::Color::from_rgba8(0xff, 0x00, 0xff, 255));
    let mut x = 0;
    for pm in states {
        out.draw_pixmap(x, 0, pm.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
        x += pm.width() as i32 + 6;
    }
    out
}

/// Tray icons, the wallpaper in use and popups in English: `scripts/dev/cargo-prueba test --lib f4_shots -- --ignored
/// --test-threads 1` (writes `target/visual/f4-*`).
#[test]
#[ignore = "changes the global theme; writes target/visual"]
fn f4_shots() {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/visual");
    std::fs::create_dir_all(&out).unwrap();
    let save = |name: &str, pm: Pixmap| pm.save_png(out.join(format!("f4-{name}.png"))).unwrap();
    let mut app = super::regress_shots::app();

    // A white tray icon with a red dot (Telegram-like), one missing
    // from every theme and a colored one, in dark and in light.
    let white = out.join("f4-white-icon.png");
    let px: Vec<u8> = (0..32 * 32)
        .flat_map(|i| {
            let (x, y) = ((i % 32) as i32 - 16, (i / 32) as i32 - 16);
            match (x * x + y * y, (x - 9) * (x - 9) + (y + 9) * (y + 9)) {
                (_, d) if d < 30 => [230, 40, 50, 255],
                (r, _) if r < 200 => [250, 250, 250, 255],
                _ => [0, 0, 0, 0],
            }
        })
        .collect();
    image::save_buffer(&white, &px, 32, 32, image::ColorType::Rgba8).unwrap();
    let items = json!({"items": [
        {"id": "1", "service": ":1.1", "path": "/a", "title": "Telegram", "status": "Active", "icon": {"png_path": white}},
        {"id": "2", "service": ":1.2", "path": "/b", "title": "obs", "status": "Active", "icon": {"name": "no-such-icon-xyz"}},
        {"id": "3", "service": ":1.3", "path": "/c", "title": "Steam", "status": "Active", "icon": {"name": "steam"}}]});
    for st in [ColorStyle::Pildora, ColorStyle::Aylur] {
        style(&mut app, st);
        app.st.topics.insert("tray", items.clone());
        app.st.open.insert("systray");
        let mut shots = Vec::new();
        for th in [Theme::Dark, Theme::Light] {
            theme::set(th);
            let pm = render(&app, "systray", W, H);
            let key = super::tray::PANEL;
            let el = App::view(&app, "systray", Screen { width: W, height: H });
            let (x, y, w, h) = crate::ui::probe::Probe::new().rect_of(&el, W as f32, H as f32, key).unwrap();
            let r = tiny_skia::IntRect::from_xywh(x as i32 - 16, y as i32 - 16, w as u32 + 32, h as u32 + 32).unwrap();
            shots.push(pm.clone_rect(r).unwrap());
        }
        theme::set(Theme::Dark);
        app.st.open.clear();
        app.st.topics.remove("tray");
        save(&format!("bandeja-{}", st.as_str()), side_by_side(&shots));
    }

    // The wallpaper in use inside its ring at 1.6.
    for st in [ColorStyle::Pildora, ColorStyle::Aylur] {
        style(&mut app, st);
        app.st.open.insert("wallpapers");
        let el = App::view(&app, "wallpapers", Screen { width: W, height: H });
        let backdrop = ui::overlay(vec![ui::spacer().with(|s| s.background = Some(ui::Color::hex(0x3a3d44))), el]);
        let pm = ui::render_pixmap_scaled(backdrop, W, H, ui::scale::Scale::new(1.6)).unwrap();
        save(&format!("wallpapers-1.6-{}", st.as_str()), pm);
        app.st.open.clear();
    }

    // Popups in English.
    let mut en = Settings::builtin();
    en.set("general.language", Val::Str("en".into())).unwrap();
    for (st, window, w, h) in [
        (ColorStyle::Pildora, "calendar", 560, 1000),
        (ColorStyle::Pildora, "keyboard", 560, 700),
        (ColorStyle::Pildora, "clipboard", 1600, 1000),
        (ColorStyle::Pildora, "rog", 1600, 1000),
        (ColorStyle::Aylur, "quicksettings", 700, 1000),
        (ColorStyle::Aylur, "calendar", 700, 1000),
        (ColorStyle::Aylur, "clipboard", 1600, 1000),
    ] {
        style(&mut app, st);
        let mut s = en.clone();
        s.set("bar.style", Val::Str(st.as_str().into())).unwrap();
        cfg::install(s);
        app.st.open.insert(window);
        save(&format!("en-{}-{window}", st.as_str()), render(&app, window, w, h));
        app.st.open.clear();
    }

    theme::set(Theme::Dark);
    theme::set_style(ColorStyle::Aylur);
    cfg::install(Settings::builtin());
}
