//! One finished picture: every layer of it ready to be drawn, and the
//! drawing, row by row, so that a frame can be shared between threads (the
//! editor) or many frames drawn at once (an export).

use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use tiny_skia::Pixmap;

use super::back::grain;
use super::camera::Card;
use super::halo::{Halo, Haze};
use super::planes::{Sampler, Scratch};
use crate::editor::pixels;

/// A picture on top of the others, premultiplied.
#[derive(Clone)]
pub struct Sprite {
    pub pix: Arc<Pixmap>,
    pub x: i32,
    pub y: i32,
    pub alpha: f32,
}

/// A video in a shape with round corners.
pub struct Tile<'a> {
    pub video: Sampler<'a>,
    pub rect: Card,
    pub radius: f64,
    /// 0..1.
    pub shadow: f32,
    /// The size its shadow goes by.
    pub unit: f64,
    /// It moves: its place and radius at a few moments, as far in time one
    /// from the next. Empty: it does not, or not what it is seen through.
    pub way: Vec<(Card, f64)>,
}

/// Everything but a circle gets darker.
pub struct Dim {
    pub x: f32,
    pub y: f32,
    pub by: f32,
    pub from: f32,
    pub to: f32,
}

pub enum Back<'a> {
    Still(&'a Pixmap),
    /// Already with the shadow of the screen.
    Shaded(&'a Pixmap),
    Video(Sampler<'a>),
}

pub struct Scene<'a> {
    pub back: Back<'a>,
    pub screen: Tile<'a>,
    /// On the recording, cut by its shape.
    pub notes: Vec<Sprite>,
    pub dim: Option<Dim>,
    /// Over it, free to leave it.
    pub pointer: Vec<Sprite>,
    pub camera: Option<Tile<'a>>,
    /// How wide the halo of the webcam is, in short sides; 0 is none.
    pub halo: f32,
    pub top: Vec<Sprite>,
}

/// Distance to the edge of a rounded rectangle, negative inside.
#[derive(Clone, Copy)]
pub struct Shape {
    pub cx: f32,
    pub cy: f32,
    pub hw: f32,
    pub hh: f32,
    r: f32,
}

impl Shape {
    pub fn new(rect: Card, r: f64) -> Shape {
        let (hw, hh) = ((rect.w / 2.0) as f32, (rect.h / 2.0) as f32);
        Shape { cx: (rect.x + rect.w / 2.0) as f32, cy: (rect.y + rect.h / 2.0) as f32, hw, hh, r: (r as f32).clamp(0.0, hw.min(hh)) }
    }

    pub fn away(&self, x: f32, y: f32) -> f32 {
        let (qx, qy) = ((x - self.cx).abs() - self.hw + self.r, (y - self.cy).abs() - self.hh + self.r);
        let out = if qx > 0.0 && qy > 0.0 { (qx * qx + qy * qy).sqrt() } else { qx.max(qy) };
        out - self.r
    }

    /// Its edge `by` further in all around.
    pub fn smaller(&self, by: f32) -> Shape {
        Shape { hw: self.hw - by, hh: self.hh - by, r: (self.r - by).max(0.0), ..*self }
    }

    /// How much of the pixel at `x`, `y` is inside.
    fn cover(&self, x: usize, y: usize) -> f32 {
        (0.5 - self.away(x as f32 + 0.5, y as f32 + 0.5)).clamp(0.0, 1.0)
    }

    /// The pixels of row `y` that are inside for sure.
    pub fn whole(&self, y: usize, w: usize) -> (usize, usize) {
        let y = y as f32 + 0.5;
        let qy = (y - self.cy).abs() - self.hh + self.r;
        if qy - self.r > -0.5 {
            return (0, 0);
        }
        // How far in the corner reaches on this row.
        let inset = if qy > 0.0 { self.r - ((self.r - 0.5).powi(2) - qy * qy).max(0.0).sqrt() } else { 0.5 };
        let (a, b) = (self.cx - self.hw + inset + 0.5, self.cx + self.hw - inset - 0.5);
        let a = a.ceil().max(0.0) as usize;
        (a, (b.floor().max(0.0) as usize).clamp(a, w.max(a)))
    }
}

/// What is left of the light at a distance from what makes the shadow: the
/// tail of a bell, in 1/64 of its width up to 4 widths on each side.
static TAIL: std::sync::LazyLock<Vec<f32>> = std::sync::LazyLock::new(|| {
    let erf = |x: f64| {
        // Abramowitz and Stegun 7.1.26, good to 1.5e-7.
        let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
        let p = t * (0.254_829_592 + t * (-0.284_496_736 + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429))));
        (1.0 - p * (-x * x).exp()) * x.signum()
    };
    (0..=513).map(|i| (0.5 - 0.5 * erf((i as f64 / 64.0 - 4.0) / std::f64::consts::SQRT_2)) as f32).collect()
});

