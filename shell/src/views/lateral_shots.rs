//! The side bar beside the top bar with the notch, composed on a wallpaper
//! as GNOME places the windows: `scripts/dev/cargo-prueba test --lib lateral_shots -- --ignored
//! --test-threads 1` writes `target/lateral/`. `LATERAL=words` renders only
//! the shots whose name has them all. Changes the global theme: run alone.

use tiny_skia::{Pixmap, PixmapPaint, Transform};

use super::{notch, BarPos, ShellApp};
use crate::settings::{self as cfg, Settings};
use crate::theme::{self, ColorStyle, Theme};
use crate::ui::{self, scale::Scale, App, Edge, Screen, WindowKind};

/// The laptop at 1.25.
const SCREEN: Screen = Screen { width: 2048, height: 1280 };

fn wallpaper(w: u32, h: u32) -> Pixmap {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/wallpapers/drawn-1.jpg");
    let img = image::open(file).unwrap().resize_to_fill(w, h, image::imageops::FilterType::Triangle).to_rgba8();
    Pixmap::from_vec(img.into_raw(), tiny_skia::IntSize::from_wh(w, h).unwrap()).unwrap()
}

fn compose(app: &ShellApp, screen: Screen, scale: f32) -> Pixmap {
    let px = |v: f32| (v * scale).round();
    let mut out = wallpaper(px(screen.width as f32) as u32, px(screen.height as f32) as u32);
    for w in app.windows() {
        let (x, y, area, factor) = match w.kind {
            WindowKind::Dock { edge, thickness, start, .. } => {
                let (sw, sh, t, s) = (screen.width, screen.height, thickness, start);
                let f = if w.name == notch::BAR { 1.0 } else { super::bar_factor() };
                match edge {
                    Edge::Left => (0, s, Screen { width: t, height: sh - s }, f),
                    Edge::Right => (sw - t, s, Screen { width: t, height: sh - s }, f),
                    Edge::Top => (0, 0, Screen { width: sw, height: t }, f),
                    Edge::Bottom => (0, sh - t, Screen { width: sw, height: t }, f),
                }
            }
            _ => (0, 0, screen, 1.0),
        };
        let el = App::view(app, &w.name, area);
        let (lw, lh) = ((area.width as f32 / factor).ceil() as u32, (area.height as f32 / factor).ceil() as u32);
        let pm = ui::render_pixmap_scaled(el, lw, lh, Scale::output(scale).times(factor)).unwrap();
        out.draw_pixmap(px(x as f32) as i32, px(y as f32) as i32, pm.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    }
    out
}

#[test]
#[ignore = "changes the global theme; writes target/lateral"]
fn lateral_shots() {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/lateral");
    std::fs::create_dir_all(&out).unwrap();
    let only = std::env::var("LATERAL").unwrap_or_default();
    let mut app = super::regress_shots::app();
    app.bar_open = true;
    app.st.screen = SCREEN;
    // `LATERAL_SET="bar.power=on bar.tray=on"` tries other settings.
    let more = std::env::var("LATERAL_SET").unwrap_or_default();
    let windows = ["", "quicksettings", "media", "calendar", "systray", "tray_menu", "keyboard", "display", "rog", "settings", "osd"];
    for style in ColorStyle::NAMES {
        for th in [Theme::Dark, Theme::Light] {
            for size in cfg::SIZES {
                for pos in ["left", "right", "bottom"] {
                    for window in windows {
                        let name = format!("{style}-{}-{size}-{pos}-{}", th.as_str(), if window.is_empty() { "bar" } else { window });
                        if only.split_whitespace().any(|w| !name.contains(w)) {
                            continue;
                        }
                        let mut s = Settings::builtin();
                        let set = [("notch.enabled", "on"), ("bar.style", style), ("bar.size", size), ("general.language", "en")];
                        for (k, v) in set.into_iter().chain(more.split_whitespace().filter_map(|w| w.split_once('='))) {
                            s.set_cli(k, v).unwrap();
                        }
                        theme::set_style(s.style());
                        cfg::install(s);
                        theme::set(th);
                        app.st.pos = BarPos::parse(pos).unwrap().shown();
                        app.st.open.clear();
                        app.osd_visible = window == "osd";
                        app.st.open.extend(super::POPUPS.iter().copied().find(|p| *p == window));
                        compose(&app, SCREEN, 1.25).save_png(out.join(format!("{name}.png"))).unwrap();
                    }
                }
            }
        }
    }
    theme::set(Theme::Dark);
    theme::set_style(ColorStyle::Aylur);
    cfg::install(Settings::builtin());
}
