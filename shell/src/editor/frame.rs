//! The frame around the image: Gradia's background (none, solid, gradient,
//! image) and image options (padding, corner radius, shadow, aspect ratio,
//! auto balance), plus the bar's watermark pill under the image.
//!
//! Sizes follow Gradia: padding and radius are percentages of the image's
//! smaller side, the shadow strength 0..10 blurs `2 * strength` preview
//! pixels (Gradia previews at most 1 MP, so full-resolution images scale it
//! by `unit`). Everything is laid out at full resolution (`Geom`) and drawn
//! at any scale `p` (the editor previews at most a few megapixels).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tiny_skia::{
    FillRule, FilterQuality, Paint, Path as SkPath, PathBuilder, Pattern, Pixmap, PixmapPaint, Rect, SpreadMode,
    Transform,
};

use super::pixels;
use crate::services::screenshot::edit;

/// Straight (not premultiplied) RGBA.
pub type Rgba = [u8; 4];

pub const TRANSPARENT: Rgba = [0, 0, 0, 0];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BgMode {
    None,
    #[default]
    Solid,
    Gradient,
    Image,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum GradKind {
    #[default]
    Linear,
    Radial,
    Conic,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gradient {
    pub kind: GradKind,
    /// Degrees, like Gradia (0 = left to right, 90 = top to bottom).
    pub angle: f32,
    /// (position 0..1, color), sorted by position.
    pub stops: Vec<(f32, Rgba)>,
}

impl Default for Gradient {
    fn default() -> Self {
        GRADIENTS[4].1.clone()
    }
}

/// Most colors a gradient can have (Gradia's limit).
pub const STOPS_MAX: usize = 5;

impl Gradient {
    /// Add a color at `t` that leaves the gradient looking the same. Its
    /// place in `stops`, None when it's full.
    pub fn add_stop(&mut self, t: f32) -> Option<usize> {
        if self.stops.len() >= STOPS_MAX {
            return None;
        }
        let t = t.clamp(0.0, 1.0);
        let c = stop_color(&self.stops, t);
        let i = self.stops.iter().position(|s| s.0 > t).unwrap_or(self.stops.len());
        self.stops.insert(i, (t, c));
        Some(i)
    }

    /// Move color `i` to `t`; it can pass the others. Its new place.
    pub fn move_stop(&mut self, i: usize, t: f32) -> usize {
        if i >= self.stops.len() {
            return i;
        }
        let (_, c) = self.stops.remove(i);
        let t = t.clamp(0.0, 1.0);
        let before = self.stops.iter().filter(|s| s.0 < t).count();
        // Among equals it stays where it was.
        let after = self.stops.iter().filter(|s| s.0 <= t).count();
        let at = i.clamp(before, after);
        self.stops.insert(at, (t, c));
        at
    }
}

/// Gradia's gradient presets.
pub static GRADIENTS: std::sync::LazyLock<Vec<(&'static str, Gradient)>> = std::sync::LazyLock::new(|| {
    let g = |angle: f32, stops: &[(f32, u32)]| Gradient {
        kind: GradKind::Linear,
        angle,
        stops: stops.iter().map(|(p, c)| (*p, hex(*c))).collect(),
    };
    vec![
        ("Red Flame", g(45.0, &[(0.0, 0xf66151), (1.0, 0xed333b)])),
        ("Sunset Orange", g(45.0, &[(0.0, 0xff5f6d), (1.0, 0xffc371)])),
        ("Golden Hour", g(135.0, &[(0.0, 0xffd200), (1.0, 0xf7971e)])),
        ("Mint Fresh", g(135.0, &[(0.0, 0xdfffcd), (0.5, 0x90f9c4), (1.0, 0x39f3bb)])),
        ("Ocean Breeze", g(135.0, &[(0.0, 0x57e389), (1.0, 0x3584e4)])),
        ("Purple Dream", g(45.0, &[(0.0, 0x23d4fd), (0.5, 0x3a98f0), (1.0, 0xb721ff)])),
    ]
});

/// Gradia's solid presets (the last one is transparent).
pub const SOLIDS: [Rgba; 14] = [
    [0xf6, 0x61, 0x51, 255],
    [0xe6, 0x61, 0x00, 255],
    [0xf6, 0xd3, 0x2d, 255],
    [0x33, 0xd1, 0x7a, 255],
    [0x35, 0x84, 0xe4, 255],
    [0xc0, 0x61, 0xcb, 255],
    [0xff, 0xd1, 0xdc, 255],
    [0xff, 0xf4, 0xd1, 255],
    [0xd1, 0xff, 0xd1, 255],
    [0xd1, 0xf0, 0xff, 255],
    [0xff, 0xff, 0xff, 255],
    [0x00, 0x00, 0x00, 255],
    [0x77, 0x76, 0x7b, 255],
    TRANSPARENT,
];

/// Gradia's aspect ratios (None = the image's own).
pub const ASPECTS: [(&str, Option<(f32, f32)>); 10] = [
    ("Auto", None),
    ("1:1", Some((1.0, 1.0))),
    ("16:9", Some((16.0, 9.0))),
    ("4:3", Some((4.0, 3.0))),
    ("3:2", Some((3.0, 2.0))),
    ("2:3", Some((2.0, 3.0))),
    ("3:4", Some((3.0, 4.0))),
    ("9:16", Some((9.0, 16.0))),
    ("21:9", Some((21.0, 9.0))),
    ("1.618", Some((1.618, 1.0))),
];

pub const fn hex(v: u32) -> Rgba {
    [(v >> 16) as u8, (v >> 8) as u8, v as u8, 255]
}

/// The frame settings (Gradia's background + image options).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FrameCfg {
    pub mode: BgMode,
    pub solid: Rgba,
    pub gradient: Gradient,
    pub image: Option<PathBuf>,
    /// % of the image's smaller side, 0..75.
    pub padding: f32,
    /// % of the image's smaller side, 0..50.
    pub radius: f32,
    /// 0..10.
    pub shadow: f32,
    pub aspect: Option<(f32, f32)>,
    pub balance: bool,
    /// The bar's watermark pill under the image (not saved: Ajustes decides
    /// where every edit starts).
    #[serde(skip)]
    pub watermark: bool,
}

