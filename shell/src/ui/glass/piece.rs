//! A control on a pane of glass: a veil, so much white in the dark or so much ink in light, or
//! all of the accent. It has no edge of its own, but the chosen one of some, and no gloss: what
//! is glass is the pane it is on.
//!
//! What it adds to what is under it depends on its height, its corners and its state, and not on
//! where it is: it is worked out once for each and kept (`Kept`), its two ends apart from what
//! goes between them, so that one that grows is the same. A frame lays it over what there is.
//!
//! Pixels are premultiplied RGBA in a u32, R in the lowest byte.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::pane::over;
use crate::theme::veil::{laid, Sure, Veil, OWN};
use crate::ui::element::{Color, Element, Made, Radius, Style};
use crate::ui::layout::RectF;
use crate::ui::transition::{self, Motion};
use crate::ui::tween::Spring;

/// How far out of itself a knob leaves its shade, logical px.
pub const REACH: f32 = 6.0;
/// How wide the edge of the lens that bends is, and how far it looks for what it shows.
const LENS: f32 = 10.0;
const BENDS: f32 = 24.0;
/// Where the light of the lens comes from: from over it and a bit from the left.
const SUN: (f32, f32) = (0.30, 0.954);

/// A box with corners of its own (upper left, upper right, lower right, lower left), px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Block {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub r: [f32; 4],
}
impl Block {
    pub fn of(r: RectF, rad: Radius) -> Self {
        let most = (r.w / 2.0).min(r.h / 2.0).max(0.0);
        Self { x0: r.x, y0: r.y, x1: r.x + r.w, y1: r.y + r.h, r: [rad.tl, rad.tr, rad.br, rad.bl].map(|v| v.clamp(0.0, most)) }
    }
    /// `by` less at each side.
    fn inset(self, x: f32, y: f32) -> Self {
        let by = x.min(y);
        Self { x0: self.x0 + x, y0: self.y0 + y, x1: self.x1 - x, y1: self.y1 - y, r: self.r.map(|r| (r - by).max(0.0)) }
    }
    /// How far a place is from its outline, negative inside, and which way is out.
    #[inline(always)]
    pub(super) fn field(&self, x: f32, y: f32) -> (f32, f32, f32) {
        let (cx, cy) = ((self.x0 + self.x1) * 0.5, (self.y0 + self.y1) * 0.5);
        let (dx, dy) = (x - cx, y - cy);
        let r = match (dx > 0.0, dy > 0.0) {
            (false, false) => self.r[0],
            (true, false) => self.r[1],
            (true, true) => self.r[2],
            (false, true) => self.r[3],
        };
        let (qx, qy) = (dx.abs() - (self.x1 - cx) + r, dy.abs() - (self.y1 - cy) + r);
        let (sx, sy) = (1f32.copysign(dx), 1f32.copysign(dy));
        if qx > 0.0 && qy > 0.0 {
            let len = (qx * qx + qy * qy).sqrt().max(1e-4);
            (len - r, qx / len * sx, qy / len * sy)
        } else if qx > qy {
            (qx - r, sx, 0.0)
        } else {
            (qy - r, 0.0, sy)
        }
    }
}

/// How it is cast.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cast {
    /// A control: a veil, or all of its color. It answers to the pointer.
    Drop,
    /// What is written in, or goes along: a veil that says nothing.
    Groove,
    /// A card that only holds others.
    Thin,
    /// What can't be used.
    Frost,
    /// The chosen one of some: a veil with a hair of light on its outline.
    Pill,
    /// What is held of a switch or a slider: white, over the rest by its shade.
    Knob,
}

