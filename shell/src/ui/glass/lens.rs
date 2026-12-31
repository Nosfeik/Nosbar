//! What marks the chosen one of a row, and the knob of a slider, as something that can be
//! taken: at rest it is a quiet capsule; held, or on its way to another place, it lifts into a
//! clear lens, bigger than what it was, that bends what is behind in its edge and shows what it
//! is over bigger. It gets longer with its speed and keeps its area.
//!
//! Where it is, is of nobody's view: `Body`, by the name of the element. It goes by springs in
//! closed form that go on from where they are and as fast as they went, so the frames in which it
//! is asked do not matter (240 a second or 60), and a change half way is no jump. It is painted
//! by whoever has the window just then: the tree (`paint`), or a transition between two of them
//! (`transition`), with the same `lay`.
//!
//! Pixels are premultiplied RGBA in a u32, R in the lowest byte.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::behind::Behind;
use super::pane::over;
use super::piece::{Block, Sheet};
use crate::ui::element::{Color, Element, Kind, Radius};
use crate::ui::layout::{child_at, child_count, LNode, RectF};
use crate::ui::transition::{self, Motion};
use crate::ui::tween::Spring;

// ---------------------------------------------------------------- what an element says of it

/// What it is at rest: a veil, with a hair of light on its outline or without one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    pub fill: Color,
    /// How much light its outline has below, 0..=1; above it has some less.
    pub hair: f32,
}

/// As many as `Way::Cells` may have.
pub const CELLS: usize = 8;

/// Where it can be, in logical px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    /// Over one of the first `n` of `of` parts of the same width, `gap` apart.
    Row { n: usize, of: usize, gap: f32, radius: f32 },
    /// Over one of the first `n` of these, that start there and are so wide.
    Cells { n: usize, at: [(f32, f32); CELLS], radius: f32 },
    /// Along a line: its middle goes from `from` of the start to `to` of the end; `size` big.
    Line { from: f32, to: f32, size: (f32, f32) },
}

/// The knob of the thin slider (`ui::slider`), at rest.
pub const KNOB: (f32, f32) = (24.0 * 1.55, 24.0);

/// The one of an element: what it says, or the one of the knob of a slider.
pub fn has<M>(el: &Element<M>, path: &[u32]) -> Option<Has> {
    use crate::ui::element::Direction;
    let by_place = || {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (path, el.key.as_deref()).hash(&mut h);
        h.finish()
    };
    let Kind::Slider { value, dir: Direction::Row, on_change: Some(_), grip: true, .. } = &el.kind else {
        return el.lens.map(|l| if l.key == 0 { Has { key: by_place(), ..l } } else { l });
    };
    if !crate::theme::is_glass() {
        return None;
    }
    let half = KNOB.0 / 2.0;
    let way = Way::Line { from: half, to: half, size: KNOB };
    Some(Has { key: by_place(), on: value.clamp(0.0, 1.0), way, face: Face { fill: Color::hex(0xffffff), hair: 0.0 } })
}

/// An overlay whose last child is what is seen through the lens (the row in the ink of the
/// chosen one), and the one before it what is seen beside it; the rest is under both. One that goes along a line has
/// two more: its face at rest and lifted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Has {
    pub key: u64,
    /// The part it is on, or how far along its line (0..=1).
    pub on: f32,
    pub way: Way,
    pub face: Face,
}
impl Has {
    /// `key`: its name, the same for as long as it is the same one (`"<window>/<what>"`);
    /// without one it is by its place in the tree.
    pub fn new(key: &str, on: f32, way: Way, face: Face) -> Self {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut h);
        Self { key: if key.is_empty() { 0 } else { h.finish() }, on, way, face }
    }
    pub(in crate::ui) fn told(&self, h: &mut impl Hasher) {
        (self.key, self.on.to_bits(), self.face.fill, self.face.hair.to_bits()).hash(h);
        match self.way {
            Way::Row { n, of, gap, radius } => (n, of, gap.to_bits(), radius.to_bits()).hash(h),
            Way::Cells { n, at, radius } => (n, at.map(|(x, w)| (x.to_bits(), w.to_bits())), radius.to_bits()).hash(h),
            Way::Line { from, to, size } => [from, to, size.0, size.1].map(f32::to_bits).hash(h),
        }
    }
    /// Its box at rest when it is at `x`, in `c` px, and from one place to the next.
    fn rest(&self, x: f32, c: RectF, s: f32) -> (RectF, f32, f32) {
        match self.way {
            Way::Row { of, gap, radius, .. } => {
                let step = (c.w + gap * s) / of.max(1) as f32;
                let r = RectF::new(c.x + x * step, c.y, step - gap * s, c.h);
                (r, super::piece::rounder(radius * s, r.w.min(r.h), s), step)
            }
            Way::Cells { n, at, radius } => {
                let last = n.clamp(1, CELLS) - 1;
                let (i, k) = (x.clamp(0.0, last as f32) as usize, x.clamp(0.0, last as f32).fract());
                let (a, b) = (at[i], at[(i + 1).min(last)]);
                // (A bit past the first or the last one it goes as if there were more.)
                let past = (x - x.clamp(0.0, last as f32)) * a.1;
                let (from, wide) = ((a.0 + (b.0 - a.0) * k + past) * s, (a.1 + (b.1 - a.1) * k) * s);
                let r = RectF::new(c.x + from, c.y, wide, c.h);
                let step = (at[last].0 + at[last].1 - at[0].0) * s / (last + 1) as f32;
                (r, super::piece::rounder(radius * s, r.w.min(r.h), s), step)
            }
            Way::Line { from, to, size } => {
                let run = (c.w - (from + to) * s).max(0.0);
                let (w, h) = (size.0 * s, size.1 * s);
                // (Whole, also at the ends of its line.)
                let at = (from * s + x * run - w / 2.0).clamp(0.0, (c.w - w).max(0.0));
                (RectF::new(c.x + at, c.y + (c.h - h) / 2.0, w, h), w.min(h) / 2.0, run)
            }
        }
    }
    fn row(&self) -> Option<usize> {
        match self.way {
            Way::Row { n, .. } | Way::Cells { n, .. } => Some(n),
            Way::Line { .. } => None,
        }
    }
    /// Which one is there, and how far into it, px of the window. Whatever is outside of all
    /// of them: before the first one, or past the last one.
    fn place(&self, x: f32, c: RectF, s: f32) -> f32 {
        if let Way::Cells { n, at, .. } = self.way {
            let x = (x - c.x) / s;
            let at = &at[..n.clamp(1, CELLS)];
            return at.iter().position(|(from, wide)| x < from + wide).map_or(n as f32, |i| i as f32 + ((x - at[i].0) / at[i].1).clamp(if i == 0 { -1.0 } else { 0.0 }, 0.999));
        }
        let (first, _, step) = self.rest(0.0, c, s);
        (x - first.x) / step
    }
}

// ---------------------------------------------------------------- how it goes

/// It goes to another place; the slower one it leaves behind says how long it gets.
const GOES: Spring = Spring { period: 0.34, damping: 0.86, after: 0 };
const TRAILS: Spring = Spring { period: 0.50, damping: 1.0, after: 0 };
/// Under the pointer.
const HELD: Spring = Spring { period: 0.13, damping: 1.0, after: 0 };
const DRAGS: Spring = Spring { period: 0.34, damping: 1.0, after: 0 };
/// It lifts, and it comes down.
const LIFTS: Spring = Spring { period: 0.24, damping: 0.84, after: 0 };
const LANDS: Spring = Spring { period: 0.40, damping: 0.80, after: 0 };
/// Lifted at least for this long, or a click would not be seen to lift it.
const LEAST: f32 = 0.14;
/// It comes down when this much of a place is left.
const CLOSE: f32 = 0.10;
/// The pointer goes this far, logical px, before it takes it along.
const SLIP: f32 = 4.0;

