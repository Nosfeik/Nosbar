//! What is behind the recording: the desktop's wallpaper, a gradient, a
//! color, a picture or a video. Laid out like the screenshot editor's
//! backgrounds, with a grain too fine to see that keeps the video encoder
//! from drawing steps where there should be a soft change.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use tiny_skia::Pixmap;

use super::super::project::FrameLook;
use crate::editor::{frame, picker, pixels};
use crate::services::util;

pub type Rgba = [u8; 4];

/// `#rrggbb[aa]`, or `other` when it is not one.
pub fn color(s: &str, other: Rgba) -> Rgba {
    if s.trim().is_empty() { other } else { picker::parse_hex(s).unwrap_or(other) }
}

/// Without a picture to show, or without colors of its own.
const DUSK: [Rgba; 3] = [[0x2b, 0x2d, 0x5b, 255], [0x5a, 0x4a, 0x8c, 255], [0xc9, 0x6f, 0x7b, 255]];

/// A steady grain, 0..1: spread evenly, without a pattern to see.
pub fn grain(x: usize, y: usize) -> f32 {
    let v = 0.067_110_56 * x as f32 + 0.005_837_15 * y as f32;
    (52.982_918 * v.fract()).fract()
}

/// The colors evenly spaced along `angle` (0 = left to right, 90 = top to
/// bottom), from corner to corner.
fn gradient(colors: &[Rgba], angle: f32, w: u32, h: u32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w, h)?;
    let (sa, ca) = (if angle.is_finite() { angle } else { 0.0 }).to_radians().sin_cos();
    let (fw, fh) = (w as f32 - 1.0, h as f32 - 1.0);
    let ends = [0.0, fw * ca, fh * sa, fw * ca + fh * sa];
    let lo = ends.iter().copied().fold(f32::MAX, f32::min);
    let range = (ends.iter().copied().fold(f32::MIN, f32::max) - lo).max(1e-3);
    let stride = w as usize * 4;
    let last = colors.len() - 1;
    pixels::bands(pm.data_mut(), stride, |y0, band| {
        for (y, row) in band.chunks_exact_mut(stride).enumerate() {
            let y = y0 + y;
            for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let t = ((x as f32 * ca + y as f32 * sa - lo) / range).clamp(0.0, 1.0) * last as f32;
                let i = (t as usize).min(last.saturating_sub(1));
                let (a, b, k) = (colors[i], colors[(i + 1).min(last)], t - i as f32);
                let g = grain(x, y);
                for c in 0..3 {
                    px[c] = (a[c] as f32 + (b[c] as f32 - a[c] as f32) * k + g).min(255.0) as u8;
                }
                px[3] = 255;
            }
        }
    });
    Some(pm)
}

/// The desktop's wallpaper: what the bar knows, or what GNOME says.
fn wallpaper() -> Option<PathBuf> {
    crate::services::wallpaper::current().or_else(|| {
        let get = |schema: &str, key: &str| {
            let out = super::child::command("gsettings").args(["get", schema, key]).output().ok()?;
            Some(String::from_utf8(out.stdout).ok()?.trim().trim_matches('\'').to_string())
        };
        let dark = get("org.gnome.desktop.interface", "color-scheme").is_some_and(|s| s == "prefer-dark");
        let uri = get("org.gnome.desktop.background", if dark { "picture-uri-dark" } else { "picture-uri" })?;
        Some(PathBuf::from(util::file_uri_to_path(&uri)?))
    })
}