/// All that says how one looks, but for its size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Look {
    pub cast: Cast,
    /// Its color, and how much of it there is.
    pub dye: [u8; 4],
    pub light: bool,
    /// How much more of it there is by the pointer and the press, of `LIT`.
    pub lit: u8,
    pub what: What,
    /// How much of its ink there is in a line all around it, of 255 (`Sure`).
    pub edge: u8,
}
/// What a veil is there for: they are not the same on a glass that is clearer than the shell's own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum What {
    #[default]
    Other,
    /// One to be pressed, at rest.
    Button,
    /// The chosen one of some, and where one is in a list.
    Chosen,
}
/// The line around the chosen one of some on a pane of that half, 0..=1, on a glass that is clearer
/// than the shell's own.
pub fn edge(light: bool) -> f32 {
    Sure::CHOSEN.line(light) * crate::theme::clearer()
}
/// The least of a line around the chosen one of some, whose color is `c` there, for it to be told
/// by it from the rest, 3 to 1: from what is out of it, or from what is in it. `seen`: how light
/// the pane is, of 255. By how light it is and no more, a white one over a white window was as the
/// others.
pub fn told(c: Color, seen: u8, light: bool) -> f32 {
    /// More than 3: where it goes round, or between two px, it is part of one.
    const TOLD: f64 = 3.5;
    const MOST: f32 = 0.66;
    type Key = (Color, u8, bool);
    thread_local! {
        static LAST: RefCell<Vec<(Key, f32)>> = const { RefCell::new(Vec::new()) };
    }
    let key = (c, seen, light);
    LAST.with_borrow_mut(|all| {
        if let Some((_, had)) = all.iter().find(|(k, _)| *k == key) {
            return *had;
        }
        // (Some of them are in a box of their own, that is a bit nearer to the line.)
        let around = OWN.of(Veil::Common, light, 0.62);
        let out = laid(around, Color::rgb(seen, seen, seen));
        let own = laid(c, out);
        let ink = Color::hex(if light { 0x0c0d10 } else { 0xffffff });
        let reads = |much: f32| {
            let line = laid(ink.alpha(much), own);
            [out, own].iter().any(|c| crate::theme::contrast(line, *c) >= TOLD)
        };
        let much = (0..).map(|i| i as f32 * 0.04).find(|v| *v >= MOST || reads(*v)).unwrap_or(MOST).min(MOST);
        if all.len() >= 16 {
            all.remove(0);
        }
        all.push((key, much));
        much
    })
}
/// What tells a chosen one from a dark pane that is over white and over something dark: darker than
/// one, lighter than the other.
pub const BETWEEN: Color = Color::rgba(50, 51, 55, 191);
/// What a dark pane is over, for what is chosen on it to be told by its fill (`Look::pool`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// A veil has room there, and tells it.
    Dark,
    Light,
    /// Some of it is one, and some the other.
    Both,
}
impl Place {
    /// By how light the pane is there where it is darkest and where it is lightest, of 255.
    pub fn of([least, most]: [u8; 2]) -> Self {
        /// With less than that behind it there is room for the veil; and with more than the other a
        /// pool is seen.
        const VEIL: u8 = 73;
        const POOL: u8 = 58;
        match (most < VEIL, least < POOL) {
            (true, _) => Self::Dark,
            (_, true) => Self::Both,
            _ => Self::Light,
        }
    }
}
/// How light a pane is for that, in steps: what moves a bit behind it is no reason to paint again
/// all that is chosen on it. As the worst of what is in one.
pub fn step(seen: u8, light: bool) -> u8 {
    const STEP: u8 = 18;
    if light { seen / STEP * STEP } else { seen.div_ceil(STEP).saturating_mul(STEP) }
}
impl Look {
    /// A button of the shell's own glass.
    pub fn clear(light: bool) -> Self {
        Self::dyed(OWN.of(Veil::Common, light, 1.0), light)
    }
    pub fn dyed(c: Color, light: bool) -> Self {
        Self { cast: Cast::Drop, dye: [c.r, c.g, c.b, c.a], light, lit: 0, what: What::Other, edge: 0 }
    }
    pub fn of(cast: Cast, c: Color, light: bool) -> Self {
        Self { cast, ..Self::dyed(c, light) }
    }
    /// A white veil under words, on a pane that is as light as `seen` (of 255) and has a light ink:
    /// no more of it than they read on. One that needed a shade around each word had a blot.
    pub fn under_words(self, seen: f32) -> Self {
        /// What a white word reads on, and a bit; and the least there is of a button. The chosen one
        /// is told by its line: it can be less, and what is dimmer reads on it too.
        const MOST: [f32; 2] = [108.0, 102.0];
        const LEAST: [f32; 2] = [0.13, 0.07];
        let chosen = usize::from(self.what == What::Chosen);
        let [r, g, b, a] = self.dye;
        let (high, low) = (r.max(g).max(b), r.min(g).min(b));
        // One with a color of its own (red, that ends something) is not less of it: it goes darker, for
        // as much as those words take on it.
        if high - low > 40 && a < 178 {
            let pane = Color::rgb(seen as u8, seen as u8, seen as u8);
            let c = Color { r, g, b, a };
            let reads = |c: Color| crate::theme::contrast(Color::hex(0xffffff), laid(c, pane)) >= f64::from(super::halo::enough(super::halo::TEXT));
            let deeper = |i: i32| Color { a, ..Color::hex(0x000000).mix(c.alpha(1.0), i as f32 / 16.0) };
            let c = (0..12).map(|i| if i == 0 { c } else { deeper(i) }).find(|c| reads(*c)).unwrap_or(c);
            return Self { dye: [c.r, c.g, c.b, c.a], ..self };
        }
        if a > 70 || low < 200 {
            return self;
        }
        let most = ((MOST[chosen] - seen) / (255.0 - seen).max(1.0)).max(LEAST[chosen]);
        Self { dye: [r, g, b, a.min((most * 255.0 + 0.5) as u8)], ..self }
    }
    /// The row where one is, and the chosen one of a list, on a dark pane: `on` is how light that is
    /// where it is darkest and where it is lightest, in the place of the row. Over something white
    /// there is no room left for more light under a light ink (`under_words`), and the row was told
    /// by a line of a px and no more. There it is a pool: as dark as the tab on screen is, and what is
    /// written on it reads better than out of it. Over a half of each it is a gray between the two:
    /// darker than one, lighter than the other. `k`: how much of the way it is chosen.
    fn pool(self, on: [u8; 2], k: f32) -> Self {
        /// Of black: what `theme::notch_tab` has.
        const MUCH: u8 = 107;
        let [r, g, b, a] = self.dye;
        if self.light || !matches!(self.cast, Cast::Drop | Cast::Pill) || r.min(g).min(b) < 128 {
            return self;
        }
        let to = match Place::of(on) {
            Place::Dark => return self,
            Place::Light => Color { r: 0, g: 0, b: 0, a: MUCH },
            Place::Both => BETWEEN,
        };
        let c = to.mix(Color { r, g, b, a }, k);
        Self { dye: [c.r, c.g, c.b, c.a], ..self }
    }
    /// As it is on a pane of the side that is behind (`light`): its color is the one of the theme.
    fn sided(self) -> Self {
        let (own, sure, light) = (self.veiled(), crate::theme::clearer(), self.light);
        // The shell's own, on the side of its theme: as it says.
        if sure <= 0.0 && light == crate::theme::is_light() {
            return own;
        }
        let c = |l: Self| Color { r: l.dye[0], g: l.dye[1], b: l.dye[2], a: l.dye[3] };
        let track = crate::theme::notch_track(false).0;
        // A white knob is seen on it, over white too: as much of it in a dark theme over that.
        let empty = |l: Self| {
            let [r, g, b, a] = if sure > 0.0 && light != crate::theme::is_light() { Self::dyed(OWN.of(Veil::Track, light, 1.0), light).dye } else { l.dye };
            Self { dye: [r, g, b, if light { (f32::from(a) * (1.0 + sure)) as u8 } else { a }], ..l }
        };
        if let Some(c) = crate::theme::full_as(c(self), light, super::ink::pane_here(), || c(empty(Self::dyed(track, light).veiled()))) {
            return Self { dye: [c.r, c.g, c.b, c.a], ..self };
        }
        if sure <= 0.0 {
            return own;
        }
        let goes = |to: Sure, own: Self| {
            let c = c(own).mix(to.veil(light), 1.0 - sure);
            Self { dye: [c.r, c.g, c.b, c.a], edge: (to.line(light) * sure * 255.0) as u8, ..own }
        };
        match (self.cast, self.what) {
            (Cast::Groove, _) if c(self) == track => goes(Sure::TRACK, own),
            (Cast::Drop, What::Button) => goes(Sure::BUTTON, own),
            (Cast::Drop, _) if c(self) == track => empty(own),
            // (Its edge tells it, and what is written on it reads better on less of a veil.)
            (_, What::Chosen) => {
                let [r, g, b, a] = own.dye;
                let less = if a > 28 && light == (r < 128) { 1.0 - 0.4 * sure } else { 1.0 };
                Self { dye: [r, g, b, (f32::from(a) * less) as u8], edge: (edge(light) * 255.0) as u8, ..own }
            }
            _ => own,
        }
    }
    /// The veil of the other side, if it is one and the place it is on is of it. As much of it as
    /// that side has.
    fn veiled(self) -> Self {
        let [r, g, b, a] = self.dye;
        let (high, low) = (r.max(g).max(b), r.min(g).min(b));
        if a == 0 || a > 180 || high - low > 40 {
            return self;
        }
        let white = low > 127;
        let to = |c: Color, a: f32| Self { dye: [c.r, c.g, c.b, (f32::from(self.dye[3]) * a).min(180.0) as u8], ..self };
        let ink = OWN.of(Veil::Common, true, 1.0);
        let (dark, bright) = (Veil::Common.much(false), Veil::Common.much(true));
        match (self.cast, self.light, white) {
            // The chosen one is white on both, and a card lets more light in, or less.
            (Cast::Pill, true, true) if a < 60 => to(Color::hex(0xffffff), 6.2),
            (Cast::Pill, false, true) if a > 100 => to(Color::hex(0xffffff), 1.0 / 6.2),
            // (One that is a stronger button, the one of light, is that over something dark too.)
            (Cast::Pill, false, false) => to(Color::hex(0xffffff), Veil::Raised.much(false) / Veil::Raised.much(true)),
            (Cast::Thin, true, false) => to(Color::hex(0xffffff), Veil::Card.much(true) / Veil::Card.much(false)),
            (Cast::Thin, false, true) => to(Color::hex(0x000000), Veil::Card.much(false) / Veil::Card.much(true)),
            (Cast::Pill | Cast::Thin | Cast::Knob, ..) => self,
            (_, true, true) => to(ink, bright / dark),
            // (In light glass over something dark is not as dark as in the dark: less white on it.)
            (_, false, false) if a < 60 => to(Color::hex(0xffffff), 0.92),
            // (The tab on screen: dark on both.)
            (_, true, false) if a > 60 => to(ink, 0.22),
            _ => self,
        }
    }
    pub fn knob(light: bool) -> Self {
        Self::of(Cast::Knob, Color::hex(0xffffff), light)
    }
}
/// A veil of the theme as the side that is behind asks for it. `pill`: the chosen one of some.
pub fn sided(c: Color, pill: bool, light: bool) -> Color {
    let [r, g, b, a] = Look::of(if pill { Cast::Pill } else { Cast::Drop }, c, light).sided().dye;
    Color { r, g, b, a }
}
/// The steps between one at rest and one that is pressed: under a level of light each.
const LIT: f32 = 16.0;