impl Default for FrameCfg {
    /// Like Super+S: the capture on #292929 with a soft shadow.
    fn default() -> Self {
        let [r, g, b] = edit::FRAME_BG;
        Self {
            mode: BgMode::Solid,
            solid: [r, g, b, 255],
            gradient: Gradient::default(),
            image: None,
            padding: 5.0,
            radius: 2.0,
            shadow: 5.0,
            aspect: None,
            balance: false,
            watermark: true,
        }
    }
}

impl FrameCfg {
    pub fn framed(&self) -> bool {
        self.mode != BgMode::None
    }
}

// ---------------------------------------------------------------- geometry

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl R {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
    pub fn scaled(&self, s: f32) -> R {
        R::new(self.x * s, self.y * s, self.w * s, self.h * s)
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x <= self.x + self.w && y <= self.y + self.h
    }
    /// `by` more on every side.
    pub fn grown(&self, by: f32) -> R {
        R::new(self.x - by, self.y - by, self.w + 2.0 * by, self.h + 2.0 * by)
    }
    pub fn union(&self, o: &R) -> R {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        R::new(x, y, (self.x + self.w).max(o.x + o.w) - x, (self.y + self.h).max(o.y + o.h) - y)
    }
    pub fn touches(&self, o: &R) -> bool {
        self.x <= o.x + o.w && o.x <= self.x + self.w && self.y <= o.y + o.h && o.y <= self.y + self.h
    }
    pub fn sk(&self) -> Option<Rect> {
        Rect::from_xywh(self.x, self.y, self.w.max(0.01), self.h.max(0.01))
    }
}

/// Border of one uniform color around the image, evened out by auto balance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Balance {
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
    pub left: u32,
    /// Premultiplied, like the pixmap it came from.
    pub color: [u8; 4],
}

/// Where everything goes, in full-resolution pixels.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Geom {
    pub w: f32,
    pub h: f32,
    /// The image with the auto-balance border.
    pub block: R,
    /// The image itself: annotations are relative to its center.
    pub content: R,
    pub radius: f32,
    pub pill: Option<R>,
    pub pill_radius: f32,
}

