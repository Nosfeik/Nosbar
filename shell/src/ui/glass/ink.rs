//! Which ink is read on glass. Clear glass is as light as what is behind it, whatever the
//! theme is: where it is too light for the light ink of the dark one (or too dark for the
//! dark one of the light) what is written there has the opposite one (`turned`).
//!
//! It is decided once for a whole pane, from the light there is behind all of it
//! (`Inks::pane`), and where it would not read the pane goes some of the way (`ground`): what
//! is on one pane is of one ink. What is on glass with no pane around it that is known decides
//! by itself, by piece (`Behind::light_at`). One that was decided stays until it is
//! clearly the other way, and goes from one to the other in a moment: what moves behind
//! never makes it blink (`Inks`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::behind::{lab, linear_of, luminance, srgb, unlab, Behind};
use super::ground::{Ground, Region, Under};
use super::piece::Place;
use crate::ui::layout::RectF;
use crate::ui::{Color, Side};

/// Px of the output: as big as a word is tall.
pub(super) const CELL: i32 = 32;
/// The time an ink goes by. In a test that says what time it is (`transition::set_now`) it is that
/// one: the rows of a list are painted one after another, and with the machine busy the last ones
/// were some ms further on their way than the first.
pub fn moment() -> Instant {
    #[cfg(test)]
    return crate::ui::transition::now();
    #[cfg(not(test))]
    Instant::now()
}
/// How long an ink takes to be the other one.
pub const FADE: Duration = Duration::from_millis(160);
/// From this light on (of 255) a dark ink reads better there, in the dark and in light: where
/// both read the same, or a gray in the middle would keep the worse one. And how much more or
/// less there has to be for one that has the other to change.
const TURNS: [f32; 2] = [122.0, 122.0];
const HOLDS: f32 = 7.0;
/// The same for a whole pane, that has one ink for all that is on it, and makes it read
/// (`ground`): the one of the theme for as long as it takes little.
const PANE: [f32; 2] = [134.0, 110.0];
const PANE_HOLDS: f32 = 10.0;

/// The gray that has as much light as that color, 0..=255: which ink reads on it is a thing of its
/// light, and a pure red has more of it than its numbers say.
fn gray([r, g, b]: [u8; 3]) -> f32 {
    srgb(luminance(u32::from_le_bytes([r, g, b, 255]))) * 255.0
}

