//! The censor tool. What it draws only looks like the picture under it:
//! averages of small blocks can be matched back to the text they came from,
//! so only the average and the contrast of areas many letters wide are read,
//! and the blocks inside each one get random tones of them.

use std::hash::{BuildHasher, RandomState};
use std::sync::{Arc, LazyLock, Mutex};

use tiny_skia::{Pixmap, Transform};

use super::frame::R;

/// The picture to hide, its transform from image coordinates and a number
/// that changes with its pixels.
pub struct Under<'a> {
    pub pm: &'a Pixmap,
    pub t: Transform,
    pub id: u64,
}

impl Under<'_> {
    /// Is it dark around image point `p`?
    pub fn dark(&self, p: (f32, f32), reach: f32) -> bool {
        let mut c = [tiny_skia::Point::from_xy(p.0 - reach, p.1 - reach), tiny_skia::Point::from_xy(p.0 + reach, p.1 + reach)];
        self.t.map_points(&mut c);
        let a = area(self.pm, c[0].x, c[0].y, c[1].x, c[1].y);
        a.solid && a.rgb[0] * 0.3 + a.rgb[1] * 0.6 + a.rgb[2] * 0.1 < 96.0
    }
}

/// Blocks on each side of an area that is averaged.
const AREA: usize = 4;
/// Pixels read per side of an area.
const SAMPLES: usize = 32;

/// The tones of the blocks, straight RGB; alpha 0 where there is nothing.
struct Tones {
    nx: usize,
    ny: usize,
    c: Vec<[f32; 4]>,
}

/// What an area looks like from afar.
#[derive(Clone, Copy, Default)]
struct Area {
    rgb: [f32; 3],
    /// How much its brightness varies.
    spread: f32,
    solid: bool,
}

fn area(pm: &Pixmap, x0: f32, y0: f32, x1: f32, y1: f32) -> Area {
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let span = |a: f32, b: f32, len: usize| {
        let a = (a.floor().max(0.0) as usize).min(len);
        (a, (b.ceil().max(0.0) as usize).min(len))
    };
    let ((x0, x1), (y0, y1)) = (span(x0, x1, w), span(y0, y1, h));
    let step = ((x1.saturating_sub(x0)).max(y1.saturating_sub(y0)) / SAMPLES).max(1);
    let px = pm.pixels();
    let (mut sum, mut alpha, mut n) = ([0u64; 3], 0u64, 0u64);
    let (mut light, mut light2) = (0f64, 0f64);
    for y in (y0..y1).step_by(step) {
        for p in px[y * w + x0..y * w + x1].iter().step_by(step) {
            let c = [p.red() as u64, p.green() as u64, p.blue() as u64];
            for (s, c) in sum.iter_mut().zip(c) {
                *s += c;
            }
            alpha += p.alpha() as u64;
            let l = (c[0] * 3 + c[1] * 6 + c[2]) as f64 / 10.0;
            light += l;
            light2 += l * l;
            n += 1;
        }
    }
    if n == 0 || alpha < n * 8 {
        return Area::default();
    }
    let k = 255.0 / alpha as f32;
    let mean = light / n as f64;
    Area { rgb: sum.map(|v| v as f32 * k), spread: (light2 / n as f64 - mean * mean).max(0.0).sqrt() as f32, solid: true }
}

/// Random tones that no one can work out again: not even this program once
/// it is closed.
static DICE: LazyLock<RandomState> = LazyLock::new(RandomState::new);