/// The shadow of a tile: a tight one that sets it on the background and a
/// wide one that lifts it.
struct Shadow {
    parts: [(Shape, f32, f32); 2],
    /// Farther than this from the wide one there is none.
    reach: f32,
}

impl Shadow {
    fn new(rect: Card, radius: f64, strength: f32, unit: f64) -> Option<Shadow> {
        let s = if strength.is_finite() { strength.clamp(0.0, 1.0) } else { 0.0 };
        if s <= 0.0 {
            return None;
        }
        let wide = unit * (0.022 + 0.028 * s as f64);
        let tight = unit * 0.006;
        let low = |by: f64| Card { y: rect.y + by, ..rect };
        // A blurred corner is rounder than the one that casts it.
        let round = |sigma: f64| (radius * radius + (1.6 * sigma).powi(2)).sqrt();
        Some(Shadow {
            parts: [
                (Shape::new(low(tight * 0.6), round(tight)), tight as f32, 0.42 * s),
                (Shape::new(low(wide * 0.55), round(wide)), wide as f32, 0.85 * s),
            ],
            reach: (wide * 3.6) as f32,
        })
    }

    /// The light that gets to a pixel.
    fn light(&self, x: f32, y: f32) -> f32 {
        let mut keep = 1.0;
        for (shape, sigma, alpha) in &self.parts {
            let u = ((shape.away(x, y) / sigma + 4.0) * 64.0).clamp(0.0, 512.0);
            let i = u as usize;
            let t = TAIL[i] + (TAIL[i + 1] - TAIL[i]) * (u - i as f32);
            keep *= 1.0 - alpha * t;
        }
        keep
    }

    /// Darken `row` (pixel row `y`), but not between `skip`.
    fn row(&self, row: &mut [u8], y: usize, skip: (usize, usize)) {
        let (shape, ..) = &self.parts[1];
        let w = row.len() / 4;
        let fy = y as f32 + 0.5;
        if (fy - shape.cy).abs() - shape.hh > self.reach {
            return;
        }
        let from = (shape.cx - shape.hw - self.reach).max(0.0) as usize;
        let to = ((shape.cx + shape.hw + self.reach).max(0.0).ceil() as usize).min(w);
        for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate().take(to).skip(from) {
            if x >= skip.0 && x < skip.1 {
                continue;
            }
            let keep = self.light(x as f32 + 0.5, fy);
            let g = grain(x, y);
            for c in &mut px[..3] {
                *c = (*c as f32 * keep + g).min(255.0) as u8;
            }
        }
    }
}

/// The shadow of a tile on `pm`, to be used again and again.
pub fn bake(pm: &mut Pixmap, rect: Card, radius: f64, strength: f32, unit: f64) {
    let Some(shadow) = Shadow::new(rect, radius, strength, unit) else { return };
    let stride = pm.width() as usize * 4;
    pixels::bands(pm.data_mut(), stride, |y0, band| {
        for (i, row) in band.chunks_exact_mut(stride).enumerate() {
            shadow.row(row, y0 + i, (0, 0));
        }
    });
}

