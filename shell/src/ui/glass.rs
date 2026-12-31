//! Glass: what a box is made of when the theme says so (`element::Made`).
//!
//! A pane shows what is behind its window, and Wayland does not say what that
//! is: somebody has to put a picture of it here (`put`). The wallpaper is the
//! shell's own (`services::glass_wall`); what is over a window has a picture of
//! that region, for that window of ours, for as long as it is open. Without one
//! a pane is its color, as in any other theme.
//!
//! The pictures are made on other threads. When one comes the engine paints
//! again what is glass and shows it (`turn`), and nothing else.

mod behind;
pub(super) mod halo;
#[cfg(test)]
pub(crate) use halo::without as without_shades;
pub(super) mod ground;
pub(super) mod hands;
pub mod ink;
mod pane;
pub mod lens;
pub mod piece;
#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use super::element::Made;
use super::layout::RectF;
use super::shape::{Outline, Px};
use super::transition::Side;
pub use behind::{ambient, contrast, luminance, Behind, Ground, Lamp, Recipe, Sheet, Shore, Through, Veil, LIMIT};
pub use behind::{deepen, lerp_px, BODY_LABEL, CLEARER, TINT};
pub use halo::Halo;
pub(crate) use behind::rows;
pub use pane::{cut, dim, lens, over, over_at, paint, shadow_of, Canvas, Cut, Lens, Optics, Shape, Slab, Wall, BAND};

impl Recipe {
    /// What the theme in use asks of the glass. None: it is ink.
    pub fn now() -> Option<Self> {
        let s = crate::theme::wears().1;
        if s.material != crate::theme::skin::Material::Glass {
            return None;
        }
        let (dye, much) = crate::theme::dye();
        Some(Self {
            light: crate::theme::is_light(),
            frost: if s.blur > 0.0 { s.blur } else { 0.0 },
            depth: s.opacity,
            tint: ([dye.r, dye.g, dye.b], much),
            glow: s.highlight,
            sharp: crate::theme::contrasted(),
            smoke: s.smoke,
        })
    }
    /// The one of what is read for minutes: with twice the frost.
    pub fn read(self) -> Self {
        Self { frost: (self.frost * 2.0).min(40.0), ..self }
    }
}

// ------------------------------------------------------------ what is behind

struct Kept {
    output: String,
    /// None: the whole output.
    window: Option<String>,
    behind: Arc<Behind>,
}
static KEPT: RwLock<Vec<Kept>> = RwLock::new(Vec::new());
static TURN: AtomicU64 = AtomicU64::new(1);
static WALLS: AtomicU64 = AtomicU64::new(1);

/// Another number each time that a picture comes or goes.
pub fn turn() -> u64 {
    TURN.load(Ordering::Acquire)
}

/// `turn`, and the one of the pictures that are behind everything. Both of the same
/// moment: with a new one of the second and an old one of the first, who looked had seen
/// the wallpaper of the second monitor without knowing it, and its bar kept the one before.
pub(super) fn news() -> (u64, u64) {
    let _still = KEPT.read().unwrap_or_else(|e| e.into_inner());
    (turn(), WALLS.load(Ordering::Acquire))
}