/// Full-resolution pixels per Gradia preview pixel: Gradia edits a copy of
/// at most 1 MP, so sizes it gives in pixels grow with bigger images.
pub fn unit(w: f32, h: f32) -> f32 {
    (w * h / 1_000_000.0).sqrt().max(1.0)
}

/// The watermark pill of an image `bw`x`bh`: its size and the gap above it,
/// like the Super+S edit (`edit::Sizes`).
pub struct Pill {
    pub w: f32,
    pub h: f32,
    pub gap: f32,
    pub radius: f32,
    pub point: f32,
    pub text: String,
}

pub fn pill(bw: u32, bh: u32, name: &str) -> Option<Pill> {
    let s = edit::Sizes::for_capture(bw, bh);
    let text = edit::watermark_text(name);
    let label = edit::render_label(&text, s.point as f32)?;
    Some(Pill {
        w: (label.w + 2 * s.border_x) as f32,
        h: (label.h + 2 * s.border_y) as f32,
        gap: s.gap as f32,
        radius: s.pill_radius as f32,
        point: s.point as f32,
        text,
    })
}

pub fn geom(iw: u32, ih: u32, f: &FrameCfg, bal: Option<&Balance>, pill: Option<&Pill>) -> Geom {
    let (l, t, r, b) = match (f.balance, bal) {
        (true, Some(b)) => (b.left, b.top, b.right, b.bottom),
        _ => (0, 0, 0, 0),
    };
    let (bw, bh) = ((iw + l + r) as f32, (ih + t + b) as f32);
    let content = |bx: f32, by: f32| R::new(bx + l as f32, by + t as f32, iw as f32, ih as f32);
    if !f.framed() {
        return Geom {
            w: bw,
            h: bh,
            block: R::new(0.0, 0.0, bw, bh),
            content: content(0.0, 0.0),
            radius: 0.0,
            pill: None,
            pill_radius: 0.0,
        };
    }
    let small = bw.min(bh);
    let pad = (f.padding.clamp(0.0, 75.0) / 100.0 * small).floor();
    let radius = (f.radius.clamp(0.0, 50.0) / 100.0 * small).floor();
    let pill = pill.filter(|_| f.watermark);
    let (cw, ch) = match pill {
        Some(p) => (bw.max(p.w), bh + p.gap + p.h),
        None => (bw, bh),
    };
    // The pill never touches the bottom edge.
    let extra = pill.map_or(0.0, |p| (p.gap - pad).max(0.0));
    let (mut w, mut h) = (cw + 2.0 * pad, ch + 2.0 * pad + extra);
    if let Some((aw, ah)) = f.aspect.filter(|(aw, ah)| *aw > 0.0 && *ah > 0.0) {
        let ratio = (aw / ah).clamp(0.2, 5.0);
        let cur = w / h;
        if cur < ratio {
            w = (h * ratio).floor();
        } else if cur > ratio {
            h = (w / ratio).floor();
        }
    }
    let bx = ((w - bw) / 2.0).floor();
    let by = ((h - ch - extra) / 2.0).floor();
    Geom {
        w,
        h,
        block: R::new(bx, by, bw, bh),
        content: content(bx, by),
        radius,
        pill: pill.map(|p| R::new(((w - p.w) / 2.0).floor(), by + bh + p.gap, p.w, p.h)),
        pill_radius: pill.map_or(0.0, |p| p.radius),
    }
}

// ---------------------------------------------------------------- pixmaps

/// Straight RGBA bytes to a premultiplied pixmap.
pub fn pixmap_from_rgba(w: u32, h: u32, mut data: Vec<u8>) -> Option<Pixmap> {
    for px in data.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if a < 255 {
            for c in &mut px[..3] {
                *c = ((*c as u32 * a + 127) / 255) as u8;
            }
        }
    }
    Pixmap::from_vec(data, tiny_skia::IntSize::from_wh(w, h)?)
}

/// Decode a PNG, JPEG or WebP picture, turned as its camera says.
pub fn decode(bytes: &[u8]) -> Result<Pixmap, String> {
    use image::ImageDecoder;
    let read = || -> Result<image::RgbaImage, image::ImageError> {
        let mut dec = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?.into_decoder()?;
        let turn = dec.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
        let mut img = image::DynamicImage::from_decoder(dec)?;
        img.apply_orientation(turn);
        Ok(img.into_rgba8())
    };
    let img = read().map_err(|e| e.to_string())?;
    let (w, h) = img.dimensions();
    pixmap_from_rgba(w, h, img.into_raw()).ok_or_else(|| "empty image".to_string())
}