/// A number on a spring: asked at any time, told another place at any time.
#[derive(Clone, Copy, Debug)]
struct Go {
    from: f32,
    to: f32,
    speed: f32,
    since: Instant,
    how: Spring,
    lasts: f32,
}
impl Go {
    fn still(at: f32, now: Instant) -> Self {
        Self { from: at, to: at, speed: 0.0, since: now, how: GOES, lasts: 0.0 }
    }
    fn slow() -> f32 {
        (transition::scaled_ms(1000) as f32 / 1000.0).max(0.01)
    }
    fn gone(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.since).as_secs_f32() / Self::slow()
    }
    fn at(&self, now: Instant) -> (f32, f32) {
        let t = self.gone(now);
        if t >= self.lasts {
            return (self.to, 0.0);
        }
        let (left, speed) = self.how.left(self.to - self.from, -self.speed, t);
        (self.to - left, -speed)
    }
    fn done(&self, now: Instant) -> bool {
        self.gone(now) >= self.lasts
    }
    /// `near`: when that is left of it, it is there.
    fn go(&mut self, to: f32, how: Spring, near: f32, now: Instant) {
        if self.to != to {
            let (from, speed) = self.at(now);
            *self = Self { from, to, speed, since: now, how, lasts: how.rests(to - from, speed, near) };
        }
    }
    /// In how many seconds it is this near for the first time.
    fn near(&self, by: f32) -> f32 {
        const STEP: f32 = 0.004;
        let mut t = 0.0;
        while t < self.lasts && self.how.left(self.to - self.from, -self.speed, t).0.abs() > by {
            t += STEP;
        }
        t
    }
}

#[derive(Clone, Copy, Debug)]
struct Hold {
    /// Where the pointer took it, and the place it was over; it goes along with it.
    from: f32,
    place: f32,
    dragged: bool,
}

struct Body {
    x: Go,
    trail: Go,
    up: Go,
    /// When it comes down.
    lands: Option<Instant>,
    held: Option<Hold>,
    /// It goes with the pointer or with a value: what it says is where it is.
    line: bool,
    shown: [u32; 3],
}

/// Where it is and how, at a time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Now {
    pub x: f32,
    pub trail: f32,
    /// How much it is lifted: 0..=1, a bit past them as it settles.
    pub up: f32,
}
impl Now {
    pub fn bits(&self) -> [u32; 3] {
        [self.x, self.trail, self.up].map(f32::to_bits)
    }
}

thread_local! {
    static BODIES: RefCell<HashMap<u64, Body>> = RefCell::new(HashMap::new());
}

impl Body {
    fn new(at: f32, line: bool, now: Instant) -> Self {
        let still = Go::still(at, now);
        Self { x: still, trail: still, up: Go::still(0.0, now), lands: None, held: None, line, shown: Now { x: at, trail: at, up: 0.0 }.bits() }
    }
    fn now(&self, now: Instant) -> Now {
        // It comes down when it has to, whatever the frame in which that is seen.
        let mut up = self.up;
        if let Some(t) = self.lands.filter(|t| *t <= now) {
            up.go(0.0, LANDS, 0.004, t);
        }
        let (x, up) = (self.x.at(now).0, up.at(now).0);
        // Down, what it leaves behind does not show.
        Now { x, trail: if up == 0.0 { x } else { self.trail.at(now).0 }, up }
    }
    fn settle(&mut self, now: Instant) {
        if let Some(t) = self.lands.take_if(|t| *t <= now) {
            self.up.go(0.0, LANDS, 0.004, t);
        }
    }
    fn lift(&mut self, now: Instant) {
        self.settle(now);
        self.lands = None;
        self.up.go(1.0, LIFTS, 0.004, now);
    }
    /// It goes there by itself.
    fn go(&mut self, to: f32, now: Instant) {
        if self.x.to != to {
            self.x.go(to, GOES, 0.002, now);
            self.trail.go(to, TRAILS, 0.002, now);
            self.lift(now);
        } else if self.up.to == 0.0 || self.lands.is_some() {
            // It is there, or it is known when it will be: another view of the same says nothing.
            return;
        }
        let after = |from: Instant, s: f32| from + Duration::from_secs_f32(s * Go::slow());
        self.lands = Some(after(self.x.since, self.x.near(CLOSE)).max(after(self.up.since, LEAST)).max(now));
    }
    fn jump(&mut self, to: f32, now: Instant) {
        *self = Self::new(to, self.line, now);
    }
    fn still(&self, now: Instant) -> bool {
        self.held.is_none() && self.lands.is_none() && self.x.done(now) && self.up.done(now)
    }
}

/// The view was made again: where each of them goes now.
pub fn aim(l: &Has) {
    let now = transition::now();
    BODIES.with_borrow_mut(|b| {
        let line = l.row().is_none();
        let body = b.entry(l.key).or_insert_with(|| Body::new(l.on, line, now));
        if transition::motion() != Motion::Full {
            return if body.x.to != l.on || !body.still(now) { body.jump(l.on, now) };
        }
        if line {
            // The value is where it is: only what it leaves behind has to catch up.
            body.x = Go::still(l.on, now);
            return body.trail.go(l.on, DRAGS, 0.0005, now);
        }
        if body.held.is_none() {
            body.go(l.on, now);
        }
    });
}

#[cfg(test)]
thread_local! {
    /// All of them are lifted that much, for a test that looks at one that is held.
    pub static LIFTED: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
}
/// How that one is now.
pub fn now_of(l: &Has) -> Now {
    let still = Now { x: l.on, trail: l.on, up: 0.0 };
    #[cfg(test)]
    if LIFTED.get() > 0.0 {
        return Now { up: LIFTED.get(), ..still };
    }
    if transition::motion() != Motion::Full || crate::ui::tween::resting() {
        return still;
    }
    BODIES.with_borrow(|b| b.get(&l.key).map_or(still, |b| {
        let now = b.now(transition::now());
        if b.line { Now { x: l.on, ..now } } else { now }
    }))
}

/// The ones of a window, and the one that is held.
pub struct Lenses {
    /// Of the window.
    pub scale: f32,
    keys: Vec<u64>,
    held: Option<Held>,
}
impl Default for Lenses {
    fn default() -> Self {
        Self { scale: 1.0, keys: Vec::new(), held: None }
    }
}
struct Held {
    has: Has,
    /// Of the row of its parts.
    path: Vec<u32>,
    /// Its box, px, and the scale it has.
    room: RectF,
    scale: f32,
    /// Where the pointer went down.
    at: f32,
}
impl Lenses {
    pub fn look<M>(&mut self, tree: &Element<M>) {
        fn rec<M>(el: &Element<M>, keys: &mut Vec<u64>, path: &mut Vec<u32>) {
            if !el.visible {
                return;
            }
            if let Some(l) = has(el, path) {
                aim(&l);
                keys.push(l.key);
            }
            for i in 0..child_count(el) {
                if let Some(c) = child_at(el, i) {
                    path.push(i as u32);
                    rec(c, keys, path);
                    path.pop();
                }
            }
        }
        let was = std::mem::take(&mut self.keys);
        if crate::theme::is_glass() {
            rec(tree, &mut self.keys, &mut Vec::new());
        }
        // One that is gone starts over where it is asked for next.
        let gone: Vec<u64> = was.into_iter().filter(|k| !self.keys.contains(k)).collect();
        if !gone.is_empty() {
            BODIES.with_borrow_mut(|b| gone.iter().for_each(|k| drop(b.remove(k))));
        }
        if self.held.as_ref().is_some_and(|h| !self.keys.contains(&h.has.key)) {
            self.held = None;
        }
    }

