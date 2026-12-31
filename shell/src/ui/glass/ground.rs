//! What a pane goes of its own so that all that is written on it is of one ink. What is behind
//! a pane is of many lights (a white window beside a dark one, a wood); where that ink would
//! not read the pane is a little deeper, or lighter, as softly as what is behind is out of
//! focus, and nowhere else. It is of the pane and not of the letters: there is no blot under
//! a word, and what is behind is still seen through it.
//!
//! It is worked out from the cells of the picture (`ink::Cells`) once for each picture and
//! place, and kept (`ink::Inks`); a pane over one light that reads has none.
//!
//! A pane that its window paints apart from what is on it (`wayland::panel`), and one that hangs
//! in a bar, has it in the picture it shows (`Ground::on`): it is one tone from rim to rim, its
//! arcs too, and a frame copies.

use std::sync::{Arc, Mutex};

use super::behind::{lerp_px, Behind};
use super::hands;
use super::ink::CELL;
use crate::ui::layout::RectF;
use crate::ui::Side;

/// As light as the ground of a light ink is at the most, and the one of a dark ink at the
/// least, of 255: there is still a control over it, that is lighter than it (darker).
pub const ENDS: (f32, f32) = (90.0, 140.0);
/// How much of it is of all a smoked pane at the most, as its worst cell asks: what the shell's
/// own glass asks over white. What a clearer one needs past that is only where it needs it.
const WHOLE: f32 = 0.22;
/// How much further than `ENDS` it goes in a cell that has something light and something dark in
/// it, on glass with no frost.
const BUSY: f32 = 28.0;
/// Under this there is nothing to see of it.
const LEAST: f32 = 0.02;

/// How deep it goes in each cell of a pane.
#[derive(Debug)]
pub struct Ground {
    /// It goes to black, for a light ink, or to white.
    dark: bool,
    /// Its first cell, and how many.
    x: i32,
    y: i32,
    w: usize,
    h: usize,
    /// Of 256 * 256.
    much: Vec<i32>,
    /// The most there is of it in a cell, 0..=1.
    pub most: f32,
    /// The outline of the pane, px of the output, how round it is, and how soft this is at it.
    at: [f32; 4],
    r: f32,
    soft: f32,
    /// The pane is painted with this in the picture it shows (`on`), and not laid over it:
    /// there is some wherever there is pane.
    pub apart: bool,
}
/// One, and how much of it there is now, of 256.
#[derive(Clone, Debug)]
pub struct Under(pub Arc<Ground>, pub u32);