pub fn load(path: &Path) -> Result<Pixmap, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    decode(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// `src` mirrored left to right when `flip`, then turned clockwise.
pub fn orient(src: &Pixmap, flip: bool, quarters: u8) -> Pixmap {
    let q = quarters % 4;
    if q == 0 && !flip {
        return src.clone();
    }
    let (w, h) = (src.width() as usize, src.height() as usize);
    let (nw, nh) = if q % 2 == 1 { (h, w) } else { (w, h) };
    let mut out = Pixmap::new(nw as u32, nh as u32).expect("size");
    let s = src.pixels();
    pixels::bands(out.data_mut(), nw * 4, |y0, band| {
        for (i, px) in band.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (nx, ny) = (i % nw, y0 + i / nw);
            let (x, y) = match q {
                0 => (nx, ny),
                1 => (ny, h - 1 - nx),
                2 => (w - 1 - nx, h - 1 - ny),
                _ => (w - 1 - ny, nx),
            };
            let p = s[y * w + if flip { w - 1 - x } else { x }];
            *px = [p.red(), p.green(), p.blue(), p.alpha()];
        }
    });
    out
}

/// Gradia's auto balance: the border of the color of the top-left pixel
/// (±5 per channel), evened out to the widest side.
pub fn balance(src: &Pixmap) -> Option<Balance> {
    let (w, h) = (src.width() as usize, src.height() as usize);
    if w == 0 || h == 0 {
        return None;
    }
    let px = src.pixels();
    let r = px[0];
    let rc = [r.red(), r.green(), r.blue(), r.alpha()];
    let similar = |i: usize| {
        let p = px[i];
        let c = [p.red(), p.green(), p.blue(), p.alpha()];
        c.iter().zip(rc).all(|(a, b)| a.abs_diff(b) <= 5)
    };
    let row = |y: usize| (0..w).all(|x| similar(y * w + x));
    let col = |x: usize| (0..h).all(|y| similar(y * w + x));
    let top = (0..h).find(|y| !row(*y)).unwrap_or(h) as u32;
    let bottom = (0..h).rev().find(|y| !row(*y)).map_or(h, |y| h - 1 - y) as u32;
    let left = (0..w).find(|x| !col(*x)).unwrap_or(w) as u32;
    let right = (0..w).rev().find(|x| !col(*x)).map_or(w, |x| w - 1 - x) as u32;
    let m = top.max(bottom).max(left).max(right);
    Some(Balance { top: m - top, right: m - right, bottom: m - bottom, left: m - left, color: rc })
}

/// Rounded rectangle path (circular corners).
pub fn rrect(r: R, rad: f32) -> Option<SkPath> {
    let rad = rad.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
    if rad <= 0.0 {
        return Some(PathBuilder::from_rect(r.sk()?));
    }
    const K: f32 = 0.552_284_8;
    let (x0, y0, x1, y1) = (r.x, r.y, r.x + r.w, r.y + r.h);
    let c = rad * K;
    let mut pb = PathBuilder::new();
    pb.move_to(x0 + rad, y0);
    pb.line_to(x1 - rad, y0);
    pb.cubic_to(x1 - rad + c, y0, x1, y0 + rad - c, x1, y0 + rad);
    pb.line_to(x1, y1 - rad);
    pb.cubic_to(x1, y1 - rad + c, x1 - rad + c, y1, x1 - rad, y1);
    pb.line_to(x0 + rad, y1);
    pb.cubic_to(x0 + rad - c, y1, x0, y1 - rad + c, x0, y1 - rad);
    pb.line_to(x0, y0 + rad);
    pb.cubic_to(x0, y0 + rad - c, x0 + rad - c, y0, x0 + rad, y0);
    pb.close();
    pb.finish()
}

pub fn sk_color(c: Rgba) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba8(c[0], c[1], c[2], c[3])
}

pub fn paint(c: Rgba) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c[0], c[1], c[2], c[3]);
    p.anti_alias = true;
    p
}

// ---------------------------------------------------------------- background