    /// The button went down there, px of the layout. True: one of them was taken.
    pub fn press<M>(&mut self, tree: &Element<M>, node: &LNode, (x, y): (f32, f32), scale: f32) -> bool {
        fn find<M>(el: &Element<M>, n: &LNode, at: (f32, f32), takes: bool, path: &mut Vec<u32>, out: &mut Option<(Has, Vec<u32>, RectF)>) {
            if !el.visible || !n.visible || n.untouched || n.clip.is_some_and(|c| !c.contains(at.0, at.1)) {
                return;
            }
            // (A level that is only read is not taken.)
            let takes = takes || el.on_pointer.is_some() || el.on_drag.is_some() || matches!(el.kind, Kind::Slider { .. });
            if let Some(l) = has(el, path).filter(|l| n.rect.contains(at.0, at.1) && (takes || l.row().is_some())) {
                let cells = child_count(el).saturating_sub(2) as u32;
                *out = Some((l, path.iter().copied().chain([cells]).collect(), n.content));
            }
            for (i, c) in n.children.iter().enumerate() {
                if let Some(e) = child_at(el, i) {
                    path.push(i as u32);
                    find(e, c, at, takes, path, out);
                    path.pop();
                }
            }
        }
        if self.keys.is_empty() || transition::motion() != Motion::Full {
            return false;
        }
        let mut found = None;
        find(tree, node, (x, y), false, &mut Vec::new(), &mut found);
        let Some((has, path, room)) = found else { return false };
        let now = transition::now();
        let place = has.place(x, room, scale);
        if has.row().is_some_and(|n| place < 0.0 || place >= n as f32) {
            return false;
        }
        BODIES.with_borrow_mut(|b| {
            let Some(body) = b.get_mut(&has.key) else { return };
            body.lift(now);
            let place = place.floor();
            body.held = Some(Hold { from: place, place, dragged: false });
            if !body.line {
                body.x.go(place, GOES, 0.002, now);
                body.trail.go(place, TRAILS, 0.002, now);
            }
        });
        self.held = Some(Held { has, path, room, scale, at: x });
        true
    }
    pub fn holds(&self) -> bool {
        self.held.is_some()
    }
    /// The pointer is there now.
    pub fn goes(&mut self, x: f32) -> bool {
        let Some(h) = &self.held else { return false };
        let Some(n) = h.has.row() else { return false };
        let step = h.has.rest(0.0, h.room, h.scale).2;
        let by = x - h.at;
        let now = transition::now();
        BODIES.with_borrow_mut(|b| {
            let Some((body, hold)) = b.get_mut(&h.has.key).and_then(|b| b.held.map(|h| (b, h))) else { return false };
            if !hold.dragged && by.abs() < SLIP * h.scale {
                return false;
            }
            // Past the ends it goes on a bit, as if something held it.
            let to = hold.from + by / step;
            let last = n as f32 - 1.0;
            let to = if to < 0.0 { to * 0.12 } else if to > last { last + (to - last) * 0.12 } else { to };
            body.held = Some(Hold { place: to.round().clamp(0.0, last), dragged: true, ..hold });
            body.x.go(to, HELD, 0.002, now);
            body.trail.go(to, DRAGS, 0.002, now);
            true
        })
    }
    /// The button came up. The child of the row that it was left over, if it is not the one it
    /// was taken from: the path of it in the tree.
    pub fn let_go(&mut self) -> Option<Vec<u32>> {
        let h = self.held.take()?;
        let now = transition::now();
        BODIES.with_borrow_mut(|b| {
            let body = b.get_mut(&h.has.key)?;
            let hold = body.held.take()?;
            if body.line {
                body.lands = Some((body.up.since + Duration::from_secs_f32(LEAST * Go::slow())).max(now));
                return None;
            }
            body.go(hold.place, now);
            (hold.dragged && hold.place != hold.from).then(|| h.path.iter().copied().chain([hold.place as u32]).collect())
        })
    }
    /// Its window goes to other colors: what comes is a picture that fades in over the one
    /// that shows, and in it each of them is already where it goes. One on its way in it
    /// was a second one beside the one that fades out, with its words twice.
    pub fn rest(&self) {
        let now = transition::now();
        BODIES.with_borrow_mut(|b| {
            for k in &self.keys {
                let Some(b) = b.get_mut(k).filter(|b| !b.line && !b.held.is_some_and(|h| h.dragged)) else { continue };
                let held = b.held;
                b.jump(b.x.to, now);
                b.held = held;
            }
        });
    }
    /// The frame that comes is another one than the last.
    pub fn step(&self) -> bool {
        let now = transition::now();
        BODIES.with_borrow_mut(|b| {
            let mut moved = false;
            for k in &self.keys {
                if let Some(b) = b.get_mut(k) {
                    b.settle(now);
                    let is = b.now(now).bits();
                    moved |= std::mem::replace(&mut b.shown, is) != is;
                }
            }
            moved
        })
    }
    pub fn moving(&self) -> bool {
        if self.keys.is_empty() {
            return false;
        }
        let now = transition::now();
        BODIES.with_borrow(|b| self.keys.iter().filter_map(|k| b.get(k)).any(|b| {
            // Held and still, nothing changes until the pointer goes.
            let rests = b.lands.is_none() && b.x.done(now) && b.up.done(now) && (b.trail.done(now) || b.up.to == 0.0);
            !rests || b.shown != b.now(now).bits()
        }))
    }
}

// ---------------------------------------------------------------- its shape

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub at: RectF,
    pub radius: f32,
    /// How much of the lens there is, and not of the capsule: 0..=1.
    pub up: f32,
    pub face: Face,
    /// How much bigger is what it is over.
    zoom: f32,
    scale: f32,
    /// Its face covers what it is over (a knob), and is gone when it is lifted.
    knob: bool,
    /// How much of the way its face is to the other side, as the ink on it (`ink::Inks`).
    turn: f32,
    /// The line all around it, in the dark and in light (`piece::edge`, `told`).
    line: (f32, f32),
    /// What it is filled with on a dark pane that is over something white (`piece::BETWEEN`): there
    /// its own veil has no room to be seen.
    dark: Option<Color>,
}

/// How far its shade goes, logical px.
const SHADE: f32 = 14.0;
/// And the one of a white knob at rest.
const UNDER: f32 = 7.0;
/// The most it gets longer.
const LONGER: f32 = 0.24;

