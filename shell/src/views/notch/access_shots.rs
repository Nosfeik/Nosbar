//! What the bar draws with bigger text and with more contrast, in pictures:
//! `SHOTS=DIR scripts/dev/cargo-prueba test --profile prueba --lib access_shots -- --ignored --test-threads 1`.

use super::super::App;
use crate::settings::{self as cfg, Settings};
use crate::theme::{self, ColorStyle, Theme};
use crate::ui::{self, scale::Scale, tween, Screen};

const SHOWN: [&str; 12] = ["bar", "tucked bar", "widgets", "launcher", "wifi", "battery", "clock", "note", "osd", "settings general", "settings sound", "tools"];

#[test]
#[ignore = "writes pictures"]
fn access_shots() {
    let dir = std::path::PathBuf::from(std::env::var("SHOTS").expect("SHOTS"));
    std::fs::create_dir_all(&dir).unwrap();
    let only = std::env::var("ONLY").unwrap_or_default();
    let monitor = ui::Rect { x: 0, y: 0, w: 2560, h: 1600 };
    for own in [1.0f32, 1.25] {
        for (theme, dark) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
            for (percent, contrast) in [(100, false), (112, false), (125, false), (150, false), (100, true), (150, true)] {
                ui::scale::set_text(percent);
                theme::set_contrast(contrast);
                let scale = Scale::output(own).reading(monitor);
                let screen = scale.screen(Screen { width: monitor.w, height: monitor.h });
                super::scales::each_on(screen, |name, app, window, size| {
                    let Some(what) = name.strip_prefix("es bar_top ").filter(|w| SHOWN.contains(w)) else { return };
                    let file = format!("{}-{dark}-{own}-{percent}{}.png", what.replace(' ', "-"), if contrast { "-contrast" } else { "" });
                    if !file.contains(&only) {
                        return;
                    }
                    theme::scoped(Some((theme, ColorStyle::Nosbar)));
                    let el = ui::scale::viewing(scale, || tween::at_rest(|| App::view(app, window, screen)));
                    let pm = ui::render_pixmap_scaled(el, size.0 as u32, size.1 as u32, scale).unwrap();
                    pm.save_png(dir.join(file)).unwrap();
                    theme::scoped(Some((Theme::Dark, ColorStyle::Nosbar)));
                });
            }
        }
    }
    ui::scale::set_text(100);
    theme::set_contrast(false);
    cfg::install(Settings::builtin());
}