fn tones(r: R, block: f32, soft: bool, under: &Under) -> Tones {
    let (nx, ny) = (((r.w / block).ceil() as usize).max(1), ((r.h / block).ceil() as usize).max(1));
    let (ax, ay) = (nx.div_ceil(AREA), ny.div_ceil(AREA));
    let side = block * AREA as f32;
    let mut areas = Vec::with_capacity(ax * ay);
    for j in 0..ay {
        for i in 0..ax {
            let (x, y) = (r.x + i as f32 * side, r.y + j as f32 * side);
            let mut c = [
                tiny_skia::Point::from_xy(x, y),
                tiny_skia::Point::from_xy((x + side).min(r.x + r.w), (y + side).min(r.y + r.h)),
            ];
            under.t.map_points(&mut c);
            areas.push(area(under.pm, c[0].x, c[0].y, c[1].x, c[1].y));
        }
    }
    let swing = if soft { 0.6 } else { 0.9 };
    let mut c = Vec::with_capacity(nx * ny);
    for j in 0..ny {
        for i in 0..nx {
            if !areas[j / AREA * ax + i / AREA].solid {
                c.push([0.0; 4]);
                continue;
            }
            // Between the middles of the areas around it.
            let near = |v: usize, len: usize| {
                let u = ((v as f32 + 0.5) / AREA as f32 - 0.5).clamp(0.0, len as f32 - 1.0);
                (u as usize, (u as usize + 1).min(len - 1), u.fract())
            };
            let ((i0, i1, fx), (j0, j1, fy)) = (near(i, ax), near(j, ay));
            let (mut rgb, mut spread, mut sum) = ([0f32; 3], 0f32, 0f32);
            for (a, k) in [(j0 * ax + i0, (1.0 - fx) * (1.0 - fy)), (j0 * ax + i1, fx * (1.0 - fy)), (j1 * ax + i0, (1.0 - fx) * fy), (j1 * ax + i1, fx * fy)] {
                if areas[a].solid {
                    for (t, v) in rgb.iter_mut().zip(areas[a].rgb) {
                        *t += v * k;
                    }
                    spread += areas[a].spread * k;
                    sum += k;
                }
            }
            let dice = (DICE.hash_one((i, j)) >> 40) as f32 / (1u32 << 23) as f32 - 1.0;
            let shift = dice * spread * swing / sum;
            let tone = |v: f32| ((v / sum + shift) / 8.0).round() * 8.0;
            c.push([tone(rgb[0]).clamp(0.0, 255.0), tone(rgb[1]).clamp(0.0, 255.0), tone(rgb[2]).clamp(0.0, 255.0), 255.0]);
        }
    }
    Tones { nx, ny, c }
}

type Key = (u64, [u32; 5], bool);

/// The tones of what is on screen, so that drawing something else over a
/// censored part doesn't read the picture again.
fn cached(r: R, block: f32, soft: bool, under: &Under) -> Arc<Tones> {
    static KEPT: Mutex<Vec<(Key, Arc<Tones>)>> = Mutex::new(Vec::new());
    let key = (under.id, [r.x, r.y, r.w, r.h, block].map(f32::to_bits), soft);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, t)) = kept.iter().find(|(k, _)| *k == key) {
        return t.clone();
    }
    let t = Arc::new(tones(r, block, soft, under));
    if kept.len() >= 24 {
        kept.remove(0);
    }
    kept.push((key, t.clone()));
    t
}