impl Ground {
    /// Of a pane at `at` (px of the output). `dark`: what is written on it is light.
    pub fn of(b: &Behind, at: [f32; 4], pane: &Region, scale: f32, dark: bool) -> Option<Self> {
        if b.veil.is_some() || b.w == 0 || b.h == 0 || at[2] <= at[0] || at[3] <= at[1] {
            return None;
        }
        // Only where there is a picture. One that opens right after another is over the picture of
        // that one until its own comes, and that may be at the other end of the bar.
        let (x0, y0) = (at[0].max(b.at.0 as f32), at[1].max(b.at.1 as f32));
        let (x1, y1) = (at[2].min((b.at.0 + b.w as i32) as f32), at[3].min((b.at.1 + b.h as i32) as f32));
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        // All that hangs in a bar has the same, from end to end of it: an island that gets longer
        // or shorter keeps the one it had, and its arcs have it too.
        let (x0, y0, x1, y1) = match pane.hangs {
            Some(Side::Top | Side::Bottom) => (b.at.0 as f32, y0, (b.at.0 + b.w as i32) as f32, y1),
            Some(Side::Left | Side::Right) => (x0, b.at.1 as f32, x1, (b.at.1 + b.h as i32) as f32),
            None => (x0, y0, x1, y1),
        };
        let cells = b.cells();
        // One more at each side, and another for what is between two.
        let first = |v: f32| (v as i32).div_euclid(CELL) - 2;
        let last = |v: f32| (v as i32).div_euclid(CELL) + 3;
        let (x, y) = (first(x0), first(y0));
        let (w, h) = ((last(x1) - x) as usize, (last(y1) - y) as usize);
        let asks = |x: i32, y: i32| {
            // (Lines of a page, lights of a city: with no frost they are as they are.)
            let v = cells.worst_of(x, y, dark);
            let (low, high) = if v == cells.light_of(x, y) { ENDS } else {
                // Some of what is there is worse than that: it goes a bit further, as the two differ.
                let busy = ((v - cells.worst_of(x, y, !dark)).abs() / 80.0).min(1.0) * BUSY;
                (ENDS.0 - busy, ENDS.1 + busy)
            };
            if dark { 1.0 - low / v.max(low) } else { 1.0 - (255.0 - high) / (255.0 - v.min(high)) }
        };
        let own: Vec<f32> = (0..w * h).map(|i| asks(x + (i % w) as i32, y + (i / w) as i32)).collect();
        // Up to there it is of all the pane: with each cell held at the same light, what is behind
        // would be a flat gray with a ring around each shape.
        let whole = own.iter().copied().fold(0.0, f32::max);
        if whole < LEAST {
            return None;
        }
        let whole = whole.min(WHOLE * b.through.smoked());
        let own: Vec<f32> = own.into_iter().map(|v| v.max(whole)).collect();
        // Some of what the one beside it asks for, and then as soft as two of them.
        let around = |all: &[f32], f: &dyn Fn(&[f32; 3]) -> f32| -> Vec<f32> {
            let near = |v: usize, by: i32, n: usize| (v as i32 + by).clamp(0, n as i32 - 1) as usize;
            let across: Vec<f32> = (0..w * h).map(|i| f(&[-1, 0, 1].map(|d| all[i / w * w + near(i % w, d, w)]))).collect();
            (0..w * h).map(|i| f(&[-1, 0, 1].map(|d| across[near(i / w, d, h) * w + i % w]))).collect()
        };
        let more = around(&own, &|v| v[0].max(v[1]).max(v[2]));
        let own: Vec<f32> = own.iter().zip(&more).map(|(a, b)| a + (b - a) * 0.6).collect();
        let much = around(&own, &|v| (v[0] + 2.0 * v[1] + v[2]) * 0.25);
        let most = much.iter().copied().fold(0.0, f32::max);
        Some(Self { dark, x, y, w, h, much: much.into_iter().map(|v| (v.clamp(0.0, 1.0) * 65536.0) as i32).collect(), most, at, r: pane.r, soft: 3.0 * scale, apart: pane.apart || pane.hangs.is_some() })
    }