impl Shape {
    /// `c`: the content of the element, px.
    pub fn of(l: &Has, c: RectF, scale: f32) -> Option<Self> {
        super::costs();
        if l.on < 0.0 && l.row().is_some() {
            return None;
        }
        let now = now_of(l);
        let (r, radius, step) = l.rest(now.x, c, scale);
        let up = now.up.max(-0.06);
        let row = l.row().is_some();
        // As the reference grows: half as tall again, and less in its width.
        let (wide, tall) = if row { ((r.w * 0.15).max(r.h * 0.30).min(26.0 * scale), r.h * 0.40) } else { ((r.w * 0.60).min(22.0 * scale), (r.h * 0.50).min(14.0 * scale)) };
        let far = (now.x - now.trail) * step;
        // (Smooth where it turns back.)
        let soft = 2.0 * scale;
        let far = (far * far + soft * soft).sqrt() - soft;
        let long = 1.0 + LONGER * (1.0 - (-far / (0.42 * r.w.max(1.0))).exp()) * up.clamp(0.0, 1.0);
        let (w, h) = ((r.w + wide * up) * long, (r.h + tall * up) / long);
        let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let most = w.min(h) / 2.0;
        let k = up.clamp(0.0, 1.0);
        let radius = (radius + (most - radius) * k).min(most);
        let zoom = if row { 1.0 + 0.18 * k } else { 1.0 };
        Some(Self { at: RectF::new(cx - w / 2.0, cy - h / 2.0, w, h), radius, up: k, face: l.face, zoom, scale, knob: !row, turn: 0.0, line: if row { (super::piece::edge(false), super::piece::edge(true)) } else { (0.0, 0.0) }, dark: None })
    }
    /// The same, that much of the way to the other side.
    pub fn turned(self, turn: f32) -> Self {
        Self { turn, ..self }
    }
    /// The same, whose capsule is told by its line from what is beside it (`piece::told`): the pane
    /// is as light as `seen` where that is worst.
    pub fn told(self, seen: Option<u8>) -> Self {
        if self.knob {
            return self;
        }
        let light = crate::theme::is_light();
        let line = |of: bool, had: f32| {
            let fill = super::piece::sided(self.face.fill, self.face.hair > 0.0, of);
            let seen = seen.map_or(if of { 240 } else { 40 }, |v| super::piece::step(v, of));
            // (Of the side it is not on there is some only on its way there.)
            if of == light || self.turn > 0.0 { super::piece::told(fill, seen, of).max(had) } else { had }
        };
        // (By the worst of its pane, that is all that is known here: it is told from both.)
        let white = self.face.hair > 0.0 && seen.is_some_and(|v| super::piece::Place::of([v; 2]) != super::piece::Place::Dark);
        let dark = (white && (!light || self.turn > 0.0)).then_some(super::piece::BETWEEN);
        Self { line: (line(false, self.line.0), line(true, self.line.1)), dark, ..self }
    }
    /// How much of what it is at rest is gone, 0..=1.
    pub fn clear(&self) -> f32 {
        let t = (self.up * 1.25).min(1.0);
        t * t * (3.0 - 2.0 * t)
    }
    /// Everywhere it paints, whole px.
    pub fn band(&self) -> RectF {
        let out = if self.up > 0.0 { ((SHADE + 4.0) * self.scale).ceil() } else if self.knob { (UNDER * 1.3 * self.scale).ceil() } else { 1.0 };
        let (x, y) = ((self.at.x - out).floor(), (self.at.y - out).floor());
        RectF::new(x, y, (self.at.right() + out).ceil() - x, (self.at.bottom() + out).ceil() - y)
    }
    /// Its box, whole px: what it is over has to be there.
    pub fn over(&self) -> RectF {
        let (x, y) = (self.at.x.floor() - 1.0, self.at.y.floor() - 1.0);
        RectF::new(x, y, self.at.right().ceil() + 1.0 - x, self.at.bottom().ceil() + 1.0 - y)
    }
    fn block(&self) -> Block {
        Block::of(self.at, Radius::all(self.radius))
    }
}

// ---------------------------------------------------------------- its pixels

/// A picture and where its first pixel is.
#[derive(Clone, Copy)]
pub struct Pic<'a> {
    pub px: &'a [u32],
    pub w: usize,
    pub h: usize,
    pub at: (i32, i32),
}
impl Pic<'_> {
    pub fn of(pm: &tiny_skia::Pixmap, at: (i32, i32)) -> Option<Pic<'_>> {
        // SAFETY: the same bytes, four each; it is checked that they are aligned.
        let (head, px, tail) = unsafe { pm.data().align_to::<u32>() };
        (head.is_empty() && tail.is_empty()).then(|| Pic { px, w: pm.width() as usize, h: pm.height() as usize, at })
    }
    #[inline(always)]
    fn take(&self, x: f32, y: f32) -> u32 {
        sample(self.px, self.w, self.h, x - self.at.0 as f32, y - self.at.1 as f32)
    }
}
#[inline(always)]
fn sample(px: &[u32], w: usize, h: usize, x: f32, y: f32) -> u32 {
    let (fx, fy) = ((x * 16.0) as i32 - 8, (y * 16.0) as i32 - 8);
    let (fx, fy) = (fx.clamp(0, (w as i32 - 1) * 16), fy.clamp(0, (h as i32 - 1) * 16));
    let (ix, iy) = ((fx >> 4) as usize, (fy >> 4) as usize);
    let (u, v) = ((fx & 15) as u32 * 16, (fy & 15) as u32 * 16);
    let i = iy * w + ix;
    if u | v == 0 {
        return px[i];
    }
    let (right, down) = (usize::from(ix + 1 < w), if iy + 1 < h { w } else { 0 });
    mix(mix(px[i], px[i + right], u), mix(px[i + down], px[i + down + right], u), v)
}
#[inline(always)]
fn mix(a: u32, b: u32, k: u32) -> u32 {
    let i = 256 - k;
    let rb = ((a & 0x00ff_00ff) * i + (b & 0x00ff_00ff) * k) >> 8 & 0x00ff_00ff;
    let ga = ((a >> 8 & 0x00ff_00ff) * i + (b >> 8 & 0x00ff_00ff) * k) & 0xff00_ff00;
    rb | ga
}
/// So much of `c`, of 256.
#[inline(always)]
fn part(c: u32, k: u32) -> u32 {
    let rb = ((c & 0x00ff_00ff) * k) >> 8 & 0x00ff_00ff;
    let ga = ((c >> 8 & 0x00ff_00ff) * k) & 0xff00_ff00;
    rb | ga
}
#[inline(always)]
fn veil(v: u32, a: f32) -> u32 {
    let a = (a.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    v * a / 255 * 0x0001_0101 | a << 24
}

/// What a lens shows is what is behind in focus, with the tone of the pane it is on (over a white
/// window it would be a white blot in the dark), and a bit lighter than what is beside it.
#[derive(Clone, Copy)]
pub struct Glass {
    through: super::Through,
    milk: u32,
}
impl Glass {
    pub fn of(b: &Behind) -> Self {
        Self { through: b.through, milk: veil(255, if b.light { 0.14 } else { 0.07 }) }
    }
    #[inline(always)]
    pub fn px(&self, p: u32) -> u32 {
        over(self.through.px(p), self.milk)
    }
}

/// `cells` over `out`, but where the lens is.
pub fn beside(out: &mut Sheet, cells: &Pic, sh: Option<&Shape>) {
    let c = out.clip;
    let (x0, y0) = (c[0].max(cells.at.0), c[1].max(cells.at.1));
    let (x1, y1) = (c[2].min(cells.at.0 + cells.w as i32), c[3].min(cells.at.1 + cells.h as i32));
    if x0 >= x1 {
        return;
    }
    let (b, o) = (sh.map(Shape::block), sh.map(Shape::over));
    for y in y0..y1 {
        let i = (y - out.at.1) as usize * out.stride + (x0 - out.at.0) as usize;
        let j = (y - cells.at.1) as usize * cells.w + (x0 - cells.at.0) as usize;
        let n = (x1 - x0) as usize;
        let near = o.filter(|o| y as f32 >= o.y && (y as f32) < o.bottom());
        for (x, (p, q)) in (x0..).zip(out.px[i..i + n].iter_mut().zip(&cells.px[j..j + n])).filter(|(_, (_, q))| **q != 0) {
            let q = match (near, &b) {
                (Some(o), Some(b)) if x as f32 >= o.x && (x as f32) < o.right() => {
                    let d = b.field(x as f32 + 0.5, y as f32 + 0.5).0;
                    part(*q, ((0.5 + d).clamp(0.0, 1.0) * 256.0) as u32)
                }
                _ => *q,
            };
            *p = over(*p, q);
        }
    }
}

/// How the picture parts in the edge: red goes in further than blue but at the bottom, where
/// it is the other way round.
const PARTS: f32 = 0.19;

/// The lens over what is on `out`, with `lit` in it. `seen`: what is behind the window, and
/// where on it the px of `out` are.
///
/// By several hands, some rows each: held or on its way it is another one in every frame.
pub fn lay(out: &mut Sheet, lit: &Pic, seen: Option<(&Behind, (i32, i32))>, sh: &Shape, light: bool) {
    const ROWS: i32 = 20;
    let ([x0, top, x1, end], band) = (out.clip, sh.band());
    let (y0, y1) = (top.max(band.y as i32), end.min(band.bottom() as i32));
    let parts = ((y1 - y0) / ROWS).clamp(1, 4);
    if parts < 2 || sh.up <= 0.0 {
        return lay_part(out, lit, seen, sh, light);
    }
    let (stride, at) = (out.stride, out.at);
    let mut rest = out.px.get_mut((y0 - at.1) as usize * stride..).unwrap_or_default();
    let rows: Vec<_> = (0..parts)
        .map(|i| {
            let (a, b) = (y0 + (y1 - y0) * i / parts, y0 + (y1 - y0) * (i + 1) / parts);
            let many = ((b - a) as usize * stride).min(rest.len());
            let (own, after) = std::mem::take(&mut rest).split_at_mut(many);
            rest = after;
            std::sync::Mutex::new(Sheet { px: own, stride, at: (at.0, a), clip: [x0, a, x1, b] })
        })
        .collect();
    super::hands::all(rows.len(), |i| {
        if let Ok(mut out) = rows[i].lock() {
            lay_part(&mut out, lit, seen, sh, light);
        }
    });
}
fn lay_part(out: &mut Sheet, lit: &Pic, seen: Option<(&Behind, (i32, i32))>, sh: &Shape, light: bool) {
    #[cfg(target_arch = "x86_64")]
    {
        #[target_feature(enable = "avx2")]
        fn wide(out: &mut Sheet, lit: &Pic, seen: Option<(&Behind, (i32, i32))>, sh: &Shape, light: bool) {
            lay_with(out, lit, seen, sh, light);
        }
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: it has it.
            return unsafe { wide(out, lit, seen, sh, light) };
        }
    }
    lay_with(out, lit, seen, sh, light);
}

