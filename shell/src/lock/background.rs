//! The lock's background: the current wallpaper, blurred and darkened (or
//! lightened with the light theme). Never a screenshot.
//!
//! The expensive part runs once per wallpaper: decode, shrink to `SMALL`
//! px and blur there (three box passes ≈ a gaussian). The result is cached
//! as a small PNG keyed by path, size and mtime. Each lock then only fills
//! every monitor from that small image (bilinear, `feh --bg-fill` crop),
//! with the tone, a soft vignette and ordered dithering against banding.
//! All of it runs off the UI thread; the window is mapped with a solid
//! color first.

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::view::R;
use crate::services::{util, wallpaper};
use crate::ui::glass::{Behind, Recipe};

/// Width (longest side) of the blurred copy.
pub const SMALL: u32 = 480;
/// Box radius at `SMALL`; three passes ≈ sigma 8.5 px (≈ 45 px at 2560).
const RADIUS: usize = 8;
/// Bump when the processing changes, so old cache files are not used.
const VERSION: u32 = 1;
/// Brightness kept in the dark theme, and white mixed in for the light one
/// (at least: a light wallpaper is darkened more, see `strength`).
const DARKEN: f32 = 0.55;
const LIGHTEN: f32 = 0.45;
/// Mean brightness (0-255) the background must stay under (dark theme) or
/// over (light theme), so the text on it stays readable.
const DARK_TARGET: f32 = 70.0;
const LIGHT_TARGET: f32 = 205.0;
/// How much darker the corners get.
const VIGNETTE: f32 = 0.22;

/// Blurred wallpaper, RGB.
#[derive(Clone)]
pub struct Small {
    pub w: u32,
    pub h: u32,
    pub rgb: Vec<u8>,
}

impl Small {
    pub fn solid(rgb: [u8; 3]) -> Self {
        Self { w: 1, h: 1, rgb: rgb.to_vec() }
    }

    /// Mean luma, 0-255.
    pub fn mean(&self) -> f32 {
        let px = self.rgb.chunks_exact(3);
        let n = px.len().max(1) as f32;
        px.map(|p| 0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32).sum::<f32>() / n
    }

    /// Accent of the image (Ajustes → Wallpaper → accent from the wallpaper).
    pub fn accent(&self) -> &'static str {
        crate::services::dominant::dominant(self.rgb.chunks_exact(3).map(|p| [p[0], p[1], p[2]])).accent
    }
}

fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| util::home().join(".config"))
}

/// The wallpaper feh shows: ~/.config/wallpaper (a symlink the picker sets).
pub fn current_wallpaper() -> Option<PathBuf> {
    std::fs::canonicalize(config_dir().join("wallpaper"))
        .ok()
        .filter(|p| p.is_file())
}

fn cache_path(p: &Path) -> PathBuf {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    VERSION.hash(&mut h);
    SMALL.hash(&mut h);
    RADIUS.hash(&mut h);
    p.hash(&mut h);
    if let Ok(m) = std::fs::metadata(p) {
        m.len().hash(&mut h);
        m.modified().ok().hash(&mut h);
    }
    util::cache_dir().join("lock").join(format!("{:016x}.png", h.finish()))
}

/// Three horizontal and three vertical box passes, edges clamped.
pub fn blur(img: &mut Small, radius: usize) {
    let (w, h) = (img.w as usize, img.h as usize);
    if w == 0 || h == 0 || radius == 0 {
        return;
    }
    let mut line = Vec::new();
    for _ in 0..3 {
        for y in 0..h {
            line.clear();
            line.extend_from_slice(&img.rgb[y * w * 3..(y + 1) * w * 3]);
            box_line(&line, &mut img.rgb[y * w * 3..(y + 1) * w * 3], w, 3, radius);
        }
        let mut col = vec![0u8; h * 3];
        let mut out = vec![0u8; h * 3];
        for x in 0..w {
            for y in 0..h {
                col[y * 3..y * 3 + 3].copy_from_slice(&img.rgb[(y * w + x) * 3..(y * w + x) * 3 + 3]);
            }
            box_line(&col, &mut out, h, 3, radius);
            for y in 0..h {
                img.rgb[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&out[y * 3..y * 3 + 3]);
            }
        }
    }
}