fn lerp(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    [m(a[0], b[0]), m(a[1], b[1]), m(a[2], b[2]), m(a[3], b[3])]
}

fn stop_color(stops: &[(f32, Rgba)], t: f32) -> Rgba {
    let Some(first) = stops.first() else { return TRANSPARENT };
    if t <= first.0 {
        return first.1;
    }
    for w in stops.windows(2) {
        let (a, b) = (w[0], w[1]);
        if t <= b.0 {
            let span = (b.0 - a.0).max(1e-6);
            return lerp(a.1, b.1, (t - a.0) / span);
        }
    }
    stops[stops.len() - 1].1
}

/// Color of the gradient at `t` for conic gradients: Gradia squeezes the
/// stops into 0.05..0.95, turns them by the angle and wraps around.
fn conic_color(g: &Gradient, t: f32) -> Rgba {
    let off = (g.angle.rem_euclid(360.0)) / 360.0;
    let u = (t - off).rem_euclid(1.0);
    let s = (u - 0.05) / 0.9;
    let (first, last) = (g.stops[0].1, g.stops[g.stops.len() - 1].1);
    if s < 0.0 {
        // Between the last stop (previous turn) and the first one.
        lerp(last, first, (u + 0.05) / 0.1)
    } else if s > 1.0 {
        lerp(last, first, (u - 0.95) / 0.1)
    } else {
        stop_color(&g.stops, s)
    }
}

/// Shades the gradient is drawn with.
const SHADES: usize = 4096;

/// `g` into a `w`x`h` pixmap, laid out like Gradia's: a linear one goes from
/// corner to corner along its angle, a radial one reaches the corners.
pub fn gradient(g: &Gradient, w: u32, h: u32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w.max(1), h.max(1))?;
    if g.stops.is_empty() {
        return Some(pm);
    }
    let last = (SHADES - 1) as f32;
    let shades: Vec<[u8; 4]> = (0..SHADES)
        .map(|i| {
            let t = i as f32 / last;
            let c = if g.kind == GradKind::Conic { conic_color(g, t) } else { stop_color(&g.stops, t) };
            let m = |v: u8| ((v as u32 * c[3] as u32 + 127) / 255) as u8;
            [m(c[0]), m(c[1]), m(c[2]), c[3]]
        })
        .collect();
    let (fw, fh) = (w as f32, h as f32);
    let (sa, ca) = g.angle.to_radians().sin_cos();
    let corners = [0.0, (fw - 1.0) * ca, (fh - 1.0) * sa, (fw - 1.0) * ca + (fh - 1.0) * sa];
    let lo = corners.iter().cloned().fold(f32::MAX, f32::min);
    let hi = corners.iter().cloned().fold(f32::MIN, f32::max);
    let range = if hi - lo == 0.0 { 1.0 } else { hi - lo };
    let (cx, cy) = (fw / 2.0, fh / 2.0);
    let max_r = (cx * cx + cy * cy).sqrt().max(1e-6);
    let stride = pm.width() as usize * 4;
    pixels::bands(pm.data_mut(), stride, |y0, band| {
        for (y, row) in band.chunks_exact_mut(stride).enumerate() {
            let yf = (y0 + y) as f32;
            for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let xf = x as f32;
                let t = match g.kind {
                    GradKind::Linear => (xf * ca + yf * sa - lo) / range,
                    GradKind::Radial => ((xf - cx).powi(2) + (yf - cy).powi(2)).sqrt() / max_r,
                    GradKind::Conic => ((yf - cy).atan2(xf - cx) + std::f32::consts::PI) / std::f32::consts::TAU,
                };
                *px = shades[(t.clamp(0.0, 1.0) * last + 0.5) as usize];
            }
        }
    });
    Some(pm)
}

/// Background pictures, decoded once.
pub fn picture(path: &Path) -> Option<Arc<Pixmap>> {
    static CACHE: Mutex<Option<HashMap<PathBuf, Option<Arc<Pixmap>>>>> = Mutex::new(None);
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let map = c.get_or_insert_with(HashMap::new);
    if map.len() > 2 && !map.contains_key(path) {
        map.clear();
    }
    map.entry(path.to_path_buf()).or_insert_with(|| load(path).ok().map(Arc::new)).clone()
}