/// The color of a body in each `CELL` px of the output.
#[derive(Clone, Debug)]
pub struct Cells {
    /// Its first one, in cells.
    x: i32,
    y: i32,
    w: usize,
    h: usize,
    px: Vec<[u8; 3]>,
    /// The light of the eighth of each that is darkest, and of the one that is lightest, 0..=255: of
    /// what is behind a glass clearer than the shell's own, that has no frost to make them one. (The
    /// lines of a page are more than that of it, and the stars of a night are less: those the shade
    /// of each letter does.) Empty: they are of one light.
    ends: Vec<[u8; 2]>,
    /// How much light there is from the first one up to each corner of them, in cells.
    upto: Vec<f32>,
}
impl Cells {
    fn of(b: &Behind) -> Self {
        let (x, y) = (b.at.0.div_euclid(CELL), b.at.1.div_euclid(CELL));
        let (w, h) = (((b.at.0 + b.w as i32 - 1).div_euclid(CELL) - x + 1).max(0) as usize, ((b.at.1 + b.h as i32 - 1).div_euclid(CELL) - y + 1).max(0) as usize);
        let mut px = Vec::with_capacity(w * h);
        let busy = crate::theme::clearer() > 0.0;
        let mut ends = Vec::with_capacity(if busy { w * h } else { 0 });
        for j in 0..h as i32 {
            for i in 0..w as i32 {
                let mut sum = [0u32; 3];
                // It is out of focus: some of them are as good as all.
                for k in 0..16 {
                    let (u, v) = ((x + i) * CELL + 4 + k % 4 * 8 - b.at.0, (y + j) * CELL + 4 + k / 4 * 8 - b.at.1);
                    let p = b.deep[v.clamp(0, b.h as i32 - 1) as usize * b.w + u.clamp(0, b.w as i32 - 1) as usize];
                    (0..3).for_each(|c| sum[c] += p >> (8 * c) & 255);
                }
                if busy {
                    let mut lights: [u8; 64] = std::array::from_fn(|k| {
                        let (u, v) = ((x + i) * CELL + 2 + k as i32 % 8 * 4 - b.at.0, (y + j) * CELL + 2 + k as i32 / 8 * 4 - b.at.1);
                        super::ground::gray(b.deep[v.clamp(0, b.h as i32 - 1) as usize * b.w + u.clamp(0, b.w as i32 - 1) as usize]) as u8
                    });
                    lights.sort_unstable();
                    let mean = |l: &[u8]| (l.iter().map(|v| u32::from(*v)).sum::<u32>() / l.len() as u32) as u8;
                    ends.push([mean(&lights[..8]), mean(&lights[56..])]);
                }
                px.push(sum.map(|v| (v / 16) as u8));
            }
        }
        let mut upto = vec![0.0; (w + 1) * (h + 1)];
        for j in 0..h {
            let mut row = 0.0;
            for i in 0..w {
                row += gray(px[j * w + i]);
                upto[(j + 1) * (w + 1) + i + 1] = upto[j * (w + 1) + i + 1] + row;
            }
        }
        Self { x, y, w, h, px, ends, upto }
    }
    /// Up to there, in cells.
    fn upto(&self, x: f32, y: f32) -> f32 {
        let (i, j) = ((x as usize).min(self.w - 1), (y as usize).min(self.h - 1));
        let (u, v) = (x - i as f32, y - j as f32);
        let at = |i: usize, j: usize| self.upto[j * (self.w + 1) + i];
        let (a, b) = (at(i, j) + (at(i + 1, j) - at(i, j)) * u, at(i, j + 1) + (at(i + 1, j + 1) - at(i, j + 1)) * u);
        a + (b - a) * v
    }
    /// The mean light there is in that part of the output.
    fn light(&self, [x0, y0, x1, y1]: [i32; 4]) -> f32 {
        let across = |v: i32| (v as f32 / CELL as f32 - self.x as f32).clamp(0.0, self.w as f32);
        let down = |v: i32| (v as f32 / CELL as f32 - self.y as f32).clamp(0.0, self.h as f32);
        let (mut a, mut b, mut c, mut d) = (across(x0), down(y0), across(x1), down(y1));
        // Out of it, it is as at its edge.
        const LEAST: f32 = 1.0 / 32.0;
        if c - a < LEAST {
            (a, c) = if a < self.w as f32 * 0.5 { (a, a + LEAST) } else { (c - LEAST, c) };
        }
        if d - b < LEAST {
            (b, d) = if b < self.h as f32 * 0.5 { (b, b + LEAST) } else { (d - LEAST, d) };
        }
        (self.upto(c, d) - self.upto(a, d) - self.upto(c, b) + self.upto(a, b)) / ((c - a) * (d - b))
    }
    /// How light one of them is, 0..=255.
    pub(super) fn light_of(&self, x: i32, y: i32) -> f32 {
        gray(self.at(x, y))
    }
    /// The light of what is worst in one of them for an ink that is light (`dark`), or dark.
    pub(super) fn worst_of(&self, x: i32, y: i32, dark: bool) -> f32 {
        let i = (y - self.y).clamp(0, self.h as i32 - 1) as usize * self.w + (x - self.x).clamp(0, self.w as i32 - 1) as usize;
        self.ends.get(i).map_or_else(|| self.light_of(x, y), |e| f32::from(e[usize::from(dark)]))
    }
    fn at(&self, x: i32, y: i32) -> [u8; 3] {
        self.px[(y - self.y).clamp(0, self.h as i32 - 1) as usize * self.w + (x - self.x).clamp(0, self.w as i32 - 1) as usize]
    }
    /// Where the two are not the same, px of the output, of what is in `area` of it.
    pub fn changes(&self, o: &Self, area: [i32; 4]) -> Vec<[i32; 4]> {
        if self.px.is_empty() || o.px.is_empty() {
            return vec![area];
        }
        let mut out: Vec<[i32; 4]> = Vec::new();
        let cell = |v: i32| v.div_euclid(CELL);
        for y in cell(area[1])..=cell(area[3] - 1) {
            let mut from = None;
            for x in cell(area[0])..=cell(area[2] - 1) + 1 {
                let other = x <= cell(area[2] - 1) && self.at(x, y).iter().zip(o.at(x, y)).any(|(a, b)| a.abs_diff(b) > 5);
                match from {
                    None if other => from = Some(x),
                    Some(a) if !other => {
                        let row = [a * CELL, y * CELL, x * CELL, (y + 1) * CELL];
                        // The same as the one above it: one box.
                        match out.iter_mut().find(|r| r[3] == row[1] && (r[0], r[2]) == (row[0], row[2])) {
                            Some(r) => r[3] = row[3],
                            None => out.push(row),
                        }
                        from = None;
                    }
                    _ => {}
                }
            }
        }
        out
    }
}

impl Behind {
    /// The color of its body in each part of it, worked out the first time.
    pub fn cells(&self) -> &Arc<Cells> {
        self.cells.get_or_init(|| Arc::new(Cells::of(self)))
    }
    /// How light its body is around that pixel of the output, 0..=255.
    pub fn light_around(&self, x: i32, y: i32) -> f32 {
        match self.veil {
            Some(v) => gray(v.ink),
            None if self.cells().px.is_empty() => if self.light { 255.0 } else { 0.0 },
            None => self.cells().light_of(x.div_euclid(CELL), y.div_euclid(CELL)),
        }
    }
    /// How light its body is there (px of the output), 0..=255.
    pub fn light_at(&self, area: [i32; 4]) -> f32 {
        if let Some(v) = self.veil {
            return gray(v.ink);
        }
        let cells = self.cells();
        if cells.px.is_empty() {
            return if self.light { 255.0 } else { 0.0 };
        }
        cells.light(area)
    }
    /// How light a clear lens is there: what is behind as it is, with its bit of milk.
    pub fn clear_light_at(&self, [x0, y0, x1, y1]: [i32; 4]) -> f32 {
        if self.veil.is_some() || self.w < 2 || self.h < 2 {
            return self.light_at([x0, y0, x1, y1]);
        }
        // Some of them are as good as all.
        const N: i32 = 8;
        let at = |i: i32, a: i32, b: i32, from: i32, most: usize| (a + (b - a) * (2 * i + 1) / (2 * N) - from).clamp(0, most as i32 - 1) as usize;
        let (glass, mut sum) = (super::lens::Glass::of(self), 0.0);
        for j in 0..N {
            let row = &self.clear[at(j, y0, y1, self.at.1, self.h) * self.w..][..self.w];
            for i in 0..N {
                let p = glass.px(row[at(i, x0, x1, self.at.0, self.w)]);
                sum += gray([p as u8, (p >> 8) as u8, (p >> 16) as u8]);
            }
        }
        sum / (N * N) as f32
    }
}

