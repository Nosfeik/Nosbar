//! What is written, while a theme of glass turns light or dark. In a plain mix of the two
//! pictures an ink goes through the gray that its ground is at, and for some frames nothing can
//! be read: here the ground goes little by little and each letter keeps the ink it had until
//! the other one reads there as well as it, and then it is of that one.
//!
//! What is written is what is thinner than a stroke can be and is lighter than what is around it
//! in one of the pictures and darker in the other.

use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::glass::Behind;
use super::super::Rect;
use super::{placed, Area, WHOLE};

/// What is under what is written and is not in the picture of its window.
#[derive(Clone, Default)]
pub(crate) enum Under {
    #[default]
    Nothing,
    /// The pane of its panel.
    Glass(Arc<Behind>),
    /// The box of its panel, of ink: how light it is, of 255.
    Ink(u8),
}

impl Under {
    /// The box of a panel painted with that.
    pub fn ink(of: super::super::Color) -> Self {
        Self::Ink(((54 * u32::from(of.r) + 183 * u32::from(of.g) + 19 * u32::from(of.b)) * u32::from(of.a) / 255 >> 8) as u8)
    }

    /// How light it is around there, px of the output.
    fn light(&self, x: i32, y: i32) -> u32 {
        // (The pane sees to it that its ink reads.)
        let ends = super::super::glass::ground::ENDS;
        match self {
            Self::Nothing => 0,
            Self::Glass(b) if b.light => b.light_around(x, y).max(ends.1) as u32,
            Self::Glass(b) => b.light_around(x, y).min(ends.0) as u32,
            Self::Ink(v) => u32::from(*v),
        }
    }
}

/// What there is to know of a window for that: how big its pixels are, the order they have in
/// each of its two pictures, and what is under each.
#[derive(Clone, Default)]
pub(crate) struct Reads {
    pub scale: f32,
    pub rgba: (bool, bool),
    pub was: Under,
    pub now: Under,
}

/// Where a light ink and a dark one read the same, of 255.
const EVEN: f32 = 119.0;
/// What is told from its ground less than this is not an ink in one of the two.
const LEAST: u8 = 26;
/// How much firmer an ink is at the most around where it turns, of 255, and for how long, of
/// `WHOLE`: one that is faint, or thin, would hardly read there.
const FIRM: (i32, i32) = (70, 100);
/// No ink is new later than this, of `WHOLE`: it would seem to change after the rest.
const LAST: f32 = 230.0;

/// What turns together is told by squares of so many px.
const CELL: usize = 12;

/// A pixel of a letter: its column, how much of the new picture there is when it turns (of
/// `WHOLE`), and how much lighter its ink makes it in the new one.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Mark {
    x: u16,
    turn: u16,
    by: i16,
    /// How much of the pixel is ink, of 255.
    ink: u8,
}

/// All of them, by rows.
#[derive(Debug, Default)]
pub(crate) struct Letters {
    /// The first row that has some.
    y: usize,
    rows: Vec<Vec<Mark>>,
}

/// Rows that are looked at together, and how many look at what there is.
const ROWS: usize = 64;
const READERS: usize = 4;
/// Longer than this for the letters, once all is painted, and it sets off without them.
const PATIENCE: Duration = Duration::from_millis(60);

/// Somebody that looks for the letters of a window while it is painted: they are there a moment
/// after its last row is, and who paints does not look for any. It took as long as four frames.
pub(crate) struct Finder {
    /// None: it has all the rows.
    rows: Option<Sender<Vec<u8>>>,
    found: Receiver<Letters>,
    until: Option<Instant>,
}

impl Finder {
    /// `old` is what shows, at `was`, and what is painted is going to be at `at`.
    pub fn start(old: Arc<Vec<u8>>, was: Rect, at: Rect, of: Reads) -> Option<Self> {
        let ((rows, come), (say, found)) = (channel(), channel());
        let look = move || {
            if let Some(all) = Letters::follow(old, was, at, &of, &come) {
                let _ = say.send(all);
                crate::bus::wake_ui();
            }
        };
        std::thread::Builder::new().name("letters".into()).spawn(look).ok()?;
        Some(Self { rows: Some(rows), found, until: None })
    }