/// Moving average of `n` pixels of `ch` channels, window 2r+1, clamped edges.
fn box_line(src: &[u8], dst: &mut [u8], n: usize, ch: usize, r: usize) {
    let win = (2 * r + 1) as u32;
    let at = |i: isize, c: usize| -> u32 { src[(i.clamp(0, n as isize - 1) as usize) * ch + c] as u32 };
    for c in 0..ch {
        let mut sum: u32 = (-(r as isize)..=r as isize).map(|i| at(i, c)).sum();
        for i in 0..n {
            dst[i * ch + c] = ((sum + win / 2) / win) as u8;
            sum += at(i as isize + r as isize + 1, c);
            sum -= at(i as isize - r as isize, c);
        }
    }
}

fn shrink(img: &image::DynamicImage) -> Small {
    let small = img.thumbnail(SMALL, SMALL).to_rgb8();
    Small { w: small.width(), h: small.height(), rgb: small.into_raw() }
}

/// The blurred copy of `path`, from the cache or made now (and cached).
pub fn small_for(path: &Path) -> Result<Small, String> {
    let cache = cache_path(path);
    if let Ok(img) = image::open(&cache) {
        let rgb = img.to_rgb8();
        return Ok(Small { w: rgb.width(), h: rgb.height(), rgb: rgb.into_raw() });
    }
    let img = wallpaper::open(path)?;
    let mut small = shrink(&img);
    drop(img);
    blur(&mut small, RADIUS);
    if let Some(buf) = image::RgbImage::from_raw(small.w, small.h, small.rgb.clone()) {
        if let Err(e) = wallpaper::save_png(&image::DynamicImage::ImageRgb8(buf), &cache) {
            eprintln!("nosbar: lock: cache: {e}");
        }
    }
    wallpaper::trim();
    Ok(small)
}

const BAYER: [[f32; 4]; 4] = [
    [0.0, 8.0, 2.0, 10.0],
    [12.0, 4.0, 14.0, 6.0],
    [3.0, 11.0, 1.0, 9.0],
    [15.0, 7.0, 13.0, 5.0],
];

/// How strong the tone is for an image of mean luma `mean`: the factor kept
/// (dark theme) or the share of white (light theme), enough to reach the
/// target mean.
pub fn strength(mean: f32, light: bool) -> f32 {
    if light {
        let need = (LIGHT_TARGET - mean) / (255.0 - mean).max(1.0);
        need.clamp(LIGHTEN, 0.9)
    } else {
        (DARK_TARGET / mean.max(1.0)).clamp(0.2, DARKEN)
    }
}

/// One channel after the tone: darkened (dark theme) or mixed with white,
/// `k` from `strength`.
pub fn tone(c: f32, light: bool, k: f32, vignette: f32) -> f32 {
    if light {
        (c * (1.0 - k) + 255.0 * k) * (1.0 - vignette * 0.4)
    } else {
        c * k * (1.0 - vignette)
    }
}