/// The background of a `w`x`h` frame.
pub fn background(f: &FrameCfg, w: u32, h: u32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w.max(1), h.max(1))?;
    match f.mode {
        BgMode::None => {}
        BgMode::Solid => pm.fill(sk_color(f.solid)),
        BgMode::Gradient => return gradient(&f.gradient, w, h),
        BgMode::Image => match f.image.as_deref().and_then(picture) {
            Some(img) => {
                // Cover: fill the frame, cut what is left over, centered.
                let (iw, ih) = (img.width() as f32, img.height() as f32);
                let s = (w as f32 / iw).max(h as f32 / ih);
                pixels::place(&mut pm, &img, (s, s), ((w as f32 - iw * s) / 2.0, (h as f32 - ih * s) / 2.0));
            }
            None => pm.fill(sk_color(f.solid)),
        },
    }
    Some(pm)
}

// ---------------------------------------------------------------- render

/// The framed image at scale `p`. `src` is the turned image already resized
/// to `sized(g.content, p)`; `g` the full-resolution layout; `wm` the pill.
pub fn render(src: &Pixmap, g: &Geom, p: f32, f: &FrameCfg, bal: Option<&Balance>, wm: Option<&Pill>) -> Option<Pixmap> {
    let (w, h) = ((g.w * p).round().max(1.0) as u32, (g.h * p).round().max(1.0) as u32);
    let mut out = background(f, w, h)?;
    let at = |v: f32| (v * p).round() as i32;
    let (bx, by) = (at(g.block.x), at(g.block.y));
    // With its balance border, when it has one.
    let block = match bal.filter(|_| f.balance) {
        Some(b) => {
            let (bw, bh) = sized(g.block, p);
            let mut pm = Pixmap::new(bw, bh)?;
            pm.data_mut().as_chunks_mut::<4>().0.fill(b.color);
            pixels::copy_rounded(&mut pm, src, at(g.content.x) - bx, at(g.content.y) - by, 0.0);
            std::borrow::Cow::Owned(pm)
        }
        None => std::borrow::Cow::Borrowed(src),
    };
    let radius = g.radius * p;
    if f.framed() && f.shadow > 0.0 {
        shadow(&mut out, &block, (bx as f32, by as f32), radius, f.shadow, unit(g.content.w, g.content.h) * p);
    }
    pixels::copy_rounded(&mut out, &block, bx, by, radius);
    if let (Some(pr), Some(pl)) = (g.pill, wm) {
        draw_pill(&mut out, pr.scaled(p), g.pill_radius * p, pl.point * p, &pl.text);
    }
    Some(out)
}

/// Pixels of `r` at scale `p`.
pub fn sized(r: R, p: f32) -> (u32, u32) {
    ((r.w * p).round().max(1.0) as u32, (r.h * p).round().max(1.0) as u32)
}

/// Gradia's shadow: the image's alpha at 150 * strength / 5, blurred by
/// 10 * strength / 5 preview pixels, right under the image.
fn shadow(out: &mut Pixmap, block: &Pixmap, at: (f32, f32), radius: f32, strength: f32, unit: f32) {
    let s = strength.clamp(0.0, 10.0) / 5.0;
    let sigma = (10.0 * s * unit).max(0.1);
    let alpha = (150.0 * s).min(255.0) / 255.0;
    // Big blurs at a lower resolution: the result is the same.
    let d = (sigma / 4.0).floor().max(1.0);
    let margin = (sigma * 3.0 / d).ceil() + 1.0;
    let (bw, bh) = (block.width() as f32 / d, block.height() as f32 / d);
    let Some(mut small) = Pixmap::new((bw.ceil() + 2.0 * margin) as u32, (bh.ceil() + 2.0 * margin) as u32) else { return };
    if let Some(path) = rrect(R::new(margin, margin, bw, bh), radius / d) {
        let look = Transform::from_row(1.0 / d, 0.0, 0.0, 1.0 / d, margin, margin);
        let pat = Pattern::new(block.as_ref(), SpreadMode::Pad, FilterQuality::Bilinear, 1.0, look);
        let paint = Paint { shader: pat, anti_alias: true, ..Default::default() };
        small.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }
    let (w, h) = (small.width() as usize, small.height() as usize);
    let mut buf: Vec<f32> = small.pixels().iter().map(|p| p.alpha() as f32 / 255.0 * alpha).collect();
    edit::gaussian_blur(&mut buf, w, h, sigma / d);
    pixels::darken(out, &buf, w, h, d, (at.0 - margin * d, at.1 - margin * d));
}