    /// The next rows of the new picture.
    pub fn take(&mut self, rows: Vec<u8>) {
        if let Some(to) = &self.rows {
            let _ = to.send(rows);
        }
    }

    /// There are no more.
    pub fn all(&mut self) {
        (self.rows, self.until) = (None, Some(Instant::now() + PATIENCE));
    }

    /// Until when it is waited for, once it has all.
    pub fn until(&self) -> Option<Instant> {
        self.until
    }

    /// What it found. An error: it is still at it.
    pub fn found(&self) -> Result<Option<Letters>, ()> {
        match self.found.try_recv() {
            Ok(all) => Ok(Some(all)),
            Err(TryRecvError::Empty) if self.until.is_none_or(|t| Instant::now() < t) => Err(()),
            Err(_) => Ok(None),
        }
    }
}

impl Letters {
    /// The ones of a window that is at `at` and goes from `old` to a picture whose rows `come`.
    /// None: the rest of them is not going to.
    fn follow(old: Arc<Vec<u8>>, was: Rect, at: Rect, of: &Reads, come: &Receiver<Vec<u8>>) -> Option<Self> {
        let old = if was == at { old } else { Arc::new(placed(&old, was, at)) };
        let (w, h) = (at.w as usize, at.h as usize);
        if old.len() != w * h * 4 || old.is_empty() {
            return None;
        }
        let mut new = vec![0u8; old.len()];
        let (mut have, mut rows) = (0, Vec::with_capacity(h));
        while rows.len() < h {
            for part in std::iter::once(come.recv().ok()?).chain(come.try_iter()) {
                new.get_mut(have..have + part.len())?.copy_from_slice(&part);
                have += part.len();
            }
            let there = have / (w * 4);
            let mut bands = Vec::new();
            loop {
                let a = bands.last().map_or(rows.len(), |b: &(usize, usize)| b.1);
                let b = (a + ROWS).min(h);
                if a == h || there < (b + far(reach(of.scale))).min(h) {
                    break;
                }
                bands.push((a, b));
            }
            // Who paints goes faster than one of these: what is there already, by several.
            let one = |all: &[(usize, usize)]| all.iter().flat_map(|ab| band(&old, &new, at, (0, 0, w, h), *ab, of)).collect::<Vec<_>>();
            let each = bands.len().div_ceil(READERS).max(1);
            let one = &one;
            std::thread::scope(|s| {
                let others: Vec<_> = bands.chunks(each).skip(1).map(|some| s.spawn(move || one(some))).collect();
                rows.extend(one(&bands[..each.min(bands.len())]));
                for o in others {
                    rows.extend(o.join().unwrap_or_default());
                }
            });
            if bands.last().is_some_and(|b| b.1 != rows.len()) {
                return None;
            }
        }
        let mut all = Self { y: 0, rows };
        all.together(w);
        Some(all)
    }

    /// The same with all of `new` there.
    #[cfg(test)]
    pub fn find(old: &[u8], new: &[u8], at: Rect, of: &Reads) -> Self {
        let (rows, come) = channel();
        rows.send(new.to_vec()).expect("rows");
        Self::follow(Arc::new(old.to_vec()), at, at, of, &come).expect("letters")
    }

    /// What is there is another thing now: it is a mix as the rest.
    pub fn forget(&mut self, (x, y, w, h): Area) {
        let to = (y + h).saturating_sub(self.y).min(self.rows.len());
        for row in self.rows.get_mut(y.saturating_sub(self.y)..to).unwrap_or_default() {
            row.retain(|m| !(x..x + w).contains(&usize::from(m.x)));
        }
    }