/// Fill `mon` (inside a `stride`-px-wide BGRX buffer) from `small`, cropped
/// like `feh --bg-fill`.
pub fn fill(buf: &mut [u8], stride: usize, mon: R, small: &Small, light: bool) {
    let (mw, mh) = (mon.w.max(0) as usize, mon.h.max(0) as usize);
    if mw == 0 || mh == 0 || small.w == 0 || small.h == 0 {
        return;
    }
    let (sw, sh) = (small.w as f32, small.h as f32);
    let s = (mw as f32 / sw).max(mh as f32 / sh);
    let (ox, oy) = ((sw - mw as f32 / s) / 2.0, (sh - mh as f32 / s) / 2.0);
    let axis = |n: usize, off: f32, len: u32| -> Vec<(usize, usize, f32)> {
        (0..n)
            .map(|i| {
                let v = ((i as f32 + 0.5) / s + off - 0.5).clamp(0.0, len as f32 - 1.0);
                let i0 = v.floor() as usize;
                let i1 = (i0 + 1).min(len as usize - 1);
                (i0, i1, v - i0 as f32)
            })
            .collect()
    };
    let k = strength(small.mean(), light);
    let xs = axis(mw, ox, small.w);
    let ys = axis(mh, oy, small.h);
    let vx: Vec<f32> = (0..mw).map(|x| ((x as f32 + 0.5) / mw as f32 * 2.0 - 1.0).powi(2)).collect();
    let row = small.w as usize * 3;
    for (y, &(y0, y1, fy)) in ys.iter().enumerate() {
        let gy = mon.y as usize + y;
        let vy = ((y as f32 + 0.5) / mh as f32 * 2.0 - 1.0).powi(2);
        let base = (gy * stride + mon.x as usize) * 4;
        let Some(out) = buf.get_mut(base..base + mw * 4) else { return };
        let (r0, r1) = (&small.rgb[y0 * row..(y0 + 1) * row], &small.rgb[y1 * row..(y1 + 1) * row]);
        let dither = &BAYER[gy & 3];
        for (x, &(x0, x1, fx)) in xs.iter().enumerate() {
            let v = VIGNETTE * (vx[x] + vy) * 0.5;
            let d = (dither[(mon.x as usize + x) & 3] + 0.5) / 16.0 - 0.5;
            let px = &mut out[x * 4..x * 4 + 4];
            for c in 0..3 {
                let a = r0[x0 * 3 + c] as f32 * (1.0 - fx) + r0[x1 * 3 + c] as f32 * fx;
                let b = r1[x0 * 3 + c] as f32 * (1.0 - fx) + r1[x1 * 3 + c] as f32 * fx;
                let val = tone(a * (1.0 - fy) + b * fy, light, k, v) + d;
                // BGRX: blue first.
                px[2 - c] = val.round().clamp(0.0, 255.0) as u8;
            }
            px[3] = 0xff;
        }
    }
}

/// The whole root (`w`×`h`, BGRX): every monitor filled, gaps between
/// monitors in `base`.
pub fn compose_root(w: u32, h: u32, monitors: &[R], small: &Small, light: bool, base: [u8; 3]) -> Vec<u8> {
    let mut buf = vec![0u8; w as usize * h as usize * 4];
    for px in buf.chunks_exact_mut(4) {
        px.copy_from_slice(&[base[2], base[1], base[0], 0xff]);
    }
    let root = R { x: 0, y: 0, w: w as i32, h: h as i32 };
    for m in monitors {
        let m = m.intersect(root);
        if m.w > 0 && m.h > 0 {
            fill(&mut buf, w as usize, m, small, light);
        }
    }
    buf
}

/// How much of the cold light of thick glass this screen has, in dark and in light: with 0 it is as
/// gray as its wallpaper is, as the panes are; with 1, over a gray one, navy, and a bluish white.
const TINTED: (f32, f32) = (0.0, 1.0);

/// The glass of this screen: more frosted than any pane, and darker (or lighter) than one, for
/// it has to be told at once from a desktop with nothing open. The colors of the wallpaper stay.
pub fn recipe() -> Option<Recipe> {
    Recipe::now().map(|r| {
        // A smoked one is dark enough by itself, and gray: with less depth it would have the cold
        // light of thick glass, navy over a gray wallpaper.
        let smoke = r.smoke.clamp(0.0, 1.0) * (1.0 - if r.light { TINTED.1 } else { TINTED.0 });
        let depth = r.depth.min(0.66);
        Recipe { frost: r.frost.max(24.0), depth: depth + (r.depth - depth) * smoke, ..r }
    })
}