/// `behind::lerp_px`, that goes into the loops that are eight at a time.
#[inline(always)]
fn lerp_px(a: u32, b: u32, k: u32) -> u32 {
    let i = 256 - k;
    let rb = ((a & 0x00ff_00ff) * i + (b & 0x00ff_00ff) * k) >> 8 & 0x00ff_00ff;
    let ga = ((a >> 8 & 0x00ff_00ff) * i + (b >> 8 & 0x00ff_00ff) * k) & 0xff00_ff00;
    rb | ga
}

// ---------------------------------------------------------------- what is kept

/// A color under others, premultiplied, 0..=1.
#[derive(Clone, Copy, Default)]
struct Laid([f32; 4]);
impl Laid {
    fn lay(&mut self, c: [f32; 3], a: f32) {
        let a = a.clamp(0.0, 1.0);
        for i in 0..3 {
            self.0[i] = c[i] * a + self.0[i] * (1.0 - a);
        }
        self.0[3] = a + self.0[3] * (1.0 - a);
    }
    fn mix(self, o: Self, k: f32) -> Self {
        Self(std::array::from_fn(|i| self.0[i] + (o.0[i] - self.0[i]) * k))
    }
    fn px(self) -> u32 {
        let a = (self.0[3] * 255.0 + 0.5) as u32;
        let q = |v: f32| ((v * 255.0 + 0.5) as u32).min(a);
        q(self.0[0]) | q(self.0[1]) << 8 | q(self.0[2]) << 16 | a << 24
    }
}

const WHITE: [f32; 3] = [1.0; 3];
const BLACK: [f32; 3] = [0.0; 3];
/// The first ink of light glass.
const INK: [f32; 3] = [0.047, 0.051, 0.063];

/// The hair of light on an outline: `n`, the way out of it. It is of what looks up and, a bit
/// more, of what looks down; at the sides there is hardly any.
fn hair(n: (f32, f32)) -> f32 {
    let v = n.1.abs();
    (0.03 + 0.22 * v * v * v) * if n.1 > 0.0 { 1.0 + 0.35 * v } else { 1.0 }
}

/// What a pixel of one has over the picture. `d`: from its outline, negative inside; `n`: the way
/// out; `cast`: from the outline of its shade.
fn shaded(l: &Look, s: f32, d: f32, n: (f32, f32), cast: f32) -> u32 {
    let cover = (0.5 - d).clamp(0.0, 1.0);
    let mut out = Laid::default();
    if cover < 1.0 && l.cast == Cast::Knob {
        let t = (1.0 - cast.max(0.0) / (REACH * s)).max(0.0);
        out.lay(BLACK, 0.20 * t * t);
    }
    if cover <= 0.0 {
        return out.px();
    }
    let dye = [l.dye[0], l.dye[1], l.dye[2]].map(|v| f32::from(v) / 255.0);
    let much = f32::from(l.dye[3]) / 255.0;
    let mut c = Laid::default();
    c.lay(dye, much);
    // A pixel of it, and a third of it in the next one.
    let deep = (-d - 0.5).max(0.0) / s.max(1.0);
    let line = if deep < 1.0 { 1.0 - deep * 2.0 / 3.0 } else { (2.0 - deep).max(0.0) / 3.0 };
    match l.cast {
        // One that is full has a bit of light on its upper edge.
        Cast::Drop if much > 0.5 => c.lay(WHITE, line * (much - 0.5) * 1.1 * hair(n) * if n.1 < 0.0 { 1.0 } else { 0.35 }),
        // In light what draws it is its shade.
        Cast::Pill if l.light => {
            c.lay(WHITE, line * 2.2 * hair(n));
            out.lay(BLACK, (1.0 - (d - 0.5).abs()).max(0.0) * 0.12);
        }
        Cast::Pill => c.lay(WHITE, line * hair(n)),
        _ => {}
    }
    if l.edge > 0 {
        // (As thin as the one of a lens.)
        c.lay(if l.light { INK } else { WHITE }, (1.5 + d.min(0.0)).clamp(0.0, 1.0) * f32::from(l.edge) / 255.0);
    }
    if l.lit > 0 {
        // Away from what is written on it.
        let up = if much > 0.5 { 0.2126 * dye[0] * dye[0] + 0.7152 * dye[1] * dye[1] + 0.0722 * dye[2] * dye[2] > 0.18 } else { !l.light };
        c.lay(if up { WHITE } else { BLACK }, f32::from(l.lit) / LIT * if much > 0.5 { 0.20 } else if l.light { 0.09 } else { 0.13 });
    }
    out.mix(c, cover).px()
}

/// What one of a height, corners and state has over what is under it: its left end, its right
/// one, and what each row has between them.
struct Kept {
    /// How far out of it, px, and how wide each end is with that.
    out: i32,
    ends: (usize, usize),
    rows: usize,
    left: Vec<u32>,
    right: Vec<u32>,
    mid: Vec<u32>,
    used: u64,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    look: Look,
    scale: u32,
    /// Quarters of a px: where its edges are in theirs, its height and its corners.
    parts: [u8; 3],
    tall: u32,
    r: [u16; 4],
    /// One too short to have two ends.
    whole: Option<u32>,
}

#[derive(Default)]
struct Shelf {
    all: HashMap<Key, Arc<Kept>>,
    clock: u64,
    px: usize,
    #[cfg(test)]
    made: usize,
}
/// Past these px the ones that were used last stay.
const ROOM: usize = 3 << 20;

thread_local! {
    static SHELF: RefCell<Shelf> = RefCell::new(Shelf::default());
}

fn quarters(v: f32) -> f32 {
    (v * 4.0).round() / 4.0
}

