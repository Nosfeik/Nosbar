//! Wallpapers the bar draws itself, for whoever has no pictures: two plain
//! ones, two light and four dark, soft colors that run into each other. They
//! are files like any other (the setup offers their folder, and so does
//! Ajustes once it is chosen), drawn once in the user's data.

use std::path::{Path, PathBuf};

use super::{guard, util};

/// For any screen: whoever puts it up fits it.
const SIZE: (u32, u32) = (1920, 1200);

/// A light behind the picture: where (0 to 1), how far it reaches, and its color.
struct Glow(f32, f32, f32, u32);

struct Paper {
    file: &'static str,
    base: u32,
    glows: &'static [Glow],
}

const PAPERS: &[Paper] = &[
    Paper { file: "01.png", base: 0x141a33, glows: &[Glow(0.12, 0.1, 0.75, 0x35509c), Glow(0.95, 0.9, 0.8, 0x7a3f8f), Glow(0.6, 0.35, 0.4, 0x24396f)] },
    Paper { file: "02.png", base: 0x0f2326, glows: &[Glow(0.85, 0.05, 0.8, 0x1f7a74), Glow(0.1, 0.95, 0.7, 0x1d4a63), Glow(0.5, 0.55, 0.35, 0x17403f)] },
    Paper { file: "03.png", base: 0x2a1524, glows: &[Glow(0.1, 0.9, 0.8, 0xb4543f), Glow(0.9, 0.15, 0.75, 0x5b2a66), Glow(0.45, 0.6, 0.4, 0x7c3344)] },
    Paper { file: "04.png", base: 0xdfe7ef, glows: &[Glow(0.08, 0.1, 0.7, 0xf4ddd2), Glow(0.95, 0.85, 0.8, 0xa9c3df), Glow(0.6, 0.2, 0.4, 0xf0eef4)] },
    Paper { file: "05.png", base: 0x1d2317, glows: &[Glow(0.9, 0.9, 0.8, 0x6b7a35), Glow(0.05, 0.2, 0.7, 0x2c4a38), Glow(0.5, 0.4, 0.4, 0x33401f)] },
    Paper { file: "06.png", base: 0xf0e4d4, glows: &[Glow(0.9, 0.08, 0.7, 0xf7c9a3), Glow(0.1, 0.95, 0.8, 0xc9d6c0), Glow(0.45, 0.4, 0.4, 0xf8efe2)] },
    Paper { file: "07.png", base: 0x22262e, glows: &[] },
    Paper { file: "08.png", base: 0x2f4a6b, glows: &[] },
];

/// Their folder, there or not yet.
pub fn dir() -> PathBuf {
    let data = std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()).map_or_else(|| util::home().join(".local/share"), PathBuf::from);
    data.join("nosbar/wallpapers")
}

/// Draws the ones that are not there. A second of one thread, once.
pub fn ready() {
    if !crate::settings::live() {
        return;
    }
    let dir = dir();
    if !guard::may_write(&dir) {
        return;
    }
    // Two at a time would draw the same.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if let Err(e) = write(&dir, SIZE) {
        eprintln!("nosbar: wallpapers: {e}");
    }
}

/// `nosbar wallpaper draw FOLDER`, for the installer of i3: all of them, there.
pub fn draw(dir: &Path) -> Result<(), String> {
    write(dir, SIZE)
}

fn write(dir: &Path, size: (u32, u32)) -> Result<(), String> {
    for p in PAPERS {
        let path = dir.join(p.file);
        if !path.exists() {
            crate::settings::write_atomic(&path, encoded(p, size)?)?;
        }
    }
    Ok(())
}

fn encoded(p: &Paper, (w, h): (u32, u32)) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut to = png::Encoder::new(&mut out, w, h);
    to.set_color(png::ColorType::Rgb);
    to.set_depth(png::BitDepth::Eight);
    let mut to = to.write_header().map_err(|e| e.to_string())?;
    to.write_image_data(&pixels(p, (w, h))).map_err(|e| e.to_string())?;
    to.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