    /// How much of it there is in each px of a row, of 256, from (`x`, `y`) of the output on.
    /// False: none in all of it.
    fn row(&self, x: i32, y: i32, part: u32, out: &mut [u16]) -> bool {
        let v = (y as f32 + 0.5) / CELL as f32 - 0.5 - self.y as f32;
        let j = v.floor().clamp(0.0, self.h as f32 - 2.0);
        let k = ((v - j).clamp(0.0, 1.0) * 256.0) as i32;
        let (up, down) = (&self.much[j as usize * self.w..][..self.w], &self.much[(j as usize + 1) * self.w..][..self.w]);
        let of = |i: i32| {
            let i = i.clamp(0, self.w as i32 - 1) as usize;
            ((up[i] * (256 - k) + down[i] * k) >> 16).clamp(0, 256)
        };
        let (mut any, half, mut done) = (0, CELL / 2, 0usize);
        while done < out.len() {
            // From the middle of a cell to the one of the next.
            let from = x + done as i32 - half;
            let i = from.div_euclid(CELL);
            let at = from - i * CELL;
            let n = ((CELL - at) as usize).min(out.len() - done);
            let (a, b) = (of(i - self.x) * part as i32 >> 8, of(i - self.x + 1) * part as i32 >> 8);
            any |= a | b;
            for (n, o) in out[done..done + n].iter_mut().enumerate() {
                *o = (a + (b - a) * (at + n as i32) / CELL) as u16;
            }
            done += n;
        }
        if any == 0 || self.apart {
            return any != 0;
        }
        // Nothing of it out of the pane.
        let [x0, y0, x1, y1] = self.at;
        let fy = y as f32 + 0.5;
        let ramp = |d: f32| {
            let t = (d / self.soft).clamp(0.0, 1.0);
            ((t * t * (3.0 - 2.0 * t)) * 256.0) as u32
        };
        let level = ramp(fy - y0).min(ramp(y1 - fy));
        let far = self.r.max(self.soft);
        let n = out.len() as i32;
        let a = (((x0 + far).ceil() as i32).saturating_sub(x)).clamp(0, n);
        let b = (((x1 - far).floor() as i32).saturating_sub(x)).clamp(a, n);
        if level < 256 {
            out[a as usize..b as usize].iter_mut().for_each(|o| *o = (u32::from(*o) * level >> 8) as u16);
        }
        let deep = (fy - y0).min(y1 - fy);
        for i in (0..a).chain(b..n) {
            let fx = (x + i) as f32 + 0.5;
            let side = (fx - x0).min(x1 - fx);
            let mut k = level.min(ramp(side));
            if side < self.r && deep < self.r {
                k = k.min(ramp(self.r - ((self.r - side).powi(2) + (self.r - deep).powi(2)).sqrt()));
            }
            out[i as usize] = (u32::from(out[i as usize]) * k >> 8) as u16;
        }
        true
    }
    /// What is behind a pane, with `much` (of 256) of this in it: what its rim bends too. Of
    /// that `area` of the output and no more: the wallpaper is all of the screen, and a pane
    /// some of it. None: there is nothing behind there.
    pub fn on(&self, b: &Behind, much: u32, area: [i32; 4]) -> Option<Behind> {
        const ROWS: usize = 32;
        let [x0, y0, x1, y1] = b.within(area)?;
        let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
        let t = &b.through;
        // The rim shows what is in focus through `Through`: what that has to be of for the pane
        // to end as deep there. By how light it is; in the dark each color goes by itself.
        let add = 0.2126 * t.add[0] + 0.7152 * t.add[1] + 0.0722 * t.add[2];
        let seen = |l: f32| l * t.hue + t.gray(l) + add;
        let takes: [i32; 256] = std::array::from_fn(|l| i32::from(self.takes()[l]));
        let dyes = Dyes {
            dark: self.dark,
            to: self.to(),
            clear: std::array::from_fn(|l| takes[(seen(l as f32) as usize).min(255)]),
            takes,
            adds: t.add.map(|v| (v / t.keep.max(0.05)) as i32),
            light: std::array::from_fn(|l| {
                let (a, z) = ((l as f32 - 8.0).max(0.0), (l as f32 + 8.0).min(255.0));
                let steep = ((seen(z) - seen(a)) / (z - a)).max(0.1);
                ((255.0 - seen(l as f32)).max(0.0) / steep) as i32
            }),
        };
        let (mut deep, mut clear) = (vec![0u32; w * h], vec![0u32; w * h]);
        let parts: Vec<_> = deep.chunks_mut(w * ROWS).zip(clear.chunks_mut(w * ROWS)).map(Mutex::new).collect();
        hands::all(parts.len(), |i| {
            let (deep, clear) = &mut *parts[i].lock().unwrap_or_else(|e| e.into_inner());
            let mut row = vec![0u16; w];
            for (j, (deep, clear)) in deep.chunks_exact_mut(w).zip(clear.chunks_exact_mut(w)).enumerate() {
                let y = y0 + (i * ROWS + j) as i32;
                let from = (y - b.at.1) as usize * b.w + (x0 - b.at.0) as usize;
                let (was, was_clear) = (&b.deep[from..from + w], &b.clear[from..from + w]);
                if self.row(x0, y, much, &mut row) {
                    dyes.row(was, was_clear, &row, deep, clear);
                } else {
                    deep.copy_from_slice(was);
                    clear.copy_from_slice(was_clear);
                }
            }
        });
        drop(parts);
        Some(b.showing((x0, y0), (w, h), clear, deep))
    }
    /// It is for a light ink.
    pub fn is_dark(&self) -> bool {
        self.dark
    }
    fn to(&self) -> u32 {
        if self.dark { 0xff00_0000 } else { 0xffff_ffff }
    }
    /// How much of it a pixel takes, of 256, by how light it is: beside what is too light there
    /// is what was dark enough, and that one hardly goes darker.
    fn takes(&self) -> &'static [u16; 256] {
        const fn table(dark: bool) -> [u16; 256] {
            let (mut out, mut i) = ([0; 256], 0);
            while i < 256 {
                let far = if dark { i as i32 - 45 } else { 200 - i as i32 };
                let k = far * 256 / 65;
                out[i] = if k < 48 { 48 } else if k > 256 { 256 } else { k as u16 };
                i += 1;
            }
            out
        }
        static ALL: [[u16; 256]; 2] = [table(false), table(true)];
        &ALL[usize::from(self.dark)]
    }
}