/// With a theme of glass the screen is one pane over the wallpaper: its frosted picture,
/// all of it (BGRX), and what the field needs to be a drop on it. None: the theme is ink.
pub fn frosted(w: u32, h: u32, monitors: &[R], scale: f32, base: [u8; 3]) -> Option<(Vec<u8>, Arc<Behind>)> {
    let recipe = recipe().filter(|_| crate::theme::is_glass())?;
    let mut px = vec![u32::from_le_bytes([base[0], base[1], base[2], 255]); w as usize * h as usize];
    let root = R { x: 0, y: 0, w: w as i32, h: h as i32 };
    let img = current_wallpaper().and_then(|p| wallpaper::open(&p).map_err(|e| eprintln!("nosbar: lock: {e}")).ok());
    for m in img.iter().flat_map(|_| monitors).map(|m| m.intersect(root)).filter(|m| !m.is_empty()) {
        let fit = img.as_ref()?.resize_to_fill(m.w as u32, m.h as u32, image::imageops::FilterType::Triangle).to_rgb8();
        for (y, row) in fit.as_raw().chunks_exact(m.w as usize * 3).enumerate() {
            let from = (m.y as usize + y) * w as usize + m.x as usize;
            for (to, c) in px[from..from + m.w as usize].iter_mut().zip(row.chunks_exact(3)) {
                *to = u32::from_le_bytes([c[0], c[1], c[2], 255]);
            }
        }
    }
    drop(img);
    let mut behind = Behind::of(&px, (w as usize, h as usize), (0, 0), scale, &recipe, None);
    wallpaper::trim();
    if behind.light {
        // Around the field there is milk, and not the wallpaper: a night in its rim would be
        // a black frame.
        let Behind { clear, deep, .. } = &mut behind;
        Arc::make_mut(clear).iter_mut().zip(&*deep).for_each(|(c, d)| *c = milky(*c, *d));
    }
    let buf = behind.deep.iter().flat_map(|p| {
        let [r, g, b, _] = p.to_le_bytes();
        [b, g, r, 0xff]
    });
    Some((buf.collect(), Arc::new(behind)))
}

/// `px` with this much of `milk` in it.
fn milky(px: u32, milk: u32) -> u32 {
    const MUCH: u32 = 160;
    let mix = |mask: u32| ((px & mask) * (256 - MUCH) + (milk & mask) * MUCH) >> 8 & mask;
    mix(0x00ff_00ff) | (px >> 8 & 0x00ff_00ff) * (256 - MUCH) + (milk >> 8 & 0x00ff_00ff) * MUCH & 0xff00_ff00
}