impl Kept {
    fn of(b: &Block, look: Look, s: f32) -> Arc<Self> {
        let part = |v: f32| ((v - v.floor()) * 4.0) as u8;
        let reach = b.r.iter().copied().fold(0.0, f32::max) + 2.0 * s.max(1.0) + 1.0;
        let end = reach.ceil() as i32;
        let out = if look.cast == Cast::Knob { (REACH * s).ceil() as i32 + 3 } else { 2 };
        let (wide, tall) = (b.x1.ceil() - b.x0.floor(), b.y1.ceil() - b.y0.floor());
        let whole = wide as i32 <= 2 * end;
        let key = Key { look, scale: s.to_bits(), parts: [part(b.x0), part(b.x1), part(b.y0)], tall: ((b.y1 - b.y0) * 4.0) as u32, r: b.r.map(|r| (r * 4.0) as u16), whole: whole.then_some(((b.x1 - b.x0) * 4.0) as u32) };
        SHELF.with_borrow_mut(|shelf| {
            shelf.clock += 1;
            let clock = shelf.clock;
            if let Some(k) = shelf.all.get_mut(&key) {
                if k.used + 64 < clock {
                    if let Some(k) = Arc::get_mut(k) {
                        k.used = clock;
                    }
                }
                return k.clone();
            }
            // Its own place: the same parts of a pixel, close to nothing.
            let own = Block { x0: b.x0 - b.x0.floor(), y0: b.y0 - b.y0.floor(), x1: b.x1 - b.x0.floor(), y1: b.y1 - b.y0.floor(), r: b.r };
            let shade = Block { y0: own.y0 + 1.8 * s, y1: own.y1 + 1.8 * s, ..own };
            let rows = (tall as i32 + 2 * out) as usize;
            let one = |x: i32, y: i32| {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let (d, nx, ny) = own.field(fx, fy);
                let cast = if d > -1.0 { shade.field(fx, fy).0 } else { 0.0 };
                shaded(&look, s, d, (nx, ny), cast)
            };
            // By several, if it is a big one: a new theme casts all there are of a page.
            let strip = |x: std::ops::Range<i32>| -> Vec<u32> {
                const SOME: usize = 64;
                let n = x.len();
                let mut px = vec![0u32; rows * n];
                let parts: Vec<_> = px.chunks_mut((n * SOME).max(1)).map(std::sync::Mutex::new).collect();
                super::hands::all(parts.len(), |i| {
                    let mut part = parts[i].lock().unwrap_or_else(|e| e.into_inner());
                    for (j, row) in part.chunks_mut(n).enumerate() {
                        let y = (i * SOME + j) as i32 - out;
                        row.iter_mut().zip(x.clone()).for_each(|(p, x)| *p = one(x, y));
                    }
                });
                drop(parts);
                px
            };
            let w = wide as i32;
            let (l, r) = if whole { (-out..w + out, 0..0) } else { (-out..end, w - end..w + out) };
            let ends = (l.len(), r.len());
            let (left, right, mid) = (strip(l), strip(r), strip(if whole { 0..0 } else { end..end + 1 }));
            let kept = Arc::new(Self { out, ends, rows, left, right, mid, used: clock });
            shelf.px += kept.rows * (ends.0 + ends.1);
            #[cfg(test)]
            {
                shelf.made += 1;
            }
            if shelf.px > ROOM {
                let half = clock.saturating_sub(shelf.all.len() as u64 * 4);
                shelf.all.retain(|_, k| k.used > half);
                shelf.px = shelf.all.values().map(|k| k.rows * (k.ends.0 + k.ends.1)).sum::<usize>() + kept.rows * (ends.0 + ends.1);
            }
            shelf.all.insert(key, kept.clone());
            kept
        })
    }
}

// ---------------------------------------------------------------- a frame

/// `kept` of a box that starts at (`x0`, `y0`) and ends at `x1`, whole px, over what is on
/// `row`: the px of `y` from `from` on.
fn row(k: &Kept, (x0, y0, x1): (i32, i32, i32), y: i32, from: i32, row: &mut [u32]) {
    #[cfg(target_arch = "x86_64")]
    {
        #[target_feature(enable = "avx2")]
        fn wide(k: &Kept, at: (i32, i32, i32), y: i32, from: i32, row: &mut [u32]) {
            row_with(k, at, y, from, row);
        }
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: it has it.
            return unsafe { wide(k, (x0, y0, x1), y, from, row) };
        }
    }
    row_with(k, (x0, y0, x1), y, from, row);
}
#[inline(always)]
fn row_with(k: &Kept, (x0, y0, x1): (i32, i32, i32), y: i32, from: i32, row: &mut [u32]) {
    let j = y - (y0 - k.out);
    if j < 0 || j as usize >= k.rows {
        return;
    }
    let j = j as usize;
    let to = from + row.len() as i32;
    let (l0, l1) = (x0 - k.out, x0 - k.out + k.ends.0 as i32);
    let r0 = if k.ends.1 > 0 { x1 + k.out - k.ends.1 as i32 } else { l1 };
    let ends = |start: i32, wide: usize, px: &[u32], row: &mut [u32]| {
        let (a, z) = (start.max(from), (start + wide as i32).min(to));
        if a < z {
            let (i, n) = (j * wide + (a - start) as usize, (z - a) as usize);
            row[(a - from) as usize..][..n].iter_mut().zip(&px[i..i + n]).for_each(|(p, c)| *p = over(*p, *c));
        }
    };
    ends(l0, k.ends.0, &k.left, row);
    if k.ends.1 == 0 {
        return;
    }
    ends(r0, k.ends.1, &k.right, row);
    let (a, z, c) = (l1.max(from), r0.min(to), k.mid[j]);
    if a < z && c > 0 {
        row[(a - from) as usize..(z - from) as usize].iter_mut().for_each(|p| *p = over(*p, c));
    }
}

/// The pointer over one: where, and how much of its light is there.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Touch {
    pub at: (f32, f32),
    /// 0..=1.
    pub near: f32,
    /// How much it is pressed: a bit under 0 as it lets go.
    pub give: f32,
    /// Where it was pressed.
    pub from: Option<(f32, f32)>,
}
impl Touch {
    /// All that says how it is painted.
    pub fn bits(&self) -> [u32; 6] {
        let (x, y) = self.from.unwrap_or((f32::NAN, f32::NAN));
        // (Where the light is matters while there is some.)
        let at = if self.near > 0.0 { self.at } else { (0.0, 0.0) };
        [at.0, at.1, self.near, self.give, x, y].map(f32::to_bits)
    }
}

/// A number that goes as a spring does.
#[derive(Clone, Copy, Debug)]
struct Go {
    from: f32,
    to: f32,
    speed: f32,
    since: Instant,
    how: Spring,
}
impl Go {
    fn still(at: f32, now: Instant) -> Self {
        Self { from: at, to: at, speed: 0.0, since: now, how: COMES }
    }
    /// Seconds since it set off, as long as everything that moves takes them to be.
    fn gone(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.since).as_secs_f32() / (transition::scaled_ms(1000) as f32 / 1000.0).max(0.01)
    }
    fn at(&self, now: Instant) -> (f32, f32) {
        let t = self.gone(now);
        let (left, speed) = self.how.left(self.to - self.from, -self.speed, t);
        if self.done(now) { (self.to, 0.0) } else { (self.to - left, -speed) }
    }
    fn done(&self, now: Instant) -> bool {
        self.from == self.to && self.speed == 0.0 || self.gone(now) >= self.how.rests(self.to - self.from, self.speed, 0.01)
    }
    fn to(&mut self, to: f32, how: Spring, now: Instant) {
        if self.to != to {
            let (from, speed) = self.at(now);
            *self = Self { from, to, speed, since: now, how };
        }
    }
}
/// The light as the pointer comes and as it goes; and the piece as it gives and as it lets go.
const COMES: Spring = Spring { period: 0.20, damping: 1.0, after: 0 };
const GOES: Spring = Spring { period: 0.34, damping: 1.0, after: 0 };
const GIVES: Spring = Spring { period: 0.13, damping: 1.0, after: 0 };
const LETS: Spring = Spring { period: 0.36, damping: 0.62, after: 0 };
/// Where one was pressed is where its dye comes from, for this long.
const HELD: Duration = Duration::from_millis(1200);