/// What a ground does to each pixel, by how light it is (`Ground::on`).
struct Dyes {
    dark: bool,
    to: u32,
    /// How much of it one that is out of focus takes, and one that is in focus, of 256.
    takes: [i32; 256],
    clear: [i32; 256],
    /// In the dark, what each color has of the pane; in light, how far there is to go.
    adds: [i32; 3],
    light: [i32; 256],
}
impl Dyes {
    /// A row of both pictures with `much` of it in each pixel, of 256.
    fn row(&self, was: &[u32], was_clear: &[u32], much: &[u16], deep: &mut [u32], clear: &mut [u32]) {
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            let n = was.len().min(was_clear.len()).min(much.len()).min(deep.len()).min(clear.len()) / 8 * 8;
            // SAFETY: the processor has it, and the five are at least `n` long.
            unsafe { self.wide(was, was_clear, much, deep, clear, n) };
            return self.each(&was[n..], &was_clear[n..], &much[n..], &mut deep[n..], &mut clear[n..]);
        }
        self.each(was, was_clear, much, deep, clear);
    }
    fn each(&self, was: &[u32], was_clear: &[u32], much: &[u16], deep: &mut [u32], clear: &mut [u32]) {
        for (((p, q), k), (deep, clear)) in was.iter().zip(was_clear).zip(much).zip(deep.iter_mut().zip(clear)) {
            let k = i32::from(*k);
            *deep = lerp_px(*p, self.to, (k * self.takes[gray(*p)] >> 8) as u32);
            let l = gray(*q);
            let k = k * self.clear[l] >> 8;
            let one = |i: usize| {
                let v = (q >> (8 * i) & 255) as i32;
                let v = if self.dark { v - (k * (v + self.adds[i]) >> 8) } else { v + (k * self.light[l] >> 8) };
                (v.clamp(0, 255) as u32) << (8 * i)
            };
            *clear = 0xff00_0000 | one(0) | one(1) | one(2);
        }
    }
    /// `each`, eight at a time, of the first `n`.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    unsafe fn wide(&self, was: &[u32], was_clear: &[u32], much: &[u16], deep: &mut [u32], clear: &mut [u32], n: usize) {
        use std::arch::x86_64::*;
        let set = |v: i32| _mm256_set1_epi32(v);
        let (low, two) = (set(255), set(0x00ff_00ff));
        // As light as each is, of 255: every product and their sum fit in 16 bits.
        let grays = |p: __m256i| {
            let (r, g, b) = (_mm256_and_si256(p, low), _mm256_and_si256(_mm256_srli_epi32::<8>(p), low), _mm256_and_si256(_mm256_srli_epi32::<16>(p), low));
            let sum = _mm256_add_epi32(_mm256_mullo_epi16(r, set(54)), _mm256_add_epi32(_mm256_mullo_epi16(g, set(183)), _mm256_mullo_epi16(b, set(19))));
            _mm256_and_si256(_mm256_srli_epi32::<8>(sum), low)
        };
        let to = set(self.to as i32);
        let (to_even, to_odd) = (_mm256_and_si256(to, two), _mm256_and_si256(_mm256_srli_epi32::<8>(to), two));
        let mut i = 0;
        while i < n {
            // SAFETY: the five are at least `n` long, and what is looked up is under 256.
            unsafe {
                let k = _mm256_cvtepu16_epi32(_mm_loadu_si128(much.as_ptr().add(i).cast()));
                let p = _mm256_loadu_si256(was.as_ptr().add(i).cast());
                let own = _mm256_i32gather_epi32::<4>(self.takes.as_ptr(), grays(p));
                let own = _mm256_srli_epi32::<8>(_mm256_mullo_epi32(k, own));
                let own = _mm256_or_si256(own, _mm256_slli_epi32::<16>(own));
                let left = _mm256_sub_epi16(_mm256_set1_epi16(256), own);
                let mix = |a: __m256i, b: __m256i| _mm256_add_epi16(_mm256_mullo_epi16(a, left), _mm256_mullo_epi16(b, own));
                let even = _mm256_srli_epi16::<8>(mix(_mm256_and_si256(p, two), to_even));
                let odd = mix(_mm256_and_si256(_mm256_srli_epi32::<8>(p), two), to_odd);
                let odd = _mm256_andnot_si256(two, odd);
                _mm256_storeu_si256(deep.as_mut_ptr().add(i).cast(), _mm256_or_si256(even, odd));

                let q = _mm256_loadu_si256(was_clear.as_ptr().add(i).cast());
                let l = grays(q);
                let k = _mm256_srai_epi32::<8>(_mm256_mullo_epi32(k, _mm256_i32gather_epi32::<4>(self.clear.as_ptr(), l)));
                let up = _mm256_srai_epi32::<8>(_mm256_mullo_epi32(k, _mm256_i32gather_epi32::<4>(self.light.as_ptr(), l)));
                let one = |v: __m256i, add: i32| {
                    let v = if self.dark { _mm256_sub_epi32(v, _mm256_srai_epi32::<8>(_mm256_mullo_epi32(k, _mm256_add_epi32(v, set(add))))) } else { _mm256_add_epi32(v, up) };
                    _mm256_min_epi32(_mm256_max_epi32(v, _mm256_setzero_si256()), low)
                };
                let r = one(_mm256_and_si256(q, low), self.adds[0]);
                let g = one(_mm256_and_si256(_mm256_srli_epi32::<8>(q), low), self.adds[1]);
                let b = one(_mm256_and_si256(_mm256_srli_epi32::<16>(q), low), self.adds[2]);
                let all = _mm256_or_si256(_mm256_or_si256(r, _mm256_slli_epi32::<8>(g)), _mm256_or_si256(_mm256_slli_epi32::<16>(b), set(0xff00_0000u32 as i32)));
                _mm256_storeu_si256(clear.as_mut_ptr().add(i).cast(), all);
            }
            i += 8;
        }
    }
}

