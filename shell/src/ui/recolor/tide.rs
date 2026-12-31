//! Ink that drains out of the shell when glass comes into it, and that runs down
//! over it when it goes: a level in each body of the shell, with one theme over it
//! and the other one below. They all start and end at once, whatever each is deep:
//! with one level for the whole screen the bar turned in two frames, and a fifth of
//! a second after Ajustes. A frame is copies of the two pictures but for the band of
//! the wave, and only the rows that the level went over since the last one change.

use super::super::Edge;
use super::Area;

/// Logical px: how high its wave is at its fastest, and how thick the light in
/// its edge.
const WAVE: f32 = 22.0;
const LIP: f32 = 7.0;
const SOFT: f32 = 2.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tide {
    /// Where it starts and ends, px from the top of the output, or from the bottom
    /// of what hangs from there (`foot`).
    pub from: f32,
    pub deep: f32,
    pub foot: bool,
    /// How fast it goes near the edge, of what it would if it went the same all along (1):
    /// a bar and what hangs from it have one level, and it is a tenth of what there is.
    pub drag: f32,
    /// The output, px, and how many of them a logical one is.
    pub size: (f32, f32),
    pub scale: f32,
    /// What comes is over the level, that goes down; if not it is below it.
    pub down: bool,
}

/// A window on its way to other colors.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Body {
    pub out: u32,
    /// The output, px, and how many of them a logical one is.
    pub size: (f32, f32),
    pub scale: f32,
    /// The rows of the output that change in it.
    pub rows: (f32, f32),
    pub hangs: Option<Edge>,
    /// It is what other things hang from.
    pub bar: bool,
}

/// The tide of each of them. A bar and what hangs from it are one body and have the same
/// one; the rest have theirs, that takes as long.
pub(crate) fn tides(all: &[Body], down: bool) -> Vec<Tide> {
    let own = |b: &Body| {
        let foot = b.hangs == Some(Edge::Bottom);
        let (y0, y1) = (b.rows.0.max(0.0), b.rows.1.min(b.size.1));
        let (from, deep) = if foot { (b.size.1 - y1, b.size.1 - y0) } else { (y0, y1) };
        Tide { from, deep: deep.max(from), foot, drag: 1.0, size: b.size, scale: b.scale, down }
    };
    let mates = |b: &Body, m: &&Body| b.hangs.is_some() && (m.out, m.hangs) == (b.out, b.hangs);
    let tide = |b: &Body| {
        let (mut t, mut bar) = (own(b), None);
        for m in all.iter().filter(|m| mates(b, m)) {
            let o = own(m);
            (t.from, t.deep) = (t.from.min(o.from), t.deep.max(o.deep));
            bar = bar.or(m.bar.then_some(o.deep - o.from));
        }
        bar.map_or(t, |bar| t.over_a_bar(bar))
    };
    all.iter().map(tide).collect()
}

/// Two pictures of a window as big as it, four bytes a pixel, and where on the
/// output they are.
pub(crate) struct Pair<'a> {
    pub old: &'a [u8],
    pub new: &'a [u8],
    pub at: (i32, i32),
    pub wide: usize,
    /// It is over a box that has the light of the edge already: what is clear in
    /// it lets that one through, and its shadows are its own.
    pub over: bool,
}

impl Tide {
    /// How far a row is from the edge it hangs from.
    pub fn from_edge(&self, y: f32) -> f32 {
        if self.foot { self.size.1 - y } else { y }
    }

    /// With the bar that is on the way as deep as that: it takes its time to go over it.
    pub fn over_a_bar(mut self, bar: f32) -> Self {
        /// Of the way of the ink.
        const SHARE: f32 = 0.35;
        let part = (bar + self.margin()) / (self.deep - self.from + 2.0 * self.margin());
        let last = SHARE.powi(3);
        self.drag = ((part - last) / (SHARE - last)).clamp(0.05, 1.0);
        self
    }

    /// It starts and ends out of what it goes over.
    fn margin(&self) -> f32 {
        (LIP + SOFT) * self.scale + 1.0
    }