fn blend(o: &mut [u8; 4], s: &[u8; 4], cov: f32) {
    let k = (cov * 256.0 + 0.5) as u32;
    let keep = 65280 - s[3] as u32 * k;
    for c in 0..3 {
        o[c] = ((s[c] as u32 * k * 255 + o[c] as u32 * keep + 32640) / 65280).min(255) as u8;
    }
    o[3] = 255;
}

/// How much of the time a pixel is inside of an edge that is `a` away at
/// first and `b` at the end, going from one to the other.
fn meanwhile(a: f32, b: f32) -> f32 {
    // All of what `cover` says up to a distance.
    let sum = |d: f32| if d < -0.5 { d + 0.5 } else { let d = d.min(0.5) + 0.5; d - d * d / 2.0 };
    if (a - b).abs() < 0.01 { (0.5 - (a + b) / 2.0).clamp(0.0, 1.0) } else { ((sum(b) - sum(a)) / (b - a)).clamp(0.0, 1.0) }
}

struct Ready<'a> {
    tile: &'a Tile<'a>,
    shape: Shape,
    /// The ones of `Tile::way`.
    way: Vec<Shape>,
    shadow: Option<Shadow>,
    halo: Option<Halo>,
}

impl<'a> Ready<'a> {
    fn new(tile: &'a Tile<'a>, shadow: bool) -> Ready<'a> {
        let shadow = if shadow { Shadow::new(tile.rect, tile.radius, tile.shadow, tile.unit) } else { None };
        let way = tile.way.iter().map(|(rect, r)| Shape::new(*rect, *r)).collect();
        Ready { tile, shape: Shape::new(tile.rect, tile.radius), way, shadow, halo: None }
    }

    /// The pixels of row `y` that are inside for sure, all of the time.
    fn whole(&self, y: usize, w: usize) -> (usize, usize) {
        if let Some(h) = &self.halo {
            return h.whole(y);
        }
        let of = if self.way.is_empty() { std::slice::from_ref(&self.shape) } else { &self.way[..] };
        let all = of.iter().map(|s| s.whole(y, w)).reduce(|a, b| (a.0.max(b.0), a.1.min(b.1))).unwrap_or((0, 0));
        if all.0 < all.1 { all } else { (0, 0) }
    }

    fn cover(&self, x: usize, y: usize) -> f32 {
        if let Some(h) = &self.halo {
            return h.cover(x, y);
        }
        if self.way.len() < 2 {
            return self.shape.cover(x, y);
        }
        let away = |s: &Shape| s.away(x as f32 + 0.5, y as f32 + 0.5);
        let mut last = away(&self.way[0]);
        let mut sum = 0.0;
        for s in &self.way[1..] {
            let now = away(s);
            sum += meanwhile(last, now);
            last = now;
        }
        sum / (self.way.len() - 1) as f32
    }

    /// None of it is on a row.
    fn misses(&self, y: usize) -> bool {
        let out = |s: &Shape| (y as f32 + 0.5 - s.cy).abs() - s.hh >= 0.5;
        if self.way.is_empty() { out(&self.shape) } else { self.way.iter().all(out) }
    }

    fn row(&self, y: usize, row: &mut [u8], line: &mut [u8], s: &mut Scratch) {
        let w = row.len() / 4;
        let whole = self.whole(y, w);
        if let Some(sh) = &self.shadow {
            sh.row(row, y, whole);
        }
        let v = &self.tile.video;
        if self.misses(y) || v.width() == 0 {
            return;
        }
        v.row(y, s, line);
        let (x0, x1) = (v.left(), v.left() + v.width());
        let (a, b) = (whole.0.clamp(x0, x1), whole.1.clamp(x0, x1));
        row[a * 4..b * 4].copy_from_slice(&line[(a - x0) * 4..(b - x0) * 4]);
        let from = line.as_chunks::<4>().0;
        for x in (x0..a).chain(b.max(a)..x1) {
            let cov = self.cover(x, y);
            if cov > 0.0 {
                blend(&mut row.as_chunks_mut::<4>().0[x], &from[x - x0], cov);
            }
        }
    }
}

