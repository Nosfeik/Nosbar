//! Icons of the tray and its menus, ready to draw: programs send them as
//! theme names, files or raw pixels, in any size and drawn for a panel of
//! any color. Here they become 64 px PNGs in the cache, one that reads well
//! on a dark background and one for a light one. Service threads only.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use image::{imageops, RgbaImage};

/// Twice what the bar draws at the usual scales.
const SIZE: u32 = 64;
/// A pixel is seen from this contrast on, and a dark icon gets this one.
const SEEN: f32 = 2.2;
const GOOD: f32 = 3.5;
/// An icon with less than this share of its pixels seen is repainted.
const ENOUGH: f32 = 0.35;

/// Straight RGBA.
#[derive(Clone)]
pub struct Pic(RgbaImage);

fn dir() -> PathBuf {
    super::util::cache_dir().join("tray")
}

/// Pictures of the last session: the programs send theirs again.
pub fn clean() {
    let _ = std::fs::remove_dir_all(dir());
}

/// The smallest one that is big enough, or the biggest.
pub fn from_pixmaps(list: Vec<(i32, i32, Vec<u8>)>) -> Option<Pic> {
    let mut good: Vec<_> = list.into_iter().filter_map(|(w, h, b)| Some((w as u32, h as u32, super::tray::pixmap_rgba(w, h, &b)?))).collect();
    good.sort_by_key(|(w, h, _)| w.max(h).to_owned());
    let i = good.iter().position(|(w, h, _)| *w.max(h) >= 48).unwrap_or(good.len().checked_sub(1)?);
    let (w, h, px) = good.swap_remove(i);
    RgbaImage::from_raw(w, h, px).map(Pic)
}

pub fn from_png(data: &[u8]) -> Option<Pic> {
    Some(Pic(image::load_from_memory(data).ok()?.into_rgba8()))
}

pub fn from_file(path: &Path) -> Option<Pic> {
    if !super::util::is_picture(path) {
        return None;
    }
    let svg = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("svgz"));
    if !svg {
        return Some(Pic(super::wallpaper::open(path).ok()?.into_rgba8()));
    }
    let tree = resvg::usvg::Tree::from_data(&std::fs::read(path).ok()?, &Default::default()).ok()?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let k = SIZE as f32 / w.max(h);
    let mut pm = tiny_skia::Pixmap::new((w * k).ceil() as u32, (h * k).ceil() as u32)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut pm.as_mut());
    let px = pm.pixels().iter().flat_map(|p| {
        let c = p.demultiply();
        [c.red(), c.green(), c.blue(), c.alpha()]
    });
    RgbaImage::from_raw(pm.width(), pm.height(), px.collect()).map(Pic)
}

/// A name of the icon theme, of the program's own folder or a file.
pub fn from_name(name: &str, theme_path: &str) -> Option<Pic> {
    if name.starts_with('/') {
        return from_file(Path::new(name));
    }
    let own = (!theme_path.is_empty()).then(|| private(Path::new(theme_path), name, 0)).flatten();
    from_file(&own.or_else(|| themed(name))?)
}

/// `IconThemePath`: a flat folder, or a theme of its own under it.
fn private(dir: &Path, name: &str, depth: usize) -> Option<PathBuf> {
    let file = ["svg", "png"].iter().map(|ext| dir.join(format!("{name}.{ext}"))).find(|p| p.is_file());
    if file.is_some() || depth > 3 {
        return file;
    }
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).take(64).collect();
    // "scalable" and the big sizes first.
    dirs.sort_by_key(|d| {
        let n = d.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let px: u32 = n.split('x').next().and_then(|n| n.parse().ok()).unwrap_or(if n == "scalable" { 1000 } else { 0 });
        std::cmp::Reverse(px)
    });
    dirs.iter().find_map(|d| private(d, name, depth + 1))
}

/// Drawn for a panel if the theme has it as a vector (bolder lines), or big.
fn themed(name: &str) -> Option<PathBuf> {
    let theme = theme();
    let find = |px| {
        let in_theme = theme.as_ref().and_then(|t| freedesktop_icons::lookup(name).with_size(px).with_theme(t).find());
        in_theme.or_else(|| freedesktop_icons::lookup(name).with_size(px).find())
    };
    find(16)
        .filter(|p| p.extension().is_some_and(|e| e == "svg"))
        .or_else(|| find(48))
        .or_else(|| ["svg", "png"].iter().map(|ext| PathBuf::from(format!("/usr/share/pixmaps/{name}.{ext}"))).find(|p| p.is_file()))
}

/// The icon theme (it runs `gsettings`): asked again now and then, a menu
/// looks up many names at once.
fn theme() -> Option<String> {
    static THEME: Mutex<Option<(Instant, Option<String>)>> = Mutex::new(None);
    let mut t = THEME.lock().unwrap_or_else(|e| e.into_inner());
    match &*t {
        Some((at, name)) if at.elapsed() < Duration::from_secs(5) => name.clone(),
        _ => {
            let name = std::env::var("NOSBAR_ICON_THEME").ok().or_else(freedesktop_icons::default_theme_gtk);
            *t = Some((Instant::now(), name.clone()));
            name
        }
    }
}