/// Where there is something in a picture: from, and up to.
fn written(p: &Pic) -> [f32; 4] {
    let (mut x0, mut y0, mut x1, mut y1) = (p.w, p.h, 0, 0);
    for (y, row) in p.px.chunks_exact(p.w).enumerate() {
        if let Some(a) = row.iter().position(|v| *v != 0) {
            let z = row.iter().rposition(|v| *v != 0).unwrap_or(a);
            (x0, x1, y0, y1) = (x0.min(a), x1.max(z + 1), y0.min(y), y + 1);
        }
    }
    let (x, y) = (p.at.0 as f32, p.at.1 as f32);
    [x + x0 as f32 - 1.0, y + y0 as f32 - 1.0, x + x1 as f32 + 1.0, y + y1 as f32 + 1.0]
}

#[inline(always)]
fn lay_with(out: &mut Sheet, lit: &Pic, seen: Option<(&Behind, (i32, i32))>, sh: &Shape, light: bool) {
    let (s, b, up) = (sh.scale, sh.block(), sh.up);
    let (c, band) = (out.clip, sh.band());
    let (x0, y0) = (c[0].max(band.x as i32), c[1].max(band.y as i32));
    let (x1, y1) = (c[2].min(band.right() as i32), c[3].min(band.bottom() as i32));
    if x0 >= x1 || y0 >= y1 || lit.w == 0 {
        return;
    }
    let seen = seen.filter(|(b, _)| b.veil.is_none() && b.w > 1 && b.h > 1);
    let (cx, cy) = ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
    // It is clear before it is all the way up.
    let clear = if seen.is_some() { (sh.clear() * 256.0) as u32 } else { 0 };
    let gone = (sh.clear() * 256.0) as u32;
    let small = (b.x1 - b.x0).min(b.y1 - b.y0);
    let wide = (small * 0.27).min(20.0 * s).max(1.0);
    let deep = wide * 0.95 * up;
    let zoom = 1.0 / sh.zoom;
    let fill = {
        let q = |f: Color| {
            let q = |v: u8| u32::from(v) * u32::from(f.a) / 255;
            q(f.r) | q(f.g) << 8 | q(f.b) << 16 | u32::from(f.a) << 24
        };
        let f = sh.face.fill;
        let of = |own: Color, side: bool| sh.dark.filter(|_| !side).unwrap_or(own);
        if sh.turn > 0.0 && !sh.knob { mix(q(of(f, light)), q(of(super::piece::sided(f, sh.face.hair > 0.0, !light), !light)), (sh.turn.min(1.0) * 256.0) as u32) } else { q(of(f, light)) }
    };
    // Of the ink of the side it is on.
    let edged = {
        let other = light != (sh.turn > 0.5);
        let (ink, much) = if other { (0x0010_0d0c, sh.line.1) } else { (0x00ff_ffff, sh.line.0) };
        move |line: f32| {
            let a = (much * line * (1.0 - up).max(0.0) * 255.0) as u32;
            part(ink | 0xff00_0000, a * 256 / 255)
        }
    };
    let marks = written(lit);
    // What it is over gets bigger from its middle.
    let mark = |x: f32, y: f32| {
        let (x, y) = (cx + (x - cx) * zoom, cy + (y - cy) * zoom);
        if x < marks[0] || x > marks[2] || y < marks[1] || y > marks[3] { 0 } else { lit.take(x, y) }
    };
    let reach = SHADE * s;
    let under = UNDER * s;
    let glass = seen.map(|(b, _)| Glass::of(b));
    // How dark it leaves what is `d` px from it, where the way out looks `ny` down.
    let shade = |d: f32, ny: f32| {
        let low = if sh.knob { (1.0 - (d - 2.0 * s * ny).max(0.0) / under).max(0.0) } else { 0.0 };
        let far = (1.0 - (d - 3.0 * s * ny).max(0.0) / reach).max(0.0);
        0.20 * low * low * (1.0 - gone as f32 / 256.0) + up * far * far * far * if light { 0.13 } else { 0.26 }
    };
    let (edge, below, above) = if light { (0.16, 0.74, 0.64) } else { (0.12, 0.32, 0.24) };
    for y in y0..y1 {
        let i = (y - out.at.1) as usize * out.stride + (x0 - out.at.0) as usize;
        let row = &mut out.px[i..i + (x1 - x0) as usize];
        let fy = y as f32 + 0.5;
        // From where to where nothing bends: as far from its outline as its edge is wide.
        let (from, to) = {
            let far = wide.max(1.5) + 0.5;
            let (dy, tall, r) = ((fy - cy).abs(), (b.y1 - b.y0) * 0.5, b.r[0]);
            let (own, less) = ((r - far).max(0.0), (dy - (tall - r)).max(0.0));
            if dy >= tall - far || less > own {
                (x1, x1)
            } else {
                let side = (b.x1 - b.x0) * 0.5 - r.max(far) + if less > 0.0 { (own * own - less * less).sqrt() } else { own };
                let (a, z) = (((cx - side).ceil() as i32).clamp(x0, x1), ((cx + side).floor() as i32).clamp(x0, x1));
                if a < z { (a, z) } else { (x1, x1) }
            }
        };
        if from < to {
            let row = &mut row[(from - x0) as usize..(to - x0) as usize];
            flat(row, seen.map(|(b, at)| (&b.clear[..], b.w, b.h, from + at.0 - b.at.0, y + at.1 - b.at.1)), clear, glass, (!sh.knob).then_some(fill));
            if fy > cy + (marks[1] - cy) / zoom - 1.0 && fy < cy + (marks[3] - cy) / zoom + 1.0 {
                for (x, p) in (from..).zip(row.iter_mut()) {
                    let m = mark(x as f32 + 0.5, fy);
                    if m != 0 {
                        *p = over(*p, m);
                    }
                }
            }
            if sh.knob && gone < 256 {
                let white = part(fill, 256 - gone);
                row.iter_mut().for_each(|p| *p = over(*p, white));
            }
        }
        // Past its hair there is only its shade, which changes little from one px to the next.
        let (left, right) = {
            let (over, round) = ((fy - cy).abs() - (b.y1 - b.y0) * 0.5 + b.r[0], b.r[0] + 2.5);
            let half = (b.x1 - b.x0) * 0.5 - b.r[0] + if over > 0.0 { (round * round - over * over).max(0.0).sqrt() } else { round };
            if over >= round { (x1, x1) } else { (((cx - half).floor() as i32).clamp(x0, x1), ((cx + half).ceil() as i32).clamp(x0, x1)) }
        };
        for (a, z) in [(x0, left), (right, x1)] {
            const STEP: i32 = 4;
            let at = |x: i32| {
                let (d, _, ny) = b.field(x as f32 + 0.5, fy);
                (shade(d, ny).min(1.0) * 255.0 * 64.0) as i32
            };
            // (By the px of the window and not by the ones that are painted now, or a part of it
            // painted again would not be the same.)
            let mut from = a.div_euclid(STEP) * STEP;
            let mut one = at(from);
            while from < z {
                let next = at(from + STEP);
                if one | next != 0 {
                    for x in from.max(a)..(from + STEP).min(z) {
                        let p = &mut row[(x - x0) as usize];
                        *p = over(*p, ((one + (next - one) * (x - from) / STEP + 32) >> 6 << 24) as u32);
                    }
                }
                (from, one) = (from + STEP, next);
            }
        }
        let own = |x: i32, p: &mut u32| {
            let fx = x as f32 + 0.5;
            let (d, nx, ny) = b.field(fx, fy);
            let cover = (0.5 - d).clamp(0.0, 1.0);
            if cover < 1.0 {
                // At its sides a dark hair tells it from what is there.
                let hair = (1.0 - (d - 0.6).abs()).max(0.0) * (1.0 - ny.abs()) * up * if light { 0.26 } else { 0.30 };
                *p = over(*p, veil(0, shade(d, ny) + hair));
                if cover <= 0.0 {
                    return;
                }
            }
            let base = *p;
            // The capsule it is at rest.
            let mut c = if sh.knob || clear == 256 { base } else { over(base, fill) };
            let line = (1.5 + d.min(0.0)).clamp(0.0, 1.0);
            let up_down = ny * ny;
            if sh.face.hair > 0.0 && line > 0.0 && up < 1.0 {
                let a = sh.face.hair * line * (0.2 + 0.8 * up_down * if ny > 0.0 { 1.0 } else { 0.6 }) * (1.0 - up);
                c = over(c, veil(255, a));
            }
            if sh.line != (0.0, 0.0) && line > 0.0 && up < 1.0 {
                c = over(c, edged(line));
            }
            let t = (1.0 + d.min(0.0) / wide).max(0.0);
            let far = deep * t * t;
            let (sx, sy) = (fx - nx * far, fy - ny * far);
            if let Some((b, at)) = seen.filter(|_| clear > 0) {
                let (ox, oy) = ((at.0 - b.at.0) as f32, (at.1 - b.at.1) as f32);
                let take = |x: f32, y: f32| sample(&b.clear, b.w, b.h, x + ox, y + oy);
                // (Less than half a px apart they are the same.)
                let q = if far > 2.5 {
                    let by = far * PARTS * if ny > 0.0 { 1.0 - 1.45 * up_down } else { 1.0 };
                    take(sx - nx * by, sy - ny * by) & 0xff | take(sx, sy) & 0xff00 | take(sx + nx * by, sy + ny * by) & 0xff_0000
                } else {
                    take(sx, sy)
                };
                let q = Glass::of(b).px(q);
                c = if clear == 256 { q } else { mix(c, q, clear) };
            }
            let m = mark(sx, sy);
            if m != 0 {
                c = over(c, m);
            }
            if sh.knob && gone < 256 {
                c = over(c, part(fill, 256 - gone));
            }
            if up > 0.0 && line > 0.0 {
                c = over(c, veil(255, (edge + if ny > 0.0 { below } else { above } * up_down) * line * up));
            }
            *p = if cover >= 1.0 { c } else { mix(base, c, (cover * 256.0) as u32) };
        };
        // Over and under its flat part its edge runs straight: two rows of the picture for each
        // color, the same ones all along.
        let (mut from, mut to) = (from, to);
        if from >= to {
            let half = (b.x1 - b.x0) * 0.5 - b.r[0];
            let d = (fy - cy).abs() - (b.y1 - b.y0) * 0.5;
            let (a, z) = (((cx - half).ceil() as i32).clamp(x0, x1), ((cx + half).floor() as i32).clamp(x0, x1));
            if let Some((bh, at)) = seen.filter(|_| a + 8 < z && d <= -0.5 && clear > 0) {
                let ny = 1f32.copysign(fy - cy);
                let t = (1.0 + d / wide).max(0.0);
                let far = deep * t * t;
                let by = if far > 2.5 { far * PARTS * if ny > 0.0 { 1.0 - 1.45 } else { 1.0 } } else { 0.0 };
                let x = a + at.0 - bh.at.0;
                let n = (z - a) as usize;
                if x >= 0 && x as usize + n <= bh.w {
                    let line = |v: f32| {
                        let y = ((fy - ny * v) * 16.0) as i32 - 8 + (at.1 - bh.at.1) * 16;
                        let y = y.clamp(0, (bh.h as i32 - 1) * 16);
                        let row = |j: i32| &bh.clear[(j as usize).min(bh.h - 1) * bh.w + x as usize..][..n];
                        (row(y >> 4), row((y >> 4) + 1), (y & 15) as u32 * 16)
                    };
                    let (red, green, blue) = (line(far + by), line(far), line(far - by));
                    let line = (1.5 + d.min(0.0)).clamp(0.0, 1.0);
                    let hair = if sh.face.hair > 0.0 && up < 1.0 { veil(255, sh.face.hair * line * if ny > 0.0 { 1.0 } else { 0.68 } * (1.0 - up)) } else { 0 };
                    let around = if sh.line != (0.0, 0.0) && up < 1.0 { edged(line) } else { 0 };
                    let bright = if up > 0.0 { veil(255, (edge + if ny > 0.0 { below } else { above }) * line * up) } else { 0 };
                    let glass = Glass::of(bh);
                    let row = &mut row[(a - x0) as usize..(z - x0) as usize];
                    for (i, p) in row.iter_mut().enumerate() {
                        let one = |(a, b, k): (&[u32], &[u32], u32)| mix(a[i], b[i], k);
                        let q = glass.px(if by == 0.0 { one(green) } else { one(red) & 0xff | one(green) & 0xff00 | one(blue) & 0xff_0000 });
                        let c = if clear == 256 || sh.knob { *p } else { over(over(over(*p, fill), hair), around) };
                        *p = if clear == 256 { q } else { mix(c, q, clear) };
                    }
                    let sy = fy - ny * far;
                    if cy + (sy - cy) * zoom >= marks[1] && cy + (sy - cy) * zoom <= marks[3] {
                        for (x, p) in (a..).zip(row.iter_mut()) {
                            let m = mark(x as f32 + 0.5, sy);
                            if m != 0 {
                                *p = over(*p, m);
                            }
                        }
                    }
                    let white = if sh.knob && gone < 256 { part(fill, 256 - gone) } else { 0 };
                    if white | bright != 0 {
                        row.iter_mut().for_each(|p| *p = over(over(*p, white), bright));
                    }
                    (from, to) = (a, z);
                }
            }
        }
        let (a, z) = if from < to { (from, to) } else { (right, right) };
        for (from, to) in [(left, a), (z, right)] {
            if from < to {
                (from..to).zip(&mut row[(from - x0) as usize..]).for_each(|(x, p)| own(x, p));
            }
        }
    }
}