fn sprites(list: &[Sprite], y: usize, row: &mut [u8], cut: Option<&Shape>) {
    let w = (row.len() / 4) as i32;
    for s in list {
        let sy = y as i32 - s.y;
        let (sw, sh) = (s.pix.width() as i32, s.pix.height() as i32);
        if sy < 0 || sy >= sh || s.alpha <= 0.0 {
            continue;
        }
        let (x0, x1) = (s.x.max(0), (s.x + sw).min(w));
        if x0 >= x1 {
            continue;
        }
        let whole = cut.map(|c| c.whole(y, w as usize));
        let from = &s.pix.data().as_chunks::<4>().0[(sy * sw + x0 - s.x) as usize..][..(x1 - x0) as usize];
        let to = &mut row.as_chunks_mut::<4>().0[x0 as usize..x1 as usize];
        for (i, (o, p)) in to.iter_mut().zip(from).enumerate() {
            if p[3] == 0 {
                continue;
            }
            let x = x0 as usize + i;
            let cov = match (cut, whole) {
                (Some(c), Some((a, b))) if x < a || x >= b => c.cover(x, y),
                _ => 1.0,
            };
            blend(o, p, cov * s.alpha.min(1.0));
        }
    }
}

/// The bands of a picture with a halo: `first` what is under the webcam,
/// and once it is out of focus the same ones again, in `last`. `rest`, any
/// time.
struct Turns<'b> {
    first: Vec<(usize, &'b mut [u8])>,
    drawing: usize,
    small: Vec<(usize, Vec<[f32; 3]>)>,
    haze: Option<Arc<Haze>>,
    last: Vec<(usize, &'b mut [u8])>,
    rest: Vec<(usize, &'b mut [u8])>,
    broken: bool,
}

fn lock<'a, 'b>(m: &'a Mutex<Turns<'b>>) -> MutexGuard<'a, Turns<'b>> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A thread that ends badly does not leave the others waiting for it.
struct Alive<'a, 'b>(&'a Mutex<Turns<'b>>, &'a Condvar);

impl Drop for Alive<'_, '_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            lock(self.0).broken = true;
            self.1.notify_all();
        }
    }
}