impl Pic {
    /// Its PNG in the cache, named by its content.
    pub fn save(&self) -> Option<String> {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.0.dimensions(), self.0.as_raw()).hash(&mut h);
        let path = dir().join(format!("{:016x}.png", h.finish()));
        // Several programs may send the same picture at once.
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        if !path.exists() {
            super::wallpaper::save_png(&image::DynamicImage::ImageRgba8(self.0.clone()), &path).ok()?;
        }
        Some(path.to_string_lossy().into_owned())
    }

    /// The copy of a glyph that reads on the notch, if it does not. A tile
    /// (an app's icon) shows its drawing whatever is behind.
    fn legible(&self, light: bool) -> Option<Pic> {
        const TILE: f32 = 0.6;
        let mut img = self.square(SIZE);
        let solid = img.pixels().filter(|p| p.0[3] >= 128).count();
        let glyph = (solid as f32) < TILE * (SIZE * SIZE) as f32;
        (glyph && legible(&mut img, light)).then_some(Pic(img))
    }

    /// Centered in a `size` px square.
    fn square(&self, size: u32) -> RgbaImage {
        let (w, h) = self.0.dimensions();
        let k = size as f32 / w.max(h).max(1) as f32;
        let (nw, nh) = (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1));
        let small = if (nw, nh) == (w, h) { self.0.clone() } else { imageops::resize(&premultiplied(&self.0, true), nw, nh, imageops::FilterType::Lanczos3) };
        let small = if (nw, nh) == (w, h) { small } else { premultiplied(&small, false) };
        let mut out = RgbaImage::new(size, size);
        imageops::replace(&mut out, &small, i64::from((size - nw) / 2), i64::from((size - nh) / 2));
        out
    }
}

/// To premultiplied alpha or back: resizing straight pixels drags the color
/// of the transparent ones into the edges.
fn premultiplied(img: &RgbaImage, to: bool) -> RgbaImage {
    let mut img = img.clone();
    for p in img.pixels_mut() {
        let a = u32::from(p.0[3]);
        for c in &mut p.0[..3] {
            *c = if to { (u32::from(*c) * a / 255) as u8 } else { (u32::from(*c) * 255).checked_div(a).unwrap_or(0).min(255) as u8 };
        }
    }
    img
}

/// (for a dark background, for a light one). Remembers the last ones: a
/// program sends the same few pictures over and over.
pub fn prepare(pic: Pic, overlay: Option<Pic>) -> (Option<String>, Option<String>) {
    let mut img = pic.square(SIZE);
    if let Some(o) = overlay {
        // As in Plasma: the lower right quarter.
        let o = o.square(SIZE / 2);
        imageops::overlay(&mut img, &o, i64::from(SIZE / 2), i64::from(SIZE / 2));
    }
    type Done = HashMap<Vec<u8>, (Option<String>, Option<String>)>;
    static DONE: Mutex<Option<Done>> = Mutex::new(None);
    let lock = || DONE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(r) = lock().get_or_insert_with(HashMap::new).get(img.as_raw()) {
        return r.clone();
    }
    let on = |light: bool| {
        let mut img = img.clone();
        legible(&mut img, light);
        Pic(img).save()
    };
    let r = (on(false), on(true));
    let mut done = lock();
    let done = done.get_or_insert_with(HashMap::new);
    if done.len() > 64 {
        done.clear();
    }
    done.insert(img.into_raw(), r.clone());
    r
}

/// The icon of a notification as it is seen on the notch: itself, or a copy
/// if it would be lost there (the white battery of a dark theme, on the
/// light one). For the views: the copy is made in the background, and the
/// topic `icon_seen` says it is ready.
pub fn seen(icon: &str, light: bool) -> String {
    type Copies = HashMap<(String, bool), Option<String>>;
    static COPIES: Mutex<Option<Copies>> = Mutex::new(None);
    let lock = || COPIES.lock().unwrap_or_else(|e| e.into_inner());
    let mut copies = lock();
    let copies = copies.get_or_insert_with(HashMap::new);
    let key = (icon.to_owned(), light);
    if let Some(copy) = copies.get(&key) {
        return copy.clone().unwrap_or(key.0);
    }
    if copies.len() > 128 {
        copies.clear();
    }
    copies.insert(key.clone(), None);
    std::thread::spawn(move || {
        let Some(copy) = from_name(&key.0, "").and_then(|p| p.legible(light)).and_then(|p| p.save()) else { return };
        lock().get_or_insert_with(HashMap::new).insert(key, Some(copy.clone()));
        crate::bus::publish("icon_seen", &serde_json::json!(copy));
    });
    icon.to_owned()
}

/// Contrast of a color with the bar (black, or white when `light`).
fn contrast(c: [f32; 3], light: bool) -> f32 {
    let lin = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let l = 0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2]);
    if light { 1.05 / (l + 0.05) } else { (l + 0.05) / 0.05 }
}