/// A part of a row where nothing bends. `seen`: what is behind, how big, and where in it the
/// first px is.
#[inline(always)]
fn flat(row: &mut [u32], seen: Option<(&[u32], usize, usize, i32, i32)>, clear: u32, glass: Option<Glass>, fill: Option<u32>) {
    if let Some(fill) = fill.filter(|_| clear < 256) {
        row.iter_mut().for_each(|p| *p = over(*p, fill));
    }
    let Some(((px, w, h, x, y), glass)) = seen.filter(|_| clear > 0).zip(glass) else { return };
    let line = &px[y.clamp(0, h as i32 - 1) as usize * w..][..w];
    let n = row.len();
    if x >= 0 && x as usize + n <= w {
        let line = &line[x as usize..][..n];
        if clear == 256 {
            row.iter_mut().zip(line).for_each(|(p, q)| *p = glass.px(*q));
        } else {
            row.iter_mut().zip(line).for_each(|(p, q)| *p = mix(*p, glass.px(*q), clear));
        }
        return;
    }
    for (x, p) in (x..).zip(row) {
        *p = mix(*p, glass.px(line[x.clamp(0, w as i32 - 1) as usize]), clear);
    }
}

/// The px of a `Pixmap` as a sheet to `lay` on: `at` is where its first one is.
pub fn on(pm: &mut tiny_skia::PixmapMut, at: (i32, i32), clip: [i32; 4], f: impl FnOnce(&mut Sheet)) {
    let (w, h) = (pm.width() as i32, pm.height() as i32);
    let clip = [clip[0].max(at.0), clip[1].max(at.1), clip[2].min(at.0 + w), clip[3].min(at.1 + h)];
    super::piece::on_bytes(pm.data_mut(), w as usize, at, clip, f);
}