/// Hide `r` (image coordinates) of `pm`, drawn with `t`, with blocks of
/// `block` image pixels: flat, or melted together when `soft`.
pub fn draw(pm: &mut Pixmap, r: R, t: Transform, block: f32, soft: bool, under: &Under) {
    if r.w <= 0.0 || r.h <= 0.0 || t.sx <= 0.0 {
        return;
    }
    let block = block.max(1.0);
    let tones = cached(r, block, soft, under);
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let span = |a: f32, len: f32, shift: f32, max: usize| {
        let at = |v: f32| ((v * t.sx + shift).round().max(0.0) as usize).min(max);
        (at(a), at(a + len))
    };
    let ((x0, x1), (y0, y1)) = (span(r.x, r.w, t.tx, w), span(r.y, r.h, t.ty, h));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    // Pixel to blocks.
    let to = |v: usize, shift: f32, from: f32| (((v as f32 + 0.5 - shift) / t.sx - from) / block).max(0.0);
    let (nx, ny) = (tones.nx, tones.ny);
    // Weights of the four blocks around, a cubic B-spline.
    let spline = |u: f32, len: usize| {
        let u = u - 0.5;
        let i = u.floor();
        let f = u - i;
        let g = 1.0 - f;
        let k = [g * g * g, 3.0 * f * f * f - 6.0 * f * f + 4.0, 3.0 * g * g * g - 6.0 * g * g + 4.0, f * f * f].map(|v| v / 6.0);
        let at = [-1, 0, 1, 2].map(|d| (i as i64 + d).clamp(0, len as i64 - 1) as usize);
        (at, k)
    };
    let columns: Vec<_> = (x0..x1).map(|x| to(x, t.tx, r.x)).collect();
    let across: Vec<_> = if soft { columns.iter().map(|u| spline(*u, nx)).collect() } else { Vec::new() };
    let mut line = vec![[0f32; 4]; nx];
    for (y, row) in pm.data_mut().chunks_exact_mut(w * 4).enumerate().take(y1).skip(y0) {
        let v = to(y, t.ty, r.y);
        let row = row[x0 * 4..x1 * 4].as_chunks_mut::<4>().0;
        if soft {
            let (at, k) = spline(v, ny);
            for (i, l) in line.iter_mut().enumerate() {
                *l = [0.0; 4];
                for (j, k) in at.iter().zip(k) {
                    for c in 0..4 {
                        l[c] += tones.c[j * nx + i][c] * if c < 3 { k * tones.c[j * nx + i][3] / 255.0 } else { k };
                    }
                }
            }
            for (o, (at, k)) in row.iter_mut().zip(&across) {
                let mut c = [0f32; 4];
                for (i, k) in at.iter().zip(k) {
                    for (c, v) in c.iter_mut().zip(line[*i]) {
                        *c += v * k;
                    }
                }
                if c[3] >= 1.0 {
                    let m = 255.0 / c[3];
                    *o = [(c[0] * m + 0.5) as u8, (c[1] * m + 0.5) as u8, (c[2] * m + 0.5) as u8, 255];
                }
            }
        } else {
            let j = (v as usize).min(ny - 1);
            for (o, u) in row.iter_mut().zip(&columns) {
                let c = tones.c[j * nx + (*u as usize).min(nx - 1)];
                if c[3] > 0.0 {
                    *o = [c[0] as u8, c[1] as u8, c[2] as u8, 255];
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Black and white pixels placed by `on`, half of them in every area.
    fn page(on: impl Fn(u32, u32) -> bool) -> Pixmap {
        let mut pm = Pixmap::new(256, 128).unwrap();
        for y in 0..128 {
            for x in 0..256 {
                let v = if on(x, y) { 255 } else { 0 };
                pm.pixels_mut()[(y * 256 + x) as usize] = tiny_skia::PremultipliedColorU8::from_rgba(v, v, v, 255).unwrap();
            }
        }
        pm
    }

    fn hidden(under: &Pixmap, id: u64, soft: bool) -> Pixmap {
        let mut pm = under.clone();
        let u = Under { pm: under, t: Transform::identity(), id };
        draw(&mut pm, R::new(0.0, 0.0, 256.0, 128.0), Transform::identity(), 8.0, soft, &u);
        pm
    }

    /// Nothing of what was inside an area is left: two texts with as much
    /// ink come out the same, pixel by pixel.
    #[test]
    fn what_was_under_cannot_be_told() {
        let stripes = page(|x, _| (x / 16) % 2 == 0);
        let rows = page(|_, y| (y / 4) % 2 == 0);
        for (soft, id) in [(false, 9001), (true, 9003)] {
            let a = hidden(&stripes, id, soft);
            assert_eq!(a.data(), hidden(&rows, id + 1, soft).data());
            assert_ne!(a.data(), stripes.data());
            // It still looks like something: its tones vary.
            let tones: std::collections::HashSet<u8> = a.pixels().iter().map(|p| p.red()).collect();
            assert!(tones.len() > 4, "{}", tones.len());
        }
    }

    #[test]
    fn it_covers_exactly_its_rectangle() {
        let red = {
            let mut p = Pixmap::new(100, 100).unwrap();
            p.fill(tiny_skia::Color::from_rgba8(200, 0, 0, 255));
            p
        };
        let mut pm = Pixmap::new(100, 100).unwrap();
        let u = Under { pm: &red, t: Transform::identity(), id: 9005 };
        draw(&mut pm, R::new(20.0, 30.0, 41.0, 13.0), Transform::identity(), 8.0, false, &u);
        let on = |x: usize, y: usize| pm.pixels()[y * 100 + x].alpha();
        assert_eq!((on(19, 35), on(20, 30), on(60, 42), on(61, 42), on(30, 43)), (0, 255, 255, 0, 0));
        // A flat color stays itself.
        assert_eq!(pm.pixels()[35 * 100 + 30].red(), 200);
    }
}