impl Scene<'_> {
    /// Draw all of it, opaque. `threads`: 1, or as many as there are.
    pub fn draw(&self, out: &mut Pixmap, shared: bool) {
        let screen = Ready::new(&self.screen, !matches!(self.back, Back::Shaded(_)));
        let mut camera = self.camera.as_ref().map(|t| Ready::new(t, true));
        let size = (out.width() as usize, out.height() as usize);
        let halo = camera.as_mut().and_then(|c| {
            c.halo = Halo::new(c.shape, self.halo, size);
            c.halo
        });
        let Some(halo) = halo else {
            return rows(out, shared, |y, row, line, s| {
                self.under(y, row, &screen, line, s);
                self.over(y, row, camera.as_ref(), None, line, s);
            });
        };
        let Some(camera) = &camera else { return };
        self.haloed(out, shared, &screen, camera, &halo);
    }

    /// The same with the halo, which needs what is behind the webcam to be
    /// there, all of it, before it goes out of focus. Those rows go first,
    /// and nobody waits for them while there are others to draw.
    fn haloed(&self, out: &mut Pixmap, shared: bool, screen: &Ready, camera: &Ready, halo: &Halo) {
        let stride = out.width() as usize * 4;
        let n = if shared { threads() } else { 1 };
        let per = (out.height() as usize).div_ceil(n * 3).max(8);
        fn bands<'b>(data: &'b mut [u8], from: usize, per: usize, stride: usize) -> Vec<(usize, &'b mut [u8])> {
            data.chunks_mut(per * stride).enumerate().map(|(i, b)| (from + i * per, b)).collect()
        }
        let (from, to) = halo.rows;
        let (above, more) = out.data_mut().split_at_mut(from * stride);
        let (near, below) = more.split_at_mut((to - from) * stride);
        let first = bands(near, from, per.next_multiple_of(halo.step()), stride);
        let mut rest = bands(above, 0, per, stride);
        rest.extend(bands(below, to, per, stride));
        let turns = Mutex::new(Turns { drawing: 0, small: vec![], haze: None, last: Vec::with_capacity(first.len()), first, rest, broken: false });
        let bell = Condvar::new();
        let work = || {
            let _alive = Alive(&turns, &bell);
            let mut s = Scratch::default();
            let mut line = vec![0u8; stride];
            let mut t = lock(&turns);
            loop {
                if let Some((y0, band)) = t.first.pop() {
                    t.drawing += 1;
                    drop(t);
                    for (i, row) in band.chunks_exact_mut(stride).enumerate() {
                        self.under(y0 + i, row, screen, &mut line, &mut s);
                    }
                    let small = halo.gather(band);
                    t = lock(&turns);
                    t.small.push((y0, small));
                    t.last.push((y0, band));
                    t.drawing -= 1;
                    if t.first.is_empty() && t.drawing == 0 {
                        let mut parts = std::mem::take(&mut t.small);
                        drop(t);
                        parts.sort_by_key(|p| p.0);
                        let haze = halo.blur(parts.into_iter().flat_map(|p| p.1).collect());
                        t = lock(&turns);
                        t.haze = Some(Arc::new(haze));
                        bell.notify_all();
                    }
                } else if let Some((haze, (y0, band))) = t.haze.clone().and_then(|h| Some((h, t.last.pop()?))) {
                    drop(t);
                    for (i, row) in band.chunks_exact_mut(stride).enumerate() {
                        self.over(y0 + i, row, Some(camera), Some((halo, &haze)), &mut line, &mut s);
                    }
                    t = lock(&turns);
                } else if let Some((y0, band)) = t.rest.pop() {
                    drop(t);
                    for (i, row) in band.chunks_exact_mut(stride).enumerate() {
                        self.under(y0 + i, row, screen, &mut line, &mut s);
                        self.over(y0 + i, row, Some(camera), None, &mut line, &mut s);
                    }
                    t = lock(&turns);
                } else if t.haze.is_some() || t.broken {
                    break;
                } else {
                    t = bell.wait(t).unwrap_or_else(|e| e.into_inner());
                }
            }
        };
        std::thread::scope(|s| {
            for _ in 1..n {
                s.spawn(work);
            }
            work();
        });
    }

    /// Everything up to the webcam.
    fn under(&self, y: usize, row: &mut [u8], screen: &Ready, line: &mut [u8], s: &mut Scratch) {
        let w = row.len() / 4;
        let (a, b) = screen.whole(y, w);
        // Zoomed in, the recording covers all of it.
        if a > 0 || b < w {
            match &self.back {
                Back::Still(pm) | Back::Shaded(pm) => row.copy_from_slice(&pm.data()[y * w * 4..(y + 1) * w * 4]),
                Back::Video(v) => v.row(y, s, row),
            }
        }
        screen.row(y, row, line, s);
        sprites(&self.notes, y, row, Some(&screen.shape));
        if let Some(d) = &self.dim {
            d.row(y, row, &screen.shape);
        }
        sprites(&self.pointer, y, row, None);
    }

    /// The webcam and what is on it.
    fn over(&self, y: usize, row: &mut [u8], camera: Option<&Ready>, halo: Option<(&Halo, &Haze)>, line: &mut [u8], s: &mut Scratch) {
        if let Some((halo, haze)) = halo {
            halo.row(haze, y, row);
        }
        if let Some(c) = camera {
            c.row(y, row, line, s);
        }
        sprites(&self.top, y, row, None);
    }
}