/// Blend a premultiplied RGBA pixmap over the BGRX buffer `dst` (`dw`×`dh`)
/// with its top-left corner at (x, y). Pixels outside are skipped.
pub fn blend(dst: &mut [u8], dw: i32, dh: i32, pm: &tiny_skia::Pixmap, x: i32, y: i32) {
    let (pw, ph) = (pm.width() as i32, pm.height() as i32);
    let src = pm.data();
    for py in 0..ph {
        let ty = y + py;
        if ty < 0 || ty >= dh {
            continue;
        }
        for px in 0..pw {
            let tx = x + px;
            if tx < 0 || tx >= dw {
                continue;
            }
            let s = ((py * pw + px) * 4) as usize;
            let a = src[s + 3] as u32;
            if a == 0 {
                continue;
            }
            let d = ((ty * dw + tx) * 4) as usize;
            let inv = 255 - a;
            // Source is premultiplied RGBA, destination BGRX.
            dst[d] = (src[s + 2] as u32 + (dst[d] as u32 * inv + 127) / 255).min(255) as u8;
            dst[d + 1] = (src[s + 1] as u32 + (dst[d + 1] as u32 * inv + 127) / 255).min(255) as u8;
            dst[d + 2] = (src[s] as u32 + (dst[d + 2] as u32 * inv + 127) / 255).min(255) as u8;
            dst[d + 3] = 0xff;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blur_keeps_flat_images_and_spreads_edges() {
        let mut flat = Small { w: 8, h: 5, rgb: vec![77; 8 * 5 * 3] };
        blur(&mut flat, 3);
        assert!(flat.rgb.iter().all(|v| *v == 77));
        // Half black, half white: the edge becomes a ramp, the mean stays.
        let mut img = Small { w: 40, h: 2, rgb: Vec::new() };
        for _ in 0..2 {
            for x in 0..40 {
                img.rgb.extend_from_slice(&[if x < 20 { 0 } else { 255 }; 3]);
            }
        }
        blur(&mut img, 3);
        let at = |x: usize| img.rgb[x * 3];
        assert_eq!(at(0), 0);
        assert_eq!(at(39), 255);
        assert!(at(19) > 60 && at(19) < 128, "{}", at(19));
        assert!(at(20) > 128 && at(20) < 195, "{}", at(20));
        assert!((1..40).all(|x| at(x) >= at(x - 1)));
    }

    #[test]
    fn tone_darkens_or_lightens_enough() {
        assert_eq!(tone(200.0, false, 0.55, 0.0), 110.0);
        assert!(tone(200.0, false, 0.55, 0.2) < 110.0);
        assert!(tone(0.0, true, 0.45, 0.0) > 110.0);
        assert!(tone(255.0, true, 0.45, 0.0) <= 255.0);
        // A dark wallpaper keeps DARKEN, a light one goes down to the target.
        assert_eq!(strength(60.0, false), DARKEN);
        let k = strength(225.0, false);
        assert!((225.0 * k - DARK_TARGET).abs() < 0.01);
        assert_eq!(strength(250.0, true), LIGHTEN);
        let k = strength(40.0, true);
        assert!((40.0 * (1.0 - k) + 255.0 * k - LIGHT_TARGET).abs() < 0.01);
        assert_eq!(Small::solid([10, 10, 10]).mean().round(), 10.0);
    }

    #[test]
    fn fill_covers_each_monitor_and_crops_like_feh() {
        // A 4x2 image: left half red, right half blue, filled into a square:
        // the crop keeps the middle, so both colors stay, left red.
        let mut small = Small { w: 4, h: 2, rgb: Vec::new() };
        for _ in 0..2 {
            for x in 0..4 {
                small.rgb.extend_from_slice(if x < 2 { &[255, 0, 0] } else { &[0, 0, 255] });
            }
        }
        let mons = [R { x: 0, y: 0, w: 8, h: 8 }, R { x: 8, y: 0, w: 4, h: 4 }];
        let buf = compose_root(12, 8, &mons, &small, false, [1, 2, 3]);
        let px = |x: usize, y: usize| &buf[(y * 12 + x) * 4..(y * 12 + x) * 4 + 4];
        // BGRX: red shows in byte 2.
        assert!(px(0, 4)[2] > 100 && px(0, 4)[0] < 20);
        assert!(px(7, 4)[0] > 100 && px(7, 4)[2] < 20);
        // Below the small monitor: the base color.
        assert_eq!(px(10, 6), [3, 2, 1, 0xff]);
        assert_eq!(px(10, 2)[3], 0xff);
        assert!(buf.chunks(4).all(|p| p[3] == 0xff));
    }

    #[test]
    fn blend_premultiplied_over_bgrx() {
        let mut dst = vec![0u8, 0, 0, 0xff].repeat(4);
        let mut pm = tiny_skia::Pixmap::new(1, 1).unwrap();
        pm.fill(tiny_skia::Color::from_rgba8(255, 0, 0, 128));
        blend(&mut dst, 2, 2, &pm, 1, 1);
        assert_eq!(&dst[12..16], &[0, 0, 128, 0xff]);
        assert_eq!(&dst[0..4], &[0, 0, 0, 0xff]);
        // Off the buffer: nothing happens.
        blend(&mut dst, 2, 2, &pm, 5, -3);
    }
}