    /// The letters of a word turn at once, and so do the lines of a text: over a wood each of
    /// them has a ground of its own, and a word would be of two inks for some frames.
    fn together(&mut self, wide: usize) {
        let (w, h) = (wide / CELL + 1, self.rows.len() / CELL + 1);
        // How many there are in each cell, and the sum of when they turn; to dark and to light.
        let mut cells = vec![[(0u32, 0u32); 2]; w * h];
        for (y, row) in self.rows.iter().enumerate() {
            for m in row {
                let c = &mut cells[y / CELL * w + usize::from(m.x) / CELL][usize::from(m.by > 0)];
                (c.0, c.1) = (c.0 + 1, c.1 + u32::from(m.turn));
            }
        }
        // What is between two strokes (the ring of what is chosen and its disc) looks like one
        // that goes the other way: there is less of it.
        let around = |i: usize, way: usize| {
            let (x, y) = (i % w, i / w);
            (y.saturating_sub(1)..(y + 2).min(h)).flat_map(|y| (x.saturating_sub(1)..(x + 2).min(w)).map(move |x| (x, y))).map(|(x, y)| cells[y * w + x][way].0).sum::<u32>()
        };
        let less = |i: usize, way: usize| cells[i][way].0 > 0 && {
            let (own, other) = (around(i, way), around(i, 1 - way));
            other > 8 * own || cells[i][1 - way].0 > 0 && other > own
        };
        let gone: Vec<[bool; 2]> = (0..w * h).map(|i| [less(i, 0), less(i, 1)]).collect();
        if gone.iter().any(|g| g[0] || g[1]) {
            for (y, row) in self.rows.iter_mut().enumerate() {
                row.retain(|m| !gone[y / CELL * w + usize::from(m.x) / CELL][usize::from(m.by > 0)]);
            }
            cells.iter_mut().zip(&gone).for_each(|(c, g)| (0..2).filter(|i| g[*i]).for_each(|i| c[i] = (0, 0)));
        }
        let mut turns = vec![[u16::MAX; 2]; w * h];
        let (mut left, mut some) = (Vec::new(), Vec::new());
        for way in 0..2 {
            for i in 0..w * h {
                if cells[i][way].0 == 0 || turns[i][way] != u16::MAX {
                    continue;
                }
                left.push(i);
                turns[i][way] = 0;
                let mut sum = (0u32, 0u32);
                while let Some(i) = left.pop() {
                    some.push(i);
                    (sum.0, sum.1) = (sum.0 + cells[i][way].0, sum.1 + cells[i][way].1);
                    let (x, y) = ((i % w) as i32, (i / w) as i32);
                    // Between two words of a line there is a cell at the most.
                    for (dx, dy) in [(-2, 0), (-1, 0), (1, 0), (2, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
                        let (x, y) = (x + dx, y + dy);
                        if (0..w as i32).contains(&x) && (0..h as i32).contains(&y) {
                            let to = y as usize * w + x as usize;
                            if cells[to][way].0 > 0 && turns[to][way] == u16::MAX {
                                turns[to][way] = 0;
                                left.push(to);
                            }
                        }
                    }
                }
                let mean = (sum.1 / sum.0.max(1)) as u16;
                some.drain(..).for_each(|i| turns[i][way] = mean);
            }
        }
        for (y, row) in self.rows.iter_mut().enumerate() {
            row.iter_mut().for_each(|m| m.turn = turns[y / CELL * w + usize::from(m.x) / CELL][usize::from(m.by > 0)]);
        }
    }

    /// Over a row of the mix of both with `share` of the new one, from its column `x` on.
    pub fn row(&self, y: usize, x: usize, share: u16, out: &mut [u8]) {
        let Some(row) = y.checked_sub(self.y).and_then(|y| self.rows.get(y)) else { return };
        let (gone, left) = (i32::from(share), i32::from(WHOLE - share.min(WHOLE)));
        for m in &row[row.partition_point(|m| usize::from(m.x) < x)..] {
            let i = (usize::from(m.x) - x) * 4;
            let Some(px) = out.get_mut(i..i + 4) else { return };
            // As much ink as the mix took from it already, or did not give it yet.
            let was = share < m.turn;
            let by = i32::from(m.by) * if was { -gone } else { left } / i32::from(WHOLE);
            // The old one goes to the side that the new one leaves.
            let firm = FIRM.0 * (FIRM.1 - (gone - i32::from(m.turn)).abs()).max(0) / FIRM.1 * i32::from(m.ink) / 255 * left.min(24) / 24;
            let by = if was == (m.by < 0) { by + firm } else { by - firm };
            let most = i32::from(px[3]);
            px[..3].iter_mut().for_each(|v| *v = (i32::from(*v) + by).clamp(0, most) as u8);
        }
    }

    #[cfg(test)]
    fn count(&self) -> usize {
        self.rows.iter().map(Vec::len).sum()
    }
}

/// How light a row of a picture is, over what is behind it.
fn grays(px: &[u8], rgba: bool, under: impl Fn(usize) -> u32, out: &mut [u8]) {
    let (r, b) = if rgba { (54, 19) } else { (19, 54) };
    for (i, (px, out)) in px.chunks(4 * 32).zip(out.chunks_mut(32)).enumerate() {
        let under = under(i * 32);
        for (p, o) in px.as_chunks::<4>().0.iter().zip(out) {
            let own = r * u32::from(p[0]) + 183 * u32::from(p[1]) + b * u32::from(p[2]) + (255 - u32::from(p[3])) * under;
            *o = (own >> 8).min(255) as u8;
        }
    }
}

/// The most (or the least) there is `r` around each pixel, across and down.
fn around(px: &mut [u8], room: &mut [u8], w: usize, r: usize, most: bool) {
    fn into(out: &mut [u8], other: &[u8], most: bool) {
        if most { out.iter_mut().zip(other).for_each(|(o, v)| *o = (*o).max(*v)) } else { out.iter_mut().zip(other).for_each(|(o, v)| *o = (*o).min(*v)) }
    }
    let mut wide = vec![0u8; w + 2 * r];
    for (row, out) in px.chunks_exact(w).zip(room.chunks_exact_mut(w)) {
        wide[..r].fill(row[0]);
        wide[r..r + w].copy_from_slice(row);
        wide[r + w..].fill(row[w - 1]);
        out.copy_from_slice(&wide[..w]);
        (1..=2 * r).for_each(|k| into(out, &wide[k..k + w], most));
    }
    let h = room.len() / w;
    for (y, out) in px.chunks_exact_mut(w).enumerate() {
        let (a, b) = (y.saturating_sub(r), (y + r).min(h - 1));
        out.copy_from_slice(&room[a * w..][..w]);
        (a + 1..=b).for_each(|k| into(out, &room[k * w..][..w], most));
    }
}

/// How light it is around each square of `NEAR` px, with the ones beside it: what there is most
/// of there, that among letters is their ground and not them.
fn mean(px: &[u8], w: usize) -> (Vec<u8>, usize) {
    let (h, wide) = (px.len() / w, w.div_ceil(NEAR));
    let tall = h.div_ceil(NEAR);
    let mut sums = vec![(0u32, 0u32); wide * tall];
    for (y, row) in px.chunks_exact(w).enumerate() {
        for (c, some) in sums[y / NEAR * wide..].iter_mut().zip(row.chunks(NEAR)) {
            (c.0, c.1) = (c.0 + some.iter().map(|v| u32::from(*v)).sum::<u32>(), c.1 + some.len() as u32);
        }
    }
    let one = |i: usize| {
        let (x, y) = (i % wide, i / wide);
        let mut all = (0, 0);
        for y in y.saturating_sub(1)..(y + 2).min(tall) {
            for c in &sums[y * wide..][x.saturating_sub(1)..(x + 2).min(wide)] {
                all = (all.0 + c.0, all.1 + c.1);
            }
        }
        (all.0 / all.1.max(1)) as u8
    };
    ((0..wide * tall).map(one).collect(), wide)
}
const NEAR: usize = 10;

/// How far a stroke goes from its middle. (Between two controls there is more than in one.)
fn reach(scale: f32) -> usize {
    (((6.0 * scale - 1.0) / 2.0) as usize).clamp(2, 7)
}
/// How far around a row counts for what is written in it.
fn far(r: usize) -> usize {
    (2 * r).max(2 * NEAR)
}

/// Whether what is there is only the edge of something thick, that a square does not go into: the
/// rim of a disc, the corner of a box, what an icon leaves of the disc it is on. `v` is how light
/// it is, and `plain` the picture without what is thin.
fn edge(plain: &[u8], w: usize, i: usize, v: u8, light: bool) -> bool {
    let (x, h) = (i % w, plain.len() / w);
    let near = |far: usize| {
        let (y, across) = (i / w, [x.saturating_sub(far), x, (x + far).min(w - 1)]);
        [y.saturating_sub(far), y, (y + far).min(h - 1)].into_iter().flat_map(move |y| across.map(|x| plain[y * w + x]))
    };
    let mut of = near(2).chain(near(5));
    if light { of.any(|p| p.saturating_add(LEAST / 2) > v) } else { of.any(|p| p < v.saturating_add(LEAST / 2)) }
}

/// The letters in the rows from `a` to `b`.
fn band(old: &[u8], new: &[u8], at: Rect, (x, y, w, h): Area, (a, b): (usize, usize), of: &Reads) -> Vec<Vec<Mark>> {
    let r = reach(of.scale);
    let wide = at.w as usize;
    let mut out = vec![Vec::new(); b - a];
    // What is around it counts too.
    let far = far(r);
    let (from, to) = (a.saturating_sub(far).max(y), (b + far).min(y + h));
    if w == 0 || from >= to || old.len() < (y + h) * wide * 4 || new.len() < old.len() {
        return out;
    }
    let gray = |all: &[u8], under: &Under, rgba: bool| {
        let mut out = vec![0u8; w * (to - from)];
        for (i, out) in out.chunks_exact_mut(w).enumerate() {
            let y = from + i;
            grays(&all[(y * wide + x) * 4..][..w * 4], rgba, |i| under.light(at.x + (x + i) as i32, at.y + y as i32), out);
        }
        out
    };
    let (was, is) = (gray(old, &of.was, of.rgba.0), gray(new, &of.now, of.rgba.1));
    let mut room = vec![0u8; was.len()];
    // What is left of each without what is thin and light, or thin and dark.
    let mut without = |all: &[u8], light: bool| {
        let mut v = all.to_vec();
        around(&mut v, &mut room, w, r, !light);
        around(&mut v, &mut room, w, r, light);
        v
    };
    let (was_low, is_low) = (without(&was, true), without(&is, true));
    let (was_high, is_high) = (without(&was, false), without(&is, false));
    // Between two strokes there is something thin too, that is not one: the ground of the two.
    let ((was_mean, squares), (is_mean, _)) = (mean(&was, w), mean(&is, w));
    let mostly = |mean: u8, low: u8, high: u8| 2 * u16::from(mean) < u16::from(low) + u16::from(high);
    let row_of = |y: usize| y / NEAR * squares;
    let mut some = vec![0u8; w];
    for (row, out) in (a..b).zip(&mut out) {
        let at = (row - from) * w;
        // Most of a window has nothing written on it: told by many pixels at once.
        for (n, some) in some.chunks_mut(32).enumerate() {
            let (from, to) = (at + n * 32, (at + n * 32 + 32).min(at + w));
            let (a, b, c, d) = (&was_low[from..to], &was_high[from..to], &is_low[from..to], &is_high[from..to]);
            for (i, m) in some.iter_mut().enumerate() {
                *m = b[i].wrapping_sub(a[i]).min(d[i].wrapping_sub(c[i]));
            }
        }
        let squares = row_of(row - from);
        for i in some.chunks(32).enumerate().filter(|(_, m)| m.iter().fold(0, |a, v| a.max(*v)) >= LEAST).flat_map(|(n, m)| at + n * 32..at + n * 32 + m.len()) {
            if some[i - at] < LEAST {
                continue;
            }
            let (v, u) = (was[i], is[i]);
            let near = squares + (i - at) / NEAR;
            // Light in the old one and dark in the new one, or the other way.
            let (was_dark, is_dark) = (mostly(was_mean[near], was_low[i], was_high[i]), mostly(is_mean[near], is_low[i], is_high[i]));
            let (g0, g1, dark) = if was_dark && !is_dark && v.saturating_sub(was_low[i]) >= LEAST && is_high[i].saturating_sub(u) >= LEAST {
                (was_low[i], is_high[i], true)
            } else if !was_dark && is_dark && was_high[i].saturating_sub(v) >= LEAST && u.saturating_sub(is_low[i]) >= LEAST {
                (was_high[i], is_low[i], false)
            } else {
                continue;
            };
            let thick = if dark { edge(&was_low, w, i, v, true) || edge(&is_high, w, i, u, false) } else { edge(&was_high, w, i, v, false) || edge(&is_low, w, i, u, true) };
            if thick {
                continue;
            }
            let [g0, g1, v, u] = [g0, g1, v, u].map(f32::from);
            // At the edge of a stroke there is less of it.
            let there = |ink: f32, ground: f32, full: f32| ((ink - ground) / (full - ground).abs().max(1.0)).abs();
            let k = if dark { there(v, g0, 236.0).max(there(u, g1, 24.0)) } else { there(v, g0, 24.0).max(there(u, g1, 236.0)) }.min(1.0);
            let by = (u - v) - (1.0 - k) * (g1 - g0);
            // Where the new ink reads as well as the old one.
            let good = |g: f32| if dark { g >= EVEN } else { g <= EVEN };
            let turn = if good(g0) { 0.0 } else if good(g1) { (EVEN - g0) / (g1 - g0) * f32::from(WHOLE) } else { LAST };
            out.push(Mark { x: (x + i - at) as u16, turn: turn.clamp(0.0, LAST) as u16, by: by as i16, ink: (k * 255.0) as u8 });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;
    use crate::ui::glass::contrast;

    /// How long it takes to find them in a window like Ajustes, and to put them in a frame.
    #[test]
    #[ignore = "measures"]
    fn letters_time() {
        let (w, h) = (1200usize, 1010usize);
        let picture = |paper: u8, ink: u8| (0..w * h).flat_map(|i| { let (x, y) = (i % w, i / w); let v = if y % 50 > 18 && y % 50 < 32 && x % 9 < 4 && x % 400 < 160 { ink } else { paper }; [v, v, v, 255] }).collect::<Vec<u8>>();
        let (old, new) = (picture(88, 245), picture(236, 14));
        let at = Rect { x: 0, y: 0, w: w as u32, h: h as u32 };
        let of = Reads { scale: 1.25, ..Default::default() };
        let find = || Letters::find(&old, &new, at, &of);
        let l = find();
        let time = |f: &mut dyn FnMut()| { let mut all: Vec<_> = (0..21).map(|_| { let t = Instant::now(); f(); t.elapsed().as_secs_f32() * 1000.0 }).collect(); all.sort_by(f32::total_cmp); (all[10], all[20]) };
        let mut out = vec![0u8; w * 4];
        eprintln!("{} px of letters; find {:?} ms, a frame {:?} ms", l.count(), time(&mut || drop(find())), time(&mut || (0..h).for_each(|y| { out.copy_from_slice(&old[y * w * 4..][..w * 4]); l.row(y, 0, 100, &mut out) })));
    }

    /// A pane that is dark and turns light, or the other way, with a card and a tile on it that
    /// is on; and strokes on each: in every frame each of them reads, what is not a letter is
    /// the mix that it was, and it ends as the new picture.
    #[test]
    fn what_is_written_reads_all_the_way() {
        let (w, h) = (300usize, 160usize);
        // The pane, the card and the tile that is on, and the ink of each.
        let dark = [(88, 245), (76, 245), (170, 16)];
        let light = [(236, 14), (244, 14), (100, 250)];
        let picture = |of: [(u8, u8); 3]| {
            let mut out = Vec::new();
            for y in 0..h {
                for x in 0..w {
                    let i = if x < 100 { 0 } else if x < 200 { 1 } else { 2 };
                    let stroke = x % 100 > 20 && x % 100 < 80 && y > 30 && y < 120 && (x % 11 < 4 || y % 23 < 3);
                    let v = if stroke { of[i].1 } else { of[i].0 };
                    out.extend([v, v, v, 255]);
                }
            }
            out
        };
        let at = Rect { x: 0, y: 0, w: w as u32, h: h as u32 };
        let of = Reads { scale: 1.25, rgba: (true, true), ..Default::default() };
        for (old, new) in [(picture(dark), picture(light)), (picture(light), picture(dark))] {
            let t = Instant::now();
            let mut r = Recolor::new(old.clone(), at, Pace { dur: Duration::from_millis(220), ease: Ease::Both });
            r.letters_for(&new, at, &of);
            assert_eq!(r.set_off(&new, at, t), Way::Goes { moved: false });
            assert!(r.letters.as_ref().unwrap().count() > 3000);
            let y = |v: u8| crate::ui::glass::luminance(u32::from_le_bytes([v, v, v, 255]));
            for ms in (0..220).step_by(4) {
                let share = r.share(t + Duration::from_millis(ms)).unwrap();
                let (mut out, mut plain) = (old.clone(), old.clone());
                r.draw(&new, share, &mut out, w, (0, 0));
                mix(&mut plain, &old, &new, share);
                for (i, x) in [50usize, 150, 250].into_iter().enumerate() {
                    // The middle of a stroke that lies, and what is over it.
                    let px = |y: usize| out[(y * w + x) * 4];
                    let (ink, ground) = (px(70), px(62 + i));
                    assert_eq!(ground, plain[((62 + i) * w + x) * 4], "{ms} {x}");
                    let reads = contrast(y(ink), y(ground));
                    // (No two inks read more than that on the gray where they read the same.)
                    assert!(reads >= 3.9, "{ms} ms, {x}: {ink} on {ground}, {reads:.2}");
                }
            }
            let mut out = old.clone();
            r.draw(&new, WHOLE, &mut out, w, (0, 0));
            assert_eq!(out, new);
        }
    }

    /// A page of `ink` on `paper`: a stroke, a disc and the corner of a box.
    fn page(w: usize, h: usize, paper: u8, ink: u8) -> Vec<u8> {
        let v = |x: usize, y: usize| {
            let far = ((x as f32 - 60.0).powi(2) + (y as f32 - 60.0).powi(2)).sqrt();
            // What is chosen has a ring around it, with the paper in between.
            if (x as f32) < 100.0 && y >= 84 {
                let far = ((x as f32 - 50.0).powi(2) + (y as f32 - 110.0).powi(2)).sqrt();
                let k = ((22.0 - far + 0.5).clamp(0.0, 1.0) - (19.0 - far + 0.5).clamp(0.0, 1.0)) + (16.0 - far + 0.5).clamp(0.0, 1.0);
                return (f32::from(paper) + (f32::from(ink) - f32::from(paper)) * k).round() as u8;
            }
            let k = if x > 120 && x < 180 && y % 13 < 3 && y > 20 && y < 100 { 1.0 } else if x < 100 { (14.0 - far + 0.5).clamp(0.0, 1.0) } else { 0.0 };
            (f32::from(paper) + (f32::from(ink) - f32::from(paper)) * k).round() as u8
        };
        (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).flat_map(|(x, y)| [v(x, y), v(x, y), v(x, y), 255]).collect()
    }

    /// Some rows at a time while they are painted, or all at once.
    #[test]
    fn it_finds_the_same_while_it_is_painted() {
        let (w, h) = (200usize, 300usize);
        let at = Rect { x: 0, y: 0, w: w as u32, h: h as u32 };
        let (old, new, of) = (page(w, h, 20, 240), page(w, h, 240, 20), Reads { scale: 1.25, ..Default::default() });
        let whole = Letters::find(&old, &new, at, &of);
        assert!(whole.count() > 500);
        let mut f = Finder::start(Arc::new(old), at, at, of).unwrap();
        for (i, rows) in new.chunks(w * 4 * 37).enumerate() {
            assert!(f.found().is_err(), "{i}: it does not have them all");
            f.take(rows.to_vec());
        }
        f.all();
        let t = Instant::now();
        let some = loop {
            match f.found() {
                Ok(some) => break some,
                Err(()) if t.elapsed() < PATIENCE => std::thread::sleep(Duration::from_millis(1)),
                Err(()) => panic!("it is still at it"),
            }
        };
        assert_eq!(some.expect("they are there").rows, whole.rows);
    }

    /// The rim of a disc that goes from white to black was taken for a stroke, where a square does
    /// not go into it: it had teeth for some frames.
    #[test]
    fn the_rim_of_a_disc_is_not_written() {
        let (w, h) = (200usize, 150usize);
        let at = Rect { x: 0, y: 0, w: w as u32, h: h as u32 };
        for (a, b) in [(20, 240), (240, 20)] {
            let (old, new) = (page(w, h, a, b), page(w, h, b, a));
            let mut l = Letters::find(&old, &new, at, &Reads { scale: 1.25, ..Default::default() });
            assert_eq!(l.rows[..80].iter().flatten().filter(|m| m.x < 100).count(), 0, "{a} to {b}");
            // Around the one that is chosen only the ring is, and not what is inside of it.
            let far = |x: u16, y: usize| ((f32::from(x) - 50.0).powi(2) + (y as f32 - 110.0).powi(2)).sqrt();
            let ring: Vec<f32> = (l.rows.iter().enumerate().skip(84)).flat_map(|(y, r)| r.iter().filter(|m| m.x < 100).map(move |m| far(m.x, y))).collect();
            assert!(ring.iter().all(|d| (18.0..24.0).contains(d)), "{a} to {b}: {ring:?}");
            // The strokes are, and not what is another thing by now.
            assert!(l.count() > 500);
            l.forget((100, 0, 100, 60));
            assert!(l.rows[..60].iter().all(Vec::is_empty) && l.count() > 100);
        }
    }

    /// What is written on the box of a panel, that is not in its picture: with a dark ink and
    /// nothing under it there was nothing to tell it from.
    #[test]
    fn on_a_box_of_ink_too() {
        let (w, h) = (200usize, 120usize);
        let at = Rect { x: 0, y: 0, w: w as u32, h: h as u32 };
        let ink = |v: u8| page(w, h, 0, 255).chunks(4).flat_map(|p| [(u32::from(v) * u32::from(p[0]) / 255) as u8, (u32::from(v) * u32::from(p[0]) / 255) as u8, (u32::from(v) * u32::from(p[0]) / 255) as u8, p[0]]).collect::<Vec<u8>>();
        let of = Reads { scale: 1.25, was: Under::Ink(18), now: Under::Ink(244), ..Default::default() };
        assert!(Letters::find(&ink(240), &ink(16), at, &of).count() > 500);
        assert_eq!(Letters::find(&ink(240), &ink(16), at, &Reads { scale: 1.25, ..Default::default() }).count(), 0);
    }
}
