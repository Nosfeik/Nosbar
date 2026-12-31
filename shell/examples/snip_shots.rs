//! The capture bar (photo, video with each audio choice, the mode menu) and
//! the bar's red recording indicator, dark and light, at 1.6x, over a dimmed
//! wallpaper like the frozen screen under the overlay.
//!
//!     cargo run --release --example snip_shots -- [out dir]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use nosbar::settings::{self, Settings, Val};
use nosbar::theme::{self, Theme};
use nosbar::ui::scale::Scale;
use nosbar::ui::{render_to_png_scaled, Screen};
use nosbar::views::{bar, snip, BarPos, State};
use image::{imageops, Rgba, RgbaImage};
use serde_json::json;

const SCALE: f32 = 1.6;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn state(pos: BarPos, w: u32, h: u32) -> State {
    let mut topics = HashMap::new();
    for name in nosbar::bus::TOPICS {
        let p = root().join(format!("reference/topics/{name}.json"));
        if let Some(v) = std::fs::read_to_string(&p).ok().and_then(|s| serde_json::from_str(&s).ok()) {
            topics.insert(*name, v);
        }
    }
    State {
        pos,
        screen: Screen { width: w, height: h },
        topics,
        open: HashSet::new(),
        launcher_query: String::new(),
        clipboard_query: String::new(),
        notch: Default::default(),
        ui: HashMap::new(),
    }
}

fn configure(system: bool, mic: bool) {
    let mut s = Settings::builtin();
    s.set("general.language", Val::Str("en".into())).unwrap();
    s.set("other.capture_system_audio", Val::Bool(system)).unwrap();
    s.set("other.capture_mic", Val::Bool(mic)).unwrap();
    settings::install(s);
}

/// The wallpaper, cropped and dimmed 45 % like the overlay.
fn backdrop(w: u32, h: u32) -> RgbaImage {
    let wall = root().join("testdata/wallpapers/drawn-7.jpg");
    let mut img = image::open(&wall)
        .map(|i| i.resize_to_fill(w, h, imageops::FilterType::Triangle).to_rgba8())
        .unwrap_or_else(|_| RgbaImage::from_pixel(w, h, Rgba([90, 100, 120, 255])));
    for p in img.pixels_mut() {
        for c in &mut p.0[..3] {
            *c = (*c as f32 * 0.55).round() as u8;
        }
    }
    img
}

fn over_backdrop(png: &Path) -> Result<(), String> {
    let fg = image::open(png).map_err(|e| e.to_string())?.to_rgba8();
    let mut bg = backdrop(fg.width(), fg.height());
    imageops::overlay(&mut bg, &fg, 0, 0);
    bg.save(png).map_err(|e| e.to_string())
}

fn main() -> Result<(), String> {
    let out = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("target/shots/snip"));
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    std::env::set_var("NOSBAR_ASSETS", root().join("../eww/assets"));
    let scale = Scale::new(SCALE);
    let (w, h) = (760, 300);
    for (theme_name, t) in [("dark", Theme::Dark), ("light", Theme::Light)] {
        theme::set(t);
        let cases: [(&str, i64, bool, bool, bool); 6] = [
            ("photo", 0, false, true, false),
            ("photo_menu", 0, true, true, false),
            ("video_none", 1, false, false, false),
            ("video_system", 1, false, true, false),
            ("video_mic", 1, false, false, true),
            ("video_both", 1, false, true, true),
        ];
        for (name, kind, menu, system, mic) in cases {
            configure(system, mic);
            let mut st = state(BarPos::Left, w, h);
            st.ui.insert("snip_kind", kind);
            st.ui.insert("snip_menu", i64::from(menu));
            let path = out.join(format!("bar_{name}_{theme_name}.png"));
            render_to_png_scaled(snip::view(&st, st.screen), w, h, scale, None, &path)?;
            over_backdrop(&path)?;
            println!("wrote {}", path.display());
        }
        // The indicator in both bars while a video records (1:23).
        configure(true, false);
        for (pos, file, bw, bh) in [(BarPos::Left, "indicator_left", 61, 840), (BarPos::Top, "indicator_top", 1566, 35)] {
            let mut st = state(pos, 1566, 840);
            st.topics.insert("recording", json!({"active": true, "elapsed": 83}));
            let el = if pos == BarPos::Left { bar::vertical(&st) } else { bar::horizontal(&st) };
            let path = out.join(format!("{file}_{theme_name}.png"));
            render_to_png_scaled(el, bw, bh, scale, None, &path)?;
            let img = image::open(&path).map_err(|e| e.to_string())?.to_rgba8();
            // The part of the bar with the indicator.
            let crop = if pos == BarPos::Left {
                imageops::crop_imm(&img, 0, 0, img.width(), img.height() * 2 / 5).to_image()
            } else {
                imageops::crop_imm(&img, 0, 0, img.width() * 2 / 5, img.height()).to_image()
            };
            let mut bg = backdrop(crop.width(), crop.height());
            imageops::overlay(&mut bg, &crop, 0, 0);
            bg.save(&path).map_err(|e| e.to_string())?;
            println!("wrote {}", path.display());
        }
    }
    Ok(())
}