#[inline(always)]
pub(super) fn gray(p: u32) -> usize {
    ((54 * (p & 255) + 183 * (p >> 8 & 255) + 19 * (p >> 16 & 255)) >> 8) as usize & 255
}

impl Under {
    /// How much there is of it where there is most, 0..=1.
    pub fn most(&self) -> f32 {
        self.0.most * self.1 as f32 / 256.0
    }
    /// A row of the body of the pane, with it: `px` from (`x`, `y`) of the output on.
    pub fn body(&self, x: i32, y: i32, px: &mut [u32]) {
        let mut much = [0u16; 512];
        for (i, px) in px.chunks_mut(512).enumerate() {
            let much = &mut much[..px.len()];
            if self.0.row(x + 512 * i as i32, y, self.1, much) {
                let (to, takes) = (self.0.to(), self.0.takes());
                px.iter_mut().zip(&*much).for_each(|(p, k)| *p = lerp_px(*p, to, u32::from(*k) * u32::from(takes[gray(*p)]) >> 8));
            }
        }
    }
    /// All of it over what there is on `px` (premultiplied, rows of `stride`), within `clip` of
    /// it; its first one is at `at` of the output. Where it is not whole `b` is seen through it.
    pub fn lay(&self, b: &Behind, px: &mut [[u8; 4]], stride: usize, [x0, y0, x1, y1]: [i32; 4], at: (i32, i32)) {
        let g = &self.0;
        let (x0, x1) = (x0.max(g.at[0].floor() as i32 - at.0), x1.min(g.at[2].ceil() as i32 - at.0));
        let (y0, y1) = (y0.max(g.at[1].floor() as i32 - at.1), y1.min(g.at[3].ceil() as i32 - at.1));
        if x0 >= x1 || y0 >= y1 || self.1 == 0 {
            return;
        }
        let (mut much, to, takes) = (vec![0u16; (x1 - x0) as usize], g.to(), g.takes());
        for y in y0..y1 {
            if g.row(x0 + at.0, y + at.1, self.1, &mut much) {
                let row = &mut px[y as usize * stride..][x0 as usize..x1 as usize];
                let (u, v) = (x0 + at.0 - b.at.0, y + at.1 - b.at.1);
                let deep = (b.veil.is_none() && u >= 0 && v >= 0 && (v as usize) < b.h && u as usize + row.len() <= b.w).then(|| &b.deep[v as usize * b.w + u as usize..][..row.len()]);
                for (i, (p, k)) in row.iter_mut().zip(&much).enumerate().filter(|(_, (_, k))| **k > 0) {
                    let own = u32::from_le_bytes(*p);
                    let seen = if own >> 24 == 255 { own } else { deep.map_or(own, |d| d[i]) };
                    *p = lerp_px(own, to, u32::from(*k) * u32::from(takes[gray(seen)]) >> 8).to_le_bytes();
                }
            }
        }
    }
}