struct One {
    path: Vec<u32>,
    over: bool,
    at: (f32, f32),
    from: Option<((f32, f32), Instant)>,
    near: Go,
    give: Go,
    /// What was painted last.
    shown: Touch,
}

/// The pieces of a window the pointer is on, or was on a moment ago.
#[derive(Default)]
pub struct Touches {
    at: (f32, f32),
    all: Vec<One>,
    /// The window is on its way to another view, until then.
    stays: Option<Instant>,
}
impl Touches {
    fn slow() -> bool {
        transition::motion() != Motion::Full
    }
    /// The pointer is over something else, or the view is another one.
    pub fn look<M>(&mut self, tree: &Element<M>, hover: Option<&[u32]>) {
        if self.all.is_empty() && hover.is_none() {
            return;
        }
        if Self::slow() {
            return self.all.clear();
        }
        let now = transition::now();
        let takes = |e: &Element<M>| {
            let one = |s: &Style| matches!(s.made, Made::Drop | Made::Film | Made::Gel);
            (one(&e.style) || e.hover.as_ref().is_some_and(|h| one(h))) && (e.on_click.is_some() || e.on_pointer.is_some() || e.on_drag.is_some() || e.hover.is_some())
        };
        let on = |path: &[u32]| crate::ui::layout::element_at(tree, path).is_some_and(takes);
        self.all.retain(|p| on(&p.path));
        // The deepest one: what is in another one has the light by itself.
        let new = hover.and_then(|h| (0..=h.len()).rev().map(|n| &h[..n]).find(|p| on(p)));
        for p in &mut self.all {
            let over = new == Some(&p.path[..]);
            if p.over != over {
                p.over = over;
                p.near.to(f32::from(u8::from(over)), if over { COMES } else { GOES }, now);
            }
        }
        if let Some(path) = new.filter(|path| !self.all.iter().any(|p| p.path == **path)) {
            let mut near = Go::still(0.0, now);
            near.to(1.0, COMES, now);
            self.all.push(One { path: path.to_vec(), over: true, at: self.at, from: None, near, give: Go::still(0.0, now), shown: Touch { at: self.at, ..Touch::default() } });
        }
    }
    /// The window is on its way to another view: each step of a light is all of the page laid out
    /// and its pictures taken again, 3 to 5 ms, and Ajustes lost every other frame as it opened
    /// with the pointer over a card. They are there at once, and stay where they are until it is.
    pub fn arrive(&mut self) {
        let now = transition::now();
        self.hold(now);
        for p in &mut self.all {
            (p.near, p.give) = (Go::still(p.near.to, now), Go::still(p.give.to, now));
            p.shown = Touch { at: p.shown.at, ..p.seen(now) };
        }
    }
    /// It is still on its way at `now`.
    pub fn hold(&mut self, now: Instant) {
        /// Said again in each frame of it: this long after the last one it is over.
        const OVER: Duration = Duration::from_millis(100);
        self.stays = Some(now + OVER);
    }
    fn stay(&self) -> bool {
        self.stays.is_some_and(|until| transition::now() < until)
    }
    /// The pointer moved, px of the layout. True: some light goes with it.
    pub fn goes(&mut self, at: (f32, f32)) -> bool {
        self.at = at;
        let (stay, mut any) = (self.stay(), false);
        for p in self.all.iter_mut().filter(|p| p.over && p.at != at) {
            p.at = at;
            if !stay {
                p.shown.at = at;
                any = true;
            }
        }
        any
    }
    pub fn press(&mut self, path: &[u32], at: (f32, f32)) {
        let now = transition::now();
        for p in self.all.iter_mut().filter(|p| p.over && path.starts_with(&p.path)) {
            p.from = Some((at, now));
            p.shown.from = Some(at);
            p.give.to(1.0, GIVES, now);
        }
    }
    pub fn let_go(&mut self) {
        let now = transition::now();
        self.all.iter_mut().for_each(|p| p.give.to(0.0, LETS, now));
    }
    pub fn moving(&self) -> bool {
        let now = transition::now();
        self.all.iter().any(|p| !p.near.done(now) || !p.give.done(now) || p.shown != p.seen(now))
    }
    /// Where they are in this frame. True: some moved.
    pub fn step(&mut self) -> bool {
        let now = transition::now();
        let (stay, mut moved) = (self.stay(), false);
        for p in &mut self.all {
            let seen = p.seen(now);
            let seen = if stay { Touch { at: p.shown.at, ..seen } } else { seen };
            moved |= seen != p.shown;
            p.shown = seen;
        }
        self.all.retain(|p| p.over || !p.near.done(now) || !p.give.done(now) || p.from.is_some_and(|(_, t)| now.saturating_duration_since(t) < HELD));
        moved
    }
    pub fn at(&self, path: &[u32]) -> Option<Touch> {
        self.all.iter().find(|p| p.path == path).map(|p| p.shown)
    }
}
impl One {
    fn seen(&self, now: Instant) -> Touch {
        Touch { at: self.at, near: self.near.at(now).0.clamp(0.0, 1.0), give: self.give.at(now).0, from: self.from.map(|f| f.0) }
    }
}

/// One to paint.
#[derive(Clone, Copy, Debug)]
pub struct Piece {
    pub block: Block,
    pub look: Look,
    pub scale: f32,
    /// How far its dye has gone from where it was pressed: 0 none of it, 1 all. Where it has not
    /// got to it is `rest`.
    pub spread: f32,
    pub rest: [u8; 4],
    /// How much of it is there.
    pub there: f32,
    /// How much of the way it is to the look of the other side, as the ink on it goes
    /// (`ink::Inks`): 0 its own, 1 the other one.
    pub turn: f32,
    pub touch: Option<Touch>,
    /// How light its pane is where that is worst for what is on it, of 255. None: nobody knows.
    pub seen: Option<u8>,
    /// How light its pane is in its own place, where it is darkest and where it is lightest.
    pub on: Option<[u8; 2]>,
    /// How much it is the chosen one, of one that goes from a button to that: 0..=1.
    pub chosen: f32,
}

/// Px to paint in, as `glass::Canvas`: its first one is at `at`.
pub struct Sheet<'a> {
    pub px: &'a mut [u32],
    pub stride: usize,
    pub at: (i32, i32),
    /// x0, y0, x1, y1.
    pub clip: [i32; 4],
}