    /// The level with that much of its way done, and how high its wave is.
    fn level(&self, p: f32) -> (f32, f32) {
        let m = self.margin();
        let (long, p) = (self.deep - self.from, p.clamp(0.0, 1.0));
        let q = if self.down { p } else { 1.0 - p };
        let far = self.drag * q + (1.0 - self.drag) * q.powi(3);
        let fast = 1.0 - (2.0 * p - 1.0).abs();
        (self.from - m + (long + 2.0 * m) * far, (WAVE * self.scale).min(long * 0.25) * fast)
    }
    /// As far as the band goes from the level: past it there is only one picture.
    fn band(&self, slosh: f32) -> f32 {
        slosh + (LIP + SOFT) * self.scale
    }

    /// The rows of the output that are not the same at `p` as they were at `was`.
    pub fn rows(&self, was: f32, p: f32) -> (i32, i32) {
        let ends = [was, p].map(|p| {
            let (level, slosh) = self.level(p);
            (level - self.band(slosh), level + self.band(slosh))
        });
        let (lo, hi) = (ends[0].0.min(ends[1].0), ends[0].1.max(ends[1].1));
        let (a, b) = if self.foot { (self.size.1 - hi, self.size.1 - lo) } else { (lo, hi) };
        (a.floor() as i32 - 1, b.ceil() as i32 + 1)
    }

    /// `area` of the pictures at `p`, in `out`: rows of `stride` pixels that have
    /// the window at `pad`.
    pub fn draw(&self, p: f32, of: &Pair, (x, y, w, h): Area, out: &mut [u8], stride: usize, pad: (usize, usize)) {
        let (level, slosh) = self.level(p);
        let band = self.band(slosh);
        let (above, below) = if self.down { (of.new, of.old) } else { (of.old, of.new) };
        let lit = Lit {
            lip: LIP * self.scale,
            soft: 1.0 / (2.0 * SOFT * self.scale),
            // Of 256.
            shine: 90.0 * (1.0 - (2.0 * p - 1.0).abs()),
            over: of.over,
        };
        // Where the level is in each column, and of each lane the highest and the lowest.
        let mut front: Vec<f32> = Vec::new();
        let mut ends: Vec<(f32, f32)> = Vec::new();
        for row in y..y + h {
            let from = (row * of.wide + x) * 4;
            let to = ((row + pad.1) * stride + x + pad.0) * 4;
            let (Some(out), Some(a), Some(b)) = (out.get_mut(to..to + w * 4), above.get(from..from + w * 4), below.get(from..from + w * 4)) else { return };
            let e = self.from_edge((of.at.1 + row as i32) as f32 + 0.5);
            if e <= level - band {
                out.copy_from_slice(a);
                continue;
            }
            if e >= level + band {
                out.copy_from_slice(b);
                continue;
            }
            if front.is_empty() {
                let t = p * 0.52;
                front.extend((0..w).map(|i| {
                    let u = (of.at.0 as f32 + (x + i) as f32) / self.size.0.max(1.0);
                    level + slosh * ((u * 9.0 + t * 7.0).sin() * 0.6 + (u * 21.0 - t * 9.0).sin() * 0.4)
                }));
                ends.extend(front.chunks(N).map(|c| c.iter().fold((f32::MAX, f32::MIN), |(lo, hi), f| (lo.min(*f), hi.max(*f)))));
            }
            lit.row(out.as_chunks_mut::<4>().0, a.as_chunks::<4>().0, b.as_chunks::<4>().0, e, &front, &ends);
        }
    }
}

/// So many pixels of a row at once.
const N: usize = 16;

/// The edge of the ink: how it goes from one picture to the other, and its light.
struct Lit {
    lip: f32,
    soft: f32,
    shine: f32,
    over: bool,
}
impl Lit {
    fn row(&self, out: &mut [[u8; 4]], a: &[[u8; 4]], b: &[[u8; 4]], e: f32, front: &[f32], ends: &[(f32, f32)]) {
        #[cfg(target_arch = "x86_64")]
        {
            #[target_feature(enable = "avx2")]
            fn wide(l: &Lit, out: &mut [[u8; 4]], a: &[[u8; 4]], b: &[[u8; 4]], e: f32, front: &[f32], ends: &[(f32, f32)]) {
                l.row_with(out, a, b, e, front, ends);
            }
            if std::is_x86_feature_detected!("avx2") {
                // SAFETY: it has it.
                return unsafe { wide(self, out, a, b, e, front, ends) };
            }
        }
        self.row_with(out, a, b, e, front, ends);
    }