/// The same element again, only to be seen: it says nothing and takes nothing.
pub fn twin<M>(el: &Element<M>) -> Element<M> {
    let of = |e: &Option<Box<Element<M>>>| e.as_ref().map(|e| Box::new(twin(e)));
    let kind = match &el.kind {
        Kind::Box { dir, spacing, homogeneous, children } => Kind::Box { dir: *dir, spacing: *spacing, homogeneous: *homogeneous, children: children.iter().map(twin).collect() },
        Kind::CenterBox { dir, start, center, end, halfway } => Kind::CenterBox { dir: *dir, start: of(start), center: of(center), end: of(end), halfway: *halfway },
        Kind::Overlay { children } => Kind::Overlay { children: children.iter().map(twin).collect() },
        Kind::Text { text, ellipsize, wrap, angle, limit_chars } => Kind::Text { text: text.clone(), ellipsize: *ellipsize, wrap: *wrap, angle: *angle, limit_chars: *limit_chars },
        Kind::Image { path, cover } => Kind::Image { path: path.clone(), cover: *cover },
        Kind::Icon { name, size } => Kind::Icon { name: name.clone(), size: *size },
        Kind::Canvas { gen, draw } => Kind::Canvas { gen: *gen, draw: Arc::clone(draw) },
        _ => Kind::Spacer,
    };
    let mut out = Element::new(kind).style(el.style.clone());
    (out.halign, out.valign, out.expand, out.visible, out.clips) = (el.halign, el.valign, el.expand, el.visible, el.clips);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::transition::set_now;

    const FACE: Face = Face { fill: Color::rgba(255, 255, 255, 30), hair: 0.3 };
    fn row(on: usize) -> Has {
        Has::new("t/row", on as f32, Way::Row { n: 4, of: 4, gap: 4.0, radius: 12.0 }, FACE)
    }
    const ROOM: RectF = RectF { x: 20.0, y: 20.0, w: 400.0, h: 48.0 };
    fn at(t0: Instant, ms: f32) {
        set_now(Some(t0 + Duration::from_secs_f32(ms / 1000.0)));
    }
    fn clean(l: &Has) {
        BODIES.with_borrow_mut(|b| b.remove(&l.key));
    }

    /// The same places at the same times, whatever the frames it was asked for in between.
    #[test]
    fn it_goes_the_same_at_any_rate() {
        let way = |every: f32| {
            let t0 = Instant::now();
            at(t0, 0.0);
            clean(&row(0));
            let mut lenses = Lenses { keys: vec![row(0).key], ..Lenses::default() };
            aim(&row(0));
            aim(&row(2));
            let mut out = Vec::new();
            let mut t = 0.0;
            while t <= 800.0 {
                at(t0, t);
                // Viewed again for something else, it goes on as it did.
                aim(&row(2));
                lenses.step();
                if (t / 50.0).fract() == 0.0 {
                    out.push(Shape::of(&row(2), ROOM, 1.0).unwrap());
                }
                t += every;
            }
            assert!(!lenses.moving(), "it settles");
            lenses.held = None;
            out
        };
        let (fast, slow) = (way(3.125), way(12.5));
        for (a, b) in fast.iter().zip(&slow) {
            assert!((a.at.x - b.at.x).abs() < 0.01 && (a.at.h - b.at.h).abs() < 0.01 && (a.up - b.up).abs() < 0.001, "{a:?} {b:?}");
        }
        assert!(fast.iter().any(|s| s.up > 0.8), "it lifts");
        assert!(fast[9].up < 0.1, "and it comes down as it arrives: {:?}", fast[9]);
        set_now(None);
    }

    /// Longer it is thinner, it never jumps, and it ends as the capsule it was.
    #[test]
    fn it_keeps_its_area_and_never_jumps() {
        let t0 = Instant::now();
        at(t0, 0.0);
        let l = |on| Has { key: 77, ..row(on) };
        clean(&l(0));
        aim(&l(0));
        let rest = Shape::of(&l(0), ROOM, 1.0).unwrap();
        aim(&l(3));
        let (mut was, mut longest) = (rest, 0f32);
        for i in 1..400 {
            at(t0, i as f32 * 4.0);
            // Half way it is asked for another place, twice.
            if i == 20 {
                aim(&l(1));
            }
            if i == 30 {
                aim(&l(2));
            }
            let on = if i < 20 { 3 } else if i < 30 { 1 } else { 2 };
            let now = Shape::of(&l(on), ROOM, 1.0).unwrap();
            assert!((now.at.x - was.at.x).abs() < 14.0 && (now.at.w - was.at.w).abs() < 6.0 && (now.at.h - was.at.h).abs() < 4.0, "{i}: {was:?} {now:?}");
            let grown = |s: &Shape| (rest.at.w + (rest.at.w * 0.15).max(rest.at.h * 0.3).min(26.0) * s.up) * (rest.at.h * (1.0 + 0.4 * s.up));
            assert!((now.at.w * now.at.h / grown(&now) - 1.0).abs() < 0.02, "{i}: {now:?}");
            longest = longest.max(now.at.w / now.at.h);
            was = now;
        }
        assert!(longest > 1.15 * (rest.at.w * 1.15) / (rest.at.h * 1.4), "{longest}");
        assert_eq!(was, Shape { at: rest.at.offset((2.0 * 101.0, 0.0)), ..rest });
        set_now(None);
    }

    /// On a dark pane over something white its capsule is the gray that is told from both; over
    /// something dark, and the dark one of some tabs, it is as it says.
    #[test]
    fn over_white_the_capsule_has_a_fill_of_its_own() {
        crate::theme::scoped(Some((crate::theme::Theme::Dark, crate::theme::ColorStyle::Nosbar)));
        let s = Shape { face: Face { fill: Color::rgba(255, 255, 255, 26), hair: 0.38 }, ..shape(0.0) };
        assert_eq!([None, Some(24), Some(90)].map(|seen| s.told(seen).dark), [None, None, Some(super::super::piece::BETWEEN)]);
        assert_eq!(Shape { face: Face { fill: Color::rgba(0, 0, 0, 107), hair: 0.0 }, ..s }.told(Some(90)).dark, None);
        crate::theme::scoped(None);
    }

    /// Dragged it goes with the pointer, and says where it was left.
    #[test]
    fn it_goes_with_the_pointer_and_says_where_it_was_left() {
        use crate::ui::{overlay, row as line};
        let t0 = Instant::now();
        at(t0, 0.0);
        let l = Has { key: 78, ..row(1) };
        clean(&l);
        let mut tree: Element<()> = overlay(vec![line(vec![]), line(vec![])]);
        tree.lens = Some(l);
        let node = LNode { rect: ROOM, content: ROOM, visible: true, ..LNode::default() };
        let mut lenses = Lenses { keys: vec![l.key], ..Lenses::default() };
        aim(&l);
        assert!(!lenses.press(&tree, &node, (900.0, 30.0), 1.0));
        assert!(lenses.press(&tree, &node, (150.0, 30.0), 1.0));
        at(t0, 60.0);
        // A hand that trembles moves nothing.
        assert!(!lenses.goes(152.0));
        assert!(lenses.goes(250.0));
        at(t0, 400.0);
        let there = now_of(&l);
        assert!((there.x - 1.99).abs() < 0.02 && there.up > 0.98, "{there:?}");
        assert_eq!(lenses.let_go(), Some(vec![0, 2]));
        // Pressed and let go where it was, there is nothing to say.
        assert!(lenses.press(&tree, &node, (150.0, 30.0), 1.0));
        assert_eq!(lenses.let_go(), None);
        at(t0, 2000.0);
        lenses.step();
        assert!(!lenses.moving());
        set_now(None);
    }

    const W: usize = 900;
    const H: usize = 300;
    fn behind(light: bool) -> Behind {
        use super::super::Recipe;
        let px: Vec<u32> = (0..W * H).map(|i| ((i as u32).wrapping_mul(2_654_435_761) >> 9 & 0x3f3f3f) + ((i % W) as u32 / 4 | ((i / W) as u32 / 2) << 8) | 0xff00_0000).collect();
        Behind::of(&px, (W, H), (0, 0), 1.25, &Recipe { light, ..Recipe::default() }, None)
    }
    fn shape(up: f32) -> Shape {
        let at = RectF::new(100.25 - 9.0 * up, 60.0 - 12.0 * up, 116.0 + 18.0 * up, 60.0 + 24.0 * up);
        Shape { at, radius: 27.0 + (at.h / 2.0 - 27.0) * up, up, face: FACE, zoom: 1.0 + 0.18 * up, scale: 1.25, knob: false, turn: 0.0, line: (0.0, 0.0), dark: None }
    }
    fn painted(b: &Behind, sh: &Shape, light: bool, clips: &[[i32; 4]]) -> Vec<u32> {
        let mut px = b.deep.clone();
        let o = sh.over();
        let (w, h) = (o.w as usize, o.h as usize);
        // Something written in the middle of it.
        let lit: Vec<u32> = (0..w * h).map(|i| if (i % w).abs_diff(w / 2) < 12 && (i / w).abs_diff(h / 2) < 12 { 0xffff_8020 } else { 0 }).collect();
        let pic = Pic { px: &lit, w, h, at: (o.x as i32, o.y as i32) };
        for c in clips {
            lay(&mut Sheet { px: &mut px, stride: W, at: (0, 0), clip: *c }, &pic, Some((b, (0, 0))), sh, light);
        }
        px
    }

    /// Painted by parts it is the same, and out of where it says nothing changes.
    #[test]
    fn it_paints_where_it_says() {
        for light in [false, true] {
            let b = behind(light);
            for up in [0.0, 0.4, 1.0] {
                let sh = shape(up);
                let one = painted(&b, &sh, light, &[[0, 0, W as i32, H as i32]]);
                let parts = [[0, 0, 170, 90], [170, 0, W as i32, 90], [0, 90, 131, H as i32], [131, 90, W as i32, H as i32]];
                assert!(one == painted(&b, &sh, light, &parts), "{light} {up}");
                // (So few rows are for one hand.)
                let rows: Vec<[i32; 4]> = (0..H as i32).step_by(16).map(|y| [0, y, W as i32, (y + 16).min(H as i32)]).collect();
                assert!(one == painted(&b, &sh, light, &rows), "{light} {up}: by hands");
                let band = sh.band();
                for (i, (p, q)) in one.iter().zip(&b.deep).enumerate() {
                    assert!(p == q || band.contains((i % W) as f32, (i / W) as f32), "{light} {up}: {} {}", i % W, i / W);
                }
                assert!(one != b.deep);
            }
        }
    }

    /// What one costs in a frame: `-- --ignored --nocapture what_a_lens_costs`.
    #[test]
    #[ignore = "prints times"]
    fn what_a_lens_costs() {
        let b = behind(false);
        for up in [0.0, 0.5, 1.0] {
            let sh = shape(up);
            let mut px = b.deep.clone();
            let o = sh.over();
            let lit = vec![0x4040_2010; (o.w * o.h) as usize];
            let pic = Pic { px: &lit, w: o.w as usize, h: o.h as usize, at: (o.x as i32, o.y as i32) };
            let t = Instant::now();
            (0..400).for_each(|_| lay(&mut Sheet { px: &mut px, stride: W, at: (0, 0), clip: [0, 0, W as i32, H as i32] }, &pic, Some((&b, (0, 0))), &sh, false));
            println!("up {up}: {:.0} us", t.elapsed().as_secs_f64() * 1e6 / 400.0);
        }
    }
}