impl Piece {
    pub fn new(r: RectF, rad: Radius, look: Look, scale: f32) -> Self {
        Self { block: Block::of(r, rad), look, scale, spread: 1.0, rest: [0; 4], there: 1.0, turn: 0.0, touch: None, seen: None, on: None, chosen: 1.0 }
    }
    pub fn paint(&self, out: &mut Sheet) {
        super::costs();
        let other = Self { look: Look { light: !self.look.light, ..self.look }, turn: 0.0, ..*self };
        match (self.turn.clamp(0.0, 1.0) * 256.0) as u32 {
            0 => self.laid(out),
            256 => other.laid(out),
            // On its way it is both, each as much as there is of its ink.
            k => {
                let (b, by) = (&self.block, (REACH * self.scale).ceil() + 4.0);
                let c = out.clip;
                let [x0, y0, x1, y1] = [((b.x0 - by) as i32).max(c[0]), ((b.y0 - by) as i32).max(c[1]), ((b.x1 + by) as i32).min(c[2]), ((b.y1 + by) as i32).min(c[3])];
                if x0 >= x1 || y0 >= y1 {
                    return;
                }
                let n = (x1 - x0) as usize;
                let row = |y: i32| (y - out.at.1) as usize * out.stride + (x0 - out.at.0) as usize;
                let mut spare: Vec<u32> = (y0..y1).flat_map(|y| out.px[row(y)..][..n].iter().copied()).collect();
                other.laid(&mut Sheet { px: &mut spare, stride: n, at: (x0, y0), clip: [x0, y0, x1, y1] });
                let rows: Vec<usize> = (y0..y1).map(row).collect();
                self.laid(out);
                for (i, to) in rows.into_iter().zip(spare.chunks_exact(n)) {
                    out.px[i..i + n].iter_mut().zip(to).for_each(|(p, q)| *p = lerp_px(*p, *q, k));
                }
            }
        }
    }
    fn laid(&self, out: &mut Sheet) {
        let s = self.scale;
        let (near, give) = self.touch.map_or((0.0, 0.0), |t| (t.near, t.give));
        let mut look = self.look.sided();
        if look.what == What::Chosen {
            let [r, g, b, a] = look.dye;
            let seen = self.seen.map_or(if look.light { 240 } else { 40 }, |v| step(v, look.light));
            look.edge = look.edge.max((told(Color { r, g, b, a }, seen, look.light) * 255.0) as u8);
            look = look.pool(self.on.unwrap_or([seen; 2]), self.chosen);
        }
        // A film is there by the pointer: all it can have more is by the press.
        look.lit = (LIT * (0.4 * near + 0.6 * give).clamp(0.0, 1.0)).round() as u8;
        let mut b = self.block;
        if give != 0.0 && look.cast == Cast::Drop {
            let (w, h) = (b.x1 - b.x0, b.y1 - b.y0);
            b = b.inset((w * 0.015).min(3.0 * s) * give, h * 0.02 * give);
        }
        let b = Block { x0: quarters(b.x0), y0: quarters(b.y0), x1: quarters(b.x1), y1: quarters(b.y1), r: b.r };
        if b.x1 - b.x0 < 1.0 || b.y1 - b.y0 < 1.0 || self.there <= 0.0 {
            return;
        }
        let place = (b.x0.floor() as i32, b.y0.floor() as i32, b.x1.ceil() as i32);
        let clear = Look { lit: look.lit, ..Look { dye: self.rest, what: What::Button, ..self.look }.sided() };
        let dyes = look.dye[3] > 0 && self.spread < 1.0;
        let one = Kept::of(&b, if dyes { clear } else { look }, s);
        let two = (dyes && self.spread > 0.0).then(|| Kept::of(&b, look, s));
        let (y0, y1) = ((place.1 - one.out).max(out.clip[1]), (place.1 - one.out + one.rows as i32).min(out.clip[3]));
        let (x0, x1) = ((place.0 - one.out).max(out.clip[0]), (place.2 + one.out).min(out.clip[2]));
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        // From where it was pressed, or from its middle, as far as its furthest corner.
        let from = self.touch.and_then(|t| t.from).unwrap_or(((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0));
        let soft = 16.0 * s;
        let most = (from.0 - b.x0).max(b.x1 - from.0).hypot((from.1 - b.y0).max(b.y1 - from.1)) + soft + REACH * s;
        let gone = self.spread * most;
        let there = (self.there.min(1.0) * 256.0) as u32;
        let n = (x1 - x0) as usize;
        let mut spare: Vec<u32> = if two.is_some() || there < 256 { vec![0; n] } else { Vec::new() };
        for y in y0..y1 {
            let i = (y - out.at.1) as usize * out.stride + (x0 - out.at.0) as usize;
            let line = &mut out.px[i..i + n];
            if there < 256 {
                spare.copy_from_slice(line);
                row(&one, place, y, x0, &mut spare);
                line.iter_mut().zip(&spare).for_each(|(p, q)| *p = lerp_px(*p, *q, there));
                continue;
            }
            if two.is_some() {
                spare.copy_from_slice(line);
            }
            row(&one, place, y, x0, line);
            if let Some(two) = &two {
                row(two, place, y, x0, &mut spare);
                let dy = y as f32 + 0.5 - from.1;
                for (i, (p, q)) in line.iter_mut().zip(&spare).enumerate() {
                    let dx = x0 as f32 + i as f32 + 0.5 - from.0;
                    let k = ((gone - (dx * dx + dy * dy).sqrt()) / soft).clamp(0.0, 1.0);
                    *p = lerp_px(*p, *q, (k * k * (3.0 - 2.0 * k) * 256.0) as u32);
                }
            }
        }
    }
}

/// A piece that goes over what is painted: what is under it, letters and all, is bigger in its
/// middle and bent in its edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glide {
    pub at: RectF,
    pub radius: f32,
    /// How much it is off it, 0..=1: down it does nothing.
    pub up: f32,
}
pub fn magnify(out: &mut Sheet, g: &Glide, s: f32) {
    let b = Block::of(g.at, Radius::all(g.radius));
    let c = out.clip;
    let [x0, y0, x1, y1] = [(b.x0.floor() as i32).max(c[0]), (b.y0.floor() as i32).max(c[1]), (b.x1.ceil() as i32).min(c[2]), (b.y1.ceil() as i32).min(c[3])];
    if x1 - x0 < 2 || y1 - y0 < 2 || g.up <= 0.0 {
        return;
    }
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let place = |x: i32, y: i32| (y - out.at.1) as usize * out.stride + (x - out.at.0) as usize;
    let was: Vec<u32> = (y0..y1).flat_map(|y| out.px[place(x0, y)..][..w].iter().copied()).collect();
    let (cx, cy, zoom) = ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0, 1.0 / (1.0 + 0.16 * g.up));
    for y in y0..y1 {
        for x in x0..x1 {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let (d, nx, ny) = b.field(fx, fy);
            let cover = (0.5 - d).clamp(0.0, 1.0);
            if cover <= 0.0 {
                continue;
            }
            let t = (1.0 + d.min(0.0) / (LENS * s)).max(0.0);
            let far = (1.0 - (1.0 - t * t).max(0.0).sqrt()) * BENDS * 0.7 * s * g.up;
            let (sx, sy) = (cx + (fx - cx) * zoom - nx * far - 0.5 - x0 as f32, cy + (fy - cy) * zoom - ny * far - 0.5 - y0 as f32);
            let (sx, sy) = (sx.clamp(0.0, w as f32 - 1.001), sy.clamp(0.0, h as f32 - 1.001));
            let (ix, iy) = (sx as usize, sy as usize);
            let (u, v) = (((sx - ix as f32) * 256.0) as u32, ((sy - iy as f32) * 256.0) as u32);
            let i = iy * w + ix;
            let c = lerp_px(lerp_px(was[i], was[i + 1], u), lerp_px(was[i + w], was[i + w + 1], u), v);
            let to_sun = -(nx * SUN.0 + ny * SUN.1);
            let line = (1.25 * s + 0.35 + d.min(0.0)).clamp(0.0, 1.0);
            let a = g.up * (line * (0.25 + 0.45 * to_sun.max(0.0) + 0.30 * (-to_sun).max(0.0)) + 0.22 * t * t * to_sun.max(0.0));
            let i = place(x, y);
            out.px[i] = lerp_px(out.px[i], over(c, (a.min(1.0) * 255.0) as u32 * 0x0101_0101), (cover * 256.0) as u32);
        }
    }
}

