//! The date menu with the system pills, offscreen, in Aylur dark, Aylur
//! light and Midnight, each with the normal and the stress values of the
//! design ("06 Píldoras").
//!
//!     cargo run --release --example sys_pills -- [out dir] [design.png]
//!
//! Writes `calendar_<theme>_<state>.png` at 1.6x (the laptop) and
//! `board.png`: the bottom of each panel at 1x laid out like the design's
//! board, with the design on the left when its PNG is given.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use nosbar::bus::TOPICS;
use nosbar::theme::{self, ColorStyle, Theme};
use nosbar::ui::scale::Scale;
use nosbar::ui::{render_to_png_scaled, Screen};
use nosbar::views::{popups, BarPos, State};
use image::{imageops, Rgba, RgbaImage};
use serde_json::{json, Value};

const W: u32 = 1566;
const H: u32 = 840;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn state(sys: Value) -> State {
    let mut topics = HashMap::new();
    for name in TOPICS {
        let p = root().join(format!("reference/topics/{name}.json"));
        if let Some(v) = std::fs::read_to_string(&p)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        {
            topics.insert(*name, v);
        }
    }
    let base = topics.entry("sys").or_insert(json!({}));
    for (k, v) in sys.as_object().into_iter().flatten() {
        base[k] = v.clone();
    }
    // The design's panels end with the pills.
    topics.insert("weather", Value::Null);
    State {
        notch: Default::default(),
        pos: BarPos::Left,
        screen: Screen {
            width: W,
            height: H,
        },
        topics,
        open: HashSet::new(),
        launcher_query: String::new(),
        clipboard_query: String::new(),
        ui: HashMap::new(),
    }
}

/// Bounding box of the opaque panel background.
fn panel(img: &RgbaImage, bg: [u8; 3]) -> Option<(u32, u32, u32, u32)> {
    let mut b: Option<(u32, u32, u32, u32)> = None;
    for (x, y, p) in img.enumerate_pixels() {
        if p[3] == 255 && p[0] == bg[0] && p[1] == bg[1] && p[2] == bg[2] {
            b = Some(match b {
                None => (x, y, x, y),
                Some((a, c, d, e)) => (a.min(x), c.min(y), d.max(x), e.max(y)),
            });
        }
    }
    b
}

fn render(sys: &Value, scale: f32, file: &PathBuf) -> Result<RgbaImage, String> {
    let st = state(sys.clone());
    let (w, h) = ((W as f32 * scale) as u32, (H as f32 * scale) as u32);
    render_to_png_scaled(popups::calendar(&st), w, h, Scale::new(scale), None, file)?;
    Ok(image::open(file).map_err(|e| e.to_string())?.to_rgba8())
}

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let out = args
        .next()
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("target/shots/sys_pills"));
    let design = args.next().map(PathBuf::from);
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    std::env::set_var("NOSBAR_ASSETS", root().join("../eww/assets"));

    let states = [
        (
            "normal",
            json!({"cpu": 8.0, "ram": 34.0, "disk": 56.0, "ram_used": "5.2G", "ram_total": "15G",
                   "disk_used": "260G", "disk_total": "468G",
                   "battery": {"percent": 100.0, "status": "Charging", "seconds_remaining": null}}),
        ),
        (
            "stress",
            json!({"cpu": 92.0, "ram": 34.0, "disk": 56.0, "ram_used": "5.2G", "ram_total": "15G",
                   "disk_used": "260G", "disk_total": "468G",
                   "battery": {"percent": 15.0, "status": "Discharging", "seconds_remaining": 2700}}),
        ),
    ];
    let themes = [
        ("dark", Theme::Dark, ColorStyle::Aylur),
        ("light", Theme::Light, ColorStyle::Aylur),
        ("midnight", Theme::Dark, ColorStyle::Midnight),
    ];

    // The design's board: 890 wide, panels 401 x 76 at x = 28 and 461,
    // rows from y = 74 every 96 px.
    let mut board = RgbaImage::from_pixel(890, 370, Rgba([0x0c, 0x0c, 0x0d, 255]));
    for (row, (name, mode, style)) in themes.iter().enumerate() {
        theme::set(*mode);
        theme::set_style(*style);
        let bg = theme::bg();
        for (col, (state, sys)) in states.iter().enumerate() {
            render(sys, 1.6, &out.join(format!("calendar_{name}_{state}.png")))?;
            let tmp = out.join(".sys_pills_1x.png");
            let img = render(sys, 1.0, &tmp)?;
            let _ = std::fs::remove_file(&tmp);
            let (x0, _, x1, y1) =
                panel(&img, [bg.r, bg.g, bg.b]).ok_or("no panel in the render")?;
            let crop = imageops::crop_imm(&img, x0, y1 + 1 - 76, x1 + 1 - x0, 76).to_image();
            println!("{name:>8} {state:<6} panel {}x.. at ({x0}, ..)", x1 + 1 - x0);
            imageops::overlay(
                &mut board,
                &crop,
                28 + col as i64 * 433,
                74 + row as i64 * 96,
            );
        }
    }
    theme::set(Theme::Dark);
    theme::set_style(ColorStyle::Aylur);

    let board = match design.and_then(|p| image::open(p).ok()) {
        Some(d) => {
            let d = d.to_rgba8();
            let mut both = RgbaImage::from_pixel(
                d.width() + 8 + board.width(),
                d.height().max(board.height()),
                Rgba([255, 0, 255, 255]),
            );
            imageops::overlay(&mut both, &d, 0, 0);
            imageops::overlay(&mut both, &board, d.width() as i64 + 8, 0);
            both
        }
        None => board,
    };
    board
        .save(out.join("board.png"))
        .map_err(|e| e.to_string())?;
    println!("{}", out.display());
    Ok(())
}