    /// Of a row most of it is one picture or the other: only near the edge is there
    /// something to work out.
    #[inline(always)]
    fn row_with(&self, out: &mut [[u8; 4]], a: &[[u8; 4]], b: &[[u8; 4]], e: f32, front: &[f32], ends: &[(f32, f32)]) {
        let lanes = out.chunks_mut(N).zip(a.chunks(N)).zip(b.chunks(N)).zip(front.chunks(N)).zip(ends);
        for ((((out, a), b), front), (lo, hi)) in lanes {
            if lo - e >= self.lip {
                out.copy_from_slice(a);
            } else if e - hi >= self.lip {
                out.copy_from_slice(b);
            } else {
                let n = out.len();
                let (mut p, mut q, mut f, mut lane) = ([0u32; N], [0u32; N], [0f32; N], [0u32; N]);
                for i in 0..n {
                    (p[i], q[i], f[i]) = (u32::from_le_bytes(a[i]), u32::from_le_bytes(b[i]), front[i]);
                }
                self.lane(&p, &q, &f, e, &mut lane);
                out.iter_mut().zip(lane).for_each(|(o, v)| *o = v.to_le_bytes());
            }
        }
    }

    #[inline(always)]
    fn lane(&self, a: &[u32; N], b: &[u32; N], front: &[f32; N], e: f32, out: &mut [u32; N]) {
        const TWO: u32 = 0x00ff_00ff;
        let per = 1.0 / self.lip;
        let (mut k, mut light) = ([0u32; N], [0u32; N]);
        for i in 0..N {
            let d = e - front[i];
            k[i] = ((d * self.soft + 0.5).clamp(0.0, 1.0) * 256.0) as i32 as u32;
            light[i] = ((1.0 - (d * per).abs()).max(0.0) * self.shine) as i32 as u32;
        }
        for i in 0..N {
            // Two colors in each.
            let mix = |a: u32, b: u32| (((a & TWO) * (256 - k[i]) + (b & TWO) * k[i] + 0x0080_0080) >> 8) & TWO;
            let (even, odd) = (mix(a[i], b[i]), mix(a[i] >> 8, b[i] >> 8));
            let alpha = odd >> 16;
            // As much of it as there is something to be lit: not a shadow.
            let there = if self.over { alpha } else { (alpha.saturating_sub(127) * 2).min(alpha) };
            // (`/ 255`, for what is under 65536.)
            let much = (light[i] * there * 0x8081) >> 23;
            let one = |v: u32| v + (((alpha.max(v) - v) * much) >> 8);
            out[i] = one(even & 255) | one(odd & 255) << 8 | one(even >> 16) << 16 | alpha << 24;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TIDE: Tide = Tide { from: 0.0, deep: 300.0, foot: false, drag: 1.0, size: (640.0, 1000.0), scale: 1.25, down: false };

    /// The one of a window with those rows.
    fn of(y: i32, h: usize, foot: bool) -> Tide {
        let (a, b) = (y as f32, (y + h as i32) as f32);
        let (from, deep) = if foot { (1000.0 - b, 1000.0 - a) } else { (a, b) };
        Tide { from, deep, foot, ..TIDE }
    }

    fn drawn(t: &Tide, p: f32, of: &Pair, h: usize) -> Vec<u8> {
        let mut out = vec![0; of.old.len()];
        t.draw(p, of, (0, 0, of.wide, h), &mut out, of.wide, (0, 0));
        out
    }

    #[test]
    fn it_starts_with_one_theme_and_ends_with_the_other() {
        let (w, h) = (64, 300);
        let (old, new) = ([9, 9, 9, 255].repeat(w * h), [200, 210, 220, 255].repeat(w * h));
        for down in [false, true] {
            for (y, foot, drag) in [(0, false, 1.0), (700, true, 1.0), (300, false, 0.2)] {
                let pair = Pair { old: &old, new: &new, at: (100, y), wide: w, over: false };
                let (t, of) = (Tide { down, drag, ..of(y, h, foot) }, pair);
                assert!(drawn(&t, 0.0, &of, h) == old && drawn(&t, 1.0, &of, h) == new, "{down} {y}");
                let half = drawn(&t, 0.5, &of, h);
                assert!(half != old && half != new, "{down} {y}");
            }
        }
    }

    /// Each pixel by itself, as it is written down: what `draw` does many at a time.
    fn plain(t: &Tide, p: f32, of: &Pair, h: usize) -> Vec<u8> {
        let (level, slosh) = t.level(p);
        let (above, below) = if t.down { (of.new, of.old) } else { (of.old, of.new) };
        let shine = 90.0 * (1.0 - (2.0 * p - 1.0).abs());
        let time = p * 0.52;
        let at = |i: usize| {
            let (x, y) = (i % of.wide, i / of.wide);
            let u = (of.at.0 as f32 + x as f32) / t.size.0;
            let front = level + slosh * ((u * 9.0 + time * 7.0).sin() * 0.6 + (u * 21.0 - time * 9.0).sin() * 0.4);
            let d = t.from_edge((of.at.1 + y as i32) as f32 + 0.5) - front;
            let k = ((d / (2.0 * SOFT * t.scale) + 0.5).clamp(0.0, 1.0) * 256.0) as u32;
            let light = ((1.0 - (d / (LIP * t.scale)).abs()).max(0.0) * shine) as u32;
            let m: [u32; 4] = std::array::from_fn(|c| (u32::from(above[i * 4 + c]) * (256 - k) + u32::from(below[i * 4 + c]) * k + 128) >> 8);
            let there = if of.over { m[3] } else { m[3].saturating_sub(127) * 2 }.min(m[3]);
            let k = light * there / 255;
            let one = |c: usize| if c == 3 { m[3] as u8 } else { (m[c] + (m[3].max(m[c]) - m[c]) * k / 256) as u8 };
            std::array::from_fn::<u8, 4, _>(one)
        };
        (0..of.wide * h).flat_map(at).collect()
    }

    #[test]
    fn many_at_a_time_are_each_of_them() {
        // Not a whole number of lanes.
        let (w, h) = (209, 320);
        let some = |by: usize| -> Vec<u8> {
            (0..w * h).flat_map(|i| {
                let a = (i * by / 7 % 256) as u32;
                [i * 3 % 256, i / 5 % 256, i * by % 256].map(|c| (c as u32 * a / 255) as u8).into_iter().chain([a as u8])
            }).collect()
        };
        let (old, new) = (some(13), some(29));
        for (down, over, y) in [(false, false, 0), (true, true, 0), (true, false, 700)] {
            let t = Tide { down, ..of(y, h, y > 0) };
            let of = Pair { old: &old, new: &new, at: (90, y), wide: w, over };
            for p in [0.0, 0.13, 0.5, 0.77, 1.0] {
                let (fast, slow) = (drawn(&t, p, &of, h), plain(&t, p, &of, h));
                // (A distance divided and one multiplied may round to the other side.)
                let apart = fast.iter().zip(&slow).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                assert!(apart <= 1, "{down} {over} {p}: {apart}");
            }
        }
    }

    /// A panel of 1400 x 900 on its way: 2.1 ms in the walk when each pixel of the
    /// band was worked out.
    #[test]
    fn a_frame_of_it_is_cheap() {
        use crate::ui::bench::{crowd, worked};
        let (w, h) = (1400, 900);
        let (old, new) = ([9, 9, 9, 255].repeat(w * h), [200, 210, 220, 255].repeat(w * h));
        let t = Tide { deep: 900.0, size: (2560.0, 1600.0), ..TIDE };
        let of = Pair { old: &old, new: &new, at: (580, 0), wide: w, over: false };
        let mut out = old.clone();
        let mut each: Vec<_> = (1..60)
            .map(|i| {
                let (was, p) = ((i - 1) as f32 / 60.0, i as f32 / 60.0);
                let began = worked();
                let (a, b) = t.rows(was, p);
                let (a, b) = (a.clamp(0, h as i32) as usize, b.clamp(0, h as i32) as usize);
                t.draw(p, &of, (0, a, w, b - a), &mut out, w, (0, 0));
                worked() - began
            })
            .collect();
        each.sort();
        eprintln!("a frame of the tide: median {:?}, worst {:?}", each[30], each[58]);
        #[cfg(target_arch = "x86_64")]
        assert!(!std::is_x86_feature_detected!("avx2") || each[30] < std::time::Duration::from_micros(1500).mul_f32(crowd()), "{:?}", each[30]);
    }

    /// What `rows` says is all that changes from a frame to the next.
    #[test]
    fn only_the_rows_it_went_over_change() {
        let (w, h) = (64, 1000);
        let (old, new) = ([9, 9, 9, 255].repeat(w * h), [200, 210, 220, 255].repeat(w * h));
        let of = Pair { old: &old, new: &new, at: (0, 0), wide: w, over: true };
        for (down, foot, drag) in [(false, false, 1.0), (true, false, 1.0), (true, true, 1.0), (false, false, 0.3)] {
            let t = Tide { down, foot, drag, deep: 1000.0, ..TIDE };
            let mut kept = drawn(&t, 0.0, &of, h);
            let mut most = 0;
            for i in 1..=60 {
                let (was, p) = ((i - 1) as f32 / 60.0, i as f32 / 60.0);
                let (y0, y1) = t.rows(was, p);
                let (y0, y1) = (y0.clamp(0, h as i32) as usize, y1.clamp(0, h as i32) as usize);
                most = most.max(y1 - y0);
                t.draw(p, &of, (0, y0, w, y1 - y0), &mut kept, w, (0, 0));
                assert!(kept == drawn(&t, p, &of, h), "{down} {foot} {drag} {p}");
            }
            assert!(most < 160, "{most} rows in a frame");
        }
    }

    /// The bar, the dock and Ajustes in the middle, with a menu out of the bar or without
    /// it: none is there before the rest has hardly started, nor waits until it is over.
    #[test]
    fn what_is_shallow_takes_as_long_as_what_is_deep() {
        let size = (2560.0, 1600.0);
        let body = |rows, hangs, bar| Body { out: 1, size, scale: 1.25, rows, hangs, bar };
        let (bar, dock) = (body((0.0, 60.0), Some(Edge::Top), true), body((1500.0, 1600.0), Some(Edge::Bottom), true));
        let (window, menu) = (body((290.0, 1310.0), None, false), body((0.0, 700.0), Some(Edge::Top), false));
        for down in [false, true] {
            for menu in [None, Some(menu)] {
                let all: Vec<Body> = [bar, dock, window].into_iter().chain(menu).collect();
                let tides = tides(&all, down);
                // How long each of them is neither one thing nor the other.
                let long = |b: &Body, t: &Tide| {
                    let (a, z) = (t.from_edge(b.rows.0), t.from_edge(b.rows.1));
                    let goes = |ms: &i32| {
                        let l = t.level(crate::ui::morph::Ease::Both.at(*ms as f32 / 220.0)).0;
                        l > a.min(z) && l < a.max(z)
                    };
                    (0..220).filter(goes).count()
                };
                for (b, t) in all.iter().zip(&tides) {
                    assert!(long(b, t) >= 36, "{b:?} {down}: {} ms of 220", long(b, t));
                }
                // One level for the bar and what comes out of it.
                assert!(menu.is_none() || tides[0] == tides[3]);
                assert!(tides[0] != tides[2] && tides[1].foot);
            }
        }
    }

    /// Clear stays clear, and a pixel never has more color than it is there.
    #[test]
    fn its_light_is_only_where_something_is() {
        let (w, h) = (64, 300);
        let (clear, soft) = (vec![0; w * h * 4], [0, 0, 0, 90].repeat(w * h));
        for (old, over) in [(&clear, true), (&clear, false), (&soft, false)] {
            let of = Pair { old, new: old, at: (0, 0), wide: w, over };
            assert!(drawn(&TIDE, 0.5, &of, h) == *old);
        }
        let thin = [20, 30, 40, 120].repeat(w * h);
        let of = Pair { old: &thin, new: &clear, at: (0, 0), wide: w, over: true };
        assert!(drawn(&TIDE, 0.5, &of, h).chunks_exact(4).all(|p| p[..3].iter().all(|c| *c <= p[3])));
    }
}