/// What only a theme of glass pays for says so here: a theme of ink never does
/// (`views::settings_bench`).
#[inline(always)]
pub(super) fn costs() {
    #[cfg(test)]
    COSTS.set(COSTS.get() + 1);
}
#[cfg(test)]
thread_local!(pub static COSTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

/// What is there of another theme goes: a pane is its own color until there is one of this.
pub(super) fn forget() {
    let Some(r) = Recipe::now() else { return };
    let mut all = KEPT.write().unwrap_or_else(|e| e.into_inner());
    let (own, old): (Vec<Kept>, Vec<Kept>) = std::mem::take(&mut *all).into_iter().partition(|k| k.behind.is_of(&r));
    *all = own;
    if !old.is_empty() {
        moved(old.iter().any(|k| k.window.is_none()));
    }
    drop(all);
}

/// With the pictures held, so that nobody sees the half of it. `walls`: one of a whole output.
fn moved(walls: bool) {
    if walls {
        WALLS.fetch_add(1, Ordering::Release);
    }
    TURN.fetch_add(1, Ordering::Release);
}

/// An ordinary window is in another place (`services::behind::own`): who paints looks again.
pub fn elsewhere() {
    let all = KEPT.read().unwrap_or_else(|e| e.into_inner());
    moved(false);
    drop(all);
    crate::bus::wake_ui();
}

/// What is behind the panes of `output` from now on: the wallpaper, or only for
/// that `window` of the shell the region it is over. None: nobody knows any more.
/// From any thread.
pub fn put(output: &str, window: Option<&str>, behind: Option<Arc<Behind>>) {
    drop(swap(output, window, behind));
}
/// The same, and what there was.
pub fn swap(output: &str, window: Option<&str>, behind: Option<Arc<Behind>>) -> Option<Arc<Behind>> {
    let mut all = KEPT.write().unwrap_or_else(|e| e.into_inner());
    let at = all.iter().position(|k| k.output == output && k.window.as_deref() == window);
    let mut old = None;
    match (at, behind) {
        (Some(i), Some(b)) if all[i].behind.id == b.id => return None,
        (Some(i), Some(b)) => old = Some(std::mem::replace(&mut all[i].behind, b)),
        (Some(i), None) => old = Some(all.swap_remove(i).behind),
        (None, Some(behind)) => all.push(Kept { output: output.to_owned(), window: window.map(str::to_owned), behind }),
        (None, None) => return None,
    }
    moved(window.is_none());
    drop(all);
    crate::bus::wake_ui();
    old
}

/// The one that window has for itself, whatever it covers.
pub(crate) fn own(output: &str, window: &str) -> Option<Arc<Behind>> {
    let all = KEPT.read().unwrap_or_else(|e| e.into_inner());
    all.iter().find(|k| k.output == output && k.window.as_deref() == Some(window)).map(|k| k.behind.clone())
}

/// What that window has is only for a moment (`Behind::soon`).
pub(crate) fn provisional(output: &str, window: &str) -> bool {
    let all = KEPT.read().unwrap_or_else(|e| e.into_inner());
    all.iter().any(|k| k.output == output && k.window.as_deref() == Some(window) && k.behind.soon)
}

/// What some pane has behind it is not the one of the theme in use, or it is only
/// for a moment: a better one is on its way.
pub(super) fn stale() -> bool {
    let Some(r) = Recipe::now() else { return false };
    let all = KEPT.read().unwrap_or_else(|e| e.into_inner());
    all.iter().any(|k| k.behind.soon || !k.behind.is_of(&r))
}

/// What `window` has behind there (px of the output): its own region if it has
/// all of it, or the wallpaper.
pub fn behind(output: &str, window: &str, area: Px) -> Option<Arc<Behind>> {
    let all = KEPT.read().unwrap_or_else(|e| e.into_inner());
    let of = |w: Option<&str>| all.iter().find(|k| k.output == output && k.window.as_deref() == w).map(|k| &k.behind);
    of(Some(window)).filter(|b| b.covers([area.x0, area.y0, area.x1, area.y1])).or_else(|| of(None)).cloned()
}

/// A pane that is open: who shows what it is over needs to know.
#[derive(Clone, Debug, PartialEq)]
pub struct Want {
    pub output: String,
    pub window: String,
    /// What it takes, on its way and once it is there, px of the output.
    pub area: Px,
    pub scale: f32,
}
static WANTED: Mutex<Vec<Want>> = Mutex::new(Vec::new());
type Told = fn(&Want, bool);
static TOLD: Mutex<Vec<Told>> = Mutex::new(Vec::new());

/// Told of each pane that opens or takes another place (true) and of each that
/// goes (false). On the UI's thread, before it is painted: return at once.
pub fn on_want(f: Told) {
    TOLD.lock().unwrap_or_else(|e| e.into_inner()).push(f);
}
pub fn wanted() -> Vec<Want> {
    WANTED.lock().unwrap_or_else(|e| e.into_inner()).clone()
}
/// The engine: that window takes that place, or none.
fn want(output: &str, window: &str, area: Option<(Px, f32)>) {
    let mut all = WANTED.lock().unwrap_or_else(|e| e.into_inner());
    let at = all.iter().position(|w| w.output == output && w.window == window);
    let (one, open) = match (at, area) {
        (Some(i), Some((area, scale))) if all[i].area == area && all[i].scale == scale => return,
        (_, Some((area, scale))) => {
            let one = Want { output: output.into(), window: window.into(), area, scale };
            match at {
                Some(i) => all[i] = one.clone(),
                None => all.push(one.clone()),
            }
            (one, true)
        }
        (Some(i), None) => (all.swap_remove(i), false),
        (None, None) => return,
    };
    drop(all);
    let told = TOLD.lock().unwrap_or_else(|e| e.into_inner()).clone();
    told.iter().for_each(|f| f(&one, open));
}

/// `want` for as long as it is kept.
pub(super) struct Wanted {
    output: String,
    window: String,
}
impl Wanted {
    pub fn new(output: &str, window: &str) -> Self {
        Self { output: output.into(), window: window.into() }
    }
    pub fn is(&self, output: &str, window: &str) -> bool {
        self.output == output && self.window == window
    }
    pub fn area(&self, area: Px, scale: f32) {
        want(&self.output, &self.window, Some((area, scale)));
    }
}
impl Drop for Wanted {
    fn drop(&mut self) {
        want(&self.output, &self.window, None);
    }
}

/// What a window is painted over: the picture, and where the layout of the
/// window starts on the output.
#[derive(Clone, Debug)]
pub(crate) struct On {
    pub behind: Arc<Behind>,
    pub at: (i32, i32),
    pub scale: f32,
    /// What is painted is seen in a lens: under it there is what is behind as it is.
    pub clear: bool,
    /// What the pane goes for its ink to read, where what is painted does not have it yet.
    pub ground: Option<ground::Under>,
}
impl On {
    /// Px of the window as px of the output.
    pub fn there(&self, r: RectF) -> [i32; 4] {
        [r.x as i32 + self.at.0, r.y as i32 + self.at.1, r.right().ceil() as i32 + self.at.0, r.bottom().ceil() as i32 + self.at.1]
    }
    /// How light the pane is around there, for what is written on it.
    pub fn light(&self, r: RectF) -> f32 {
        // What is around it counts too: the rows of a list are of one ink more often than not.
        const AROUND: i32 = 96;
        let at = self.there(r);
        let near = [at[0] - AROUND, at[1] - AROUND, at[2] + AROUND, at[3] + AROUND];
        self.behind.light_at(at) * 0.5 + self.behind.light_at(near) * 0.5
    }
}

// ---------------------------------------------------------------- a panel

/// The way the light goes in what hangs from that edge.
fn away(edge: Side) -> (f32, f32) {
    match edge {
        Side::Top => (0.0, 1.0),
        Side::Bottom => (0.0, -1.0),
        Side::Left => (1.0, 0.0),
        Side::Right => (-1.0, 0.0),
    }
}

/// An outline as a part of a body. It goes on past the edge it hangs from.
pub(super) fn slab(o: &Outline) -> Slab {
    const ON: f32 = 4096.0;
    let mut s = Slab { x0: o.x0, y0: o.y0, x1: o.x1, y1: o.y1, r: o.r, less: 0.0, rim: 0.0 };
    if o.joint > 0.0 {
        match o.edge {
            Side::Top => s.y0 -= ON,
            Side::Bottom => s.y1 += ON,
            Side::Left => s.x0 -= ON,
            Side::Right => s.x1 += ON,
        }
    }
    s
}

fn wall(o: &Outline) -> Option<Wall> {
    let (x, y) = ((o.x0 + o.x1) * 0.5, (o.y0 + o.y1) * 0.5);
    let (start, mid, in_) = match o.edge {
        Side::Top => (o.y0, x, 1.0),
        Side::Bottom => (o.y1, x, -1.0),
        Side::Left => (o.x0, y, 1.0),
        Side::Right => (o.x1, y, -1.0),
    };
    (o.joint > 0.0).then_some(Wall { out: away(o.edge), at: o.shelf.map(|s| start + s * in_), mid, start })
}

/// As round as `m` is beside `o`, that it comes out of: as `o` until it is as deep as its own
/// corners are.
fn round_of(m: &Outline, o: &Outline) -> f32 {
    o.r + (m.r - o.r) * ((m.x1 - m.x0) / m.r.max(1.0)).clamp(0.0, 1.0)
}
/// `o` hangs from the free side of a bar at a side, whose pieces are `isles`, and not from an
/// edge that goes on for ever: past the end of a piece there is nothing, and its arc went up
/// there as a thorn. It with its corners as the bar has them (`Pane::of`), and its arcs as far
/// as the bar goes with it on that line.
pub(super) fn held(o: Outline, isles: &[Outline]) -> Outline {
    let left = match o.edge {
        Side::Left => true,
        Side::Right => false,
        Side::Top | Side::Bottom => return o,
    };
    /// It starts where the bar ends, or a hair from there.
    const NEAR: f32 = 8.0;
    let at = if left { o.x0 } else { o.x1 };
    let holds = |i: &&Outline| i.edge == o.edge && i.joint > 0.0 && (if left { i.x1 } else { i.x0 } - at).abs() < NEAR;
    let isles: Vec<Outline> = isles.iter().filter(holds).copied().collect();
    let Some(by) = isles.iter().min_by(|a, b| (a.y0.max(o.y0) - a.y1.min(o.y1)).total_cmp(&(b.y0.max(o.y0) - b.y1.min(o.y1)))) else { return o };
    let k = o.joint.min(by.joint);
    if k <= 0.0 {
        return o;
    }
    let o = Outline { r: round_of(&o, by), ..o };
    let slabs: Vec<Slab> = isles.iter().map(slab).chain([slab(&o)]).collect();
    let body = Shape { slabs: &slabs, wall: None, joint: k, hills: false };
    let x = if left { at - 0.5 } else { at + 0.5 };
    // How far past that side the body goes on, on the line where the two meet.
    let past = |from: f32, to: f32| {
        const STEP: f32 = 0.25;
        let n = (k / STEP) as i32;
        (1..=n).find(|i| body.field(x, from + to * *i as f32 * STEP).0.d > 0.0).map_or(k, |i| (i - 1) as f32 * STEP)
    };
    // An arc from an edge that is so much further in ends as far as that. (Not a hair from where
    // it was: half of a pixel of that edge would be seen, from end to end.)
    let back = |h: f32| match k - (k * k - (k - h) * (k - h)).max(0.0).sqrt() {
        _ if h <= 0.0 => -(k + 4.0),
        by if (0.5..2.0).contains(&by) => -2.0,
        by => -by,
    };
    Outline { joint: k, shelf: [back(past(o.y0, -1.0)), back(past(o.y1, 1.0))], ..o }
}

/// How a pane with that outline is painted.
pub(super) struct Pane {
    slabs: Vec<Slab>,
    wall: Option<Wall>,
    joint: f32,
    optics: Optics,
}
impl Pane {
    /// `rim`: as wide as it is now; `rest`: as it is when nothing moves.
    /// `mates`: the other panes of the same window, which it runs into.
    pub fn of(o: &Outline, rim: f32, rest: f32, scale: f32, mates: &[Outline]) -> Self {
        let mut slabs = vec![slab(o)];
        let near = |m: &&Outline| *m != o && m.edge == o.edge && (m.joint > 0.0) == (o.joint > 0.0);
        // One that comes out of its free side has the corners of this one until it is as
        // deep as they are.
        let round = |m: &Outline| match o.edge {
            Side::Left if m.x0 >= o.x1 - 1.0 => round_of(m, o),
            Side::Right if m.x1 <= o.x0 + 1.0 => round_of(m, o),
            _ => m.r,
        };
        slabs.extend(mates.iter().filter(near).map(|m| Slab { less: (o.joint - m.joint).max(0.0), r: round(m), ..slab(m) }));
        // As wide as its corners are round, or what is bent has a crease from each of them.
        slabs.iter_mut().for_each(|s| s.rim = rim.min(s.r.max(4.0 * scale)));
        let widest = slabs.iter().map(|s| s.rim).fold(0.0, f32::max);
        let light = if o.joint > 0.0 { away(o.edge) } else { (0.0, 1.0) };
        let mut optics = Optics { rim: widest, ..Optics::of(rim, scale, light) };
        // It reaches further than it is wider.
        optics.reach *= 1.0 + (rim / rest.max(1.0) - 1.0) * 0.4;
        Self { slabs, wall: wall(o), joint: o.joint, optics }
    }

    /// How strong its shadow and its light are.
    pub fn lit(mut self, shadow: f32, glow: f32, on_bar: bool) -> Self {
        (self.optics.shadow, self.optics.glow, self.optics.shaded) = (shadow, glow.max(0.0), on_bar);
        self
    }

    /// Its light is of that color, and not of the room's.
    pub fn toned(mut self, color: Option<super::Color>) -> Self {
        self.optics.tone = color.map(|c| [c.r, c.g, c.b].map(f32::from));
        self
    }

    pub fn paint(&self, b: &Behind, out: &mut Canvas) {
        let shape = Shape { slabs: &self.slabs, wall: self.wall, joint: self.joint, hills: false };
        paint(b, &shape, &self.optics, out);
    }
}

/// One pixel of `body` for this many, each way: it is frosted, and as smooth
/// when the compositor makes it big again.
pub(super) const COARSE: i32 = 4;
/// The body and nothing else, all over `area` (px of the output), small.
pub(super) fn body(b: &Behind, area: Px, px: &mut [u32], rgba: bool) {
    let size = |v: i32| (v / COARSE).max(1);
    let (w, h) = (size(area.x1 - area.x0), size(area.y1 - area.y0));
    for y in 0..h {
        for x in 0..w {
            let at = |v: i32, most: usize| v.clamp(0, most as i32 - 1) as usize;
            let c = match b.veil {
                Some(v) => u32::from_le_bytes([v.ink[0], v.ink[1], v.ink[2], 255]),
                None => {
                    let (x, y) = (area.x0 + x * COARSE + COARSE / 2 - b.at.0, area.y0 + y * COARSE + COARSE / 2 - b.at.1);
                    b.deep[at(y, b.h) * b.w + at(x, b.w)]
                }
            };
            px[(y * w + x) as usize] = if rgba { c } else { swapped(c) };
        }
    }
}
/// RGBA as BGRA, and back.
pub(crate) fn swapped(p: u32) -> u32 {
    (p & 0xff00_ff00) | (p & 255) << 16 | (p >> 16 & 255)
}

/// The part of a body that is only the picture behind it, in rectangles of whole
/// logical px of the output (`Wl::blur_behind`).
pub(super) fn body_of(o: &Outline, scale: f32) -> Vec<Px> {
    let r = o.r * 0.3;
    let hung = |side: Side| if o.joint > 0.0 && o.edge == side { 0.0 } else { r };
    let whole = |x0: f32, y0: f32, x1: f32, y1: f32| {
        let up = |v: f32| (v / scale).ceil() as i32;
        let down = |v: f32| (v / scale).floor() as i32;
        Px { x0: up(x0), y0: up(y0), x1: down(x1), y1: down(y1) }
    };
    // Its corners are out of the middle one and of the two beside it.
    let (l, t, rt, b) = (hung(Side::Left), hung(Side::Top), hung(Side::Right), hung(Side::Bottom));
    let all = [
        whole(o.x0 + l, o.y0 + t, o.x1 - rt, o.y1 - b),
        whole(o.x0 + o.r, o.y0, o.x1 - o.r, o.y1),
        whole(o.x0, o.y0 + o.r, o.x1, o.y1 - o.r),
    ];
    all.into_iter().filter(|r| !r.is_empty()).collect()
}

/// A box of a tree that is cut into the pane it is on, on `px` (RGBA, rows of
/// `stride`, whose first one is at `at`), where `clip` lets it be.
pub(super) fn cut_box(px: &mut [[u8; 4]], stride: usize, at: (i32, i32), clip: Px, r: RectF, radius: f32, made: Made, c: super::Color) {
    let c = [c.r, c.g, c.b, c.a];
    let what = if made == Made::Gel { Cut::Gel(c) } else { Cut::Well(c) };
    let s = Slab::new(r.x, r.y, r.w, r.h, radius);
    // SAFETY: the same bytes, four each; a pixmap's are only as aligned as its
    // allocator leaves them, which is checked.
    let (head, px, tail) = unsafe { px.align_to_mut::<u32>() };
    if !head.is_empty() || !tail.is_empty() {
        return;
    }
    cut(&mut Canvas { px, stride, at, clip: [clip.x0, clip.y0, clip.x1, clip.y1] }, &s, what, crate::theme::is_light(), 1.0);
}