/// A picture, in any format the bar or else ffmpeg can read.
pub fn picture(path: &Path) -> Option<Arc<Pixmap>> {
    if let Some(p) = frame::picture(path) {
        return Some(p);
    }
    let out = super::child::command("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
        .arg(super::decode::input(path))
        .args(["-frames:v", "1", "-c:v", "png", "-f", "image2pipe", "pipe:1"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    frame::decode(&out.stdout).ok().map(Arc::new)
}

/// The picture a look shows, if it shows one.
fn shown(look: &FrameLook) -> Option<Arc<Pixmap>> {
    let given = || (!look.file.is_empty()).then(|| PathBuf::from(&look.file));
    match look.background.as_str() {
        "color" | "gradient" | "video" => None,
        "image" => given().and_then(|p| picture(&p)),
        _ => given().or_else(wallpaper).and_then(|p| picture(&p)),
    }
}

/// Read the picture of a look ahead of its first frame.
pub fn warm(look: &FrameLook) {
    let _ = shown(look);
}

/// `img` over all of `w`x`h`, what is left over cut evenly.
pub fn cover(img: &Pixmap, w: u32, h: u32) -> Option<Pixmap> {
    let (iw, ih) = (img.width() as f32, img.height() as f32);
    let s = (w as f32 / iw).max(h as f32 / ih);
    let mut pm = Pixmap::new(w, h)?;
    pm.fill(tiny_skia::Color::BLACK);
    pixels::place(&mut pm, img, (s, s), ((w as f32 - iw * s) / 2.0, (h as f32 - ih * s) / 2.0));
    Some(pm)
}

/// How soft the desktop's own wallpaper is behind a recording of that
/// desktop, in parts of the short side: sharp, it could not be told where one
/// ends and the other starts. A picture that was chosen stays as it is.
const SOFT: f32 = 0.008;

fn soften(pm: &Pixmap, sigma: f32) -> Option<Pixmap> {
    let (w, h) = (pm.width(), pm.height());
    let d = (sigma / 2.0).max(1.0);
    let mut small = pixels::resize(pm, (w as f32 / d).ceil() as u32, (h as f32 / d).ceil() as u32);
    let (sw, sh) = (small.width() as usize, small.height() as usize);
    let blur = |mut v: Vec<f32>| {
        crate::services::screenshot::edit::gaussian_blur(&mut v, sw, sh, sigma / d);
        v
    };
    // Less of it near the edges, where half of what is around is missing.
    let part = blur(vec![1.0; sw * sh]);
    for c in 0..3 {
        let one = blur(small.data().iter().skip(c).step_by(4).map(|v| *v as f32).collect());
        for (i, (px, (v, part))) in small.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(one.iter().zip(&part)).enumerate() {
            (px[c], px[3]) = ((v / part + grain(i % sw, i / sw)).min(255.0) as u8, 255);
        }
    }
    cover(&small, w, h)
}

/// The background of a `w`x`h` video, opaque. For a video it is what shows
/// until its frames are there.
pub fn still(look: &FrameLook, w: u32, h: u32) -> Option<Pixmap> {
    let flat = |c: tiny_skia::Color| {
        let mut pm = Pixmap::new(w, h)?;
        pm.fill(c);
        Some(pm)
    };
    match look.background.as_str() {
        "color" => {
            let own = [0x1e, 0x1e, 0x24, 255];
            let [r, g, b, _] = look.colors.first().map_or(own, |c| color(c, own));
            return flat(tiny_skia::Color::from_rgba8(r, g, b, 255));
        }
        "video" => return flat(tiny_skia::Color::BLACK),
        _ => {}
    }
    if let Some(img) = shown(look) {
        let pm = cover(&img, w, h)?;
        let own = look.background != "image" && look.file.is_empty();
        return if own { soften(&pm, SOFT * w.min(h) as f32) } else { Some(pm) };
    }
    let colors: Vec<Rgba> = look.colors.iter().filter_map(|c| picker::parse_hex(c)).collect();
    gradient(if colors.is_empty() { &DUSK } else { &colors }, look.angle, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_soft_picture_keeps_its_color_up_to_the_edge() {
        let mut pm = Pixmap::new(200, 120).unwrap();
        pm.fill(tiny_skia::Color::from_rgba8(200, 40, 90, 255));
        let soft = soften(&pm, 6.0).unwrap();
        assert!(soft.pixels().iter().all(|p| p.red().abs_diff(200) <= 1 && p.green().abs_diff(40) <= 1 && p.alpha() == 255));
    }

    fn look(background: &str, colors: &[&str]) -> FrameLook {
        FrameLook { background: background.into(), colors: colors.iter().map(|c| c.to_string()).collect(), angle: 0.0, ..Default::default() }
    }

    #[test]
    fn a_color_is_that_color() {
        let pm = still(&look("color", &["#204060"]), 20, 10).unwrap();
        assert!(pm.pixels().iter().all(|p| (p.red(), p.green(), p.blue(), p.alpha()) == (0x20, 0x40, 0x60, 255)));
        assert_eq!(color("nope", [1, 2, 3, 4]), [1, 2, 3, 4]);
    }

    #[test]
    fn a_gradient_goes_along_its_angle_without_steps() {
        let pm = still(&look("gradient", &["#000000", "#202020"]), 1200, 40).unwrap();
        let mean = |x: usize| (0..40).flat_map(|y| (x..x + 20).map(move |x| (x, y))).map(|(x, y)| pm.pixels()[y * 1200 + x].red() as f32).sum::<f32>() / 800.0;
        assert!(mean(0) < 1.0 && (mean(1180) - 32.0).abs() < 1.0);
        // Between two shades of grey there is something: the mean of a
        // small area follows the line, it does not wait for the next shade.
        for x in (0..1180).step_by(7) {
            let want = 32.0 * (x as f32 + 9.5) / 1199.0;
            assert!((mean(x) - want).abs() < 0.12, "{x}: {} {want}", mean(x));
        }
        let down = still(&FrameLook { angle: 90.0, ..look("gradient", &["#000000", "#ffffff"]) }, 30, 100).unwrap();
        assert!(down.pixels()[5].red() < 4 && down.pixels()[99 * 30 + 5].red() > 251);
    }

    #[test]
    fn without_its_picture_there_is_still_something() {
        let l = FrameLook { file: "/nowhere/at/all.png".into(), ..look("image", &[]) };
        let pm = still(&l, 64, 36).unwrap();
        assert!(pm.pixels().iter().all(|p| p.alpha() == 255));
        assert_ne!(pm.pixels()[0], pm.pixels()[64 * 36 - 1]);
    }
}