impl Dim {
    fn row(&self, y: usize, row: &mut [u8], shape: &Shape) {
        let w = row.len() / 4;
        let (from, to) = (((shape.cx - shape.hw).max(0.0)) as usize, ((shape.cx + shape.hw).ceil().max(0.0) as usize).min(w));
        let dy = y as f32 + 0.5 - self.y;
        for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate().take(to).skip(from) {
            let dx = x as f32 + 0.5 - self.x;
            let far = (dx * dx + dy * dy).sqrt();
            let t = ((far - self.from) / (self.to - self.from).max(1e-3)).clamp(0.0, 1.0);
            let by = self.by * t * t * (3.0 - 2.0 * t);
            if by <= 0.002 {
                continue;
            }
            let keep = 1.0 - by * shape.cover(x, y);
            for c in &mut px[..3] {
                *c = (*c as f32 * keep + 0.5) as u8;
            }
        }
    }
}

/// `f` on every row of `out`, with a line and some more to work with.
fn rows(out: &mut Pixmap, shared: bool, f: impl Fn(usize, &mut [u8], &mut [u8], &mut Scratch) + Sync) {
    let stride = out.width() as usize * 4;
    let draw = |y0: usize, band: &mut [u8]| {
        let mut s = Scratch::default();
        let mut line = vec![0u8; stride];
        for (i, row) in band.chunks_exact_mut(stride).enumerate() {
            f(y0 + i, row, &mut line, &mut s);
        }
    };
    if shared {
        shares(out.data_mut(), stride, draw);
    } else {
        draw(0, out.data_mut());
    }
}

fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get()).min(12)
}

/// `f` on small bands of rows, given out as threads get free: the rows of
/// the recording cost much more than the ones of the background.
fn shares(data: &mut [u8], stride: usize, f: impl Fn(usize, &mut [u8]) + Sync) {
    let rows = data.len() / stride.max(1);
    let n = threads();
    if n < 2 || rows < 64 {
        return f(0, data);
    }
    let per = rows.div_ceil(n * 3).max(8);
    let todo = Mutex::new(data.chunks_mut(per * stride).enumerate());
    let work = || loop {
        let next = todo.lock().unwrap_or_else(|e| e.into_inner()).next();
        let Some((i, band)) = next else { break };
        f(i * per, band);
    };
    std::thread::scope(|s| {
        for _ in 1..n {
            s.spawn(work);
        }
        work();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_whole_part_of_a_row_is_whole() {
        for (rect, r) in [
            (Card { x: 10.3, y: 5.7, w: 60.4, h: 40.2 }, 9.0),
            (Card { x: 0.0, y: 0.0, w: 80.0, h: 50.0 }, 0.0),
            (Card { x: -30.0, y: -20.0, w: 160.0, h: 100.0 }, 12.0),
            (Card { x: 20.0, y: 5.0, w: 40.0, h: 40.0 }, 20.0),
        ] {
            let s = Shape::new(rect, r);
            for y in 0..50 {
                let (a, b) = s.whole(y, 80);
                assert!(b <= 80);
                for x in a..b {
                    assert!(s.cover(x, y) > 0.995, "{rect:?} {x},{y}: {}", s.cover(x, y));
                }
                // And it is not a waste: right outside there is an edge.
                if b > a && a > 2 {
                    assert!(s.cover(a - 3, y) < 0.999, "{rect:?} {a},{y}");
                }
            }
        }
    }

    #[test]
    fn a_shadow_is_soft_and_ends() {
        let mut pm = Pixmap::new(400, 300).unwrap();
        pm.fill(tiny_skia::Color::from_rgba8(200, 200, 200, 255));
        bake(&mut pm, Card { x: 100.0, y: 80.0, w: 200.0, h: 120.0 }, 8.0, 0.6, 300.0);
        let row: Vec<i32> = (0..400).map(|x| pm.pixels()[150 * 400 + x].red() as i32).collect();
        assert_eq!((row[0], row[399]), (200, 200));
        assert!(row[98] < 150, "{}", row[98]);
        // It only gets darker towards it, bit by bit.
        assert!(row[..100].windows(2).all(|w| w[1] <= w[0] + 1 && w[0] - w[1] < 16), "{:?}", &row[..100]);
        // Lower than what casts it.
        let at = |y: usize| pm.pixels()[y * 400 + 200].red();
        assert!(at(205) < at(75));
    }
}