// ---------------------------------------------------------------- of the tree

/// A box of the tree that is one of these.
pub fn is(made: Made) -> bool {
    matches!(made, Made::Drop | Made::Film | Made::Gel | Made::Pill | Made::Well | Made::Groove | Made::Frost)
}
/// How far out of its box it paints, logical px.
pub fn reach(made: Made) -> f32 {
    if is(made) { 2.0 } else { 0.0 }
}

/// How round a control is that is `short` px at its short side and has corners of `r`: a capsule
/// while it is one, and as it says once it is a card. Corners that are hardly any (cells of one
/// box) stay.
pub fn rounder(r: f32, short: f32, scale: f32) -> f32 {
    if r < 8.0 * scale {
        return r;
    }
    let small = ((96.0 - short / scale) / 32.0).clamp(0.0, 1.0);
    r.max(r + (short * 0.5 - r) * small)
}

/// The one a style asks for. `rim`: how much there is of its dye (`Fill::drop`).
pub fn of(st: &Style, r: RectF, rad: Radius, scale: f32, touch: Option<Touch>) -> Option<Piece> {
    let (c, light) = (st.background?, crate::theme::is_light());
    let mut block = Block::of(r, rad);
    if st.made != Made::Well {
        block.r = block.r.map(|v| rounder(v, r.w.min(r.h), scale));
    }
    // One that says no color is a button, or what is written in; under the pointer, half of one.
    let own = |c: Color, veil: Color| if c.a == 0 { veil } else { c };
    let button = crate::theme::notch_common();
    let chosen = || c == crate::theme::notch_chosen() && (matches!(st.made, Made::Drop | Made::Film) || crate::theme::clearer() > 0.0);
    let what = match st.made {
        Made::Drop if c.a == 0 || c == button => What::Button,
        Made::Pill => What::Chosen,
        _ if chosen() || c == crate::theme::notch_tab() => What::Chosen,
        _ => What::Other,
    };
    let look = |cast: Cast, c: Color| Look { what, ..Look::of(cast, c, light) };
    let one = Piece { block, look: look(Cast::Drop, own(c, button)), scale, spread: 1.0, rest: [button.r, button.g, button.b, button.a], there: 1.0, turn: 0.0, touch, seen: None, on: None, chosen: 1.0 };
    let film = Color { a: (f32::from(button.a) * 0.75) as u8, ..button };
    Some(match st.made {
        Made::Drop => Piece { spread: if c.a == 0 { 1.0 } else { st.rim }, ..one },
        Made::Film => Piece { look: look(Cast::Drop, own(c, film)), there: st.rim, touch: touch.map(|t| Touch { near: 0.0, ..t }), ..one },
        Made::Gel => one,
        Made::Pill => {
            let (from, to) = (f32::from(button.a), f32::from(crate::theme::notch_chosen().a));
            Piece { look: look(Cast::Pill, c), chosen: if to > from { ((f32::from(c.a) - from) / (to - from)).clamp(0.0, 1.0) } else { 1.0 }, ..one }
        }
        Made::Well => Piece { look: look(Cast::Thin, c), touch: None, ..one },
        Made::Groove => Piece { look: look(Cast::Groove, own(c, film)), touch: None, ..one },
        Made::Frost => Piece { look: look(Cast::Frost, Color { a: button.a / 2, ..button }), touch: None, ..one },
        _ => return None,
    })
}

/// A box with a color of its own that is a control all the same: one that is clicked and is a
/// veil, or that is all of the accent. It is as round as the ones of the kit, and gives as they do.
pub fn flat<M>(el: &Element<M>, st: &Style, r: RectF, rad: Radius, scale: f32, touch: Option<Touch>) -> Option<Piece> {
    let c = st.background.filter(|c| c.a > 0 && st.made == Made::Ink)?;
    let pressed = el.on_click.is_some() || el.on_pointer.is_some();
    let accent = || c == crate::theme::notch_gel() || c == crate::theme::notch_accent();
    let short = r.w.min(r.h) / scale;
    if short > 72.0 || short < 18.0 || st.border_width > 0.0 || st.joint > 0.0 || st.shadows.iter().any(|s| s.inset && s.color.a > 8) || !(pressed && c.a < 160 || c.a == 255 && accent()) {
        return None;
    }
    let mut block = Block::of(r, rad);
    block.r = block.r.map(|v| rounder(v, r.w.min(r.h), scale));
    let what = if c == crate::theme::notch_common() { What::Button } else { What::Other };
    let veil = Look { what, ..Look::dyed(c, crate::theme::is_light()) };
    // Its color says already that the pointer is on it.
    let touch = touch.map(|t| Touch { near: 0.0, ..t });
    Some(Piece { touch, ..Piece { block, ..Piece::new(r, rad, veil, scale) } })
}

/// What there is in that place of `pm` so many times as big, from its middle: what a drop that is
/// put there next has under it.
pub fn bigger(pm: &mut tiny_skia::Pixmap, r: RectF, by: f32) {
    let (w, h) = (pm.width() as i32, pm.height() as i32);
    let (x0, y0, x1, y1) = ((r.x as i32).max(0), (r.y as i32).max(0), ((r.x + r.w) as i32).min(w), ((r.y + r.h) as i32).min(h));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let was = pm.clone();
    let from: Vec<u32> = was.data().chunks_exact(4).map(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]])).collect();
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    for (y, line) in pm.data_mut().chunks_exact_mut(w as usize * 4).enumerate().skip(y0 as usize).take((y1 - y0) as usize) {
        for x in x0..x1 {
            // More in the middle than at its edge, where it is as it was.
            let (dx, dy) = ((x as f32 + 0.5 - cx) / (r.w / 2.0), (y as f32 + 0.5 - cy) / (r.h / 2.0));
            let k = 1.0 / (1.0 + (by - 1.0) * (1.0 - (dx * dx).max(dy * dy)).max(0.0));
            let (fx, fy) = (cx + dx * r.w / 2.0 * k - 0.5, cy + dy * r.h / 2.0 * k - 0.5);
            let (ix, iy) = ((fx.floor() as i32).clamp(0, w - 2), (fy.floor() as i32).clamp(0, h - 2));
            let (u, v) = (((fx - ix as f32).clamp(0.0, 1.0) * 256.0) as u32, ((fy - iy as f32).clamp(0.0, 1.0) * 256.0) as u32);
            let i = (iy * w + ix) as usize;
            let c = lerp_px(lerp_px(from[i], from[i + 1], u), lerp_px(from[i + w as usize], from[i + w as usize + 1], u), v);
            line[x as usize * 4..][..4].copy_from_slice(&c.to_le_bytes());
        }
    }
}