fn pixels(p: &Paper, (w, h): (u32, u32)) -> Vec<u8> {
    let rgb = |c: u32| [16, 8, 0].map(|s| ((c >> s) & 0xff) as f32);
    let (base, wide) = (rgb(p.base), w as f32 / h as f32);
    let glows: Vec<_> = p.glows.iter().map(|g| (g.0 * wide, g.1, g.2, rgb(g.3))).collect();
    let mut out = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            let (px, py) = ((x as f32 + 0.5) / h as f32, (y as f32 + 0.5) / h as f32);
            let mut c = base;
            for (gx, gy, far, color) in &glows {
                let d = ((px - gx).powi(2) + (py - gy).powi(2)).sqrt() / (far * wide);
                let t = (1.0 - d).clamp(0.0, 1.0);
                // Soft at both ends: no edge where a light begins.
                let t = t * t * (3.0 - 2.0 * t);
                (0..3).for_each(|i| c[i] += (color[i] - c[i]) * t);
            }
            // Between two tones, a weave of both instead of a step.
            let grain = if glows.is_empty() { 0.5 } else { weave(x, y) };
            out.extend(c.map(|v| (v + grain).min(255.0) as u8));
        }
    }
    out
}

/// Bayer's 8x8, from 0 to 1.
fn weave(x: u32, y: u32) -> f32 {
    let mut v = 0;
    for bit in 0..3 {
        let (a, b) = ((x >> bit) & 1, (y >> bit) & 1);
        v = (v << 2) | ((a ^ b) << 1) | b;
    }
    (v as f32 + 0.5) / 64.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_draws_them_once_and_they_can_be_read() {
        let dir = std::env::temp_dir().join(format!("nosbar-drawn-{}", std::process::id()));
        write(&dir, (96, 60)).unwrap();
        let first = dir.join(PAPERS[0].file);
        let when = std::fs::metadata(&first).unwrap().modified().unwrap();
        write(&dir, (96, 60)).unwrap();
        assert_eq!(std::fs::metadata(&first).unwrap().modified().unwrap(), when, "they are not drawn again");
        for p in PAPERS {
            let img = image::open(dir.join(p.file)).unwrap().to_rgb8();
            assert_eq!(img.dimensions(), (96, 60));
            let (a, b) = (img.get_pixel(1, 1), img.get_pixel(94, 58));
            assert_eq!(a == b, p.glows.is_empty(), "{}: a plain one is one color", p.file);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The wallpapers and the covers of the tests and the examples: ours,
    /// with a moon in front so that they have an edge. `scripts/dev/cargo-prueba test --lib
    /// test_wallpapers -- --ignored` draws `testdata/wallpapers/` again.
    #[test]
    #[ignore = "writes testdata/wallpapers"]
    fn test_wallpapers() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/wallpapers");
        std::fs::create_dir_all(&dir).unwrap();
        let (w, h) = (1600, 1000);
        for (i, p) in PAPERS.iter().take(7).enumerate() {
            let mut img = image::RgbImage::from_raw(w, h, pixels(p, (w, h))).unwrap();
            for (x, y, px) in img.enumerate_pixels_mut() {
                let away = |cx: f32, cy: f32| (x as f32 - cx).hypot(y as f32 - cy);
                if away(1150.0, 700.0) < 200.0 {
                    px.0 = if away(1080.0, 650.0) < 170.0 { [12, 14, 20] } else { [246, 226, 150] };
                }
            }
            let mut out = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85).encode_image(&img).unwrap();
            std::fs::write(dir.join(format!("drawn-{}.jpg", i + 1)), out).unwrap();
        }
    }

    #[test]
    fn the_weave_has_every_step_once() {
        let mut all: Vec<u32> = (0..64).map(|i| (weave(i % 8, i / 8) * 64.0) as u32).collect();
        all.sort_unstable();
        assert_eq!(all, (0..64).collect::<Vec<_>>());
    }
}