/// The watermark pill (Super+S colors) with its label at `point` px.
fn draw_pill(out: &mut Pixmap, r: R, radius: f32, point: f32, text: &str) {
    let [br, bg, bb] = edit::PILL_BG;
    if let Some(path) = rrect(r, radius) {
        out.fill_path(&path, &paint([br, bg, bb, 255]), FillRule::Winding, Transform::identity(), None);
    }
    let Some(label) = edit::render_label(text, point.max(1.0)) else { return };
    let Some(mut lp) = Pixmap::new(label.w, label.h) else { return };
    let [fr, fg, fb] = edit::PILL_FG;
    for (px, a) in lp.pixels_mut().iter_mut().zip(&label.alpha) {
        let a = (a.clamp(0.0, 1.0) * 255.0).round() as u32;
        let m = |c: u8| ((c as u32 * a + 127) / 255) as u8;
        *px = tiny_skia::PremultipliedColorU8::from_rgba(m(fr), m(fg), m(fb), a as u8).unwrap_or(*px);
    }
    let x = (r.x + (r.w - label.w as f32) / 2.0).round() as i32;
    let y = (r.y + (r.h - label.h as f32) / 2.0).round() as i32;
    out.draw_pixmap(x, y, lp.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, c: [u8; 4]) -> Pixmap {
        let mut p = Pixmap::new(w, h).unwrap();
        p.fill(sk_color(c));
        p
    }

    #[test]
    fn padding_and_radius_are_percent_of_the_smaller_side() {
        let f = FrameCfg { padding: 10.0, radius: 5.0, watermark: false, ..Default::default() };
        let g = geom(400, 200, &f, None, None);
        assert_eq!((g.w, g.h), (440.0, 240.0));
        assert_eq!(g.block, R::new(20.0, 20.0, 400.0, 200.0));
        assert_eq!(g.radius, 10.0);
        assert_eq!(g.content, g.block);
    }

    #[test]
    fn aspect_ratio_grows_the_short_side() {
        let f = FrameCfg { padding: 0.0, aspect: Some((1.0, 1.0)), watermark: false, ..Default::default() };
        let g = geom(400, 200, &f, None, None);
        assert_eq!((g.w, g.h), (400.0, 400.0));
        assert_eq!(g.block.y, 100.0);
        let f = FrameCfg { aspect: Some((16.0, 9.0)), ..f };
        let g = geom(100, 100, &f, None, None);
        assert_eq!((g.w, g.h), (177.0, 100.0));
    }

    #[test]
    fn no_background_means_no_frame() {
        let f = FrameCfg { mode: BgMode::None, padding: 30.0, aspect: Some((1.0, 1.0)), ..Default::default() };
        let g = geom(300, 100, &f, None, None);
        assert_eq!((g.w, g.h, g.radius), (300.0, 100.0, 0.0));
        assert!(g.pill.is_none());
    }

    #[test]
    fn watermark_goes_under_the_image() {
        let p = Pill { w: 120.0, h: 30.0, gap: 20.0, radius: 12.0, point: 22.0, text: String::new() };
        let f = FrameCfg { padding: 10.0, ..Default::default() };
        let g = geom(400, 200, &f, None, Some(&p));
        let pr = g.pill.unwrap();
        assert_eq!(pr.y, g.block.y + 200.0 + 20.0);
        assert_eq!(pr.x, (g.w - 120.0) / 2.0);
        assert_eq!(g.h, 200.0 + 20.0 + 30.0 + 40.0);
        let off = FrameCfg { watermark: false, ..f };
        assert!(geom(400, 200, &off, None, Some(&p)).pill.is_none());
    }

    #[test]
    fn auto_balance_evens_the_border() {
        let mut src = solid(20, 10, [255, 255, 255, 255]);
        // Dark content from x=2..15, y=1..8: left 2, right 4, top 1, bottom 1.
        for y in 1..9 {
            for x in 2..16 {
                src.pixels_mut()[y * 20 + x] = tiny_skia::PremultipliedColorU8::from_rgba(0, 0, 0, 255).unwrap();
            }
        }
        let b = balance(&src).unwrap();
        assert_eq!((b.top, b.right, b.bottom, b.left), (3, 0, 3, 2));
        let f = FrameCfg { balance: true, padding: 0.0, watermark: false, ..Default::default() };
        let g = geom(20, 10, &f, Some(&b), None);
        assert_eq!((g.block.w, g.block.h), (22.0, 16.0));
        assert_eq!((g.content.x, g.content.y), (2.0, 3.0));
    }

    #[test]
    fn rotation_turns_clockwise() {
        let mut src = Pixmap::new(3, 2).unwrap();
        src.pixels_mut()[0] = tiny_skia::PremultipliedColorU8::from_rgba(255, 0, 0, 255).unwrap();
        let r = orient(&src, false, 1);
        assert_eq!((r.width(), r.height()), (2, 3));
        // Top-left goes to top-right.
        assert_eq!(r.pixels()[1].red(), 255);
        let back = orient(&orient(&r, false, 1), false, 2);
        assert_eq!(back.data(), src.data());
        // Mirrored: top-left goes to top-right too, then down with a turn.
        let m = orient(&src, true, 0);
        assert_eq!(m.pixels()[2].red(), 255);
        assert_eq!(orient(&src, true, 1).data(), orient(&m, false, 1).data());
        assert_eq!(orient(&m, true, 0).data(), src.data());
    }

    #[test]
    fn linear_gradient_follows_the_angle() {
        let g = Gradient { kind: GradKind::Linear, angle: 0.0, stops: vec![(0.0, [0, 0, 0, 255]), (1.0, [255, 255, 255, 255])] };
        let pm = gradient(&g, 11, 3).unwrap();
        assert_eq!(pm.pixels()[0].red(), 0);
        assert_eq!(pm.pixels()[10].red(), 255);
        assert!((pm.pixels()[5].red() as i32 - 127).abs() <= 1);
        let g = Gradient { angle: 90.0, ..g };
        let pm = gradient(&g, 3, 11).unwrap();
        assert_eq!(pm.pixels()[10 * 3].red(), 255);
        assert_eq!(pm.pixels()[2].red(), 0);
    }

    #[test]
    fn render_puts_the_image_in_the_middle() {
        let src = solid(100, 50, [255, 0, 0, 255]);
        let f = FrameCfg { padding: 20.0, radius: 0.0, shadow: 0.0, watermark: false, solid: [0, 0, 255, 255], ..Default::default() };
        let g = geom(100, 50, &f, None, None);
        let out = render(&src, &g, 1.0, &f, None, None).unwrap();
        assert_eq!((out.width(), out.height()), (120, 70));
        let at = |x: u32, y: u32| out.pixels()[(y * 120 + x) as usize];
        assert_eq!((at(5, 5).red(), at(5, 5).blue()), (0, 255));
        assert_eq!((at(60, 35).red(), at(60, 35).blue()), (255, 0));
        // Half scale: same picture, half the pixels.
        let half_src = pixels::resize(&src, 50, 25);
        let out = render(&half_src, &g, 0.5, &f, None, None).unwrap();
        assert_eq!((out.width(), out.height()), (60, 35));
    }

    #[test]
    fn gradient_colors_are_added_and_moved() {
        let mut g = Gradient { kind: GradKind::Linear, angle: 0.0, stops: vec![(0.0, [0, 0, 0, 255]), (1.0, [200, 200, 200, 255])] };
        assert_eq!(g.add_stop(0.5), Some(1));
        assert_eq!(g.stops[1], (0.5, [100, 100, 100, 255]));
        // Past the last one and back.
        assert_eq!(g.move_stop(1, 1.0), 1);
        assert_eq!(g.move_stop(0, 0.8), 0);
        assert_eq!(g.move_stop(0, 2.0), 0);
        assert_eq!(g.move_stop(2, 0.1), 0);
        assert_eq!(g.stops[0], (0.1, [200, 200, 200, 255]));
        assert!(g.stops.windows(2).all(|w| w[0].0 <= w[1].0));
        g.add_stop(0.2);
        g.add_stop(0.3);
        assert_eq!((g.stops.len(), g.add_stop(0.4)), (STOPS_MAX, None));
    }
}