/// One in a picture of its own.
pub fn on(pm: &mut tiny_skia::Pixmap, p: &Piece) {
    let (w, h) = (pm.width() as i32, pm.height() as i32);
    on_bytes(pm.data_mut(), w as usize, (0, 0), [0, 0, w, h], |s| p.paint(s));
}
pub(crate) fn on_bytes(px: &mut [u8], stride: usize, at: (i32, i32), clip: [i32; 4], f: impl FnOnce(&mut Sheet)) {
    // SAFETY: the same bytes, four each; a pixmap's are only as aligned as its allocator
    // leaves them, which is checked.
    let (head, px, tail) = unsafe { px.align_to_mut::<u32>() };
    if head.is_empty() && tail.is_empty() && clip[0] < clip[2] && clip[1] < clip[3] {
        f(&mut Sheet { px, stride, at, clip });
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Behind, Recipe};
    use super::*;

    const W: usize = 700;
    const H: usize = 300;
    fn behind(light: bool) -> Behind {
        let px: Vec<u32> = (0..W * H).map(|i| ((i as u32).wrapping_mul(2_654_435_761) >> 9 & 0x3f3f3f) + ((i % W) as u32 / 4 | ((i / W) as u32 / 2) << 8) | 0xff00_0000).collect();
        Behind::of(&px, (W, H), (0, 0), 1.25, &Recipe { light, ..Recipe::default() }, None)
    }
    fn piece(x: f32, y: f32, w: f32, h: f32, look: Look) -> Piece {
        Piece { block: Block::of(RectF::new(x, y, w, h), Radius::all(16.0)), look, scale: 1.25, spread: 1.0, turn: 0.0, rest: Look::clear(look.light).dye, there: 1.0, touch: None, seen: None, on: None, chosen: 1.0 }
    }
    fn painted(p: &Piece, b: &Behind, clips: &[[i32; 4]]) -> Vec<u32> {
        let mut px = b.deep.clone();
        for c in clips {
            p.paint(&mut Sheet { px: &mut px, stride: W, at: (0, 0), clip: *c });
        }
        px
    }

    /// The row where one is is told by its fill, and not only by the line around it, on a dark pane
    /// however light what is behind makes it; and light words read on it.
    #[test]
    fn a_chosen_row_is_told_by_its_fill() {
        let veil = OWN.of(Veil::Raised, false, 1.0);
        for seen in 10..=100u8 {
            let look = Look { what: What::Chosen, ..Look::dyed(veil, false) }.under_words(f32::from(seen));
            let [r, g, b, a] = look.pool([seen; 2], 1.0).dye;
            let pane = Color::rgb(seen, seen, seen);
            let row = laid(Color { r, g, b, a }, pane);
            let (told, reads) = (crate::theme::contrast(row, pane), crate::theme::contrast(Color::hex(0xf1f4fa), row));
            assert!(told >= 1.45 && reads >= 4.5, "{seen}: {row:?}, {told:.2} from the pane, words at {reads:.2}");
        }
    }

    /// Half of a pane over a white window and half over something dark: the row is told by its fill
    /// from both of them, and words read on both.
    #[test]
    fn a_chosen_row_is_told_over_a_half_of_each() {
        let look = Look { what: What::Chosen, ..Look::dyed(OWN.of(Veil::Raised, false, 1.0), false) };
        for (dark, bright) in [(8u8, 78u8), (16, 90), (24, 102)] {
            assert_eq!((Place::of([dark; 2]), Place::of([bright; 2]), Place::of([dark, bright])), (Place::Dark, Place::Light, Place::Both));
            let [r, g, b, a] = look.under_words(f32::from(bright)).pool([dark, bright], 1.0).dye;
            for seen in [dark, bright] {
                let pane = Color::rgb(seen, seen, seen);
                let row = laid(Color { r, g, b, a }, pane);
                let (told, reads) = (crate::theme::contrast(row, pane), crate::theme::contrast(Color::hex(0xf1f4fa), row));
                assert!(told >= 1.25 && reads >= 4.5, "{seen}: {row:?}, {told:.2} from the pane, words at {reads:.2}");
            }
        }
    }

    /// However it is parted it is the same picture: what is painted again of one that did not
    /// change leaves it as it was.
    #[test]
    fn in_parts_it_is_the_same_piece() {
        let whole = [0, 0, W as i32, H as i32];
        for light in [false, true] {
            let b = behind(light);
            for look in [Look::clear(light), Look::dyed(Color::hex(0x2f6fe0), light), Look { cast: Cast::Groove, ..Look::clear(light) }] {
                let touch = Some(Touch { at: (150.0, 60.0), near: 0.7, give: 0.4, from: Some((80.0, 50.0)) });
                for p in [piece(40.0, 30.0, 256.0, 64.0, look), Piece { spread: 0.4, touch, ..piece(40.25, 30.5, 256.0, 64.0, look) }, Piece { there: 0.3, ..piece(40.0, 30.0, 40.0, 40.0, look) }] {
                    let one = painted(&p, &b, &[whole]);
                    let parts = [[0, 0, 71, 50], [71, 0, W as i32, 50], [0, 50, 200, H as i32], [200, 50, W as i32, H as i32]];
                    assert!(one == painted(&p, &b, &parts), "{light} {look:?}");
                    assert!(one != b.deep);
                }
            }
        }
    }

    /// As long as it is, its ends are the same and are worked out once.
    #[test]
    fn a_longer_one_is_not_worked_out_again() {
        let b = behind(false);
        let made = || SHELF.with_borrow(|s| s.made);
        let look = Look::dyed(Color::hex(0x60a5fa), false);
        painted(&piece(20.0, 20.0, 100.0, 60.0, look), &b, &[[0, 0, W as i32, H as i32]]);
        let was = made();
        for w in [120.0, 300.0, 500.0] {
            painted(&piece(20.0 + w / 10.0, 40.0, w, 60.0, look), &b, &[[0, 0, W as i32, H as i32]]);
        }
        assert_eq!(made(), was);
    }

    /// What one costs in a frame: `-- --ignored --nocapture what_a_piece_costs`.
    #[test]
    #[ignore = "prints times"]
    fn what_a_piece_costs() {
        let b = behind(false);
        let mut px = b.deep.clone();
        let blue = Color::hex(0x60a5fa);
        let touch = Some(Touch { at: (150.0, 60.0), near: 1.0, ..Touch::default() });
        let tile = |look| piece(40.0, 30.0, 206.0, 80.0, look);
        for (what, p) in [
            ("a tile", tile(Look::clear(false))),
            ("a tile that is on", tile(Look::dyed(blue, false))),
            ("a wide one", piece(40.0, 30.0, 430.0, 80.0, Look::clear(false))),
            ("a tile with the pointer", Piece { touch, ..tile(Look::clear(false)) }),
            ("a tile that changes", Piece { spread: 0.5, ..tile(Look::dyed(blue, false)) }),
            ("a button", piece(40.0, 30.0, 60.0, 60.0, Look::clear(false))),
        ] {
            let mut paint = || p.paint(&mut Sheet { px: &mut px, stride: W, at: (0, 0), clip: [0, 0, W as i32, H as i32] });
            SHELF.with_borrow_mut(|s| s.all.clear());
            let t = std::time::Instant::now();
            paint();
            let first = t.elapsed().as_secs_f64() * 1e6;
            let t = std::time::Instant::now();
            (0..400).for_each(|_| paint());
            println!("{what}: {:.1} us, the first time {first:.0} us", t.elapsed().as_secs_f64() * 1e6 / 400.0);
        }
    }
}