/// Whether what is as light as that asks for the opposite ink, 0..=1, all at once in a small
/// step: for who has no memory of what it had (`Inks`).
pub fn asks(seen: f32, light: bool) -> f32 {
    let k = ((seen - TURNS[usize::from(light)] + HOLDS) / (2.0 * HOLDS)).clamp(0.0, 1.0);
    let k = k * k * (3.0 - 2.0 * k);
    if light { 1.0 - k } else { k }
}

thread_local! {
    /// What is drawn just now has the opposite ink, and whether somebody wanted to know.
    static HERE: std::cell::Cell<(bool, bool)> = const { std::cell::Cell::new((false, false)) };
}
/// `c`, an ink of the theme, as it is written where a canvas is being drawn: inside of its
/// `draw`, for the ones that have more in them than one ink (`Style::color` does it for those).
pub fn here(c: Color) -> Color {
    if turned_here() { turned(c, 1.0) } else { c }
}
/// Whether the opposite ink is the one of the place where a canvas is being drawn.
pub fn turned_here() -> bool {
    let (is, _) = HERE.get();
    HERE.set((is, true));
    is
}
/// `draw` where the ink is that one. And whether it asked.
pub(crate) fn drawn<R>(turned: bool, draw: impl FnOnce() -> R) -> (R, bool) {
    let was = HERE.replace((turned, false));
    let out = draw();
    (out, HERE.replace(was).1)
}

thread_local! {
    /// How light the pane of what is painted now is where that is worst for its ink, of 255, if it
    /// is one that is clearer than the shell's own.
    static PANE_HERE: std::cell::Cell<Option<u8>> = const { std::cell::Cell::new(None) };
}
/// What is full of the accent is told from that (`theme::full_as`).
pub fn pane_here() -> Option<u8> {
    PANE_HERE.get()
}
/// `f` paints what is on a pane as light as that.
pub(crate) fn on_pane<R>(worst: Option<u8>, f: impl FnOnce() -> R) -> R {
    let was = PANE_HERE.replace(worst);
    let out = f();
    PANE_HERE.set(was);
    out
}

/// As far as a shade goes out of a text at the most (`halo::reach`).
const SHADES: f32 = 25.0;