/// An icon that would be lost on its background (Telegram's black plane on
/// a black bar, a white one on a white bar) gets its greys inverted and its
/// dark colors lightened (or the other way around). What already reads
/// stays: a red dot, or a tile whose drawing is seen.
fn legible(img: &mut RgbaImage, light: bool) -> bool {
    let rgb = |p: &image::Rgba<u8>| [0, 1, 2].map(|i| f32::from(p.0[i]) / 255.0);
    let (mut solid, mut seen) = (0u32, 0u32);
    for p in img.pixels().filter(|p| p.0[3] >= 128) {
        solid += 1;
        seen += u32::from(contrast(rgb(p), light) >= SEEN);
    }
    if solid == 0 || seen as f32 >= solid as f32 * ENOUGH {
        return false;
    }
    for p in img.pixels_mut().filter(|p| p.0[3] > 0) {
        let c = rgb(p);
        if contrast(c, light) >= SEEN {
            continue;
        }
        let (lo, hi) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
        let grey = hi - lo <= 0.16;
        let to = if grey {
            c.map(|v| 1.0 - v)
        } else {
            // Toward white (or black) until it reads, keeping its hue.
            let end = if light { 0.0 } else { 1.0 };
            (1..=10)
                .map(|k| c.map(|v| v + (end - v) * k as f32 / 10.0))
                .find(|c| contrast(*c, light) >= GOOD)
                .unwrap_or([end; 3])
        };
        for (d, v) in p.0.iter_mut().zip(to) {
            *d = (v * 255.0).round() as u8;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 10×10 of `fill` with a 3×3 blue dot in a corner.
    fn picture(fill: [u8; 4]) -> RgbaImage {
        RgbaImage::from_fn(10, 10, |x, y| image::Rgba(if x < 3 && y < 3 { [50, 130, 240, 255] } else { fill }))
    }

    #[test]
    fn lost_icons_are_inverted_and_keep_their_colors() {
        // Telegram's dark plane on the black bar, its white one on a white bar.
        for (fill, light, want) in [([20, 20, 22, 255], false, [235, 235, 233, 255]), ([250, 250, 250, 255], true, [5, 5, 5, 255])] {
            let mut img = picture(fill);
            assert!(legible(&mut img, light));
            assert_eq!(img.get_pixel(5, 5).0, want);
            assert_eq!(img.get_pixel(1, 1).0, [50, 130, 240, 255]);
        }
    }

    /// A theme's white battery on the light notch, and an app's white tile.
    #[test]
    fn only_glyphs_are_repainted_in_a_notification() {
        let side = |n: u32| Pic(RgbaImage::from_fn(64, 64, |x, y| image::Rgba(if x < n && y < n { [250, 250, 250, 255] } else { [0; 4] })));
        assert_eq!(side(40).legible(true).unwrap().0.get_pixel(5, 5).0, [5, 5, 5, 255]);
        assert!(side(40).legible(false).is_none());
        assert!(side(56).legible(true).is_none());
    }

    #[test]
    fn readable_icons_stay_as_they_are() {
        for (fill, light) in [([250, 250, 250, 255], false), ([20, 20, 22, 255], true), ([0, 180, 90, 255], false), ([0, 140, 90, 255], true)] {
            let mut img = picture(fill);
            assert!(!legible(&mut img, light));
            assert_eq!(img, picture(fill));
        }
        // A black tile whose white drawing fills half of it.
        let tile = RgbaImage::from_fn(10, 10, |x, _| image::Rgba(if x < 5 { [0, 0, 0, 255] } else { [255; 4] }));
        let mut img = tile.clone();
        assert!(!legible(&mut img, false));
        assert_eq!(img, tile);
    }

    #[test]
    fn dark_colors_are_lightened() {
        let mut img = RgbaImage::from_pixel(8, 8, image::Rgba([20, 10, 90, 255]));
        assert!(legible(&mut img, false));
        let [r, g, b, _] = img.get_pixel(0, 0).0;
        assert!(b > r && b > g && contrast([r, g, b].map(|v| f32::from(v) / 255.0), false) >= GOOD);
    }

    #[test]
    fn the_pixmap_that_fits_best() {
        let pix = |s: i32| (s, s, vec![255u8; (s * s * 4) as usize]);
        let size = |l: Vec<(i32, i32, Vec<u8>)>| from_pixmaps(l).map(|p| p.0.width());
        assert_eq!(size(vec![pix(16), pix(256), pix(48), pix(22)]), Some(48));
        assert_eq!(size(vec![pix(16), pix(24)]), Some(24));
        assert_eq!(size(vec![(9, 9, vec![0; 3])]), None);
        assert_eq!(size(vec![]), None);
    }

    #[test]
    fn a_wide_picture_is_centered() {
        let img = Pic(RgbaImage::from_pixel(40, 20, image::Rgba([255, 0, 0, 255]))).square(64);
        assert_eq!(img.get_pixel(32, 32).0, [255, 0, 0, 255]);
        assert_eq!(img.get_pixel(32, 2).0[3], 0);
        assert_eq!(img.get_pixel(0, 32).0[3], 255);
    }
}