/// A pane of a window: where in its tree, and its outline there.
#[derive(Clone, Debug)]
pub struct Region {
    pub path: Vec<u32>,
    pub key: u64,
    pub rect: RectF,
    pub r: f32,
    /// Its outline, past the edge of the screen it hangs from, px of the layout.
    pub out: [f32; 4],
    /// The window paints it apart from what is on it.
    pub apart: bool,
    /// The edge of the screen it hangs from in its own window: a bar, or a piece of one.
    pub hangs: Option<Side>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Eight at a time it is what it is one by one.
    #[test]
    fn a_ground_is_the_same_in_lanes() {
        let mut seed = 7u32;
        let mut any = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed >> 7
        };
        for dark in [false, true] {
            let table: [i32; 256] = std::array::from_fn(|l| (l as i32 * 3 + 40).min(256));
            let dyes = Dyes { dark, to: if dark { 0xff00_0000 } else { 0xffff_ffff }, takes: table, clear: std::array::from_fn(|l| 256 - l as i32), adds: [-30, 12, 400], light: std::array::from_fn(|l| 2550 - 9 * l as i32) };
            let n = 1003;
            let (was, clear): (Vec<u32>, Vec<u32>) = (0..n).map(|i| if i < 256 { (i as u32 * 0x10101 | 0xff00_0000, i as u32 * 0x10101 | 0xff00_0000) } else { (any() | 0xff00_0000, any() | 0xff00_0000) }).unzip();
            let much: Vec<u16> = (0..n).map(|i| if i % 9 == 0 { 256 } else { (any() % 257) as u16 }).collect();
            let (mut a, mut b) = ((vec![0; n], vec![0; n]), (vec![0; n], vec![0; n]));
            dyes.row(&was, &clear, &much, &mut a.0, &mut a.1);
            dyes.each(&was, &clear, &much, &mut b.0, &mut b.1);
            assert!(a == b, "{dark}");
        }
    }
}