#[derive(Clone)]
struct Held {
    dark: bool,
    /// The theme it was decided in.
    light: bool,
    /// When it changed, if it is on its way.
    since: Option<Instant>,
    /// It is to set off once what it is on is no picture of a transition.
    waits: bool,
    at: RectF,
}
/// The inks of a window, by what has them.
#[derive(Clone, Default)]
pub struct Inks {
    all: HashMap<u64, Held>,
    /// What is painted now is a picture that others fade to (a change of theme): an ink is
    /// there at once, or it would be the one of before.
    pub at_once: bool,
    /// The panes of what was painted last, and the ground of each.
    pub panes: Vec<Region>,
    /// The big lists in them: where in the tree, and what is seen of each.
    pub lists: Vec<(Vec<u32>, RectF)>,
    levels: Vec<(Level, [u8; 2])>,
    grounds: HashMap<u64, (Made, Option<Arc<Ground>>)>,
    /// The words whose ink is nearer to the first one than they say (`nearer`), by what has them: what
    /// they say and what they are. For who paints only a part of one, or it apart from what it is on.
    pub nearer: HashMap<u64, (Color, Color)>,
    /// What is behind the bar with its ground in it, and what of: the picture, the part of it, for
    /// which ink and how much of it.
    bars: Vec<((u64, [i32; 4], bool, u32), Arc<Behind>)>,
}
/// What a ground was made of: the picture, where the pane is on it, and for which ink.
type Made = (u64, [u32; 4], bool);
/// What the level of a list was made of: the picture, the part of it, the ground there and how
/// much of it, and for which ink.
type Level = (u64, [i32; 4], usize, u32, bool);
/// How light the pane is in `area` of the output, with its ground: where it is darkest and where it
/// is lightest, 0..=255.
fn lights(area: [i32; 4], on: &super::On, ground: Option<&Under>) -> [u8; 2] {
    let (cells, cell) = (on.behind.cells(), |v: i32| v.div_euclid(CELL));
    let (mut least, mut most) = (255.0f32, 0.0f32);
    for y in cell(area[1])..=cell(area[3] - 1) {
        for x in cell(area[0])..=cell(area[2] - 1) {
            let [r, g, b] = cells.at(x, y);
            let mut px = [u32::from_le_bytes([r, g, b, 255])];
            if let Some(under) = ground {
                let mid = |v: i32, a: i32, b: i32| (v * CELL + CELL / 2).clamp(a, (b - 1).max(a));
                // At its two sides, where nothing is written, it comes little by little.
                let side = (CELL * 3 / 4).min((area[2] - area[0]) / 4);
                under.body(mid(x, area[0] + side, area[2] - side), mid(y, area[1], area[3]), &mut px);
            }
            let [r, g, b, _] = px[0].to_le_bytes();
            let v = gray([r, g, b]);
            (least, most) = (least.min(v), most.max(v));
        }
    }
    // In steps: what moves a bit behind is no reason to paint all of it again.
    [(least / 6.0).floor() * 6.0, (most / 6.0).ceil() * 6.0].map(|v| v.clamp(0.0, 255.0) as u8)
}
/// The same for one row: what only touches its sides is not of it.
pub(crate) fn lights_of(r: RectF, on: &super::On, ground: Option<&Under>) -> [u8; 2] {
    let by = |v: f32| (v / 4.0).min(CELL as f32 / 2.0);
    lights(on.there(r.inset(by(r.w), by(r.h), by(r.w), by(r.h))), on, ground)
}
impl Inks {
    /// The ink of a pane, all of it, as `of`; and what it goes for that one to read. `still`:
    /// what is painted is a picture of a transition, one of many: all of them have the ink that
    /// is seen, and it goes to the other one when that is over (`fading`).
    pub(crate) fn pane(&mut self, pane: &Region, on: &super::On, light: bool, still: bool, now: Instant) -> (f32, Option<Under>) {
        // The islands of a bar are side by side: over about the same they are of one ink too.
        let seen = |p: &Region| on.behind.light_at(on.there(p.rect));
        let area = |p: &Region| p.rect.w * p.rect.h;
        let all = self.panes.iter().map(area).sum::<f32>();
        let own = seen(pane);
        let light_there = if self.panes.len() > 1 && all > 0.0 { own * 0.5 + self.panes.iter().map(|p| seen(p) * area(p)).sum::<f32>() / all * 0.5 } else { own };
        let went = self.all.get(&pane.key).is_some_and(|h| h.since.is_some() && !h.waits);
        let k = self.turning(pane.key, pane.rect, light_there, (PANE[usize::from(light)], PANE_HOLDS), light, now);
        let k = match self.all.get_mut(&pane.key).filter(|h| still && h.since.is_some()) {
            // (One that was on its way already is where it was going.)
            Some(h) if went => { h.since = None; if h.dark == light { 0.0 } else { 1.0 } }
            Some(h) => { h.waits = true; if h.dark == light { 1.0 } else { 0.0 } }
            None => k,
        };
        // Half way to the other ink there is none: neither of the two is there.
        let much = ((2.0 * k - 1.0).abs() * 256.0) as u32;
        let ground = self.ground(pane, on, (k > 0.5) == light);
        (k, ground.filter(|_| much > 0).map(|g| Under(g, much)))
    }
    fn ground(&mut self, pane: &Region, on: &super::On, dark: bool) -> Option<Arc<Ground>> {
        let [x0, y0, x1, y1] = pane.out;
        let at = [x0 + on.at.0 as f32, y0 + on.at.1 as f32, x1 + on.at.0 as f32, y1 + on.at.1 as f32];
        let made = (on.behind.id, at.map(f32::to_bits), dark);
        if let Some((_, g)) = self.grounds.get(&pane.key).filter(|(m, _)| *m == made) {
            return g.clone();
        }
        let g = Ground::of(&on.behind, at, pane, on.scale, dark).map(Arc::new);
        if self.grounds.len() > 64 {
            self.grounds.clear();
        }
        self.grounds.insert(pane.key, (made, g.clone()));
        g
    }
    /// What a pane that hangs in a bar shows: what is behind it with its ground. None: it has none.
    pub(crate) fn hung(&mut self, pane: &Region, on: &super::On, ground: &Under) -> Option<Arc<Behind>> {
        /// As far as its rim may look, and more.
        const FAR: f32 = 64.0;
        let b = &on.behind;
        let (w, h) = (b.w as i32, b.h as i32);
        let [x0, y0, x1, y1] = [pane.out[0] - FAR, pane.out[1] - FAR, pane.out[2] + FAR, pane.out[3] + FAR].map(|v| v as i32);
        let (x0, y0, x1, y1) = (x0 + on.at.0, y0 + on.at.1, x1 + on.at.0, y1 + on.at.1);
        let part = match pane.hangs? {
            Side::Top | Side::Bottom => [b.at.0, y0.max(b.at.1), b.at.0 + w, y1.min(b.at.1 + h)],
            Side::Left | Side::Right => [x0.max(b.at.0), b.at.1, x1.min(b.at.0 + w), b.at.1 + h],
        };
        // (Its ink goes to the other one in some steps: each of them is a picture.)
        let much = (ground.1 + 16) / 32 * 32;
        let made = (b.id, part, ground.0.is_dark(), much);
        if let Some((_, had)) = self.bars.iter().find(|(m, _)| *m == made) {
            return Some(had.clone());
        }
        let new = Arc::new(ground.0.on(b, much, part)?);
        self.bars.retain(|(m, _)| m.0 == b.id);
        if self.bars.len() >= 4 {
            self.bars.remove(0);
        }
        self.bars.push((made, new.clone()));
        Some(new)
    }
    /// How light the pane is for all that is written in a list that is seen at `clip`, 0..=255:
    /// as the worst place for that ink is. So a row is the same wherever it is in it.
    pub(crate) fn level(&mut self, clip: RectF, on: &super::On, ground: Option<&Under>, dark: bool) -> u8 {
        self.span(clip, on, ground, dark)[usize::from(dark)]
    }
    /// The same, where the pane is darkest there and where it is lightest.
    pub(crate) fn span(&mut self, clip: RectF, on: &super::On, ground: Option<&Under>, dark: bool) -> [u8; 2] {
        let area = on.there(clip);
        let made = (on.behind.id, area, ground.map_or(0, |g| Arc::as_ptr(&g.0) as usize), ground.map_or(0, |g| g.1), dark);
        if let Some((_, v)) = self.levels.iter().find(|(m, _)| *m == made) {
            return *v;
        }
        if on.behind.cells().px.is_empty() || clip.w < 1.0 || clip.h < 1.0 {
            return [if dark { 0 } else { 255 }; 2];
        }
        let v = lights(area, on, ground);
        if self.levels.len() > 32 {
            self.levels.remove(0);
        }
        self.levels.push((made, v));
        v
    }
    /// The big lists that are of another light now, and the panes that have something on told from
    /// it: what is behind them changed.
    pub(crate) fn relit(&mut self, on: &super::On) -> Vec<RectF> {
        let (panes, mut lists) = (self.panes.clone(), self.lists.clone());
        let (sure, many) = (crate::theme::clearer() > 0.0, lists.len());
        lists.extend(panes.iter().map(|p| (p.path.clone(), p.rect)));
        let mut at = 0;
        lists.retain(|(path, clip)| {
            let list = at < many;
            at += 1;
            let Some(p) = panes.iter().find(|p| path.starts_with(&p.path)).filter(|_| on.behind.veil.is_none()) else { return false };
            let dark = self.all.get(&p.key).is_some_and(|h| !h.dark);
            let (ground, area) = (self.ground(p, on, dark).map(|g| Under(g, 256)), on.there(*clip));
            let had = self.levels.iter().rev().find(|(m, _)| m.1 == area).map(|l| l.1);
            let is = self.span(*clip, on, ground.as_ref(), dark);
            // (What is chosen in a list has one look for all of it.)
            if list && dark && had.is_some_and(|v| Place::of(v) != Place::of(is)) {
                return true;
            }
            let (had, is) = (had.map(|v| v[usize::from(dark)]), is[usize::from(dark)]);
            // On the shell's own glass only the line around what is chosen is told from its pane.
            had.is_some_and(|v| if list || sure { v != is } else { super::piece::step(v, !dark) != super::piece::step(is, !dark) })
        });
        lists.into_iter().map(|l| l.1).collect()
    }
    /// Nothing of the window is seen yet: its inks are of what is behind it now, whatever they
    /// were the last time.
    pub fn forget(&mut self) {
        self.all.clear();
        self.nearer.clear();
    }
    /// The window moves, and nothing of it is painted while it does: what is about to go to
    /// another ink does it after that, little by little.
    pub fn put_off(&mut self, now: Instant) {
        for h in self.all.values_mut() {
            h.since = h.since.map(|t| if now.saturating_duration_since(t) < FADE { now } else { t });
        }
    }
    /// What is behind is another thing and nobody saw the ink of its panes yet: they have the one
    /// of that, at once. True: some did not.
    pub(crate) fn settle(&mut self, on: &super::On, light: bool) -> bool {
        let (panes, was, now) = (self.panes.clone(), std::mem::replace(&mut self.at_once, true), moment());
        let mut other = false;
        for p in &panes {
            // (Nor does the one it had the last time it was open hold it.)
            let had = self.all.remove(&p.key).map(|h| (h.dark, h.waits || h.since.is_some()));
            self.pane(p, on, light, false, now);
            other |= had.is_some_and(|(dark, waits)| waits || self.all.get(&p.key).is_some_and(|h| h.dark != dark));
        }
        self.at_once = was;
        other
    }
    /// The ground that the pane painted apart is to have now: if what is written on it is light,
    /// and how much of it, of 256. As `pane`, that said it of what is on it; in some steps, for
    /// each of them is another picture.
    pub(crate) fn apart(&self, now: Instant) -> Option<(bool, u32)> {
        let h = self.all.get(&self.panes.iter().find(|p| p.apart)?.key)?;
        let gone = h.since.map_or(1.0, |t| if h.waits { 0.0 } else { (now.saturating_duration_since(t).as_secs_f32() / FADE.as_secs_f32()).min(1.0) });
        let gone = gone * gone * (3.0 - 2.0 * gone);
        Some((h.dark != (gone > 0.5), ((2.0 * gone - 1.0).abs() * 8.0).round() as u32 * 32))
    }
    /// How much of the opposite ink what is at `at` has, 0..=1: there it is as light as
    /// `seen`, and the theme is `light`.
    pub fn of(&mut self, key: u64, at: RectF, seen: f32, light: bool, now: Instant) -> f32 {
        self.turning(key, at, seen, (TURNS[usize::from(light)], HOLDS), light, now)
    }
    fn turning(&mut self, key: u64, at: RectF, seen: f32, (turns, holds): (f32, f32), light: bool, now: Instant) -> f32 {
        // What is gone is not looked for: all of them go once in a while.
        if self.all.len() > 4000 {
            self.all.clear();
        }
        let held = self.all.entry(key).or_insert(Held { dark: seen > turns, light, since: None, waits: false, at });
        held.at = at;
        if std::mem::take(&mut held.waits) {
            held.since = held.since.map(|_| now);
        }
        if self.at_once {
            held.since = None;
        }
        if held.light != light {
            (held.dark, held.light, held.since) = (seen > turns, light, None);
        } else if held.dark != (seen > if held.dark { turns - holds } else { turns + holds }) {
            // On its way back it goes on from where it is.
            let gone = held.since.map_or(FADE, |t| now.saturating_duration_since(t).min(FADE));
            (held.dark, held.since) = (!held.dark, now.checked_sub(FADE - gone).filter(|_| !self.at_once));
        }
        let k = held.since.map_or(1.0, |t| (now.saturating_duration_since(t).as_secs_f32() / FADE.as_secs_f32()).min(1.0));
        let k = k * k * (3.0 - 2.0 * k);
        if held.dark == light { 1.0 - k } else { k }
    }
    /// Where the ones on their way are, with the shades of what is written there. One that got
    /// there is there once more, whole.
    pub fn fading(&mut self, now: Instant) -> Vec<RectF> {
        let mut out = Vec::new();
        for h in self.all.values_mut() {
            if std::mem::take(&mut h.waits) {
                h.since = h.since.map(|_| now);
            }
            if let Some(t) = h.since {
                out.push(h.at.inset(-SHADES, -SHADES, -SHADES, -SHADES));
                if now.saturating_duration_since(t) >= FADE {
                    h.since = None;
                }
            }
        }
        out
    }
    /// A box that only holds others, and is over what is clearly light and clearly dark: each
    /// of them has the ink of its own place.
    pub fn parts(b: &Behind, [x0, y0, x1, y1]: [i32; 4], light: bool) -> bool {
        let (turns, wide) = (TURNS[usize::from(light)], x1 - x0);
        let n = (wide / (3 * CELL)).clamp(1, 4);
        if n < 2 {
            return false;
        }
        let seen = (0..n).map(|i| b.light_at([x0 + wide * i / n, y0, x0 + wide * (i + 1) / n, y1]));
        let (low, high) = seen.fold((f32::MAX, f32::MIN), |(a, z), v| (a.min(v), z.max(v)));
        low < turns - HOLDS && high > turns + HOLDS
    }
    pub fn fades(&self) -> bool {
        self.all.values().any(|h| h.since.is_some())
    }
}
impl std::fmt::Debug for Inks {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} inks", self.all.len())
    }
}

/// `c` where the pane had to go for `most` of the way (`Under::most`): what is faint there comes
/// nearer to the first ink, or it would ask for a shade of its own under it.
pub fn firm(c: Color, most: f32) -> Color {
    let (low, high) = (c.r.min(c.g).min(c.b), c.r.max(c.g).max(c.b));
    // (What has a color says it with it.)
    if high - low > 40 || c.a < 255 {
        return c;
    }
    let first = if low > 127 { Color::hex(0xffffff) } else { Color::hex(0x0c0d10) };
    c.mix(first, 1.0 - 0.65 * (most / 0.12).min(1.0))
}

/// An ink of a color of its own (red, the accent, one that is paler because it says less) on what is
/// under it, `under`: as it is if it has `least` there, and if not as near to the first ink as that
/// takes. A color of the theme is chosen for its pane; on a row under the pointer, on a card or on
/// what is chosen there is a veil more, that goes as far as the *first* ink reads
/// (`piece::Look::under_words`), and every other one was under what it takes: the glass went dark
/// around its letters, or light, and that is a blot. What the first ink does not read on either is
/// left to the shade.
pub fn nearer(c: Color, under: Color, least: f32) -> Color {
    use crate::theme::contrast as reads;
    const STEPS: i32 = 16;
    let least = f64::from(least);
    if c.a < 255 || reads(c, under) >= least {
        return c;
    }
    let light = crate::theme::luminance(c) >= 0.18;
    let first = Color::hex(if light { 0xffffff } else { 0x0c0d10 });
    if reads(first, under) < least * 0.92 {
        return c;
    }
    (1..STEPS).map(|i| first.mix(c, i as f32 / STEPS as f32)).find(|is| reads(*is, under) >= least).unwrap_or(first)
}

/// `k` of the way from a color to the one that says the same on the opposite ground: its hue,
/// with its light turned over.
pub fn turned(c: Color, k: f32) -> Color {
    if k <= 0.0 {
        return c;
    }
    thread_local! {
        static KNOWN: RefCell<HashMap<[u8; 3], [u8; 3]>> = RefCell::new(HashMap::new());
    }
    let own = [c.r, c.g, c.b];
    let to = KNOWN.with_borrow_mut(|all| {
        if all.len() > 256 {
            all.clear();
        }
        *all.entry(own).or_insert_with(|| opposite(own))
    });
    let one = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * k.min(1.0) + 0.5) as u8;
    Color { r: one(own[0], to[0]), g: one(own[1], to[1]), b: one(own[2], to[2]), a: c.a }
}
fn opposite(c: [u8; 3]) -> [u8; 3] {
    let [l, a, b] = lab(c.map(|v| linear_of(f32::from(v) / 255.0)));
    // The first ink of a theme is the one of the other, and the fainter ones are as far
    // from it as they were.
    let to = if l > 0.6 { (0.20 + (0.97 - l) * 0.9).clamp(0.18, 0.46) } else { (1.0 - (l - 0.2) * 0.3).clamp(0.88, 0.97) };
    let fits = |k: f32| {
        let c = unlab([to, a * k, b * k]);
        c.iter().all(|v| (-0.0005..=1.0005).contains(v)).then_some(c)
    };
    let c = (0..=20).find_map(|i| fits(1.0 - i as f32 * 0.05)).unwrap_or([to * to * to; 3]);
    c.map(|v| (srgb(v) * 255.0 + 0.5) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ink_does_not_blink() {
        let (mut inks, t) = (Inks::default(), Instant::now());
        let at = RectF::new(0.0, 0.0, 10.0, 10.0);
        let ms = |n: u64| t + Duration::from_millis(n);
        // At first there is no way to go.
        assert_eq!(inks.of(1, at, 60.0, false, t), 0.0);
        assert_eq!(inks.of(2, at, 200.0, false, t), 1.0);
        assert!(!inks.fades());
        // Around the middle nothing changes.
        for (i, seen) in [117.0, 128.0, 120.0, 127.0, 116.0].into_iter().enumerate() {
            assert_eq!(inks.of(1, at, seen, false, ms(i as u64)), 0.0, "{seen}");
            assert_eq!(inks.of(2, at, seen, false, ms(i as u64)), 1.0, "{seen}");
        }
        // Clearly the other way, it goes there and stops.
        assert_eq!(inks.of(1, at, 170.0, false, ms(100)), 0.0);
        assert!(inks.fades());
        let half = inks.of(1, at, 170.0, false, ms(180));
        assert!((0.4..0.6).contains(&half), "{half}");
        // Back from there, without a jump.
        let back = inks.of(1, at, 60.0, false, ms(180));
        assert!((back - half).abs() < 0.02, "{half} {back}");
        assert_eq!(inks.of(1, at, 60.0, false, ms(400)), 0.0);
        assert_eq!(inks.fading(ms(400)).len(), 1);
        assert!(!inks.fades());
        // In a picture that others fade to it is there at once, and nothing is left on its way.
        inks.at_once = true;
        assert_eq!(inks.of(1, at, 200.0, false, ms(400)), 1.0);
        assert!(!inks.fades());
        assert_eq!(inks.of(1, at, 60.0, false, ms(400)), 0.0);
        inks.at_once = false;
        // Another theme decides again, at once.
        assert_eq!(inks.of(2, at, 200.0, true, ms(400)), 0.0);
    }

    /// The light of a place is the mean of what there is, whatever part of a cell it has.
    #[test]
    fn the_light_of_a_place() {
        let (w, h) = (320usize, 160usize);
        // Dark up to a cell, and light from there on.
        let px: Vec<u32> = (0..w * h).map(|i| if i % w < 160 { 0xff00_0000 } else { 0xffff_ffff }).collect();
        let r = super::super::Recipe { depth: 1.0, frost: 0.0, ..Default::default() };
        let b = Behind::of(&px, (w, h), (64, 32), 1.0, &r, None);
        let (dark, light) = (b.light_at([70, 40, 90, 60]), b.light_at([300, 40, 340, 60]));
        assert!(dark < 14.0 && light > 230.0, "{dark} {light}");
        let half = b.light_at([224 - 50, 50, 224 + 50, 90]);
        assert!((half - (dark + light) * 0.5).abs() < 2.0, "{half}");
        let fourth = b.light_at([224 - 60, 50, 224 + 20, 90]);
        assert!((fourth - (dark * 3.0 + light) / 4.0).abs() < 2.0, "{fourth}");
        // Past its ends it is as there.
        assert!((b.light_at([-50, -50, -10, -10]) - dark).abs() < 1.0 && (b.light_at([900, 900, 990, 990]) - light).abs() < 1.0);
    }

    /// A pane half over a white window and half over a dark one is of one ink, and reads all
    /// over: it goes some of the way where it would not, and out of it nothing changes.
    #[test]
    fn a_pane_is_of_one_ink() {
        let (w, h) = (640usize, 320usize);
        let half = |left: u32, right: u32| (0..w * h).map(|i| if i % w < w / 2 { left } else { right }).collect::<Vec<u32>>();
        let region = Region { path: vec![0], key: 7, rect: RectF::new(40.0, 40.0, 560.0, 240.0), r: 28.0, out: [40.0, 40.0, 600.0, 280.0], apart: false, hangs: None };
        for (light, px, asks) in [
            (false, half(0xffff_ffff, 0xff10_1010), true),
            (true, half(0xffff_ffff, 0xff10_1010), true),
            (false, half(0xff40_4040, 0xff10_1010), false),
            (true, half(0xffff_ffff, 0xffd0_d0d0), false),
        ] {
            let r = super::super::Recipe { light, ..Default::default() };
            let b = Arc::new(Behind::of(&px, (w, h), (0, 0), 1.25, &r, None));
            let on = super::super::On { behind: b.clone(), at: (0, 0), scale: 1.25, clear: false, ground: None };
            let mut inks = Inks::default();
            let now = Instant::now();
            let (k, ground) = inks.pane(&region, &on, light, false, now);
            assert!(k == 0.0 || k == 1.0, "{k}");
            assert_eq!(ground.is_some(), asks, "{light} {asks}");
            let Some(g) = ground else { continue };
            // The one it had, and not another one worked out.
            assert!(Arc::ptr_eq(&g.0, &inks.pane(&region, &on, light, false, now).1.unwrap().0));
            let mut out: Vec<[u8; 4]> = b.deep.iter().map(|p| p.to_le_bytes()).collect();
            g.lay(&b, &mut out, w, [0, 0, w as i32, h as i32], (0, 0));
            let bright = (k > 0.5) == light;
            for (i, (p, was)) in out.iter().zip(&b.deep).enumerate() {
                let (x, y) = (i % w, i / w);
                let p = u32::from_le_bytes(*p);
                if !(40..600).contains(&x) || !(40..280).contains(&y) || (x < 46 && y < 46) {
                    assert_eq!(p, *was, "{x} {y}");
                } else if (60..580).contains(&x) && (60..260).contains(&y) {
                    let reads = super::super::contrast(super::super::luminance(p), if bright { 1.0 } else { 0.004 });
                    assert!(reads >= 4.5, "{light} {x} {y}: {reads:.2} {p:08x}");
                }
            }
        }
    }

    /// What is behind goes to the other side while a window moves: its pictures keep the ink that
    /// is seen, and it sets off after that, from its start. One that nobody saw has it at once.
    #[test]
    fn a_pane_that_moves_fades_when_it_stops() {
        let (w, h) = (640usize, 320usize);
        let flat = |v: u32| Arc::new(Behind::of(&vec![v; w * h], (w, h), (0, 0), 1.0, &super::super::Recipe::default(), None));
        let (dark, bright) = (flat(0xff10_1010), flat(0xffff_ffff));
        let on = |b: &Arc<Behind>| super::super::On { behind: b.clone(), at: (0, 0), scale: 1.0, clear: false, ground: None };
        let pane = Region { path: vec![0], key: 7, rect: RectF::new(40.0, 40.0, 560.0, 240.0), r: 28.0, out: [40.0, 40.0, 600.0, 280.0], apart: false, hangs: None };
        let mut inks = Inks { panes: vec![pane.clone()], ..Inks::default() };
        let t = Instant::now();
        let ms = |n: u64| t + Duration::from_millis(n);
        assert_eq!(inks.pane(&pane, &on(&dark), false, false, t).0, 0.0);
        // Each of its pictures, whenever it is made.
        for n in [10, 90, 300] {
            assert_eq!(inks.pane(&pane, &on(&bright), false, true, ms(n)).0, 0.0, "{n}");
        }
        assert!(inks.fades());
        assert_eq!(inks.fading(ms(500)).len(), 1);
        let k = [500, 580, 660].map(|n| inks.pane(&pane, &on(&bright), false, false, ms(n)).0);
        assert!(k[0] < 0.01 && (0.4..0.6).contains(&k[1]) && k[2] == 1.0, "{k:?}");
        // The same with one that is painted as it is and moves after that.
        let _ = inks.fading(ms(700));
        assert!(inks.pane(&pane, &on(&dark), false, false, ms(700)).0 > 0.99);
        inks.put_off(ms(740));
        inks.put_off(ms(780));
        assert!(inks.pane(&pane, &on(&dark), false, false, ms(780)).0 > 0.99);
        // Nobody sees it: it is of what is behind now.
        assert!(inks.settle(&on(&dark), false) && !inks.settle(&on(&dark), false));
        assert!(!inks.fades());
        assert_eq!(inks.pane(&pane, &on(&dark), false, false, ms(790)).0, 0.0);
    }

    #[test]
    fn the_opposite_ink_reads_on_the_opposite_ground() {
        let y = |c: Color| crate::theme::luminance(c) as f32;
        for c in [0xf1f4fa, 0xe0e5ee, 0xc2c9d7, 0x8ab4ff, 0xff9d9d, 0x9fe0b0, 0xffd479] {
            let c = Color::hex(c);
            assert!(super::super::contrast(y(turned(c, 1.0)), 0.45) >= 4.0, "{c:?} {:?}", turned(c, 1.0));
            assert_eq!(turned(c, 0.0), c);
        }
        for c in [0x17191d, 0x333b4d, 0x414a60, 0x1f4fc0, 0xa32020] {
            let c = Color::hex(c);
            assert!(super::super::contrast(y(turned(c, 1.0)), 0.06) >= 4.5, "{c:?} {:?}", turned(c, 1.0));
        }
    }
}
