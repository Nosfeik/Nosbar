//! View transitions: the engine's take on the web's View Transitions API.
//!
//! An app asks for one with `Effect::Transition { window, transition }` in the
//! same batch of effects as the change (an `update`, a command, a topic). When
//! that window's tree changes, opens or closes, the engine keeps a picture of
//! what was on screen, paints the new state and animates between the two for
//! `Transition::ms` (ease-out). Nothing runs while no transition is active.
//!
//! Elements marked with `Element::transition(name)` (the web's
//! `view-transition-name`) get their own layer: after laying out the old and
//! the new tree the engine pairs them by name and moves/resizes each pair from
//! its old box to its new one (FLIP) while crossfading its content. Named
//! elements without a partner fade in or out, staggered by
//! `Transition::stagger_ms` in document order, and ride the motion of the
//! group they belong to (`Transition::on`, or the whole window). The ones
//! beside a group that is a page (its title, named by what it says) give way
//! to each other: the old one is gone before the new one comes.
//!
//! Units: `Transition` distances are logical pixels; everything the engine
//! keeps (`Layer`, `Part`, rectangles) is in physical screen pixels.

use std::cell::Cell;
use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};
use std::time::{Duration, Instant};

use tiny_skia::{BlendMode, FilterQuality, Paint, Pattern, Pixmap, PixmapMut, SpreadMode, Transform};

use super::crew;
use super::element::{Element, Key};
use super::glass::ink::asks as glass_asks;
use super::glass::lens;
use super::layout::{child_at, Ctx, LNode, RectF};
use super::paint::{hides, paint_bounds, Painter};
use super::state::ViewState;
use super::style::effective;
use super::tween::Spring;
use super::Rect;

/// Default length, like GNOME Shell's popups.
pub const DEFAULT_MS: u32 = 200;
/// Entering elements after this many share the last delay, so a long list
/// does not take ages to show up.
const MAX_STAGGER_STEPS: u32 = 8;
/// How far a name beside a page goes along with it (`Anim::beside`), and the
/// share of the time in which the old one goes; the new one has the rest.
const BESIDE: f32 = 16.0;
const CLEAR: f32 = 0.3;
/// With `Transition::through`, the shares of the time in which the old side is
/// gone, at an even pace, and in which the new one starts: they cross when
/// each is at a third of its opacity.
const LEAVE: f32 = 0.4;
const ENTER: f32 = 0.15;
/// The same on glass, where a page is only what it says: nothing in the new one
/// covers the old one, and two of them at a third are read one through the other.
/// Here they cross when hardly anything is left of either.
const LEAVE_CLEAR: f32 = 0.3;
const ENTER_CLEAR: f32 = 0.25;

/// A side of a box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    #[default]
    Top,
    Bottom,
}

impl Side {
    /// Unit vector from this side toward the middle of the box.
    pub fn inward(self) -> (f32, f32) {
        match self {
            Side::Left => (1.0, 0.0),
            Side::Right => (-1.0, 0.0),
            Side::Top => (0.0, 1.0),
            Side::Bottom => (0.0, -1.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// Crossfade in place.
    Fade,
    /// The new content comes in from `from` and the old one leaves the
    /// opposite way, both fading. `distance` in logical pixels; None = the
    /// size of the group on that axis (a whole page).
    Slide { from: Side, distance: Option<f32> },
}

/// How the next change of a window animates.
#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    pub kind: Kind,
    pub ms: u32,
    /// Delay between named elements that enter (list rows), in document order.
    pub stagger_ms: u32,
    /// Same for the ones that leave (clearing a list); 0 = all at once.
    pub stagger_out_ms: u32,
    /// Named element the kind applies to (the page inside a panel). None =
    /// the whole window. Its old and new pictures are clipped to its box.
    pub group: Option<Key>,
    /// Named boxes that change size (a menu's panel): stretched by their
    /// middle, corners intact (nine-slice), instead of scaled as pictures.
    pub resize: Vec<Key>,
    /// Opening or closing nudge: the window travels with its content
    /// instead of clipping it at its edges (a dialog in the middle of the
    /// screen, not out of the bar).
    pub unclipped: bool,
    /// Two pages of text are never read one over the other, nor is there an
    /// empty one between them: one has almost faded out when the other shows,
    /// or with a slide of the whole page one pushes the other out, opaque.
    /// Nothing inside `group` pairs up.
    pub through: bool,
    /// Something came on its own (a network, a notification): a transition
    /// that is on its way is not cut for it, it goes on with what is new.
    /// Cut, a page would stop half way and melt with itself.
    pub yields: bool,
    /// The group is cut where this named element is, which it passes behind:
    /// on glass nothing covers what is under it.
    pub around: Option<Key>,
    /// What shows only inside of a box (`Element::transition_lens`) does it in a
    /// drop: the end of the box that leads is quicker than the one that follows,
    /// and on its way it is thinner, lifted and clear (`Drops`).
    pub liquid: bool,
}

impl Transition {
    /// Crossfade; named elements move to their new place.
    pub fn fade() -> Self {
        Self { kind: Kind::Fade, ms: DEFAULT_MS, stagger_ms: 0, stagger_out_ms: 0, group: None, resize: Vec::new(), unclipped: false, through: false, yields: false, around: None, liquid: false }
    }
    /// Page change: the new page comes in from `from`.
    pub fn slide(from: Side) -> Self {
        Self { kind: Kind::Slide { from, distance: None }, ..Self::fade() }
    }
    /// Short slide plus fade: a popup coming out of the bar (`from` = the
    /// bar's side) or going back into it (`from` = the opposite side).
    pub fn nudge(from: Side, distance: f32) -> Self {
        Self { kind: Kind::Slide { from, distance: Some(distance) }, ..Self::fade() }
    }
    /// Apply the kind to the element named `group` instead of the window.
    pub fn on(mut self, group: impl Into<Key>) -> Self {
        self.group = Some(group.into());
        self
    }
    pub fn stagger(mut self, ms: u32) -> Self {
        self.stagger_ms = ms;
        self
    }
    /// Named elements that leave go one after another, `ms` apart, and
    /// the ones that enter come once the last one is mostly gone.
    pub fn stagger_out(mut self, ms: u32) -> Self {
        self.stagger_out_ms = ms;
        self
    }
    pub fn ms(mut self, ms: u32) -> Self {
        self.ms = ms;
        self
    }
    /// The group passes behind the element named so (`Transition::around`).
    pub fn around(mut self, name: impl Into<Key>) -> Self {
        self.around = Some(name.into());
        self
    }
    pub fn liquid(mut self) -> Self {
        self.liquid = true;
        self
    }
    /// The named element `name` is a plain box (only background, border
    /// and shadow; its content named apart): when its size changes it
    /// grows or shrinks like a box instead of scaling its picture.
    pub fn resize(mut self, name: impl Into<Key>) -> Self {
        self.resize.push(name.into());
        self
    }
    /// See `Transition::unclipped`.
    pub fn unclipped(mut self) -> Self {
        self.unclipped = true;
        self
    }
    /// How long it takes, with the speed setting.
    pub fn lasts(&self) -> Duration {
        Duration::from_millis(u64::from(scaled_ms(self.ms)))
    }
    /// See `Transition::through`.
    pub fn through(mut self) -> Self {
        self.through = true;
        self
    }
    /// See `Transition::yields`.
    pub fn yielding(mut self) -> Self {
        self.yields = true;
        self
    }
    /// Short description for logs and benchmarks.
    pub fn label(&self) -> String {
        let kind = match self.kind {
            Kind::Fade => "fade".to_string(),
            Kind::Slide { from, distance: None } => format!("slide-from-{from:?}").to_lowercase(),
            Kind::Slide { from, distance: Some(d) } => format!("nudge-from-{from:?}-{d}").to_lowercase(),
        };
        match &self.group {
            Some(g) => format!("{kind}@{g}"),
            None => kind,
        }
    }
}

/// `next` is asked for `window` in a turn that may have asked for another.
pub(crate) fn ask(all: &mut std::collections::HashMap<String, Transition>, window: String, next: Transition) {
    if !(next.yields && all.contains_key(&window)) {
        all.insert(window, next);
    }
}

// ---------------------------------------------------------------- motion setting

/// Ajustes → Animaciones, as the engine sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Full,
    /// Movimiento reducido: everything fades, nothing moves.
    Reduced,
    /// No transitions: changes are instant.
    Off,
}

/// `Motion`, and Ajustes → Animaciones → Velocidad: factor on every duration,
/// in percent. They are the whole process's; of the tests, that run beside
/// each other, each one has its own.
fn set<T>(f: impl FnOnce(&AtomicU8, &AtomicU32) -> T) -> T {
    #[cfg(not(test))]
    {
        static SET: (AtomicU8, AtomicU32) = (AtomicU8::new(0), AtomicU32::new(100));
        f(&SET.0, &SET.1)
    }
    #[cfg(test)]
    {
        thread_local! {
            static SET: (AtomicU8, AtomicU32) = const { (AtomicU8::new(0), AtomicU32::new(100)) };
        }
        SET.with(|s| f(&s.0, &s.1))
    }
}

pub fn set_motion(m: Motion) {
    let m = match m {
        Motion::Full => 0,
        Motion::Reduced => 1,
        Motion::Off => 2,
    };
    set(|motion, _| motion.store(m, Ordering::Relaxed));
}

/// 1.0 = the durations as written; 1.5 slower, 0.6 faster.
pub fn set_duration_factor(f: f32) {
    let pct = if f.is_finite() { (f.clamp(0.25, 4.0) * 100.0 * slowed()).round() as u32 } else { 100 };
    set(|_, duration| duration.store(pct, Ordering::Relaxed));
}

/// Builds for trying things out and test sessions only: `NOSBAR_SLOW=10`, ten times
/// slower, to look at a movement frame by frame.
fn slowed() -> f32 {
    if !cfg!(debug_assertions) && std::env::var_os("NOSBAR_HEADLESS_TEST").is_none() {
        return 1.0;
    }
    std::env::var("NOSBAR_SLOW").ok().and_then(|v| v.parse::<f32>().ok()).map_or(1.0, |v| v.clamp(1.0, 50.0))
}

/// With reduced motion nothing goes anywhere: a fade is only so that a change is
/// not a blink, and it is over before it is looked at.
pub const SHORT: u32 = 60;

/// `ms` with the speed setting applied.
pub fn scaled_ms(ms: u32) -> u32 {
    let ms = (u64::from(ms) * u64::from(set(|_, duration| duration.load(Ordering::Relaxed))) / 100) as u32;
    if motion() == Motion::Reduced { ms.min(SHORT) } else { ms }
}

pub fn motion() -> Motion {
    match set(|motion, _| motion.load(Ordering::Relaxed)) {
        0 => Motion::Full,
        1 => Motion::Reduced,
        _ => Motion::Off,
    }
}

// ---------------------------------------------------------------- clock

thread_local! {
    /// Time of the frame being built (set by the engine once per loop turn).
    static NOW: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Time of the current frame: views and `App::animating` use it so that a
/// whole frame (and the decision to draw another one) sees one instant.
pub fn now() -> Instant {
    NOW.with(|n| n.get()).unwrap_or_else(Instant::now)
}

/// The hour, ms since 1970. In a test that says what time it is (`set_now`) it goes with that: a
/// countdown turned a second between two views of one moment, one time of each twenty-five.
pub fn wall_ms() -> i64 {
    #[cfg(test)]
    if let Some(t) = NOW.with(|n| n.get()) {
        static START: std::sync::OnceLock<(Instant, i64)> = std::sync::OnceLock::new();
        let (at, ms) = *START.get_or_init(|| (Instant::now(), chrono::Utc::now().timestamp_millis()));
        return ms + t.saturating_duration_since(at).as_millis() as i64 - at.saturating_duration_since(t).as_millis() as i64;
    }
    chrono::Utc::now().timestamp_millis()
}

/// Pin the frame clock (the engine each loop turn; tests to step time).
pub fn set_now(t: Option<Instant>) {
    NOW.with(|n| n.set(t));
}

// ---------------------------------------------------------------- easing

/// Cubic ease-out (GNOME's `EASE_OUT_CUBIC`): fast start, soft landing.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub fn lerp_rect(a: RectF, b: RectF, t: f32) -> RectF {
    RectF::new(lerp(a.x, b.x, t), lerp(a.y, b.y, t), lerp(a.w, b.w, t), lerp(a.h, b.h, t))
}

/// Eased progress at `now` of something lasting `dur` that begins `delay`
/// after `start`: 0 before, 1 after.
pub fn progress(start: Instant, delay: Duration, dur: Duration, now: Instant) -> f32 {
    let t = now.saturating_duration_since(start + delay).as_secs_f32();
    if dur.is_zero() {
        return 1.0;
    }
    ease_out(t / dur.as_secs_f32())
}

/// Decides whether the engine wakes up for another frame: only while
/// something moves, never in idle.
#[derive(Clone, Copy, Debug)]
pub struct FrameClock {
    pub interval: Duration,
}

impl FrameClock {
    /// Frame interval: 60 fps, or `NOSBAR_FPS` (30-240).
    pub fn from_env() -> Self {
        let fps = std::env::var("NOSBAR_FPS")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .map_or(60, |f| f.clamp(30, 240));
        Self { interval: Duration::from_secs_f64(1.0 / fps as f64) }
    }
    /// The next wake-up after a frame that began at `frame`.
    pub fn next(&self, frame: Instant, moving: bool) -> Option<Instant> {
        moving.then(|| frame + self.interval)
    }
}

// ---------------------------------------------------------------- pictures

/// A picture at an absolute position (physical screen pixels).
#[derive(Clone)]
pub(crate) struct Layer {
    pub pm: Pixmap,
    pub x: i32,
    pub y: i32,
}

/// Nothing was painted on it. By pieces: a big one is looked at many bytes at a
/// time.
fn blank(pm: &Pixmap) -> bool {
    pm.data().chunks(4096).all(|c| c.iter().fold(0, |any, b| any | b) == 0)
}

impl Layer {
    fn rect(&self) -> RectF {
        RectF::new(self.x as f32, self.y as f32, self.pm.width() as f32, self.pm.height() as f32)
    }
}

/// One named element of a snapshot.
pub(crate) struct Part {
    pub name: Key,
    /// Nearest named ancestor.
    pub parent: Option<Key>,
    /// Border box.
    pub rect: RectF,
    /// None when it is scrolled out or empty.
    pub layer: Option<Layer>,
    /// Viewport of the scroll areas around it.
    pub clip: Option<RectF>,
    /// Keeps its place in the paint order while it moves
    /// (`Element::transition_under`).
    pub under: bool,
    /// The box it only shows inside of, which is its `clip`
    /// (`Element::transition_lens`).
    pub lens: Option<Key>,
    /// It has a lens that goes on by itself (`Element::lens`).
    pub strip: Option<Strip>,
}

/// What an element with a lens is made of, each part by itself: the lens is painted in every
/// frame, where it is then.
pub(crate) struct Strip {
    has: lens::Has,
    /// What is under it, beside it and in it.
    layers: [Layer; 3],
    /// What is in it in the opposite ink, where what the lens shows may ask for it; and how
    /// light the pane is there for what is written on it (`Painter::paint_apart`).
    other: Option<Layer>,
    pane: f32,
    turn: f32,
    seen: Option<u8>,
    on: Option<super::glass::On>,
    /// The content of the element, screen px.
    room: RectF,
    scale: f32,
}

impl Strip {
    fn draw(&self, d: &mut Dst, clip: RectF) {
        let [under, cells, lit] = &self.layers;
        d.blit(under, (0.0, 0.0), 1.0, clip, BlendMode::SourceOver);
        let shape = lens::Shape::of(&self.has, self.room, self.scale).map(|s| s.turned(self.turn).told(self.seen));
        let r = shape.map_or([0.0; 5], |s| [s.at.x, s.at.y, s.at.w, s.at.h, s.up]);
        if d.told(101, [cells, lit], &r, 1.0, clip) {
            return;
        }
        let Some(c) = clip.intersect(&d.only) else { return };
        // The ink in it is the one that what it shows asks for (`Painter::ink_in`).
        let light = crate::theme::is_light();
        let turned = self.other.as_ref().zip(self.on.as_ref()).zip(shape.as_ref()).map_or(0.0, |((_, on), s)| {
            let seen = self.pane + (on.behind.clear_light_at(on.there(s.at)) - self.pane) * s.clear();
            // (At rest it is the one of its row, whatever its light says.)
            (glass_asks(seen, light) - self.turn.round()).abs() * (s.clear() * 3.0).min(1.0)
        });
        let mixed;
        let lit = match &self.other {
            Some(other) if turned >= 1.0 => other,
            Some(other) if turned > 0.0 => {
                mixed = Layer { pm: between(&lit.pm, &other.pm, turned), x: lit.x, y: lit.y };
                &mixed
            }
            _ => lit,
        };
        let (Some(cells), Some(lit)) = (lens::Pic::of(&cells.pm, (cells.x, cells.y)), lens::Pic::of(&lit.pm, (lit.x, lit.y))) else { return };
        let c = [c.x as i32, c.y as i32, c.right() as i32, c.bottom() as i32];
        lens::on(&mut d.pm, d.origin, c, |s| {
            lens::beside(s, &cells, shape.as_ref());
            if let Some(shape) = &shape {
                lens::lay(s, &lit, self.on.as_ref().map(|on| (&*on.behind, on.at)), shape, light);
            }
        });
        d.fresh = false;
    }
}
/// `k` of the way from a picture to another of the same size.
fn between(a: &Pixmap, b: &Pixmap, k: f32) -> Pixmap {
    let (mut out, k) = (a.clone(), (k * 256.0) as u32);
    out.data_mut().iter_mut().zip(b.data()).for_each(|(p, q)| *p = ((u32::from(*p) * (256 - k) + u32::from(*q) * k) >> 8) as u8);
    out
}

/// A window's content split into the root (everything not named) and its
/// named elements, each painted without the named elements inside it.
#[derive(Default)]
pub(crate) struct Snapshot {
    pub root: Option<Layer>,
    pub parts: Vec<Part>,
}

/// Some element below the root has a transition name.
pub fn has_names<M>(el: &Element<M>) -> bool {
    fn rec<M>(el: &Element<M>, root: bool) -> bool {
        if !el.visible {
            return false;
        }
        if !root && el.transition.is_some() {
            return true;
        }
        (0..super::layout::child_count(el)).any(|i| child_at(el, i).is_some_and(|c| rec(c, false)))
    }
    rec(el, true)
}

impl Snapshot {
    /// Everything in it, this far from where it was.
    pub fn shift(&mut self, (x, y): (i32, i32)) {
        if (x, y) == (0, 0) {
            return;
        }
        let by = (x as f32, y as f32);
        for s in self.parts.iter_mut().filter_map(|p| p.strip.as_mut()) {
            s.room = s.room.offset(by);
            s.layers.iter_mut().for_each(|l| (l.x, l.y) = (l.x + x, l.y + y));
            if let Some(on) = &mut s.on {
                on.at = (on.at.0 - x, on.at.1 - y);
            }
        }
        for l in self.root.iter_mut().chain(self.parts.iter_mut().filter_map(|p| p.layer.as_mut())) {
            (l.x, l.y) = (l.x + x, l.y + y);
        }
        for p in &mut self.parts {
            p.rect = p.rect.offset(by);
            p.clip = p.clip.map(|c| c.offset(by));
        }
    }

    /// Only a root picture (a window's last frame).
    pub fn of(layer: Layer) -> Self {
        Self { root: Some(layer), parts: Vec::new() }
    }

    /// Paint a laid-out tree. `offset` turns layout coordinates into screen
    /// ones; `window` is the screen area of the root picture. `full` is the
    /// tree already painted whole (the window's canvas): it is reused as the
    /// root when nothing is named.
    pub fn paint<M>(
        cx: &mut Ctx,
        vs: &ViewState,
        el: &Element<M>,
        node: &LNode,
        offset: (f32, f32),
        window: Rect,
        full: Option<&Pixmap>,
    ) -> Self {
        let mut sketch = Sketch::new(cx, vs, el, node, offset, window, full);
        while sketch.piece(cx, vs, el, node) {}
        sketch.done()
    }
}

/// A snapshot on its way: a picture at a time (`piece`), for the window still
/// shows what it did and the others go on moving.
pub(crate) struct Sketch {
    window: Rect,
    offset: (f32, f32),
    root: Option<Layer>,
    /// The root is not painted yet, and if so with what is named in it.
    todo: Option<bool>,
    /// The rows of it that are.
    rows: u32,
    parts: Vec<Part>,
    /// What is still to be painted of `parts`, the last ones first.
    left: Vec<(usize, Piece)>,
    /// What tells the picture of the root and of each part from any other (`says`).
    says: (u64, Vec<u64>),
    /// What the last strip was painted on.
    scrap: Option<Pixmap>,
    /// What tells what is behind its glass, which is in all of them. None: some ink of it is
    /// on its way, and no picture is like another.
    behind: Option<u64>,
}

/// What tells the pictures of a snapshot from others, by their names.
#[derive(Default)]
pub(crate) struct Says {
    root: u64,
    parts: std::collections::HashMap<Key, u64>,
}

/// What the picture of `el` is made of, without what is named in it. 0: that can't be told
/// (a photo may not be there yet).
fn says<M>(vs: &ViewState, el: &Element<M>, n: &LNode, path: &mut Vec<u32>, inh: &super::style::Inherit, around: [f32; 6], behind: Option<u64>) -> u64 {
    use std::hash::{Hash, Hasher};
    fn rec<M>(vs: &ViewState, el: &Element<M>, n: &LNode, path: &mut Vec<u32>, h: &mut super::hash::FrameHasher) -> bool {
        // (A lens goes on by itself.)
        if matches!(el.kind, super::element::Kind::Image { .. }) || el.lens.is_some() {
            return false;
        }
        super::hash::local_hash(el, vs, path).hash(h);
        // Where the lens of a slider is just now is not in that.
        lens::has(el, path).map(|l| lens::now_of(&l).bits()).hash(h);
        let c = n.clip.unwrap_or_default();
        for r in [n.rect, n.content, c] {
            [r.x, r.y, r.w, r.h].map(f32::to_bits).hash(h);
        }
        (n.visible, n.scroll_max.to_bits(), n.scroll_off.to_bits(), n.children.len()).hash(h);
        n.children.iter().enumerate().all(|(i, cn)| {
            let Some(ce) = child_at(el, i).filter(|c| c.transition.is_none()) else { return true };
            path.push(i as u32);
            let all = rec(vs, ce, cn, path, h);
            path.pop();
            all
        })
    }
    let Some(behind) = behind.filter(|_| vs.mates.is_empty()) else { return 0 };
    let mut h = super::hash::FrameHasher::default();
    behind.hash(&mut h);
    around.map(f32::to_bits).hash(&mut h);
    (inh.color, inh.font as u8, inh.size.to_bits(), inh.weight as u8).hash(&mut h);
    inh.shadow.map(|s| ([s.x, s.y, s.blur, s.spread].map(f32::to_bits), s.color)).hash(&mut h);
    if rec(vs, el, n, path, &mut h) { h.finish().max(1) } else { 0 }
}

/// The picture of a named element: where it is in the tree and what it covers.
struct Piece {
    path: Vec<u32>,
    inh: super::style::Inherit,
    area: RectF,
    /// What there is of it: a big one is painted `STRIP` by `STRIP`.
    begun: Option<Layer>,
    rows: u32,
}

/// Pixels of a picture that are painted at a time, in whole rows: on glass the body of a window
/// takes a turn by itself.
const STRIP: u32 = 350_000;

/// The next strip of `to`, that is at (x, y) of the layout, from its row `rows` on: true when it
/// has all of them.
fn strip(to: &mut Pixmap, rows: &mut u32, scrap: &mut Option<Pixmap>, (x, y): (f32, f32), paint: impl FnOnce(&mut Pixmap, f32, f32)) -> bool {
    let (w, h) = (to.width(), to.height());
    // (In ink a strip costs almost what all of it does.)
    let n = if crate::theme::is_glass() { (STRIP / w).max(16) } else { h };
    if *rows == 0 && h <= n + n / 2 {
        paint(to, x, y);
        return true;
    }
    let n = if h - *rows <= n + n / 2 { h - *rows } else { n };
    // (The memory of the last one: to be given it anew, page by page, is a good part of a strip.)
    let had = scrap.take().filter(|s| (s.width(), s.height()) == (w, n)).map(|mut s| {
        s.data_mut().fill(0);
        s
    });
    let Some(mut some) = had.or_else(|| Pixmap::new(w, n)) else { return true };
    paint(&mut some, x, y + *rows as f32);
    let (line, from) = (w as usize * 4, some.data());
    let to = &mut to.data_mut()[*rows as usize * line..][..from.len()];
    crew::each(crew::bands(to, line, (w * n) as usize), |(row, band)| {
        let len = band.len();
        band.copy_from_slice(&from[row * line..][..len]);
    });
    *scrap = Some(some);
    *rows += n;
    *rows >= h
}

impl Sketch {
    /// What there is to paint of a laid-out tree (`Snapshot::paint`).
    pub fn new<M>(cx: &Ctx, vs: &ViewState, el: &Element<M>, node: &LNode, offset: (f32, f32), window: Rect, full: Option<&Pixmap>) -> Self {
        let mut s = Self { scrap: None, window, offset, root: None, todo: None, rows: 0, parts: Vec::new(), left: Vec::new(), says: Default::default(), behind: Self::behind(cx, vs) };
        let named = has_names(el);
        let full = full.filter(|pm| !named && pm.width() == window.w && pm.height() == window.h);
        match full {
            Some(pm) => s.root = Some(Layer { pm: pm.clone(), x: window.x, y: window.y }),
            None => s.todo = Some(!named),
        }
        if named {
            s.collect(vs, el, node, cx.inherit(), &mut Vec::new(), None, None, None);
            s.left.reverse();
            let at = [window.x as f32, window.y as f32, window.w as f32, window.h as f32, offset.0, offset.1];
            s.says.0 = says(vs, el, node, &mut Vec::new(), &cx.inherit(), at, s.behind);
        }
        s
    }

    fn behind(cx: &Ctx, vs: &ViewState) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let Some(on) = &cx.on else { return Some(0) };
        let mut h = super::hash::FrameHasher::default();
        (on.behind.id, on.at, on.scale.to_bits()).hash(&mut h);
        (!vs.inks.borrow_mut().fades()).then(|| h.finish().max(1))
    }

    /// The big pictures it is going to need are decoded on the side meanwhile.
    pub fn ask<M>(&self, cx: &mut Ctx, el: &Element<M>, n: &LNode) {
        fn rec<M>(cx: &mut Ctx, el: &Element<M>, n: &LNode, view: RectF) {
            let Some(view) = n.bounds.filter(|_| el.visible && n.visible).and_then(|b| b.intersect(&view)) else { return };
            if let super::element::Kind::Image { path, cover } = &el.kind {
                let (w, h) = (n.content.w.round() as u32, n.content.h.round() as u32);
                if w * h > super::images::ICON {
                    cx.images.want(path, w, h, *cover, el.style.image_position.unwrap_or((0.5, 0.5)));
                }
            }
            let Some(view) = n.clip.map_or(Some(view), |c| c.intersect(&view)) else { return };
            for (i, cn) in n.children.iter().enumerate() {
                if let Some(ce) = child_at(el, i) {
                    rec(cx, ce, cn, view);
                }
            }
        }
        let w = rectf(self.window);
        rec(cx, el, n, w.offset((-self.offset.0, -self.offset.1)));
    }

    /// Paints the next picture. False: there is none left.
    pub fn piece<M>(&mut self, cx: &mut Ctx, vs: &ViewState, el: &Element<M>, node: &LNode) -> bool {
        if let Some(whole) = self.todo {
            let window = self.window;
            let at = (window.x as f32 - self.offset.0, window.y as f32 - self.offset.1);
            if self.root.is_none() {
                self.root = Pixmap::new(window.w.max(1), window.h.max(1)).map(|pm| Layer { pm, x: window.x, y: window.y });
            }
            let inh = cx.inherit();
            let done = self.root.as_mut().is_none_or(|root| {
                strip(&mut root.pm, &mut self.rows, &mut self.scrap, at, |pm, x, y| {
                    let mut painter = Painter::new(cx, vs);
                    if whole {
                        painter.paint_region(el, node, pm, x, y);
                    } else {
                        painter.paint_layer(el, node, &inh, &[], pm, x, y);
                    }
                })
            });
            if done {
                self.todo = None;
            }
            return true;
        }
        let Some((i, mut piece)) = self.left.pop() else { return false };
        let area = piece.area;
        let (root, whole) = (el, node);
        let Some((el, n)) = super::layout::element_at(root, &piece.path).zip(super::layout::node_at(whole, &piece.path)) else { return true };
        let new = || Pixmap::new(area.w as u32, area.h as u32).map(|pm| Layer { pm, x: (area.x + self.offset.0) as i32, y: (area.y + self.offset.1) as i32 });
        let Some(mut layer) = piece.begun.take().or_else(new) else { return true };
        let done = strip(&mut layer.pm, &mut piece.rows, &mut self.scrap, (area.x, area.y), |pm, x, y| {
            Painter::new(cx, vs).within(root, whole, &piece.path).paint_layer(el, n, &piece.inh, &piece.path, pm, x, y);
        });
        if !done {
            piece.begun = Some(layer);
            self.left.push((i, piece));
            return true;
        }
        // One that paints nothing itself (a list whose rows are named)
        // keeps no picture: nothing to crossfade on every frame.
        self.parts[i].layer = (!blank(&layer.pm)).then_some(layer);
        self.parts[i].strip = el.lens.and_then(|_| lens::has(el, &piece.path)).and_then(|has| {
            let (x, y) = self.offset;
            let super::paint::Apart { layers, other, pane, turn, seen, behind } = Painter::new(cx, vs).paint_apart(el, n, &piece.inh, &piece.path, area)?;
            let layer = |pm| Layer { pm, x: (area.x + x) as i32, y: (area.y + y) as i32 };
            let on = cx.on.clone().map(|on| super::glass::On { at: (on.at.0 - x as i32, on.at.1 - y as i32), behind: behind.unwrap_or(on.behind), ..on });
            Some(Strip {
                has,
                layers: layers.map(layer),
                other: other.map(layer),
                pane,
                turn,
                seen,
                on,
                room: n.content.offset(self.offset),
                scale: cx.scale.factor(),
            })
        });
        true
    }

    /// What is in `other`, all painted, is not painted again: the window around a page that
    /// goes is the one around the page that comes.
    pub fn like(&mut self, other: &Self) {
        if !other.ready() {
            return;
        }
        if self.todo == Some(false) && self.rows == 0 && self.says.0 != 0 && self.says.0 == other.says.0 {
            (self.root, self.todo) = (other.root.clone(), None);
        }
        let (parts, says) = (&mut self.parts, &self.says.1);
        self.left.retain(|(i, piece)| {
            let same = says[*i] != 0 && piece.rows == 0;
            let Some(k) = other.says.1.iter().position(|s| same && *s == says[*i]) else { return true };
            parts[*i].layer = other.parts[k].layer.clone();
            false
        });
    }

    /// The pictures of `was` that are still what they were go on. `leave`: another one is going
    /// to take from it too.
    pub fn take_from(&mut self, was: &mut Snapshot, said: &Says, leave: bool) {
        let take = |l: &mut Option<Layer>| if leave { l.clone() } else { l.take() };
        if self.todo == Some(false) && self.says.0 != 0 && self.says.0 == said.root && was.root.is_some() {
            (self.root, self.todo) = (take(&mut was.root), None);
        }
        let (parts, says) = (&mut self.parts, &self.says.1);
        self.left.retain(|(i, _)| {
            let part = &mut parts[*i];
            let same = says[*i] != 0 && said.parts.get(&part.name) == Some(&says[*i]);
            let Some(old) = was.parts.iter_mut().find(|p| same && p.name == part.name) else { return true };
            part.layer = take(&mut old.layer);
            false
        });
    }

    pub fn says(&self) -> Says {
        let mut parts = std::collections::HashMap::new();
        for (p, said) in self.parts.iter().zip(&self.says.1) {
            // Two of a name can't be told apart.
            parts.entry(p.name.clone()).and_modify(|s| *s = 0).or_insert(*said);
        }
        Says { root: self.says.0, parts }
    }

    /// Nothing is left to paint.
    pub fn ready(&self) -> bool {
        self.todo.is_none() && self.left.is_empty()
    }

    pub fn done(self) -> Snapshot {
        let mut parts = self.parts;
        // A lens shows through its box; without one there is nothing to see.
        let boxes: Vec<(Key, RectF)> = parts.iter().map(|p| (p.name.clone(), p.rect)).collect();
        parts.retain_mut(|p| {
            let Some(on) = &p.lens else { return true };
            let Some((_, r)) = boxes.iter().find(|(name, _)| name == on) else { return false };
            p.clip = Some(p.clip.map_or(*r, |c| c.intersect(r).unwrap_or(RectF::new(r.x, r.y, 0.0, 0.0))));
            true
        });
        Snapshot { root: self.root, parts }
    }

    /// `on`: the color of the box around it that hides the glass, if one does (`Painter::within`).
    #[allow(clippy::too_many_arguments)]
    fn collect<M>(&mut self, vs: &ViewState, el: &Element<M>, n: &LNode, inh: super::style::Inherit, path: &mut Vec<u32>, clip: Option<RectF>, parent: Option<Key>, on: Option<super::Color>) {
        if !el.visible || !n.visible {
            return;
        }
        let offset = self.offset;
        let shift = |r: RectF| RectF::new(r.x + offset.0, r.y + offset.1, r.w, r.h);
        let mut parent = parent;
        if let (false, Some(name)) = (path.is_empty(), &el.transition) {
            let mut said = 0;
            let bounds = paint_bounds(el, n).and_then(|b| match clip.filter(|_| el.transition_lens.is_none()) {
                Some(c) => b.intersect(&c),
                None => Some(b),
            });
            if let Some(b) = bounds {
                let (x, y) = (b.x.floor(), b.y.floor());
                let area = RectF::new(x, y, (b.right().ceil() - x).max(1.0), (b.bottom().ceil() - y).max(1.0));
                let behind = self.behind.map(|b| on.map_or(b, |c| b ^ (u64::from(u32::from_be_bytes([c.r, c.g, c.b, c.a])) << 8 | 1).wrapping_mul(0x9e37_79b9_7f4a_7c15)));
                said = says(vs, el, n, path, &inh, [area.x, area.y, area.w, area.h, offset.0, offset.1], behind);
                self.left.push((self.parts.len(), Piece { path: path.clone(), inh, area, begun: None, rows: 0 }));
            }
            self.says.1.push(said);
            self.parts.push(Part {
                name: name.clone(),
                parent: parent.clone(),
                rect: shift(n.rect),
                layer: None,
                clip: clip.map(shift),
                under: el.transition_under,
                lens: el.transition_lens.clone(),
                strip: None,
            });
            parent = Some(name.clone());
        }
        let st = effective(el, vs.is_hovered(path), vs.is_pressed(path));
        let inh2 = inh.child(&st);
        let on = if crate::theme::is_glass() && st.made != super::Made::Glass { on.or_else(|| hides(&st)) } else { None };
        let clip2 = match (n.clip, clip) {
            (Some(c), Some(o)) => Some(o.intersect(&c).unwrap_or(RectF::new(c.x, c.y, 0.0, 0.0))),
            (Some(c), None) => Some(c),
            (None, o) => o,
        };
        for (i, cn) in n.children.iter().enumerate() {
            if let Some(ce) = child_at(el, i) {
                path.push(i as u32);
                self.collect(vs, ce, cn, inh2, path, clip2, parent.clone(), on);
                path.pop();
            }
        }
    }
}

/// From the pictures of a tree to those of another, as `Anim::renew` and `Sketch::like` do:
/// the pieces painted, how many there are, and that all are the ones painted from nothing.
#[cfg(test)]
pub(crate) fn renewed<M>(cx: &mut Ctx, vs: &ViewState, was: (&Element<M>, &LNode), is: (&Element<M>, &LNode), window: Rect) -> (usize, usize, bool) {
    let at = (0.0, 0.0);
    let all = |cx: &mut Ctx, s: &mut Sketch, el: &Element<M>, n: &LNode| std::iter::from_fn(|| s.piece(cx, vs, el, n).then_some(())).count();
    let mut first = Sketch::new(cx, vs, was.0, was.1, at, window, None);
    all(cx, &mut first, was.0, was.1);
    let mut whole = Sketch::new(cx, vs, is.0, is.1, at, window, None);
    let many = all(cx, &mut whole, is.0, is.1);
    let mut like = Sketch::new(cx, vs, is.0, is.1, at, window, None);
    like.like(&first);
    let few = all(cx, &mut like, is.0, is.1);
    let said = first.says();
    // (Two take from the ones that were kept: the page that goes and the one that comes.)
    let (mut left, mut taken) = (Sketch::new(cx, vs, is.0, is.1, at, window, None), Sketch::new(cx, vs, is.0, is.1, at, window, None));
    let mut kept = first.done();
    left.take_from(&mut kept, &said, true);
    taken.take_from(&mut kept, &said, false);
    let fewer = all(cx, &mut taken, is.0, is.1).max(all(cx, &mut left, is.0, is.1));
    let same = |a: &Option<Layer>, b: &Option<Layer>| match (a, b) {
        (Some(a), Some(b)) => (a.x, a.y) == (b.x, b.y) && a.pm == b.pm,
        (None, None) => true,
        _ => false,
    };
    let [whole, like, taken, left] = [whole, like, taken, left].map(Sketch::done);
    let as_new = |s: &Snapshot| same(&s.root, &whole.root) && s.parts.len() == whole.parts.len() && s.parts.iter().zip(&whole.parts).all(|(a, b)| same(&a.layer, &b.layer));
    (few.max(fewer), many, as_new(&like) && as_new(&taken) && as_new(&left))
}

/// What a bar on its way in is going to show, decoded on the side before it
/// is there: the pictures of `el` that are out of `view`.
pub(crate) fn ask_ahead<M>(cx: &mut Ctx, el: &Element<M>, n: &LNode, view: RectF) {
    if !el.visible || !n.visible {
        return;
    }
    if let (super::element::Kind::Image { path, cover }, None) = (&el.kind, n.rect.intersect(&view)) {
        let c = n.content;
        cx.images.want(path, c.w.round() as u32, c.h.round() as u32, *cover, el.style.image_position.unwrap_or((0.5, 0.5)));
    }
    for (i, cn) in n.children.iter().enumerate() {
        if let Some(ce) = child_at(el, i) {
            ask_ahead(cx, ce, cn, view);
        }
    }
}

// ---------------------------------------------------------------- pairing

/// Who animates how, by index into the old and new `Snapshot::parts`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// For each new part: the old part with the same name.
    pub matched: Vec<Option<usize>>,
    /// Old parts with no new partner: they fade out.
    pub exiting: Vec<usize>,
    /// Delay of each new part (zero for matched ones).
    pub delay: Vec<Duration>,
}

/// Pair named elements by name (the first old one with each name wins; a
/// repeated name is treated as unpaired). Entering ones get `stagger` more
/// delay each, in document order, up to `MAX_STAGGER_STEPS`.
pub fn plan(old: &[&str], new: &[&str], stagger: Duration) -> Plan {
    let mut used = vec![false; old.len()];
    let mut p = Plan::default();
    let mut entering = 0u32;
    for name in new {
        let found = old
            .iter()
            .enumerate()
            .position(|(i, o)| !used[i] && o == name);
        match found {
            Some(i) => {
                used[i] = true;
                p.matched.push(Some(i));
                p.delay.push(Duration::ZERO);
            }
            None => {
                p.matched.push(None);
                p.delay.push(stagger * entering.min(MAX_STAGGER_STEPS));
                entering += 1;
            }
        }
    }
    p.exiting = (0..old.len()).filter(|&i| !used[i]).collect();
    p
}

// ---------------------------------------------------------------- running transition

/// One transition in progress on a window.
pub(crate) struct Anim {
    pub label: String,
    pub start: Instant,
    dur: Duration,
    kind: Kind,
    through: bool,
    /// `through` on glass: `LEAVE_CLEAR` and `ENTER_CLEAR`.
    clear: bool,
    group: Option<Key>,
    /// `Transition::resize` boxes, and how much of each corner keeps its
    /// shape (physical px, plus the shadow around the box).
    resize: Vec<Key>,
    corner: f32,
    /// Named pairs move to their new box (off with reduced motion).
    morph: bool,
    /// Pictures with nothing under them may fade (needs a compositor: without
    /// one, X only shows fully opaque pixels).
    fade_alone: bool,
    /// `BESIDE` in physical px.
    aside: f32,
    stagger: Duration,
    /// Delay of each leaving part (by index into `plan.exiting`).
    exit_delay: Vec<Duration>,
    stagger_out: Duration,
    /// Parts with nothing opaque under them (by index into the old and new
    /// parts): without a compositor they can't fade, so they only move.
    alone_old: Vec<bool>,
    alone_new: Vec<bool>,
    /// The old side is the frame of an interrupted transition: its root
    /// fades where it is instead of moving again.
    pub still_root: bool,
    /// The new root is transparent (a stack of named cards with no panel
    /// behind): there is no edge to grow, so nothing is clipped to the
    /// interpolated size; the window covers both states all along.
    bare: bool,
    /// The same, because something else cuts it (`ui::morph`).
    boxed: bool,
    /// Screen area of the old and the new content.
    pub from: Rect,
    pub to: Rect,
    old: Snapshot,
    new: Snapshot,
    plan: Plan,
    /// How the old and new root pictures compare.
    root_diff: Diff,
    /// Neither has anything in it: all that shows is named.
    void: bool,
    /// Pixel-identical old and new named pictures (drawn once).
    same: Vec<bool>,
    /// For each leaving part: the new part it is drawn right after.
    exit_after: Vec<Option<usize>>,
    /// Where one frame differs from the next (`changing`).
    busy: Option<Rect>,
    /// Where the last frame is, for the next one to go over it, and what it
    /// was (`told`).
    last: Option<(usize, u64)>,
    /// `Transition::around`, and where that is (screen px).
    around: Option<Key>,
    hole: Option<RectF>,
    /// `Transition::liquid`, and the box of each lens that goes from one place to another.
    liquid: bool,
    drops: Vec<Drops>,
    /// All the rest is where it stays, and so it was painted: only the drop goes on.
    landed: bool,
    /// The window closes when it ends.
    pub closing: bool,
    pub frames: u32,
    /// What `new` is made of, by its pictures (`renew`).
    pub says: Says,
    scratch: Option<Pixmap>,
    /// The same as `new` over what was there meanwhile, that it takes the place of little by
    /// little from then on, in that long (`turns`).
    was: Option<(Layer, Instant, Duration)>,
}

fn same_pixels(a: &Layer, b: &Layer) -> bool {
    a.pm.width() == b.pm.width() && a.pm.height() == b.pm.height() && a.pm.data() == b.pm.data()
}

/// The first and the last pixel of a row that are not the same in another, as
/// long. Many bytes are compared at a time.
pub(super) fn apart(a: &[u8], b: &[u8]) -> Option<(usize, usize)> {
    const PIECE: usize = 256;
    let differ = |i: &usize| a[i * 4..i * 4 + 4] != b[i * 4..i * 4 + 4];
    let mut pieces = a.chunks(PIECE).zip(b.chunks(PIECE));
    let from = pieces.position(|(a, b)| a != b)?;
    let to = pieces.rposition(|(a, b)| a != b).map_or(from, |i| from + 1 + i);
    let end = ((to + 1) * PIECE).min(a.len()) / 4;
    let first = (from * PIECE / 4..end).find(differ)?;
    Some((first, (first..end).rev().find(differ).unwrap_or(first)))
}

/// Two pictures over the same area: identical, or the box where they differ
/// (screen px). The rest is drawn once instead of crossfaded.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Diff {
    /// Different areas: no shortcut.
    Other,
    Same,
    In(RectF),
}

fn diff(a: &Layer, b: &Layer) -> Diff {
    let (w, h) = (a.pm.width() as usize, a.pm.height() as usize);
    if (a.x, a.y, w, h) != (b.x, b.y, b.pm.width() as usize, b.pm.height() as usize) {
        return diff_apart(a, b);
    }
    let (da, db) = (a.pm.data(), b.pm.data());
    let row = |y: usize| &da[y * w * 4..(y + 1) * w * 4] != &db[y * w * 4..(y + 1) * w * 4];
    let Some(y0) = (0..h).find(|&y| row(y)) else {
        return Diff::Same;
    };
    let y1 = (y0..h).rev().find(|&y| row(y)).unwrap_or(y0) + 1;
    let (mut x0, mut x1) = (w, 0);
    for y in y0..y1 {
        let (ra, rb) = (&da[y * w * 4..(y + 1) * w * 4], &db[y * w * 4..(y + 1) * w * 4]);
        // Only out of what is known to differ.
        if let Some((first, _)) = apart(&ra[..x0 * 4], &rb[..x0 * 4]) {
            x0 = first;
        }
        if let Some((_, last)) = apart(&ra[x1 * 4..], &rb[x1 * 4..]) {
            x1 += last + 1;
        }
    }
    Diff::In(RectF::new(
        (a.x + x0 as i32) as f32,
        (a.y + y0 as i32) as f32,
        x1.saturating_sub(x0) as f32,
        (y1 - y0) as f32,
    ))
}

/// `diff` of two pictures that don't cover the same area (a window cut to
/// what it shows, a few pixels wider with one page than with another): where
/// one of them is not, there is nothing.
fn diff_apart(a: &Layer, b: &Layer) -> Diff {
    let ends = |l: &Layer| (l.x + l.pm.width() as i32, l.y + l.pm.height() as i32);
    let ((ax1, ay1), (bx1, by1)) = (ends(a), ends(b));
    // Where both are, and around both.
    let (ix0, ix1) = (a.x.max(b.x), ax1.min(bx1));
    let (ux0, uy0, ux1, uy1) = (a.x.min(b.x), a.y.min(b.y), ax1.max(bx1), ay1.max(by1));
    let px = |l: &Layer, x: i32, y: i32| -> u32 {
        let (lx, ly) = (x - l.x, y - l.y);
        if lx < 0 || ly < 0 || lx >= l.pm.width() as i32 || ly >= l.pm.height() as i32 {
            return 0;
        }
        let i = (ly as usize * l.pm.width() as usize + lx as usize) * 4;
        let d = l.pm.data();
        u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]])
    };
    // The same row of both where both are: one comparison for most rows.
    fn shared(l: &Layer, y: i32, (x0, x1): (i32, i32)) -> Option<&[u8]> {
        let ly = y - l.y;
        if x1 <= x0 || ly < 0 || ly >= l.pm.height() as i32 {
            return None;
        }
        let i = (ly as usize * l.pm.width() as usize + (x0 - l.x) as usize) * 4;
        Some(&l.pm.data()[i..i + (x1 - x0) as usize * 4])
    }
    let differs = |x: i32, y: i32| px(a, x, y) != px(b, x, y);
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for y in uy0..uy1 {
        let inside = shared(a, y, (ix0, ix1)).zip(shared(b, y, (ix0, ix1))).is_some_and(|(ra, rb)| ra == rb);
        let (first, last) = if inside {
            // Only what is beside it can differ.
            let mut sides = (ux0..ix0).chain(ix1..ux1).filter(|&x| differs(x, y));
            let Some(first) = sides.next() else { continue };
            (first, sides.last().unwrap_or(first))
        } else {
            let Some(first) = (ux0..ux1).find(|&x| differs(x, y)) else { continue };
            (first, (first..ux1).rev().find(|&x| differs(x, y)).unwrap_or(first))
        };
        (x0, x1) = (x0.min(first), x1.max(last + 1));
        (y0, y1) = (y0.min(y), y + 1);
    }
    if x1 <= x0 {
        return Diff::Same;
    }
    Diff::In(RectF::new(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32))
}

fn rectf(r: Rect) -> RectF {
    RectF::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32)
}

fn union(a: Rect, b: Rect) -> Rect {
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    let r = (a.x + a.w as i32).max(b.x + b.w as i32);
    let bt = (a.y + a.h as i32).max(b.y + b.h as i32);
    Rect { x, y, w: (r - x).max(1) as u32, h: (bt - y).max(1) as u32 }
}

impl Anim {
    /// `px` converts logical pixels (transition distances) to physical ones.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        t: &Transition,
        px: impl Fn(f32) -> f32,
        now: Instant,
        old: Snapshot,
        new: Snapshot,
        from: Rect,
        to: Rect,
        composited: bool,
        motion: Motion,
    ) -> Self {
        let reduced = motion == Motion::Reduced;
        let kind = match t.kind {
            _ if reduced => Kind::Fade,
            Kind::Slide { from, distance } => Kind::Slide { from, distance: distance.map(&px) },
            k => k,
        };
        let (mut from, mut to) = (from, to);
        if let (true, Kind::Slide { from: side, distance: Some(d) }) = (t.unclipped, kind) {
            // The window covers the way the content travels.
            let (vx, vy) = side.inward();
            let shift = |r: Rect, k: f32| Rect { x: r.x + (vx * d * k).round() as i32, y: r.y + (vy * d * k).round() as i32, ..r };
            if old.root.is_none() && old.parts.is_empty() {
                from = shift(to, -1.0);
            } else if new.root.is_none() && new.parts.is_empty() {
                to = shift(from, 1.0);
            }
        }
        let mut a = Anim {
            label: t.label(),
            start: now,
            dur: t.lasts(),
            kind,
            through: t.through,
            clear: t.through && crate::theme::is_glass(),
            group: t.group.clone(),
            resize: t.resize.clone(),
            corner: px(26.0),
            aside: px(BESIDE),
            morph: !reduced,
            fade_alone: composited,
            // One after the other is a movement too.
            stagger: Duration::from_millis(if reduced { 0 } else { scaled_ms(t.stagger_ms).into() }),
            exit_delay: Vec::new(),
            stagger_out: Duration::from_millis(if reduced { 0 } else { scaled_ms(t.stagger_out_ms).into() }),
            alone_old: Vec::new(),
            alone_new: Vec::new(),
            still_root: false,
            bare: false,
            boxed: false,
            from,
            to,
            old,
            new,
            plan: Plan::default(),
            root_diff: Diff::Other,
            void: false,
            same: Vec::new(),
            exit_after: Vec::new(),
            busy: None,
            last: None,
            around: t.around.clone(),
            hole: None,
            liquid: t.liquid && !reduced && motion != Motion::Off,
            drops: Vec::new(),
            landed: false,
            closing: false,
            frames: 0,
            scratch: None,
            says: Says::default(),
            was: None,
        };
        a.replan();
        a
    }

    fn replan(&mut self) {
        let names = |s: &Snapshot| s.parts.iter().map(|p| p.name.to_string()).collect::<Vec<_>>();
        let (o, mut n) = (names(&self.old), names(&self.new));
        if self.through && self.group.is_some() {
            // Another page: what has the same name in both is not the same.
            for (j, name) in n.iter_mut().enumerate().filter(|(j, _)| self.rides(&self.new, *j)) {
                *name = format!("\0{j}");
            }
        }
        let o: Vec<&str> = o.iter().map(String::as_str).collect();
        let n: Vec<&str> = n.iter().map(String::as_str).collect();
        self.plan = plan(&o, &n, self.stagger);
        // A part that enters inside another one that enters (a toggle's
        // glyph in its pill) comes in with it, not a step later.
        for j in 0..self.new.parts.len() {
            if self.plan.matched[j].is_some() {
                continue;
            }
            let parent = self.new.parts[j].parent.as_ref();
            if let Some(p) = parent.and_then(|name| self.new.parts[..j].iter().rposition(|q| &q.name == name)) {
                if self.plan.matched[p].is_none() {
                    self.plan.delay[j] = self.plan.delay[p];
                }
            }
        }
        self.exit_delay = (0..self.plan.exiting.len() as u32)
            .map(|k| self.stagger_out * k.min(MAX_STAGGER_STEPS))
            .collect();
        if let Some(last) = self.exit_delay.last().filter(|_| !self.stagger_out.is_zero()) {
            // What comes in waits until the last one that leaves is mostly
            // gone (half its time, ~90% with ease-out): the empty list
            // after clearing it doesn't show through the cards.
            let after = *last + self.dur / 2;
            for (d, m) in self.plan.delay.iter_mut().zip(&self.plan.matched) {
                if m.is_none() {
                    *d += after;
                }
            }
        }
        let void = |s: &Snapshot| s.root.as_ref().is_none_or(|l| blank(&l.pm));
        self.void = void(&self.old) && void(&self.new);
        self.alone_old = (0..self.old.parts.len()).map(|i| !covered(&self.old, i)).collect();
        self.alone_new = (0..self.new.parts.len()).map(|i| !covered(&self.new, i)).collect();
        self.bare = self.boxed || !self.new.parts.is_empty() && (self.void || void(&self.new));
        self.root_diff = match (&self.old.root, &self.new.root) {
            (Some(a), Some(b)) => diff(a, b),
            _ => Diff::Other,
        };
        self.same = self
            .plan
            .matched
            .iter()
            .enumerate()
            .map(|(j, m)| {
                m.and_then(|i| Some(same_pixels(self.old.parts[i].layer.as_ref()?, self.new.parts[j].layer.as_ref()?)))
                    .unwrap_or(false)
            })
            .collect();
        let mut new_of_old = vec![None; self.old.parts.len()];
        for (j, m) in self.plan.matched.iter().enumerate() {
            if let Some(i) = *m {
                new_of_old[i] = Some(j);
            }
        }
        self.exit_after = self.plan.exiting.iter().map(|&i| new_of_old[..i].iter().rev().find_map(|j| *j)).collect();
        let there = |s: &Snapshot| self.around.as_ref().and_then(|n| s.parts.iter().find(|p| &p.name == n)).map(|p| p.rect);
        self.hole = there(&self.new).or_else(|| there(&self.old));
        // (One in a page that comes has nowhere to come from: it is not one.)
        let lenses = self.new.parts.iter().filter(|_| self.liquid).filter_map(|p| p.lens.as_ref());
        let boxes = lenses.filter_map(|name| self.new.parts.iter().position(|p| &p.name == name));
        let goes = |j: usize| Some(Drops::new(j, self.old.parts[self.plan.matched[j]?].rect, self.new.parts[j].rect, self.aside / BESIDE));
        self.drops = boxes.filter_map(goes).collect();
        self.landed = false;
        self.busy = self.changing();
        self.last = None;
    }

    /// What it goes from is on `canvas`, pixel by pixel: the first frame, too, is only what
    /// changes.
    pub fn from_shown(&mut self, canvas: &Pixmap) {
        self.last = Some((canvas.data().as_ptr() as usize, 0));
    }

    /// Around everything that changes from one frame to the next (screen
    /// px), with nothing in it when nothing does. None: it may be anywhere.
    fn changing(&self) -> Option<Rect> {
        let (og, ng) = (Self::group_index(&self.old, &self.group), Self::group_index(&self.new, &self.group));
        let paged = og.is_some() && ng.is_some();
        // A group that is only there before or after takes the root with it.
        if !paged && (self.group.is_some() || self.kind != Kind::Fade) || !self.morph || self.from != self.to {
            return None;
        }
        let mut all = match self.root_diff {
            Diff::Same => Vec::new(),
            Diff::In(r) => vec![r],
            Diff::Other => return None,
        };
        // The picture `l` of a box at `a`, with the box at `b`.
        let moved = |l: &Layer, a: RectF, b: RectF| {
            let r = l.rect();
            RectF::new(r.x + b.x - a.x, r.y + b.y - a.y, r.w + (b.w - a.w).max(0.0), r.h + (b.h - a.h).max(0.0))
        };
        // What comes and goes beside a page goes a bit out of its place.
        let out = if paged { self.aside.ceil() } else { 0.0 };
        let around = |r: RectF| RectF::new(r.x - out, r.y - out, r.w + 2.0 * out, r.h + 2.0 * out);
        if let (Some(i), Some(j)) = (og, ng) {
            // It is cut to its box, with everything that comes and goes in it.
            all.extend([self.old.parts[i].rect, self.new.parts[j].rect]);
        }
        for (j, new) in self.new.parts.iter().enumerate() {
            let old = self.plan.matched[j].map(|i| &self.old.parts[i]);
            if paged && (Some(j) == ng || old.is_none() && self.rides(&self.new, j)) {
                continue;
            }
            let (a, b) = (old.and_then(|o| o.layer.as_ref()), new.layer.as_ref());
            let still = self.same[j] && new.strip.is_none()
                && old.is_some_and(|o| o.rect == new.rect && o.clip == new.clip)
                && a.zip(b).is_some_and(|(a, b)| (a.x, a.y) == (b.x, b.y))
                && !self.resize.contains(&new.name);
            if still {
                continue;
            }
            all.extend(a.into_iter().chain(b).map(|l| around(l.rect())));
            if let Some(old) = old {
                all.extend(a.map(|l| moved(l, old.rect, new.rect)));
                all.extend(b.map(|l| moved(l, new.rect, old.rect)));
            }
        }
        all.extend(self.drops.iter().map(Drops::band));
        let leaving = self.plan.exiting.iter().filter(|&&i| !paged || !self.rides(&self.old, i));
        all.extend(leaving.filter_map(|&i| self.old.parts[i].layer.as_ref()).map(|l| around(l.rect())));
        let area = rectf(self.area());
        let least = |f: fn(&RectF) -> f32| all.iter().map(f).fold(f32::MAX, f32::min).floor() - 1.0;
        let most = |f: fn(&RectF) -> f32| all.iter().map(f).fold(f32::MIN, f32::max).ceil() + 1.0;
        let nothing = Rect { x: self.from.x, y: self.from.y, w: 0, h: 0 };
        if all.is_empty() {
            return Some(nothing);
        }
        let (x, y) = (least(|r| r.x), least(|r| r.y));
        let around = RectF::new(x, y, most(RectF::right) - x, most(RectF::bottom) - y).intersect(&area);
        Some(around.map_or(nothing, |r| Rect { x: r.x as i32, y: r.y as i32, w: r.w as u32, h: r.h as u32 }))
    }

    /// The box around the content is drawn, sized and cut apart from it.
    pub fn boxed(&mut self) {
        (self.boxed, self.bare) = (true, true);
    }

    /// What is left of the old content goes this far.
    pub fn shift_old(&mut self, by: (i32, i32)) {
        self.old.shift(by);
        self.from = Rect { x: self.from.x + by.0, y: self.from.y + by.1, ..self.from };
    }

    /// Something changed in what it goes to: `el`, laid out. Only the pictures that are
    /// others are painted.
    pub fn renew<M>(&mut self, cx: &mut Ctx, vs: &ViewState, el: &Element<M>, node: &LNode, offset: (f32, f32), to: Rect) -> Snapshot {
        let mut sketch = Sketch::new(cx, vs, el, node, offset, to, None);
        sketch.take_from(&mut self.new, &self.says, false);
        while sketch.piece(cx, vs, el, node) {}
        self.says = sketch.says();
        sketch.done()
    }

    /// It is over: the pictures of where it went, and what they are of.
    pub fn arrived(self) -> (Snapshot, Says) {
        (self.new, self.says)
    }

    /// The window's content changed on its own while animating (typing, a
    /// fresh list): the new side follows it, the timing stays.
    pub fn set_new(&mut self, new: Snapshot, to: Rect) {
        self.new = new;
        self.to = to;
        self.replan();
    }

    /// It opens, and nothing else is in it.
    pub fn opens(&self) -> bool {
        !self.closing && !self.boxed && self.old.root.is_none() && self.old.parts.is_empty() && self.new.root.is_some()
    }
    /// `new` is what it goes to, over something else behind its glass: it comes in little by little
    /// over the way that is left, so by its end nobody can tell that there was another one.
    pub fn turns(&mut self, new: Snapshot, now: Instant) {
        // (Of less than this it would be seen to change.)
        const LEAST: Duration = Duration::from_millis(100);
        let there = |l: &Layer| (l.x, l.y, l.pm.width(), l.pm.height());
        let was = self.new.root.take().filter(|o| new.root.as_ref().is_some_and(|n| there(n) == there(o)));
        self.was = was.map(|was| (was, now, self.lands().saturating_duration_since(now).max(LEAST)));
        self.new = new;
        self.replan();
    }
    /// How much of the new one there is, 0 to 1.
    fn turned(&self, now: Instant) -> Option<(&Layer, f32)> {
        let (was, since, dur) = self.was.as_ref()?;
        let t = now.saturating_duration_since(*since).as_secs_f32() / dur.as_secs_f32();
        (t < 1.0).then_some((was, t * t * (3.0 - 2.0 * t)))
    }

    pub fn end(&self) -> Instant {
        self.lands().max(self.start + self.drops.iter().map(|d| d.rests).max().unwrap_or_default())
    }
    /// The same without the drop, which goes on for longer.
    fn lands(&self) -> Instant {
        let delay = self.plan.delay.iter().chain(&self.exit_delay).copied().max().unwrap_or_default();
        (self.start + self.dur + delay).max(self.was.as_ref().map_or(self.start, |(_, since, dur)| *since + *dur))
    }

    /// Nothing of it moves any more. The end of the curve is so slow that all
    /// that is left is less than half a pixel, and of a fade less than what a
    /// pixel can say: those frames would all be the last one.
    pub fn done(&self, now: Instant) -> bool {
        let area = self.area();
        let way = area.w.max(area.h).max(255) as f32;
        now >= self.lands() - self.dur.mul_f32((0.5 / way).cbrt()) && self.drops.iter().all(|d| now >= self.start + d.rests)
    }

    /// It goes on instead of `next` (`Transition::yields`).
    pub fn outlasts(&self, next: &Transition, now: Instant) -> bool {
        next.yields && !self.closing && !self.done(now)
    }

    /// Window area during the transition: big enough for both states.
    pub fn area(&self) -> Rect {
        union(self.from, self.to)
    }

    pub fn progress(&self, now: Instant) -> f32 {
        progress(self.start, Duration::ZERO, self.dur, now)
    }

    /// `progress` of what leaves `delay` after the start, and of what comes.
    fn leaving(&self, delay: Duration, now: Instant) -> f32 {
        if !self.through || self.pushes() {
            return progress(self.start, delay, self.dur, now);
        }
        let t = now.saturating_duration_since(self.start + delay).as_secs_f32() / self.dur.as_secs_f32().max(f32::EPSILON);
        (t / if self.clear { LEAVE_CLEAR } else { LEAVE }).min(1.0)
    }
    fn coming(&self, delay: Duration, now: Instant) -> f32 {
        let wait = if self.through && !self.pushes() { self.dur.mul_f32(if self.clear { ENTER_CLEAR } else { ENTER }) } else { Duration::ZERO };
        progress(self.start, wait + delay, self.dur - wait, now)
    }

    /// How far along (0..=1) is what leaves or comes beside the page, `delay`
    /// after its turn, and how far from its place.
    fn beside(&self, leaves: bool, delay: Duration, now: Instant) -> (f32, (f32, f32)) {
        let first = self.dur.mul_f32(CLEAR);
        let (q, way) = if leaves {
            let q = progress(self.start, delay, first, now);
            (q, q)
        } else {
            let q = progress(self.start, first + delay, self.dur - first, now);
            (q, q - 1.0)
        };
        let (x, y) = if let Kind::Slide { from, .. } = self.kind { from.inward() } else { (0.0, 0.0) };
        let by = (self.aside * way).round();
        (q, (x * by, y * by))
    }

    /// Each page beside the other one, `Transition::through`.
    pub fn pushes(&self) -> bool {
        self.through && matches!(self.kind, Kind::Slide { distance: None, .. })
    }

    /// A page goes and another one comes, inside of a box: that is what is looked at,
    /// and not what moves by itself in it meanwhile.
    pub fn turns_page(&self) -> bool {
        self.pushes() || self.clear && self.group.is_some()
    }

    /// Offsets of the old and the new side of the group at `p`.
    fn offsets(&self, p: f32, extent: RectF) -> ((f32, f32), (f32, f32)) {
        match self.kind {
            Kind::Fade => ((0.0, 0.0), (0.0, 0.0)),
            Kind::Slide { from, distance } => {
                let (vx, vy) = from.inward();
                let d = distance.unwrap_or(if vx != 0.0 { extent.w } else { extent.h }).round();
                // Whole pixels: text stays sharp while it moves, and the new
                // side follows the old one exactly `d` behind (no seam).
                let old = ((vx * d * p).round(), (vy * d * p).round());
                let new = (old.0 - vx * d, old.1 - vy * d);
                (old, new)
            }
        }
    }

    /// Does part `i` of `snap` live inside the transition group?
    fn rides(&self, snap: &Snapshot, i: usize) -> bool {
        let Some(group) = &self.group else { return true };
        let mut parent = snap.parts[i].parent.clone();
        while let Some(name) = parent {
            if &name == group {
                return true;
            }
            parent = snap.parts.iter().find(|p| p.name == name).and_then(|p| p.parent.clone());
        }
        false
    }

    fn group_index(snap: &Snapshot, group: &Option<Key>) -> Option<usize> {
        let g = group.as_ref()?;
        snap.parts.iter().position(|p| &p.name == g)
    }

    /// The frame at `now`, covering `area()`.
    #[cfg(test)]
    pub fn compose(&mut self, now: Instant) -> Option<Pixmap> {
        Some(self.compose_into(now, None)?.0)
    }

    /// `compose` into `reuse` (the previous frame) when it has the size.
    /// Also where it differs from it (screen px).
    pub fn compose_into(&mut self, now: Instant, mut reuse: Option<Pixmap>) -> Option<(Pixmap, Rect)> {
        let area = self.area();
        let mut only = area;
        let said = self.told(now);
        let here = |pm: &Pixmap| pm.data().as_ptr() as usize;
        if let Some(pm) = reuse.take_if(|pm| self.last == Some((here(pm), said)) && (pm.width(), pm.height()) == (area.w, area.h)) {
            // The end of a slow curve: what shows is this frame already.
            self.frames += 1;
            return Some((pm, Rect { w: 0, h: 0, ..area }));
        }
        let (mut out, again) = match reuse {
            Some(pm) if pm.width() == area.w && pm.height() == area.h => {
                if let Some(busy) = self.busy.filter(|_| self.last.is_some_and(|l| l.0 == here(&pm))) {
                    only = self.drops.iter().filter(|_| self.landed).map(Drops::band).reduce(union_f).and_then(|b| b.intersect(&rectf(busy))).map_or(busy, |b| Rect {
                        x: b.x as i32,
                        y: b.y as i32,
                        w: b.w as u32,
                        h: b.h as u32,
                    });
                }
                (pm, true)
            }
            _ => (Pixmap::new(area.w, area.h)?, false),
        };
        // By rows: each piece is near the processor from the first picture to the last, and some
        // are made by others (`crew`).
        let stride = area.w as usize * 4;
        let (left, top) = ((only.x - area.x) as usize * 4, (only.y - area.y) as usize);
        let rows = &mut out.data_mut()[top * stride..(top + only.h as usize) * stride];
        let px = only.w as usize * only.h as usize;
        let light = crate::theme::is_light();
        let all = if self.is_alone() { vec![(0, rows)] } else { crew::bands(rows, stride, px) };
        let mut scratch = self.scratch.take().filter(|_| all.len() == 1);
        let this = &*self;
        let again = again && !self.copies_all(rectf(only), now);
        let make = |(y, rows): (usize, &mut [u8]), scratch: &mut Option<Pixmap>| {
            if again {
                rows.chunks_exact_mut(stride).for_each(|row| row[left..left + only.w as usize * 4].fill(0));
            }
            let y = area.y + (top + y) as i32;
            let h = (rows.len() / stride) as u32;
            let Some(pm) = PixmapMut::from_bytes(rows, area.w, h) else { return };
            let only = rectf(Rect { x: only.x, y, w: only.w, h });
            this.draw_all(&mut Dst { pm, origin: (area.x, y), scratch, only, fresh: true, hole: None, said: None, light }, now);
        };
        if all.len() == 1 {
            all.into_iter().for_each(|rows| make(rows, &mut scratch));
        } else {
            crew::each(all, |rows| make(rows, &mut None));
        }
        self.scratch = scratch;
        if !self.fade_alone {
            // Without a compositor X only shows fully opaque pixels: a
            // crossfade that rounds to 254 must not punch holes.
            for px in out.data_mut().chunks_exact_mut(4) {
                if px[3] >= 248 {
                    px[3] = 255;
                }
            }
        }
        self.frames += 1;
        self.last = Some((here(&out), said));
        self.landed = now >= self.lands();
        Some((out, only))
    }

    /// What tells the frame at `now` from another one.
    fn told(&self, now: Instant) -> u64 {
        use std::hash::Hasher;
        let (mut none, area) = (Pixmap::new(1, 1).expect("a pixel"), self.area());
        let mut d = Dst { pm: none.as_mut(), origin: (area.x, area.y), scratch: &mut None, only: rectf(area), fresh: true, hole: None, said: Some(Default::default()), light: crate::theme::is_light() };
        self.draw_all(&mut d, now);
        d.said.map_or(0, |h| h.finish())
    }

    /// The first thing that is drawn is the window behind it all, as it is: nothing is left of
    /// what there was in `only`.
    fn copies_all(&self, only: RectF, now: Instant) -> bool {
        let within = |r: RectF| r.x <= only.x && r.y <= only.y && r.right() >= only.right() && r.bottom() >= only.bottom();
        let root = self.new.root.as_ref().filter(|_| self.group.is_some() && !self.void && matches!(self.root_diff, Diff::Same | Diff::In(_)));
        root.is_some_and(|r| within(r.rect())) && self.old.root.is_some() && within(self.at(now).screen)
    }

    /// A part with a lens is where it is at the moment it is asked, and only this thread knows.
    fn is_alone(&self) -> bool {
        self.new.parts.iter().any(|p| p.strip.is_some())
    }

    fn draw_all(&self, d: &mut Dst, now: Instant) {
        let at = self.at(now);
        self.draw_root(d, &at);
        // Leaving parts keep their place in the old order: right over the
        // part that was before them and stays (over their box, if it was
        // theirs), under the rest.
        self.draw_exiting(d, &at, now, Some(None), None);
        // Elements that move go over all the others (the indicator of the
        // focused workspace flies over the other buttons), and the named
        // ones inside them go along, over them (the text of a music card
        // that grows). Not a box behind its rows (a selection): over them
        // it would cover the rows it passes and the one it lands on.
        let moves = |j: usize| {
            self.morph
                && Some(j) != at.ng
                && !self.new.parts[j].under
                && self.plan.matched[j].is_some_and(|i| {
                    let (a, b) = (self.old.parts[i].rect, self.new.parts[j].rect);
                    (a.x - b.x).abs() > 0.5 || (a.y - b.y).abs() > 0.5
                })
        };
        let moving = |j: usize| {
            let parts = &self.new.parts;
            if parts[j].lens.is_some() {
                return true;
            }
            let mut k = Some(j);
            while let Some(i) = k {
                if moves(i) {
                    return true;
                }
                k = parts[i].parent.as_ref().and_then(|p| parts[..i].iter().rposition(|q| &q.name == p));
            }
            false
        };
        // A part that leaves from inside one that moves (the volume row of
        // a music card that shrinks and moves) goes over it too: under it,
        // the card would cover the row from the first frame.
        let old = &self.old.parts;
        let inside_moving: Vec<bool> = self
            .plan
            .exiting
            .iter()
            .zip(&self.exit_after)
            .map(|(&i, after)| {
                // Only after a part that moves: it is drawn right after it.
                if !after.is_some_and(moving) {
                    return false;
                }
                let mut parent = old[i].parent.clone();
                while let Some(name) = parent {
                    let Some(a) = old.iter().position(|p| p.name == name) else { break };
                    if self.plan.matched.iter().position(|m| *m == Some(a)).is_some_and(moving) {
                        return true;
                    }
                    parent = old[a].parent.clone();
                }
                false
            })
            .collect();
        let n = self.new.parts.len();
        for j in 0..n {
            if !moving(j) {
                self.draw_part(d, &at, j, now);
            }
            self.draw_exiting(d, &at, now, Some(Some(j)), Some((&inside_moving, false)));
        }
        for j in (0..n).filter(|&j| moving(j)) {
            self.draw_part(d, &at, j, now);
            self.draw_exiting(d, &at, now, Some(Some(j)), Some((&inside_moving, true)));
        }
    }

    /// Where everything stands at `now`.
    fn at(&self, now: Instant) -> At {
        let p = self.progress(now);
        let screen = if self.bare { rectf(self.area()) } else { lerp_rect(rectf(self.from), rectf(self.to), p) };
        // Group: the window, or a named element.
        let og = Self::group_index(&self.old, &self.group);
        let ng = Self::group_index(&self.new, &self.group);
        let group_rect = match (og, ng) {
            (Some(i), Some(j)) => lerp_rect(self.old.parts[i].rect, self.new.parts[j].rect, p),
            (None, Some(j)) => self.new.parts[j].rect,
            (Some(i), None) => self.old.parts[i].rect,
            (None, None) => screen,
        };
        let group_clip = group_rect.intersect(&screen).unwrap_or(RectF::new(0.0, 0.0, 0.0, 0.0));
        let (leave, enter) = (self.leaving(Duration::ZERO, now), self.coming(Duration::ZERO, now));
        let (mut old_off, mut new_off) = (self.offsets(leave, group_rect).0, self.offsets(enter, group_rect).1);
        if self.through {
            // Each page goes with the corner of the box it is in.
            let along = |off: &mut (f32, f32), own: Option<RectF>| {
                if let Some(r) = own {
                    let by = slid(r, group_rect, 1.0);
                    *off = (off.0 + by.0, off.1 + by.1);
                }
            };
            along(&mut old_off, og.map(|i| self.old.parts[i].rect));
            along(&mut new_off, ng.map(|j| self.new.parts[j].rect));
        }
        let has_old_side = if self.group.is_some() { og.is_some() } else { self.old.root.is_some() };
        let has_new_side = if self.group.is_some() { ng.is_some() } else { self.new.root.is_some() };
        let since = now.saturating_duration_since(self.start);
        At { now, p, leave, enter, screen, group_rect, group_clip, old_off, new_off, og, ng, has_old_side, has_new_side, since }
    }

    fn alone(&self, a: f32) -> f32 {
        if self.fade_alone { a } else { 1.0 }
    }

    fn old_alpha(&self, at: &At, p: f32) -> f32 {
        match at.has_new_side {
            true if self.pushes() => 1.0,
            true => 1.0 - p,
            false => self.alone(1.0 - p),
        }
    }

    fn new_alpha(&self, at: &At) -> f32 {
        match at.has_old_side {
            true if self.pushes() => 1.0,
            true => at.enter,
            false => self.alone(at.enter),
        }
    }

    /// The root pictures.
    fn draw_root(&self, d: &mut Dst, at: &At) {
        if self.void {
            return;
        }
        let p = at.p;
        if self.group.is_none() {
            let old_off = if self.still_root { (0.0, 0.0) } else { at.old_off };
            match (&self.old.root, &self.new.root) {
                (Some(o), Some(n)) if self.kind == Kind::Fade => d.root(o, n, self.root_diff, p, at.group_clip),
                (Some(o), Some(n)) => self.swap(d, at, o, n, old_off, at.group_clip),
                (Some(o), None) => d.blit(o, old_off, self.old_alpha(at, at.leave), at.group_clip, BlendMode::SourceOver),
                (None, Some(n)) => match self.turned(at.now) {
                    Some((was, k)) => d.turn(was, n, k, at.new_off, self.new_alpha(at), at.group_clip),
                    None => d.blit(n, at.new_off, self.new_alpha(at), at.group_clip, BlendMode::SourceOver),
                },
                (None, None) => {}
            }
        } else {
            match (&self.old.root, &self.new.root) {
                (Some(o), Some(n)) => d.root(o, n, self.root_diff, p, at.screen),
                (Some(o), None) => d.blit(o, (0.0, 0.0), self.alone(1.0 - p), at.screen, BlendMode::SourceOver),
                (None, Some(n)) => d.blit(n, (0.0, 0.0), self.alone(p), at.screen, BlendMode::SourceOver),
                (None, None) => {}
            }
        }
    }

    /// The old page and the new one.
    fn swap(&self, d: &mut Dst, at: &At, old: &Layer, new: &Layer, old_off: (f32, f32), clip: RectF) {
        if self.through {
            let there = |l: &Layer, off: (f32, f32)| l.rect().offset(off);
            // Side by side: nothing is drawn yet where the second one goes.
            let apart = d.fresh && there(old, old_off).intersect(&there(new, at.new_off)).is_none();
            d.blit(old, old_off, self.old_alpha(at, at.leave), clip, BlendMode::SourceOver);
            d.fresh |= apart;
            d.blit(new, at.new_off, self.new_alpha(at), clip, BlendMode::SourceOver);
        } else {
            d.crossfade(old, new, old_off, at.new_off, 1.0, 1.0, at.p, clip);
        }
    }

    /// Leaving parts, each one at its own pace with `stagger_out`: all of
    /// them (`only` None), or the ones drawn right after new part `only`
    /// (`Some(None)`: before the first one); with `inside`, only those whose
    /// flag (by index into `plan.exiting`) is the one given.
    fn draw_exiting(&self, d: &mut Dst, at: &At, now: Instant, only: Option<Option<usize>>, inside: Option<(&[bool], bool)>) {
        for (k, &i) in self.plan.exiting.iter().enumerate() {
            if only.is_some_and(|after| self.exit_after[k] != after) {
                continue;
            }
            if inside.is_some_and(|(flags, want)| flags[k] != want) {
                continue;
            }
            let part = &self.old.parts[i];
            let Some(l) = &part.layer else { continue };
            let q = self.leaving(self.exit_delay[k], now);
            d.hole = self.hole.filter(|_| Some(i) == at.og || self.group.is_some() && self.rides(&self.old, i));
            if Some(i) == at.og {
                d.blit(l, at.old_off, self.old_alpha(at, at.leave), at.group_clip, BlendMode::SourceOver);
                continue;
            }
            let rides = self.rides(&self.old, i);
            if !rides && at.paged() {
                let (q, off) = self.beside(true, self.exit_delay[k], now);
                let clip = part.clip.map_or(at.screen, |c| c.intersect(&at.screen).unwrap_or_default());
                d.blit(l, off, 1.0 - q, clip, BlendMode::SourceOver);
                continue;
            }
            let (off, clip) = if rides {
                (if self.through { at.old_off } else { self.offsets(q, at.group_rect).0 }, at.group_clip)
            } else {
                ((0.0, 0.0), at.screen)
            };
            let clip = part.clip.map_or(clip, |c| c.offset(off).intersect(&clip).unwrap_or_default());
            let alpha = if rides && self.pushes() {
                self.old_alpha(at, q)
            } else if !self.fade_alone && self.alone_old[i] {
                // Nothing under it: it moves away whole and goes at the end.
                if q < 1.0 { 1.0 } else { 0.0 }
            } else {
                let base = if rides && !self.through { self.old_alpha(at, q) } else { 1.0 };
                base * (1.0 - q)
            };
            d.blit(l, off, alpha, clip, BlendMode::SourceOver);
        }
    }

    /// New part `j` at `at`.
    fn draw_part(&self, d: &mut Dst, at: &At, j: usize, now: Instant) {
        d.hole = self.hole.filter(|_| Some(j) == at.ng || self.group.is_some() && self.rides(&self.new, j));
        self.draw_there(d, at, j, now);
        d.hole = None;
    }
    fn draw_there(&self, d: &mut Dst, at: &At, j: usize, now: Instant) {
        let part = &self.new.parts[j];
        let p = at.p;
        if let (Some(s), Some(i)) = (&part.strip, self.plan.matched[j]) {
            // It stays where it is and its lens goes on (one that moves is a picture as any).
            if self.old.parts[i].rect == part.rect {
                return s.draw(d, viewports(&self.old.parts[i], part, p, at.screen));
            }
        }
        let here = |d: &&Drops| d.part == j || part.lens.as_ref() == Some(&self.new.parts[d.part].name);
        if let (Some(drop), Some(l)) = (self.drops.iter().find(here), &part.layer) {
            let (rect, up) = drop.at(now.saturating_duration_since(self.start));
            if j == drop.part {
                d.nine(l, part.rect, rect, self.corner, 1.0 - 0.55 * up, at.screen);
            } else {
                // Lifted, it is clear: what it passes over is read as it was.
                let clip = rect.intersect(&at.screen).unwrap_or_default();
                d.blit(l, (0.0, 0.0), inked(1.0 - up, true, d.light), clip, BlendMode::SourceOver);
            }
            return;
        }
        if let Some(i) = self.plan.matched[j].filter(|_| Some(j) == at.ng) {
            // The group: the kind of the transition, inside its box. A
            // frozen one keeps a picture even when the new one paints nothing.
            match (&self.old.parts[i].layer, &part.layer) {
                // The same page in the same place has nothing to go through.
                (Some(o), Some(l)) if self.kind == Kind::Fade && self.same[j] && (o.x, o.y) == (l.x, l.y) => {
                    d.blit(l, (0.0, 0.0), 1.0, at.group_clip, BlendMode::SourceOver);
                }
                (Some(o), Some(l)) => self.swap(d, at, o, l, at.old_off, at.group_clip),
                (None, Some(l)) => d.blit(l, at.new_off, self.new_alpha(at), at.group_clip, BlendMode::SourceOver),
                (Some(o), None) => d.blit(o, at.old_off, self.old_alpha(at, at.leave), at.group_clip, BlendMode::SourceOver),
                (None, None) => {}
            }
            return;
        }
        let Some(l) = &part.layer else {
            if let Some(op) = self.plan.matched[j].map(|i| &self.old.parts[i]) {
                if let (true, Some(ol)) = (Some(j) != at.ng, &op.layer) {
                    let clip = viewports(op, part, p, at.screen);
                    if self.morph && scrolled_out(part) {
                        // Scrolled out of its viewport: the old picture
                        // slides there (clipped by the viewport) instead of
                        // vanishing.
                        d.blit(ol, slid(op.rect, part.rect, p), 1.0, clip, BlendMode::SourceOver);
                    } else {
                        // Paints nothing itself now (what it showed is a
                        // named element of its own, like the dot of the
                        // workspace that becomes the focused one): the old
                        // picture fades out instead of vanishing at once,
                        // under the element that lands on it when one does.
                        let off = if self.morph { slid(op.rect, part.rect, p) } else { (0.0, 0.0) };
                        let alpha = self.swap_cover(j, p, true).map_or(1.0 - p, uncovered);
                        d.blit(ol, off, alpha, clip, BlendMode::SourceOver);
                    }
                }
            }
            return;
        };
        match self.plan.matched[j] {
            Some(i) => {
                let op = &self.old.parts[i];
                let clip = viewports(op, part, p, at.screen);
                let Some(ol) = &op.layer else {
                    if self.morph && scrolled_out(op) {
                        // Scrolled into its viewport: it slides in from
                        // where it was.
                        d.blit(l, slid(part.rect, op.rect, 1.0 - p), 1.0, clip, BlendMode::SourceOver);
                    } else {
                        // Painted nothing itself (the focused workspace,
                        // under its ghost): it comes back as what was on
                        // it moves away.
                        let alpha = self.swap_cover(j, p, false).map_or(p, uncovered);
                        d.blit(l, (0.0, 0.0), alpha, clip, BlendMode::SourceOver);
                    }
                    return;
                };
                if let (false, Some(_)) = (self.morph, &part.lens) {
                    // Its box fades from one place to the other.
                    let on = |c: Option<RectF>| c.and_then(|c| c.intersect(&at.screen)).unwrap_or_default();
                    d.blit(ol, (0.0, 0.0), 1.0 - p, on(op.clip), BlendMode::SourceOver);
                    d.blit(l, (0.0, 0.0), p, on(part.clip), BlendMode::SourceOver);
                    return;
                }
                if !self.morph {
                    d.crossfade(ol, l, (0.0, 0.0), (0.0, 0.0), 1.0, 1.0, p, clip);
                    return;
                }
                if self.resize.contains(&part.name) {
                    // A box: the old one, then the new one fading in on
                    // top, both stretched to the moving box. Once there,
                    // only the new one (no doubled shadow or corners).
                    let rect = lerp_rect(op.rect, part.rect, p);
                    if self.same[j] && (op.rect.w, op.rect.h) == (part.rect.w, part.rect.h) {
                        // The same box both times (a tab of the same size):
                        // one picture, not one over the other.
                        d.nine(l, part.rect, rect, self.corner, 1.0, clip);
                        return;
                    }
                    if p < 1.0 {
                        d.nine(ol, op.rect, rect, self.corner, 1.0, clip);
                    }
                    d.nine(l, part.rect, rect, self.corner, p, clip);
                    return;
                }
                // FLIP: the box moves and resizes; both pictures keep their
                // aspect (scaled by width), anchored at its top-left corner,
                // clipped to the moving picture bounds.
                let rect = lerp_rect(op.rect, part.rect, p);
                let place = |layer: &Layer, src: RectF| {
                    let s = flip_scale(rect.w, src.w);
                    let x = rect.x + (layer.x as f32 - src.x) * s;
                    let y = rect.y + (layer.y as f32 - src.y) * s;
                    (x - layer.x as f32, y - layer.y as f32, s)
                };
                let (ox, oy, os) = place(ol, op.rect);
                let (nx, ny, ns) = place(l, part.rect);
                let bounds = lerp_rect(ol.rect(), l.rect(), p);
                let clip = bounds.intersect(&clip).unwrap_or_default();
                if self.same[j] {
                    d.draw(l, (nx, ny), ns, 1.0, clip, BlendMode::SourceOver);
                } else {
                    d.crossfade(ol, l, (ox, oy), (nx, ny), os, ns, p, clip);
                }
            }
            None => {
                let rides = self.rides(&self.new, j);
                if !rides && at.paged() {
                    let (q, off) = self.beside(false, self.plan.delay[j], now);
                    let clip = part.clip.map_or(at.screen, |c| c.intersect(&at.screen).unwrap_or_default());
                    d.blit(l, off, q, clip, BlendMode::SourceOver);
                    return;
                }
                let q = self.coming(self.plan.delay[j], now);
                let (off, clip) = if rides { (at.new_off, at.group_clip) } else { ((0.0, 0.0), at.screen) };
                let clip = part.clip.map_or(clip, |c| c.offset(off).intersect(&clip).unwrap_or_default());
                let alpha = if rides && self.pushes() {
                    self.new_alpha(at)
                } else if !self.fade_alone && self.alone_new[j] {
                    // Nothing under it: it comes in whole, from its turn on.
                    if q > 0.0 && (!self.through || at.leave >= 1.0) { 1.0 } else { 0.0 }
                } else {
                    let base = if rides && !self.through { self.new_alpha(at) } else { 1.0 };
                    base * q
                };
                d.blit(l, off, alpha, clip, BlendMode::SourceOver);
            }
        }
    }

    /// How long ago a transition of `ms` would have begun to be where
    /// this one is undone at `now` (its progress mirrored, `1 - p`): a
    /// closing window opened again plays the opening from there.
    pub fn reverse(&self, now: Instant, ms: u32) -> Duration {
        // ease_out(t) = 1 - p  <=>  t = 1 - cbrt(p)
        let t = 1.0 - self.progress(now).clamp(0.0, 1.0).cbrt();
        Duration::from_secs_f32(t * ms as f32 / 1000.0)
    }

    /// Box of new part `j` on screen at `at` (where it shows now).
    fn part_rect(&self, at: &At, j: usize) -> RectF {
        let part = &self.new.parts[j];
        match self.plan.matched[j] {
            Some(_) if Some(j) == at.ng => at.group_rect,
            Some(_) if self.drops.iter().any(|d| d.part == j) => self.drops.iter().find(|d| d.part == j).map_or(part.rect, |d| d.at(at.since).0),
            Some(i) if self.morph => lerp_rect(self.old.parts[i].rect, part.rect, at.p),
            Some(_) => part.rect,
            None if self.rides(&self.new, j) => part.rect.offset(at.new_off),
            None => part.rect,
        }
    }

    /// How much of new part `j`'s box is covered at `p` by a named element
    /// that moves into it from another part (`arriving`: the ghost of the
    /// focused workspace landing on the next one) or out of it to another
    /// (the one it leaves): from 0 to 1, where 1 is how much it covers
    /// once there (or before leaving). None without such an element.
    fn swap_cover(&self, j: usize, p: f32, arriving: bool) -> Option<f32> {
        if !self.morph {
            return None;
        }
        let (part, op) = (&self.new.parts[j], &self.old.parts[self.plan.matched[j]?]);
        let me = Some(&part.name);
        let (from, to) = self.plan.matched.iter().enumerate().find_map(|(k, m)| {
            let (o, n) = (&self.old.parts[(*m)?], &self.new.parts[k]);
            let (inside, outside) = if arriving { (&n.parent, &o.parent) } else { (&o.parent, &n.parent) };
            (inside.as_ref() == me && outside.as_ref() != me).then_some((o.rect, n.rect))
        })?;
        let area = |a: RectF, b: RectF| a.intersect(&b).map_or(0.0, |r| r.w * r.h);
        let full = if arriving { area(to, part.rect) } else { area(from, op.rect) };
        let now = area(lerp_rect(from, to, p), lerp_rect(op.rect, part.rect, p));
        (full > 0.0).then(|| (now / full).clamp(0.0, 1.0))
    }

    /// What is on screen at `now`, as a snapshot: the roots and the parts
    /// that leave flattened into the root, every new part as it shows now
    /// (moved, half faded). A transition that interrupts this one starts
    /// from it, so named elements carry on from where they are.
    pub fn freeze(&self, now: Instant) -> Snapshot {
        let at = self.at(now);
        let area = self.area();
        let mut scratch = None;
        let mut canvas = |bounds: RectF, f: &dyn Fn(&mut Dst)| -> Option<Layer> {
            let b = bounds.intersect(&rectf(area))?;
            let (x0, y0) = (b.x.floor() as i32, b.y.floor() as i32);
            let (w, h) = ((b.right().ceil() as i32 - x0).max(1) as u32, (b.bottom().ceil() as i32 - y0).max(1) as u32);
            let mut pm = Pixmap::new(w, h)?;
            let mut d = Dst { pm: pm.as_mut(), origin: (x0, y0), scratch: &mut scratch, only: RectF::new(x0 as f32, y0 as f32, w as f32, h as f32), fresh: true, hole: None, said: None, light: crate::theme::is_light() };
            f(&mut d);
            Some(Layer { pm, x: x0, y: y0 })
        };
        // A group that stays (the page of a slide): what rides with it, in
        // or out, goes into its picture, so it keeps showing over the page
        // (as something that leaves, the next transition would put it under)
        // and goes when the page goes.
        let group = at.ng.filter(|&j| self.group.is_some() && self.plan.matched[j].is_some());
        let rode: Vec<bool> = self.plan.exiting.iter().map(|&i| group.is_some() && self.rides(&self.old, i)).collect();
        let root = canvas(rectf(area), &|d| {
            self.draw_root(d, &at);
            self.draw_exiting(d, &at, now, None, Some((&rode, false)));
        });
        let baked = |j: usize| {
            group.is_some_and(|g| g != j) && self.plan.matched[j].is_none() && self.rides(&self.new, j)
        };
        let n = self.new.parts.len();
        let parts = (0..n)
            .filter(|&j| !baked(j))
            .map(|j| {
                let part = &self.new.parts[j];
                let layer = if Some(j) == group {
                    canvas(at.group_clip, &|d| {
                        self.draw_part(d, &at, j, now);
                        self.draw_exiting(d, &at, now, None, Some((&rode, true)));
                        for k in (0..n).filter(|&k| baked(k)) {
                            self.draw_part(d, &at, k, now);
                        }
                    })
                    .filter(|l| !blank(&l.pm))
                } else if part.lens.is_some() {
                    // Whole: the box goes on over more of it.
                    part.layer.as_ref().map(|l| Layer { pm: l.pm.clone(), x: l.x, y: l.y })
                } else {
                    let old = self.plan.matched[j].map(|i| &self.old.parts[i]).filter(|op| op.layer.is_some());
                    match (&part.layer, old) {
                        (Some(l), _) => {
                            // Everywhere the picture can be at `at`: in place, moved
                            // with its group, or between its old and new box.
                            let mut b = union_f(l.rect(), l.rect().offset(at.new_off));
                            if old.is_none() && at.paged() {
                                b = union_f(b, l.rect().offset(self.beside(false, self.plan.delay[j], now).1));
                            }
                            if let Some(ol) = old.and_then(|op| op.layer.as_ref()) {
                                b = union_f(b, union_f(ol.rect(), ol.rect().offset(at.old_off)));
                                let r = lerp_rect(ol.rect(), l.rect(), at.p);
                                b = union_f(b, r);
                            }
                            canvas(b, &|d| self.draw_part(d, &at, j, now))
                        }
                        // Paints nothing now: what is left of the old picture
                        // (sliding out of a viewport, or fading out).
                        (None, Some(op)) => op.layer.as_ref().and_then(|ol| {
                            let b = union_f(ol.rect(), ol.rect().offset(slid(op.rect, part.rect, at.p)));
                            canvas(b, &|d| self.draw_part(d, &at, j, now))
                                .filter(|l| !blank(&l.pm))
                        }),
                        (None, None) => None,
                    }
                };
                Part {
                    name: part.name.clone(),
                    parent: part.parent.clone(),
                    rect: self.part_rect(&at, j),
                    layer,
                    clip: match &self.plan.matched[j] {
                        Some(i) if self.morph && part.lens.is_some() => Some(viewports(&self.old.parts[*i], part, at.p, at.screen)),
                        _ => part.clip,
                    },
                    under: part.under,
                    lens: part.lens.clone(),
                    strip: None,
                }
            })
            .collect();
        Snapshot { root, parts }
    }
}

/// Opacity of what a moving element covers `c` of (`Anim::swap_cover`):
/// gone by the time it covers half, so no faded copy shows beside it.
fn uncovered(c: f32) -> f32 {
    (1.0 - 2.0 * c).clamp(0.0, 1.0)
}

/// Laid out but outside the scroll viewport around it.
fn scrolled_out(part: &Part) -> bool {
    part.clip.is_some_and(|c| part.rect.intersect(&c).is_none_or(|r| r.w < 0.5 || r.h < 0.5))
}

/// Clip of a pair on its way: its viewport, moving if it moved.
fn viewports(old: &Part, new: &Part, p: f32, screen: RectF) -> RectF {
    match (old.clip, new.clip) {
        (Some(a), Some(b)) => lerp_rect(a, b, p).intersect(&screen).unwrap_or_default(),
        _ => screen,
    }
}

/// Offset (whole pixels, so text stays sharp) of a picture painted at
/// `from` on its way to `to`, at `p`.
fn slid(from: RectF, to: RectF, p: f32) -> (f32, f32) {
    (((to.x - from.x) * p).round(), ((to.y - from.y) * p).round())
}

/// Where the pieces of a transition stand at one moment.
struct At {
    now: Instant,
    p: f32,
    /// The same for the old side and the new one, which `Transition::through`
    /// sets apart.
    leave: f32,
    enter: f32,
    screen: RectF,
    group_rect: RectF,
    group_clip: RectF,
    old_off: (f32, f32),
    new_off: (f32, f32),
    og: Option<usize>,
    ng: Option<usize>,
    has_old_side: bool,
    has_new_side: bool,
    /// How long ago it set off.
    since: Duration,
}

/// How much of the ink that goes on the accent is on what a drop covers, `full` of it (0 lifted
/// and clear, 1 down). It changes at once and where both inks read as well: half of each is a
/// color that is the one of the gel, and a name went out for as long as the drop filled. `under`:
/// what was read there is seen through the drop, which fades it, and not over it.
fn inked(full: f32, under: bool, light: bool) -> f32 {
    let at = match (light, under) {
        (true, true) => 0.31,
        (true, false) => 0.76,
        (false, true) => 0.15,
        (false, false) => 0.18,
    };
    ((full - at) / 0.06 + 0.5).clamp(0.0, 1.0)
}

/// The box of a lens as a drop of gel on its way from one place to another: what
/// `views::notch::kit::Lens` is where the view draws it, here between two pictures.
#[derive(Clone, Copy, Debug)]
struct Drops {
    /// Which of the new parts it is.
    part: usize,
    from: RectF,
    to: RectF,
    /// Physical px to a logical one, and how much slower than written it goes.
    scale: f32,
    slow: f32,
    rests: Duration,
}

impl Drops {
    const LEADS: Spring = Spring { period: 0.30, damping: 0.78, after: 0 };
    const FOLLOWS: Spring = Spring { period: 0.42, damping: 0.92, after: 20 };
    /// How far it is lifted at each side, logical px.
    const LIFT: f32 = 3.0;

    fn new(part: usize, from: RectF, to: RectF, scale: f32) -> Self {
        let slow = scaled_ms(1000) as f32 / 1000.0;
        let far = (to.x - from.x).abs().max((to.right() - from.right()).abs()).max((to.y - from.y).abs());
        let rests = Self::LEADS.rests(far, 0.0, 0.25).max(Self::FOLLOWS.rests(far, 0.0, 0.25) + 0.02).clamp(0.0, 2.0) * slow;
        Self { part, from, to, scale, slow, rests: Duration::from_secs_f32(if far < 0.5 { 0.0 } else { rests }) }
    }

    /// Its box and how much it is lifted (0..=1), that long after it set off.
    fn at(&self, t: Duration) -> (RectF, f32) {
        if t >= self.rests {
            return (self.to, 0.0);
        }
        let t = t.as_secs_f32() / self.slow;
        let end = |from: f32, to: f32, leads: bool| {
            let s = if leads { Self::LEADS } else { Self::FOLLOWS };
            to - s.left(to - from, 0.0, (t - s.after as f32 / 1000.0).max(0.0)).0
        };
        let on = self.to.x + self.to.w / 2.0 >= self.from.x + self.from.w / 2.0;
        let (x0, x1) = (end(self.from.x, self.to.x, !on), end(self.from.right(), self.to.right(), on));
        // It goes up as it sets off, and comes down once it is almost there.
        let step = |t: f32| t.clamp(0.0, 1.0) * t.clamp(0.0, 1.0) * (3.0 - 2.0 * t.clamp(0.0, 1.0));
        let up = step(t / 0.06) * (1.0 - step((t - 0.15) / 0.20));
        let w = (x1 - x0).max(4.0);
        // What gets longer gets thinner.
        let thin = (0.055 * (w / self.to.w.max(1.0) - 1.0)).clamp(0.0, 0.09) * self.to.h - Self::LIFT * self.scale * up;
        let (y, h) = (end(self.from.y, self.to.y, true), self.to.h);
        let wide = Self::LIFT * self.scale * up * 0.7;
        (RectF::new(x0 - wide, y + thin, w + 2.0 * wide, h - 2.0 * thin), up)
    }

    /// Everywhere it goes, whole px.
    fn band(&self) -> RectF {
        // It goes past its place by 2 % of its way.
        let up = ((Self::LIFT + 1.0) * self.scale + 2.0).ceil();
        let out = |a: f32, b: f32| ((a - b).abs() * 0.03).ceil() + up;
        let (wide, tall) = (out(self.to.x, self.from.x).max(out(self.to.right(), self.from.right())), out(self.to.y, self.from.y));
        let r = union_f(self.from, self.to);
        let (x, y) = ((r.x - wide).floor(), (r.y - tall).floor());
        RectF::new(x, y, (r.right() + wide).ceil() - x, (r.bottom() + tall).ceil() - y)
    }
}

/// `r` without `hole`, in rectangles that don't touch each other.
fn beside(r: RectF, hole: RectF) -> impl Iterator<Item = RectF> {
    let of = |x0: f32, y0: f32, x1: f32, y1: f32| RectF::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0));
    let (y0, y1) = (hole.y.max(r.y), hole.bottom().min(r.bottom()));
    [of(r.x, r.y, r.right(), y0), of(r.x, y0, hole.x, y1), of(hole.right(), y0, r.right(), y1), of(r.x, y1, r.right(), r.bottom())]
        .into_iter()
        .filter(|r| r.w > 0.0 && r.h > 0.0)
}

impl At {
    /// The group is a page that turns into another.
    fn paged(&self) -> bool {
        self.og.is_some() && self.ng.is_some()
    }
}

fn union_f(a: RectF, b: RectF) -> RectF {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    RectF::new(x, y, a.right().max(b.right()) - x, a.bottom().max(b.bottom()) - y)
}

/// Is something opaque under part `i` of `snap` (the root, or a named
/// ancestor's picture)? Sampled at its middle and around it.
fn covered(snap: &Snapshot, i: usize) -> bool {
    let part = &snap.parts[i];
    let r = part.rect;
    let opaque = |l: &Layer, x: f32, y: f32| {
        let (px, py) = ((x - l.x as f32).floor() as i64, (y - l.y as f32).floor() as i64);
        if px < 0 || py < 0 || px >= l.pm.width() as i64 || py >= l.pm.height() as i64 {
            return false;
        }
        l.pm.data()[(py as usize * l.pm.width() as usize + px as usize) * 4 + 3] >= 250
    };
    let mut under: Vec<&Layer> = snap.root.iter().collect();
    let mut parent = part.parent.clone();
    while let Some(name) = parent {
        let Some(p) = snap.parts.iter().find(|p| p.name == name) else { break };
        under.extend(p.layer.iter());
        parent = p.parent.clone();
    }
    [(0.5, 0.5), (0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)]
        .iter()
        .any(|&(fx, fy)| under.iter().any(|l| opaque(l, r.x + r.w * fx, r.y + r.h * fy)))
}

/// How much a named picture scales to fill its moving box: by width, and
/// not at all when the width barely changes (a scrollbar that comes or
/// goes): an unscaled picture is drawn sharp and much faster.
fn flip_scale(w: f32, src: f32) -> f32 {
    if src <= 0.0 || (w - src).abs() < 2.0 {
        1.0
    } else {
        w / src
    }
}

/// Where a frame is drawn: `origin` is the screen position of its (0,0).
struct Dst<'a> {
    pm: PixmapMut<'a>,
    origin: (i32, i32),
    scratch: &'a mut Option<Pixmap>,
    /// Nothing goes out of here (screen px).
    only: RectF,
    /// Nothing drawn yet: an opaque, unscaled picture is a plain copy.
    fresh: bool,
    /// Nor here (screen px): what is drawn passes behind it.
    hole: Option<RectF>,
    /// Nothing is drawn: this comes out of what would be, as the pixels tell it
    /// apart. The same twice is the same frame.
    said: Option<super::hash::FrameHasher>,
    /// The theme is a light one.
    light: bool,
}

impl Dst<'_> {
    /// Drawn on nothing (`said`): it is only told.
    fn told(&mut self, what: u8, pictures: [&Layer; 2], at: &[f32], alpha: f32, clip: RectF) -> bool {
        use std::hash::Hash;
        let Some(h) = &mut self.said else { return false };
        // By where it is, for a transition keeps its pictures.
        what.hash(h);
        pictures.map(|l| (l.pm.data().as_ptr() as usize, l.x, l.y)).hash(h);
        for v in at {
            v.to_bits().hash(h);
        }
        ((alpha.clamp(0.0, 1.0) * 256.0).round() as u32).hash(h);
        [clip.x, clip.y, clip.right(), clip.bottom()].map(|v| v.round() as i32).hash(h);
        self.fresh = false;
        true
    }

    fn blit(&mut self, l: &Layer, off: (f32, f32), alpha: f32, clip: RectF, blend: BlendMode) {
        self.draw(l, off, 1.0, alpha, clip, blend);
    }

    /// `l` moved by `off` and scaled by `s` around its own top-left corner,
    /// clipped to the screen rectangle `clip`.
    fn draw(&mut self, l: &Layer, off: (f32, f32), s: f32, alpha: f32, clip: RectF, blend: BlendMode) {
        let Some(clip) = clip.intersect(&self.only) else { return };
        if let Some(hole) = self.hole.filter(|h| clip.intersect(h).is_some()) {
            let (was, mut any) = (self.fresh, false);
            self.hole = None;
            for part in beside(clip, hole) {
                self.fresh = was;
                self.draw(l, off, s, alpha, part, blend);
                any |= !self.fresh;
            }
            (self.hole, self.fresh) = (Some(hole), was && !any);
            return;
        }
        // Unscaled, it goes to whole pixels.
        let at = if s == 1.0 { (off.0.round(), off.1.round()) } else { off };
        if self.told(blend as u8, [l, l], &[at.0, at.1, s], alpha, clip) {
            return;
        }
        let whole = s == 1.0 && off.0.fract() == 0.0 && off.1.fract() == 0.0;
        if self.fresh && whole && alpha >= 1.0 && blend == BlendMode::SourceOver {
            copy_on(&mut self.pm, self.origin, l, off, clip);
        } else {
            draw_on(&mut self.pm, self.origin, l, off, s, alpha, clip, blend);
        }
        self.fresh = false;
    }

    /// `l`, the picture of the box `src` (screen px, shadow around it),
    /// stretched to the box `to`: corners as they are, edges stretched along
    /// themselves and the middle both ways (nine-slice).
    fn nine(&mut self, l: &Layer, src: RectF, to: RectF, corner: f32, alpha: f32, clip: RectF) {
        let Some(clip) = clip.intersect(&self.only) else { return };
        if self.told(100, [l, l], &[to.x, to.y, to.w, to.h, corner], alpha, clip) {
            return;
        }
        let pic = l.rect();
        // Shadow around the box: it follows the box.
        let (ml, mt) = (src.x - pic.x, src.y - pic.y);
        let (mr, mb) = (pic.right() - src.right(), pic.bottom() - src.bottom());
        let dst = RectF::new(to.x - ml, to.y - mt, to.w + ml + mr, to.h + mt + mb);
        // At least a pixel stays in the middle to stretch: a box narrower
        // than its two corners (a pill) grows from its middle column.
        let ix = (corner + ml.max(mr)).min((pic.w - 1.0) / 2.0).min(dst.w / 2.0).floor().max(0.0);
        let iy = (corner + mt.max(mb)).min((pic.h - 1.0) / 2.0).min(dst.h / 2.0).floor().max(0.0);
        let cuts = |a: f32, len: f32, i: f32| [(a, i), (a + i, len - 2.0 * i), (a + len - i, i)];
        let (sx, sy) = (cuts(0.0, pic.w, ix), cuts(0.0, pic.h, iy));
        let (dx, dy) = (cuts(dst.x, dst.w, ix), cuts(dst.y, dst.h, iy));
        for (s_y, d_y) in sy.iter().zip(&dy) {
            for (s_x, d_x) in sx.iter().zip(&dx) {
                let from = RectF::new(s_x.0, s_y.0, s_x.1, s_y.1);
                let into = RectF::new(d_x.0, d_y.0, d_x.1, d_y.1);
                stretch_on(&mut self.pm, self.origin, l, from, into, alpha, clip);
            }
        }
        self.fresh = false;
    }

    /// The root pictures in place: the new one, crossfaded only where it
    /// differs from the old one.
    fn root(&mut self, o: &Layer, n: &Layer, diff: Diff, p: f32, clip: RectF) {
        let Some(clip) = clip.intersect(&self.only) else { return };
        if self.told(101, [o, n], &[], p, clip) {
            return;
        }
        match diff {
            Diff::Same => self.blit(n, (0.0, 0.0), 1.0, clip, BlendMode::SourceOver),
            Diff::In(r) if self.fresh => {
                self.blit(n, (0.0, 0.0), 1.0, clip, BlendMode::SourceOver);
                let Some(r) = r.intersect(&clip) else { return };
                if (o.x, o.y, o.pm.width(), o.pm.height()) == (n.x, n.y, n.pm.width(), n.pm.height()) {
                    mix_on(&mut self.pm, self.origin, o, n, p, r);
                } else if p < 1.0 {
                    // Not over the same area: that box again, from nothing.
                    clear_on(&mut self.pm, self.origin, r);
                    crossfade_on(&mut self.pm, self.origin, o, (0, 0), n, (0, 0), p, r);
                }
            }
            _ => self.crossfade(o, n, (0.0, 0.0), (0.0, 0.0), 1.0, 1.0, p, clip),
        }
    }

    /// The two are the same place, `off` from where they are: `p` of the way from `a` to `b`, and
    /// `alpha` of that. It is the first thing that is drawn.
    fn turn(&mut self, a: &Layer, b: &Layer, p: f32, off: (f32, f32), alpha: f32, clip: RectF) {
        let Some(clip) = clip.intersect(&self.only) else { return };
        let off = (off.0.round() as i32, off.1.round() as i32);
        if self.told(103, [a, b], &[off.0 as f32, off.1 as f32, p], alpha, clip) {
            return;
        }
        let Some((x0, y0, x1, y1)) = placed(&self.pm, self.origin, b, (off.0 as f32, off.1 as f32), clip) else { return };
        let part = |v: f32| (v.clamp(0.0, 1.0) * f32::from(super::recolor::WHOLE)).round() as u16;
        let n = (x1 - x0) as usize * 4;
        let (mut row, none) = (vec![0u8; n], vec![0u8; n]);
        let dw = self.pm.width() as usize;
        for y in y0..y1 {
            let i = ((y - off.1 - b.y) as usize * b.pm.width() as usize + (x0 - off.0 - b.x) as usize) * 4;
            super::recolor::mix(&mut row, &a.pm.data()[i..i + n], &b.pm.data()[i..i + n], part(p));
            let d = ((y - self.origin.1) as usize * dw + (x0 - self.origin.0) as usize) * 4;
            super::recolor::mix(&mut self.pm.data_mut()[d..d + n], &none, &row, part(alpha));
        }
        self.fresh = false;
    }

    /// `a` at 1 - p plus `b` at p, summed (plus-lighter) so the overlap
    /// keeps its opacity instead of dipping halfway.
    #[allow(clippy::too_many_arguments)]
    fn crossfade(&mut self, a: &Layer, b: &Layer, ao: (f32, f32), bo: (f32, f32), as_: f32, bs: f32, p: f32, clip: RectF) {
        let Some(clip) = clip.intersect(&self.only) else { return };
        // Unscaled, they go to whole pixels.
        let whole = |o: (f32, f32)| if (as_, bs) == (1.0, 1.0) { (o.0.round(), o.1.round()) } else { o };
        let ends = p <= 0.0 || p >= 1.0;
        let ((ax, ay), (bx, by)) = (whole(ao), whole(bo));
        if !ends && self.told(102, [a, b], &[ax, ay, bx, by, as_, bs], p, clip) {
            return;
        }
        // Settled on one side (a staggered part still on its way keeps the
        // transition going): a single draw.
        if ends {
            let (l, o, s) = if p <= 0.0 { (a, ao, as_) } else { (b, bo, bs) };
            self.draw(l, o, s, 1.0, clip, BlendMode::SourceOver);
            return;
        }
        let ab = RectF::new(a.x as f32 + ao.0, a.y as f32 + ao.1, a.pm.width() as f32 * as_, a.pm.height() as f32 * as_);
        let bb = RectF::new(b.x as f32 + bo.0, b.y as f32 + bo.1, b.pm.width() as f32 * bs, b.pm.height() as f32 * bs);
        // Side by side (a page slide): no overlap to sum, draw them directly.
        let (ac, bc) = (ab.intersect(&clip), bb.intersect(&clip));
        if ac.zip(bc).is_none_or(|(a2, b2)| a2.intersect(&b2).is_none_or(|i| i.w < 0.5 || i.h < 0.5)) {
            self.draw(a, ao, as_, 1.0 - p, clip, BlendMode::SourceOver);
            self.draw(b, bo, bs, p, clip, BlendMode::SourceOver);
            return;
        }
        let x = ab.x.min(bb.x);
        let y = ab.y.min(bb.y);
        let area = RectF::new(x, y, ab.right().max(bb.right()) - x, ab.bottom().max(bb.bottom()) - y);
        let Some(area) = area.intersect(&clip) else { return };
        if as_ == 1.0 && bs == 1.0 {
            let whole = |o: (f32, f32)| (o.0.round() as i32, o.1.round() as i32);
            crossfade_on(&mut self.pm, self.origin, a, whole(ao), b, whole(bo), p, area);
            self.fresh = false;
            return;
        }
        let (x0, y0) = (area.x.floor() as i32, area.y.floor() as i32);
        let (w, h) = ((area.right().ceil() as i32 - x0).max(1) as u32, (area.bottom().ceil() as i32 - y0).max(1) as u32);
        let mut tmp = match self.scratch.take() {
            Some(pm) if pm.width() == w && pm.height() == h => pm,
            _ => match Pixmap::new(w, h) {
                Some(pm) => pm,
                None => return,
            },
        };
        tmp.data_mut().fill(0);
        let full = RectF::new(x0 as f32, y0 as f32, w as f32, h as f32);
        draw_on(&mut tmp.as_mut(), (x0, y0), a, ao, as_, 1.0 - p, full, BlendMode::SourceOver);
        draw_on(&mut tmp.as_mut(), (x0, y0), b, bo, bs, p, full, BlendMode::Plus);
        let l = Layer { pm: tmp, x: x0, y: y0 };
        self.draw(&l, (0.0, 0.0), 1.0, 1.0, area, BlendMode::SourceOver);
        *self.scratch = Some(l.pm);
    }
}

/// Pixel rectangle of `l` (moved by whole pixels `off`) inside `clip` and
/// the destination, in destination coordinates.
fn placed(dst: &PixmapMut, origin: (i32, i32), l: &Layer, off: (f32, f32), clip: RectF) -> Option<(i32, i32, i32, i32)> {
    let img = RectF::new(l.x as f32 + off.0, l.y as f32 + off.1, l.pm.width() as f32, l.pm.height() as f32);
    let canvas = RectF::new(origin.0 as f32, origin.1 as f32, dst.width() as f32, dst.height() as f32);
    let r = img.intersect(&clip)?.intersect(&canvas)?;
    let (x0, y0, x1, y1) = (r.x.round() as i32, r.y.round() as i32, r.right().round() as i32, r.bottom().round() as i32);
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1, y1))
}

/// `l` copied as it is (opaque, unscaled, whole pixels) over nothing.
fn copy_on(dst: &mut PixmapMut, origin: (i32, i32), l: &Layer, off: (f32, f32), clip: RectF) {
    let Some((x0, y0, x1, y1)) = placed(dst, origin, l, off, clip) else { return };
    let (lx, ly) = (l.x + off.0 as i32, l.y + off.1 as i32);
    let (dw, sw) = (dst.width() as usize, l.pm.width() as usize);
    let n = (x1 - x0) as usize * 4;
    let src = l.pm.data();
    let out = dst.data_mut();
    for y in y0..y1 {
        let s = ((y - ly) as usize * sw + (x0 - lx) as usize) * 4;
        let d = ((y - origin.1) as usize * dw + (x0 - origin.0) as usize) * 4;
        out[d..d + n].copy_from_slice(&src[s..s + n]);
    }
}

/// The part `from` of `l` (picture px) stretched over the screen rectangle
/// `into`, inside `clip`: for each pixel the nearest one of its row and
/// column. A box is flat where it stretches, and tiny-skia's pipeline took
/// milliseconds per frame for one the size of a window.
fn stretch_on(dst: &mut PixmapMut, origin: (i32, i32), l: &Layer, from: RectF, into: RectF, alpha: f32, clip: RectF) {
    if alpha <= 0.0 || from.w < 1.0 || from.h < 1.0 || into.w <= 0.0 || into.h <= 0.0 {
        return;
    }
    let canvas = RectF::new(origin.0 as f32, origin.1 as f32, dst.width() as f32, dst.height() as f32);
    let Some(r) = into.intersect(&clip).and_then(|r| r.intersect(&canvas)) else { return };
    let (x0, y0, x1, y1) = (r.x.round() as i32, r.y.round() as i32, r.right().round() as i32, r.bottom().round() as i32);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let (sw, sh) = (l.pm.width() as i32, l.pm.height() as i32);
    // The pixel of the picture under the middle of pixel `d` of the screen.
    let near = |d: i32, d0: f32, dn: f32, s0: f32, sn: f32, len: i32| {
        let s = (s0 + (d as f32 + 0.5 - d0) * sn / dn).floor() as i32;
        s.clamp(s0 as i32, (s0 + sn) as i32 - 1).clamp(0, len - 1) as usize
    };
    let cols: Vec<usize> = (x0..x1).map(|x| near(x, into.x, into.w, from.x, from.w, sw) * 4).collect();
    let k = (alpha.min(1.0) * 256.0).round() as u32;
    const M: u32 = 0x00FF_00FF;
    let dw = dst.width() as usize;
    let src = l.pm.data();
    let out = dst.data_mut();
    for y in y0..y1 {
        let row = &src[near(y, into.y, into.h, from.y, from.h, sh) * sw as usize * 4..];
        let d = ((y - origin.1) as usize * dw + (x0 - origin.0) as usize) * 4;
        for (dp, &c) in out[d..d + cols.len() * 4].chunks_exact_mut(4).zip(&cols) {
            let sv = u32::from_le_bytes([row[c], row[c + 1], row[c + 2], row[c + 3]]);
            // Premultiplied: nothing there, nothing to add.
            if sv == 0 {
                continue;
            }
            match (sv >> 24, k) {
                (255, 256) => dp.copy_from_slice(&sv.to_le_bytes()),
                // Opaque: from what is there to it, exactly it where both
                // are the same (a box that fades in over the one it replaces).
                (255, _) => {
                    let dv = u32::from_le_bytes([dp[0], dp[1], dp[2], dp[3]]);
                    let half = |s: u32, d: u32| (((s & M) * k + (d & M) * (256 - k) + 0x0080_0080) >> 8) & M;
                    let v = half(sv, dv) | (half(sv >> 8, dv >> 8) << 8);
                    dp.copy_from_slice(&v.to_le_bytes());
                }
                // An edge or a shadow: few pixels, each channel on its own.
                (a, _) => {
                    let rest = 65280 - a * k;
                    for (o, &s) in dp.iter_mut().zip(&row[c..c + 4]) {
                        *o = ((u32::from(s) * k * 255 + u32::from(*o) * rest + 32640) / 65280) as u8;
                    }
                }
            }
        }
    }
}

/// Nothing in the screen rectangle `r`.
fn clear_on(dst: &mut PixmapMut, origin: (i32, i32), r: RectF) {
    let canvas = RectF::new(origin.0 as f32, origin.1 as f32, dst.width() as f32, dst.height() as f32);
    let Some(r) = r.intersect(&canvas) else { return };
    let (x0, y0, x1, y1) = (r.x.round() as i32, r.y.round() as i32, r.right().round() as i32, r.bottom().round() as i32);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let dw = dst.width() as usize;
    let out = dst.data_mut();
    for y in y0..y1 {
        let d = ((y - origin.1) as usize * dw + (x0 - origin.0) as usize) * 4;
        out[d..d + (x1 - x0) as usize * 4].fill(0);
    }
}

/// `a` at 1 - p plus `b` at p written over the screen rectangle `r`: the
/// crossfade of two pictures of the same area in one pass (a big window cut
/// short crossfades all of itself every frame).
fn mix_on(dst: &mut PixmapMut, origin: (i32, i32), a: &Layer, b: &Layer, p: f32, r: RectF) {
    debug_assert_eq!((a.x, a.y, a.pm.width(), a.pm.height()), (b.x, b.y, b.pm.width(), b.pm.height()));
    let Some((x0, y0, x1, y1)) = placed(dst, origin, a, (0.0, 0.0), r) else { return };
    let k = (p.clamp(0.0, 1.0) * f32::from(super::recolor::WHOLE)).round() as u16;
    let (dw, sw) = (dst.width() as usize, a.pm.width() as usize);
    let n = (x1 - x0) as usize * 4;
    let (sa, sb) = (a.pm.data(), b.pm.data());
    let out = dst.data_mut();
    for y in y0..y1 {
        let s = ((y - a.y) as usize * sw + (x0 - a.x) as usize) * 4;
        let d = ((y - origin.1) as usize * dw + (x0 - origin.0) as usize) * 4;
        super::recolor::mix(&mut out[d..d + n], &sa[s..s + n], &sb[s..s + n], k);
    }
}

/// A premultiplied RGBA pixel times `k`/256, two channels per multiply.
#[inline(always)]
fn scaled(p: u32, k: u32) -> u32 {
    let rb = (((p & 0x00FF_00FF) * k) >> 8) & 0x00FF_00FF;
    let ag = (((p >> 8) & 0x00FF_00FF) * k) & 0xFF00_FF00;
    rb | ag
}

/// Two channels per lane summed, each kept at 255 at most.
#[inline(always)]
fn saturated(v: u32) -> u32 {
    let over = v & 0x0100_0100;
    (v | (over - (over >> 8))) & 0x00FF_00FF
}

/// A row of a picture over another, whole.
fn over_row(out: &mut [u8], src: &[u8]) {
    lay::<false>(out, src, 256);
}

/// A row of a picture at `k`/256 over another, or summed with it (`PLUS`).
fn lay<const PLUS: bool>(out: &mut [u8], src: &[u8], k: u32) {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: the processor has it.
        let done = unsafe { lay_avx2::<PLUS>(out, src, k) };
        return lay_each::<PLUS>(&mut out[done..], &src[done..], k);
    }
    lay_each::<PLUS>(out, src, k);
}

/// By pieces: where it is all opaque (a card) it is copied, where there is
/// nothing of it nothing is done, and what is left has no branches: the
/// compiler does several pixels at once.
fn lay_each<const PLUS: bool>(out: &mut [u8], src: &[u8], k: u32) {
    const PIECE: usize = 16;
    for (from, to) in src.as_chunks::<4>().0.chunks(PIECE).zip(out.as_chunks_mut::<4>().0.chunks_mut(PIECE)) {
        let (all, any) = from.iter().fold((u32::MAX, 0), |(all, any), p| (all & u32::from_le_bytes(*p), any | u32::from_le_bytes(*p)));
        if any >> 24 == 0 {
            continue;
        }
        if !PLUS && k == 256 && all >> 24 == 255 {
            to.copy_from_slice(from);
            continue;
        }
        for (s, d) in from.iter().zip(to) {
            let (sv, dv) = (scaled(u32::from_le_bytes(*s), k), u32::from_le_bytes(*d));
            // Premultiplied: no channel goes past 255.
            let v = if PLUS {
                saturated((sv & 0x00FF_00FF) + (dv & 0x00FF_00FF)) | (saturated(((sv >> 8) & 0x00FF_00FF) + ((dv >> 8) & 0x00FF_00FF)) << 8)
            } else {
                sv + scaled(dv, 256 - (sv >> 24))
            };
            *d = v.to_le_bytes();
        }
    }
}

/// `lay_each`, eight pixels at a time: how many bytes it did.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn lay_avx2<const PLUS: bool>(out: &mut [u8], src: &[u8], k: u32) -> usize {
    use std::arch::x86_64::*;
    let n = out.len().min(src.len()) / 32 * 32;
    let zero = _mm256_setzero_si256();
    let (whole, share) = (_mm256_set1_epi16(256), _mm256_set1_epi16(k as i16));
    let opaque = _mm256_set1_epi32(0xFF00_0000_u32 as i32);
    // The alpha of each pixel in its four channels.
    let alpha = _mm256_setr_epi8(6, 7, 6, 7, 6, 7, 6, 7, 14, 15, 14, 15, 14, 15, 14, 15, 6, 7, 6, 7, 6, 7, 6, 7, 14, 15, 14, 15, 14, 15, 14, 15);
    let mut i = 0;
    while i < n {
        // SAFETY: both are at least `n` long.
        unsafe {
            let s = _mm256_loadu_si256(src.as_ptr().add(i).cast());
            if _mm256_testz_si256(s, s) == 1 {
                i += 32;
                continue;
            }
            let to = out.as_mut_ptr().add(i).cast();
            if !PLUS && k == 256 && _mm256_testc_si256(s, opaque) == 1 {
                _mm256_storeu_si256(to, s);
                i += 32;
                continue;
            }
            let d = _mm256_loadu_si256(to);
            let (mut lo, mut hi) = (_mm256_unpacklo_epi8(s, zero), _mm256_unpackhi_epi8(s, zero));
            if k != 256 {
                lo = _mm256_srli_epi16::<8>(_mm256_mullo_epi16(lo, share));
                hi = _mm256_srli_epi16::<8>(_mm256_mullo_epi16(hi, share));
            }
            let v = if PLUS {
                _mm256_adds_epu8(_mm256_packus_epi16(lo, hi), d)
            } else {
                let under = |s: __m256i, d: __m256i| {
                    let rest = _mm256_sub_epi16(whole, _mm256_shuffle_epi8(s, alpha));
                    _mm256_add_epi16(s, _mm256_srli_epi16::<8>(_mm256_mullo_epi16(d, rest)))
                };
                _mm256_packus_epi16(under(lo, _mm256_unpacklo_epi8(d, zero)), under(hi, _mm256_unpackhi_epi8(d, zero)))
            };
            _mm256_storeu_si256(to, v);
        }
        i += 32;
    }
    n
}

/// `l` moved by whole pixels `off`, at `alpha`, over `dst` (source-over, or
/// summed with `plus`). tiny-skia draws any picture through its float
/// pipeline, even unscaled: tens of ms per frame on a big window.
fn blend_on(dst: &mut PixmapMut, origin: (i32, i32), l: &Layer, off: (i32, i32), alpha: f32, clip: RectF, plus: bool) {
    let Some((x0, y0, x1, y1)) = placed(dst, origin, l, (off.0 as f32, off.1 as f32), clip) else { return };
    let k = (alpha.min(1.0) * 256.0).round() as u32;
    let (lx, ly) = (l.x + off.0, l.y + off.1);
    let (dw, sw) = (dst.width() as usize, l.pm.width() as usize);
    let n = (x1 - x0) as usize * 4;
    let src = l.pm.data();
    let out = dst.data_mut();
    for y in y0..y1 {
        let s = ((y - ly) as usize * sw + (x0 - lx) as usize) * 4;
        let d = ((y - origin.1) as usize * dw + (x0 - origin.0) as usize) * 4;
        if plus {
            lay::<true>(&mut out[d..d + n], &src[s..s + n], k);
        } else {
            lay::<false>(&mut out[d..d + n], &src[s..s + n], k);
        }
    }
}

/// `a` at 1 - p plus `b` at p (each moved by whole pixels), summed, over
/// `dst` inside `clip`: one row at a time, no picture in between.
#[allow(clippy::too_many_arguments)]
fn crossfade_on(dst: &mut PixmapMut, origin: (i32, i32), a: &Layer, ao: (i32, i32), b: &Layer, bo: (i32, i32), p: f32, clip: RectF) {
    let kb = (p.clamp(0.0, 1.0) * f32::from(super::recolor::WHOLE)).round() as u16;
    let ar = (a.x + ao.0, a.y + ao.1, a.pm.width() as i32, a.pm.height() as i32);
    let br = (b.x + bo.0, b.y + bo.1, b.pm.width() as i32, b.pm.height() as i32);
    let x = ar.0.min(br.0);
    let y = ar.1.min(br.1);
    let union = RectF::new(x as f32, y as f32, ((ar.0 + ar.2).max(br.0 + br.2) - x) as f32, ((ar.1 + ar.3).max(br.1 + br.3) - y) as f32);
    let canvas = RectF::new(origin.0 as f32, origin.1 as f32, dst.width() as f32, dst.height() as f32);
    let Some(r) = union.intersect(&clip).and_then(|r| r.intersect(&canvas)) else { return };
    let (x0, y0, x1, y1) = (r.x.round() as i32, r.y.round() as i32, r.right().round() as i32, r.bottom().round() as i32);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    // Both mixed (`recolor::mix`: the weights add up to 256), with nothing
    // where one of them is not: where they are the same it is exactly that one.
    let n = (x1 - x0) as usize;
    let (mut row, none) = (vec![0u8; n * 4], vec![0u8; n * 4]);
    let dw = dst.width() as usize;
    let out = dst.data_mut();
    // The part of row `y` that `l` (placed at `lr`) has, and where it starts.
    fn part<'a>(l: &'a Layer, lr: (i32, i32, i32, i32), y: i32, (x0, x1): (i32, i32)) -> (usize, &'a [u8]) {
        let (s0, s1) = (x0.max(lr.0), x1.min(lr.0 + lr.2));
        if y < lr.1 || y >= lr.1 + lr.3 || s1 <= s0 {
            return (0, &[]);
        }
        let i = ((y - lr.1) as usize * l.pm.width() as usize + (s0 - lr.0) as usize) * 4;
        ((s0 - x0) as usize * 4, &l.pm.data()[i..i + (s1 - s0) as usize * 4])
    }
    // The same row in both, in the same place: there is nothing to melt.
    let alike = ar == br && x0 >= ar.0 && x1 <= ar.0 + ar.2;
    for y in y0..y1 {
        if alike && y >= ar.1 && y < ar.1 + ar.3 {
            let i = ((y - ar.1) as usize * ar.2 as usize + (x0 - ar.0) as usize) * 4;
            let (ra, rb) = (&a.pm.data()[i..i + n * 4], &b.pm.data()[i..i + n * 4]);
            if ra == rb {
                let d = ((y - origin.1) as usize * dw + (x0 - origin.0) as usize) * 4;
                over_row(&mut out[d..d + n * 4], ra);
                continue;
            }
        }
        let ((a0, ra), (b0, rb)) = (part(a, ar, y, (x0, x1)), part(b, br, y, (x0, x1)));
        let mut cuts = [0, a0, a0 + ra.len(), b0, b0 + rb.len(), n * 4];
        cuts.sort_unstable();
        for (from, to) in cuts.iter().zip(&cuts[1..]).map(|(f, t)| (*f, *t)).filter(|(f, t)| f < t) {
            let of = |at: usize, r: &'_ [u8]| (from >= at && to <= at + r.len()).then(|| (from - at, to - at));
            let (pa, pb) = (of(a0, ra).map_or(&none[from..to], |(f, t)| &ra[f..t]), of(b0, rb).map_or(&none[from..to], |(f, t)| &rb[f..t]));
            super::recolor::mix(&mut row[from..to], pa, pb, kb);
        }
        let d = ((y - origin.1) as usize * dw + (x0 - origin.0) as usize) * 4;
        over_row(&mut out[d..d + n * 4], &row);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_on(dst: &mut PixmapMut, origin: (i32, i32), l: &Layer, off: (f32, f32), s: f32, alpha: f32, clip: RectF, blend: BlendMode) {
    if alpha <= 0.0 {
        return;
    }
    if s == 1.0 && matches!(blend, BlendMode::SourceOver | BlendMode::Plus) {
        // Unscaled: whole pixels (a slide or a move snaps to the pixel grid).
        let off = (off.0.round() as i32, off.1.round() as i32);
        return blend_on(dst, origin, l, off, alpha, clip, blend == BlendMode::Plus);
    }
    let x = l.x as f32 + off.0;
    let y = l.y as f32 + off.1;
    let img = RectF::new(x, y, l.pm.width() as f32 * s, l.pm.height() as f32 * s);
    let canvas = RectF::new(origin.0 as f32, origin.1 as f32, dst.width() as f32, dst.height() as f32);
    let Some(r) = img.intersect(&clip).and_then(|r| r.intersect(&canvas)) else { return };
    let (x0, y0) = (r.x.round(), r.y.round());
    let (x1, y1) = (r.right().round(), r.bottom().round());
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let Some(rect) = tiny_skia::Rect::from_ltrb(x0 - origin.0 as f32, y0 - origin.1 as f32, x1 - origin.0 as f32, y1 - origin.1 as f32) else {
        return;
    };
    let exact = s == 1.0 && off.0.fract() == 0.0 && off.1.fract() == 0.0;
    let tf = Transform::from_row(s, 0.0, 0.0, s, x - origin.0 as f32, y - origin.1 as f32);
    let paint = Paint {
        shader: Pattern::new(
            l.pm.as_ref(),
            SpreadMode::Pad,
            if exact { FilterQuality::Nearest } else { FilterQuality::Bilinear },
            alpha.min(1.0),
            tf,
        ),
        blend_mode: blend,
        anti_alias: false,
        ..Paint::default()
    };
    dst.fill_rect(rect, &paint, Transform::identity(), None);
}

// ---------------------------------------------------------------- frame log

/// `NOSBAR_FRAMETIMES=<file>`: one JSON line per transition frame
/// (and its start and end), for `tools/transition_bench.py`. Unset: nothing
/// is opened or formatted.
pub(crate) fn frame_log() -> Option<&'static std::sync::Mutex<std::fs::File>> {
    static LOG: std::sync::OnceLock<Option<std::sync::Mutex<std::fs::File>>> = std::sync::OnceLock::new();
    LOG.get_or_init(|| {
        let path = std::env::var_os("NOSBAR_FRAMETIMES")?;
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()
            .map(std::sync::Mutex::new)
    })
    .as_ref()
}

/// Unix time in milliseconds, kept monotonic from the first call (the
/// bench lines it up with its own clicks).
pub(crate) fn log_ms(t: Instant) -> f64 {
    static BASE: std::sync::OnceLock<(Instant, f64)> = std::sync::OnceLock::new();
    let (base, unix) = *BASE.get_or_init(|| {
        let unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
        (Instant::now(), unix)
    });
    match t.checked_duration_since(base) {
        Some(d) => unix + d.as_secs_f64() * 1000.0,
        None => unix - base.duration_since(t).as_secs_f64() * 1000.0,
    }
}

pub(crate) fn log_line(line: impl FnOnce() -> String) {
    if let Some(f) = frame_log() {
        use std::io::Write;
        let mut f = f.lock().unwrap_or_else(|e| e.into_inner());
        let _ = writeln!(f, "{}", line());
    }
}

thread_local! {
    /// Windows whose view moves on its own (`App::animating`): name, since
    /// when and frames drawn.
    static VIEW_ANIMS: std::cell::RefCell<Vec<(String, Instant, u32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The engine's bookkeeping of `App::animating` windows, once per frame
/// tick. True when the window has to be viewed this frame: while it moves
/// and once more right after it stops, so the last value gets drawn.
pub(crate) fn track_view(window: &str, moving: bool, now: Instant) -> bool {
    VIEW_ANIMS.with(|v| {
        let mut v = v.borrow_mut();
        let i = v.iter().position(|(w, ..)| w == window);
        match (i, moving) {
            (None, true) => {
                v.push((window.to_string(), now, 0));
                log_line(|| {
                    format!(
                        r#"{{"ev":"start","window":"{window}","transition":"view","t":{:.3},"expected_ms":0.0}}"#,
                        log_ms(now)
                    )
                });
                true
            }
            (Some(_), true) => true,
            (Some(i), false) => {
                let (_, since, frames) = v.remove(i);
                log_line(|| {
                    format!(
                        r#"{{"ev":"end","window":"{window}","transition":"view","t":{:.3},"actual_ms":{:.1},"frames":{frames}}}"#,
                        log_ms(now),
                        now.saturating_duration_since(since).as_secs_f64() * 1000.0
                    )
                });
                true
            }
            (None, false) => false,
        }
    })
}

/// `track_view` still follows this window (it owes it a last view).
pub(crate) fn view_tracked(window: &str) -> bool {
    VIEW_ANIMS.with(|v| v.borrow().iter().any(|(n, ..)| n == window))
}

/// A frame of a window that `track_view` follows was rendered (frame log).
pub(crate) fn view_frame(window: &str, started: Instant, w: u32, h: u32) {
    VIEW_ANIMS.with(|v| {
        let mut v = v.borrow_mut();
        let Some(entry) = v.iter_mut().find(|(n, ..)| n == window) else { return };
        entry.2 += 1;
        log_line(|| {
            format!(
                r#"{{"ev":"frame","window":"{window}","transition":"view","t":{:.3},"p":0,"paint_us":{},"present_us":0,"w":{w},"h":{h}}}"#,
                log_ms(started),
                started.elapsed().as_micros()
            )
        });
    })
}

/// Frames of `t` from `old` (None: opening) to `new`, laid out on a
/// `w`x`h` window at the origin, at each of `ms`: review PNGs of real views.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn preview<M>(
    old: Option<&Element<M>>,
    new: &Element<M>,
    w: u32,
    h: u32,
    t: &Transition,
    composited: bool,
    ms: &[u64],
) -> Vec<Pixmap> {
    use super::layout::Layouter;
    let mut cx = Ctx::default();
    let vs = ViewState::default();
    let r = Rect { x: 0, y: 0, w, h };
    let mut snap = |el: &Element<M>| {
        let node = Layouter::new(&mut cx, &vs).layout(el, w as f32, h as f32);
        Snapshot::paint(&mut cx, &vs, el, &node, (0.0, 0.0), r, None)
    };
    let o = old.map(&mut snap).unwrap_or_default();
    let n = snap(new);
    let t0 = Instant::now();
    let mut a = Anim::new(t, |v| v, t0, o, n, r, r, composited, Motion::Full);
    ms.iter().filter_map(|&m| Some(a.compose_into(t0 + Duration::from_millis(m), None)?.0)).collect()
}

/// `preview` of `t` from `a` to `b` interrupted at `at` ms by the same
/// transition to `c` (as the window does it): the frame on screen at `at`,
/// then the frames of the second one at each of `ms`.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn preview_interrupted<M>(
    a: &Element<M>,
    b: &Element<M>,
    c: &Element<M>,
    w: u32,
    h: u32,
    t: &Transition,
    composited: bool,
    at: u64,
    ms: &[u64],
) -> Vec<Pixmap> {
    use super::layout::Layouter;
    let mut cx = Ctx::default();
    let vs = ViewState::default();
    let r = Rect { x: 0, y: 0, w, h };
    let mut snap = |el: &Element<M>| {
        let node = Layouter::new(&mut cx, &vs).layout(el, w as f32, h as f32);
        Snapshot::paint(&mut cx, &vs, el, &node, (0.0, 0.0), r, None)
    };
    let (sa, sb, sc) = (snap(a), snap(b), snap(c));
    let t0 = Instant::now();
    let t1 = t0 + Duration::from_millis(at);
    let mut first = Anim::new(t, |v| v, t0, sa, sb, r, r, composited, Motion::Full);
    let mut out: Vec<Pixmap> = first.compose_into(t1, None).into_iter().map(|f| f.0).collect();
    let mut second = Anim::new(t, |v| v, t1, first.freeze(t1), sc, r, r, composited, Motion::Full);
    second.still_root = true;
    out.extend(ms.iter().filter_map(|&m| Some(second.compose_into(t1 + Duration::from_millis(m), None)?.0)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, rgba: [u8; 4]) -> Pixmap {
        let mut pm = Pixmap::new(w, h).unwrap();
        for px in pm.data_mut().chunks_exact_mut(4) {
            px.copy_from_slice(&rgba);
        }
        pm
    }

    /// A big frame is made by pieces, some by other threads: the pixels are the ones of all of
    /// it made at once, in every moment and over the frame before.
    #[test]
    fn a_frame_by_pieces_is_the_whole_one() {
        let (w, h) = (700u32, 520u32);
        let page = |seed: u32| {
            let mut pm = Pixmap::new(w - 200, h - 40).unwrap();
            for (i, p) in pm.data_mut().chunks_exact_mut(4).enumerate() {
                let n = (i as u32 / 37).wrapping_mul(2_654_435_761).wrapping_add(seed) >> 8;
                let a = [0, 40, 255, 255][(n >> 20) as usize & 3];
                p.copy_from_slice(&[(n as u8 as u32 * a / 255) as u8, ((n >> 5) as u8 as u32 * a / 255) as u8, 0, a as u8]);
            }
            Layer { pm, x: 200, y: 20 }
        };
        let snap = |seed: u32, x: f32| {
            let part = |name: &str, rect: RectF, layer| Part { name: name.into(), parent: None, rect, layer: Some(layer), clip: None, under: false, lens: None, strip: None };
            let pill = Layer { pm: solid(90, 30, [90, 90, 0, 200]), x: x as i32, y: 60 };
            Snapshot { root: Some(Layer { pm: solid(w, h, [20, 20, 20, 255]), x: 0, y: 0 }), parts: vec![part("page", RectF::new(200.0, 20.0, 500.0, 480.0), page(seed)), part("pill", RectF::new(x, 60.0, 90.0, 30.0), pill)] }
        };
        let area = Rect { x: 0, y: 0, w, h };
        for t in [Transition::fade().on("page"), Transition::slide(Side::Right).on("page"), Transition::nudge(Side::Bottom, 24.0).on("page").through()] {
            let start = Instant::now();
            let mut a = Anim::new(&t.ms(200), |v| v, start, snap(1, 10.0), snap(9, 77.0), area, area, true, Motion::Full);
            let mut last = None;
            for ms in (0..=220).step_by(20) {
                let now = start + Duration::from_millis(ms);
                let mut whole = Pixmap::new(w, h).unwrap();
                a.draw_all(&mut Dst { pm: whole.as_mut(), origin: (0, 0), scratch: &mut None, only: rectf(area), fresh: true, hole: None, said: None, light: false }, now);
                let (pm, _) = a.compose_into(now, last.take()).unwrap();
                assert!(pm.data() == whole.data(), "at {ms} ms");
                last = Some(pm);
            }
        }
    }

    #[test]
    fn easing_starts_fast_lands_soft_and_stays_in_range() {
        assert_eq!(ease_out(0.0), 0.0);
        assert_eq!(ease_out(1.0), 1.0);
        assert_eq!(ease_out(-1.0), 0.0);
        assert_eq!(ease_out(2.0), 1.0);
        // Ease-out: ahead of linear all the way, most of it early.
        for i in 1..10 {
            let t = i as f32 / 10.0;
            assert!(ease_out(t) > t, "{t}");
            assert!(ease_out(t + 0.1) >= ease_out(t));
        }
        assert!((ease_out(0.5) - 0.875).abs() < 1e-6);
        assert_eq!(lerp(10.0, 20.0, 0.25), 12.5);
        let r = lerp_rect(RectF::new(0.0, 0.0, 10.0, 10.0), RectF::new(10.0, 20.0, 30.0, 50.0), 0.5);
        assert_eq!(r, RectF::new(5.0, 10.0, 20.0, 30.0));
    }

    #[test]
    fn progress_waits_for_its_delay() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        assert_eq!(progress(t0, ms(50), ms(200), t0 + ms(40)), 0.0);
        assert_eq!(progress(t0, ms(50), ms(200), t0 + ms(250)), 1.0);
        let mid = progress(t0, ms(50), ms(200), t0 + ms(150));
        assert!((mid - 0.875).abs() < 1e-3, "{mid}");
        assert_eq!(progress(t0, ms(0), ms(0), t0), 1.0);
    }

    #[test]
    fn names_pair_up_and_the_rest_enter_staggered() {
        let ms = Duration::from_millis;
        let p = plan(&["page", "a", "b", "gone"], &["page", "b", "x", "y", "a"], ms(25));
        assert_eq!(p.matched, vec![Some(0), Some(2), None, None, Some(1)]);
        assert_eq!(p.exiting, vec![3]);
        assert_eq!(p.delay, vec![ms(0), ms(0), ms(0), ms(25), ms(0)]);
        // A repeated name pairs once.
        let p = plan(&["r", "r"], &["r"], ms(0));
        assert_eq!(p.matched, vec![Some(0)]);
        assert_eq!(p.exiting, vec![1]);
        // Long lists stop adding delay.
        let new: Vec<String> = (0..20).map(|i| format!("row{i}")).collect();
        let new: Vec<&str> = new.iter().map(String::as_str).collect();
        let p = plan(&[], &new, ms(25));
        assert_eq!(p.delay[3], ms(75));
        assert_eq!(p.delay[19], ms(25 * MAX_STAGGER_STEPS as u64));
    }

    #[test]
    fn idle_never_asks_for_a_frame() {
        let clock = FrameClock { interval: Duration::from_millis(16) };
        let t = Instant::now();
        assert_eq!(clock.next(t, false), None);
        assert_eq!(clock.next(t, true), Some(t + Duration::from_millis(16)));
    }

    fn rect(x: i32, y: i32, w: u32, h: u32) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn fade_goes_from_the_old_frame_to_the_new_one_without_a_dip() {
        let t0 = Instant::now();
        let old = Snapshot::of(Layer { pm: solid(20, 10, [200, 0, 0, 255]), x: 100, y: 50 });
        let new = Snapshot::of(Layer { pm: solid(20, 10, [0, 0, 200, 255]), x: 100, y: 50 });
        let r = rect(100, 50, 20, 10);
        let mut a = Anim::new(&Transition::fade(), |v| v, t0, old, new, r, r, true, Motion::Full);
        let first = a.compose(t0).unwrap();
        assert_eq!(&first.data()[..4], &[200, 0, 0, 255]);
        let half = a.compose(t0 + Duration::from_millis(40)).unwrap();
        // Opaque all the way through (plus-lighter crossfade), give or take rounding.
        assert!(half.data().chunks_exact(4).all(|px| px[3] >= 253));
        assert!(half.data()[0] < 200 && half.data()[2] > 0);
        let last = a.compose(a.end()).unwrap();
        assert_eq!(&last.data()[..4], &[0, 0, 200, 255]);
        assert!(a.done(a.end()) && !a.done(t0));
    }

    #[test]
    fn only_the_part_that_changed_is_crossfaded() {
        let t0 = Instant::now();
        let mut old = solid(40, 20, [255, 255, 255, 255]);
        let mut new = old.clone();
        for (pm, c) in [(&mut old, [255, 0, 0, 255]), (&mut new, [0, 0, 255, 255])] {
            for y in 5..8 {
                for x in 10..14 {
                    pm.data_mut()[(y * 40 + x) * 4..(y * 40 + x) * 4 + 4].copy_from_slice(&c);
                }
            }
        }
        let (o, n) = (Layer { pm: old, x: 3, y: 4 }, Layer { pm: new, x: 3, y: 4 });
        assert_eq!(diff(&o, &n), Diff::In(RectF::new(13.0, 9.0, 4.0, 3.0)));
        assert_eq!(diff(&o, &o), Diff::Same);
        let r = rect(3, 4, 40, 20);
        let mut a = Anim::new(&Transition::fade(), |v| v, t0, Snapshot::of(o), Snapshot::of(n), r, r, true, Motion::Full);
        let f = a.compose(t0 + Duration::from_millis(30)).unwrap();
        let px = |x: usize, y: usize| f.data()[(y * 40 + x) * 4..(y * 40 + x) * 4 + 4].to_vec();
        assert_eq!(px(0, 0), [255, 255, 255, 255]);
        assert_eq!(px(14, 8), [255, 255, 255, 255]);
        let mid = px(11, 6);
        assert!(mid[0] > 0 && mid[2] > 0 && mid[3] >= 253, "{mid:?}");
    }

    #[test]
    fn slide_moves_whole_pages_inside_the_window() {
        let t0 = Instant::now();
        let old = Snapshot::of(Layer { pm: solid(40, 4, [255, 0, 0, 255]), x: 0, y: 0 });
        let new = Snapshot::of(Layer { pm: solid(40, 4, [0, 0, 255, 255]), x: 0, y: 0 });
        let r = rect(0, 0, 40, 4);
        let mut a = Anim::new(&Transition::slide(Side::Right), |v| v, t0, old, new, r, r, true, Motion::Full);
        // Halfway in time = 87.5 % of the way (ease-out): 35 px of new on the right.
        let f = a.compose(t0 + Duration::from_millis(100)).unwrap();
        let px = |x: usize| f.data()[x * 4..x * 4 + 4].to_vec();
        assert!(px(39)[2] > 0 && px(39)[0] == 0, "{:?}", px(39));
        assert!(px(0)[0] > 0 && px(0)[2] == 0, "{:?}", px(0));
        let f = a.compose(a.end()).unwrap();
        assert!(f.data().chunks_exact(4).all(|p| p == [0, 0, 255, 255]));
    }

    /// It opens over a stand-in of what is behind it, and what is there comes in on its way: the
    /// opening is the same one, no frame is a jump from the one before, and by its end there is
    /// nothing of the first.
    #[test]
    fn what_is_behind_comes_in_as_it_opens() {
        let t0 = Instant::now();
        // Away from the corner of the screen, and so big that it is made by several.
        let one = |v: u8| Snapshot::of(Layer { pm: solid(500, 400, [v, v, v, 255]), x: 70, y: 130 });
        let r = rect(70, 130, 500, 400);
        for (from, to) in [(40, 200), (200, 40), (90, 90)] {
            for late in [0, 20, 60, 150, 215] {
                let t = Transition::nudge(Side::Top, 4.0).ms(220);
                let new = |v| Anim::new(&t, |v| v, t0, Snapshot::default(), one(v), r, r, true, Motion::Full);
                let (mut a, mut alone) = (new(from), new(to));
                assert!(a.opens());
                let px = |a: &mut Anim, ms: u64| {
                    let f = a.compose(t0 + Duration::from_millis(ms)).unwrap();
                    let of = |x: usize, y: usize| (i32::from(f.data()[(y * 500 + x) * 4]), i32::from(f.data()[(y * 500 + x) * 4 + 3]));
                    assert_eq!(of(250, 60), of(250, 330), "all of it alike");
                    of(250, 200)
                };
                let mut last = None;
                for ms in (0..=340).step_by(10) {
                    if ms >= late && a.was.is_none() && last.is_some() {
                        a.turns(one(to), t0 + Duration::from_millis(ms));
                    }
                    let (light, there) = px(&mut a, ms);
                    assert!((there - px(&mut alone, ms).1).abs() <= 1, "{late}: at {ms} as much of it as ever");
                    if there == 0 {
                        continue;
                    }
                    let light = light * 255 / there;
                    if let Some(last) = last.replace(light) {
                        // (The first ones are hardly there, and say it in few steps.)
                        assert!((light - last).abs() <= if there > 100 { 32 } else { 60 }, "{from} to {to} from {late}: at {ms} from {last} to {light}");
                    }
                }
                assert_eq!(last, Some(i32::from(to)));
                let ends = a.end();
                assert!(a.done(ends) && ends <= alone.end().max(t0 + Duration::from_millis(late + 10 + 100)), "it ends with the opening");
            }
        }
    }

    #[test]
    fn opening_slides_from_the_bar_and_fades_only_with_a_compositor() {
        let t0 = Instant::now();
        let new = || Snapshot::of(Layer { pm: solid(30, 2, [9, 9, 9, 255]), x: 0, y: 0 });
        let r = rect(0, 0, 30, 2);
        let t = Transition::nudge(Side::Left, 10.0);
        let mut a = Anim::new(&t, |v| v, t0, Snapshot::default(), new(), r, r, true, Motion::Full);
        let f = a.compose(t0).unwrap();
        // Starts 10 px to the left, clipped by the window, transparent.
        assert!(f.data().chunks_exact(4).all(|p| p[3] == 0));
        // On its way: its right end has not arrived yet, and it is half
        // transparent.
        let f = a.compose(t0 + Duration::from_millis(50)).unwrap();
        assert!(f.data()[29 * 4 + 3] == 0 && f.data()[3] > 0 && f.data()[3] < 255);
        // Without a compositor: no fade, the panel only slides (X shows no
        // half-transparent pixels).
        let mut a = Anim::new(&t, |v| v, t0, Snapshot::default(), new(), r, r, false, Motion::Full);
        let f = a.compose(t0 + Duration::from_millis(50)).unwrap();
        assert_eq!(f.data()[3], 255);
        assert_eq!(f.data()[29 * 4 + 3], 0);
    }

    fn part(name: &str, parent: Option<&str>, x: i32, y: i32, w: u32, h: u32, rgba: [u8; 4]) -> Part {
        Part {
            name: name.into(),
            parent: parent.map(Into::into),
            rect: RectF::new(x as f32, y as f32, w as f32, h as f32),
            layer: Some(Layer { pm: solid(w, h, rgba), x, y }),
            clip: None,
            under: false,
            lens: None,
            strip: None,
        }
    }

    #[test]
    fn the_changed_box_of_the_root_mixes_like_a_crossfade() {
        // Premultiplied pixels, some translucent, at an offset origin.
        let pic = |seed: u32| {
            let mut pm = Pixmap::new(30, 20).unwrap();
            for (i, px) in pm.data_mut().chunks_exact_mut(4).enumerate() {
                let v = (i as u32).wrapping_mul(2654435761).wrapping_add(seed);
                let a = if i % 3 == 0 { 255 } else { (v >> 24) as u8 };
                let c = |s: u32| ((v >> s) as u8).min(a);
                px.copy_from_slice(&[c(0), c(8), c(16), a]);
            }
            Layer { pm, x: 5, y: 7 }
        };
        let (o, n) = (pic(1), pic(99));
        let clip = RectF::new(5.0, 7.0, 30.0, 20.0);
        let r = RectF::new(9.0, 10.0, 14.0, 9.0);
        for p in [0.0, 0.25, 0.5, 0.8, 1.0] {
            let mut fast = Pixmap::new(40, 30).unwrap();
            let mut scratch = None;
            Dst { pm: fast.as_mut(), origin: (0, 0), scratch: &mut scratch, only: clip, fresh: true, hole: None, said: None, light: crate::theme::is_light() }.root(&o, &n, Diff::In(r), p, clip);
            // The long way: a cleared box, the old picture at 1 - p, the new
            // one added at p.
            let mut slow = Pixmap::new(40, 30).unwrap();
            let mut d = Dst { pm: slow.as_mut(), origin: (0, 0), scratch: &mut scratch, only: clip, fresh: true, hole: None, said: None, light: crate::theme::is_light() };
            d.blit(&n, (0.0, 0.0), 1.0, clip, BlendMode::SourceOver);
            for y in 10..19 {
                d.pm.data_mut()[(y * 40 + 9) * 4..(y * 40 + 23) * 4].fill(0);
            }
            d.crossfade(&o, &n, (0.0, 0.0), (0.0, 0.0), 1.0, 1.0, p, r);
            let worst = fast.data().iter().zip(slow.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(worst <= 2, "p = {p}: off by {worst}");
            // Outside the box: the new picture as it is.
            assert_eq!(fast.data()[(8 * 40 + 6) * 4..(8 * 40 + 7) * 4], n.pm.data()[(30 + 1) * 4..(30 + 2) * 4]);
        }
    }

    /// A window cut to what it shows is a few pixels wider with one page than
    /// with another: the two pictures are still compared, and what they share
    /// is drawn once. The frame is the one of crossfading all of both.
    #[test]
    fn pictures_of_two_sizes_differ_only_where_they_do() {
        let pic = |w: u32, tail: Option<[u8; 4]>| {
            let mut pm = solid(w, 20, [40, 40, 40, 255]);
            if let Some(c) = tail {
                for row in pm.data_mut().chunks_exact_mut(w as usize * 4) {
                    row[30 * 4..].chunks_exact_mut(4).for_each(|px| px.copy_from_slice(&c));
                }
            }
            Layer { pm, x: 5, y: 7 }
        };
        // The same and nothing beside it: nothing to go through.
        assert_eq!(diff(&pic(30, None), &pic(34, Some([0; 4]))), Diff::Same);
        let (o, n) = (pic(30, None), pic(34, Some([0, 0, 90, 90])));
        let r = RectF::new(35.0, 7.0, 4.0, 20.0);
        assert_eq!(diff(&o, &n), Diff::In(r));
        assert_eq!(diff(&n, &o), Diff::In(r));
        let mut mark = pic(30, None);
        mark.pm.data_mut()[(3 * 30 + 2) * 4..(3 * 30 + 3) * 4].copy_from_slice(&[9, 9, 9, 255]);
        assert_eq!(diff(&mark, &n), Diff::In(RectF::new(7.0, 7.0, 32.0, 20.0)));
        let clip = RectF::new(0.0, 0.0, 50.0, 40.0);
        for (a, b) in [(&o, &n), (&n, &o), (&mark, &n)] {
            for p in [0.0, 0.3, 0.75, 1.0] {
                let (mut fast, mut slow, mut scratch) = (Pixmap::new(50, 40).unwrap(), Pixmap::new(50, 40).unwrap(), None);
                Dst { pm: fast.as_mut(), origin: (0, 0), scratch: &mut scratch, only: clip, fresh: true, hole: None, said: None, light: crate::theme::is_light() }.root(a, b, diff(a, b), p, clip);
                Dst { pm: slow.as_mut(), origin: (0, 0), scratch: &mut scratch, only: clip, fresh: true, hole: None, said: None, light: crate::theme::is_light() }.root(a, b, Diff::Other, p, clip);
                let worst = fast.data().iter().zip(slow.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                assert!(worst <= 2, "p = {p}: off by {worst}");
            }
        }
    }

    /// Going over the last frame only where something changes gives the
    /// same picture as drawing it whole.
    #[test]
    fn a_frame_over_the_last_one_is_the_whole_frame() {
        let t0 = Instant::now();
        let area = rect(3, 5, 160, 60);
        let mut seed = 7u32;
        let mut dice = |n: u32| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) % n
        };
        let (mut smaller, mut again) = (0, 0);
        for round in 0..300 {
            let mut color = [0u8; 4].map(|_| dice(256) as u8);
            color[3] = [255, 160][dice(2) as usize];
            for c in 0..3 {
                color[c] = color[c].min(color[3]);
            }
            // Half of them, a page that slides in its box with some inside.
            let paged = round % 2 == 0;
            let mut side = |old: Option<&Snapshot>| {
                let mut root = solid(area.w, area.h, [40, 60, 80, 255]);
                if dice(2) == 0 {
                    let i = (dice(area.h) * area.w + dice(area.w)) as usize * 4;
                    root.data_mut()[i..i + 4].copy_from_slice(&color);
                }
                let mut parts = Vec::new();
                for name in ["a", "b", "c", "d", "e"] {
                    let same = old.and_then(|o| o.parts.iter().find(|p| *p.name == *name)).filter(|_| dice(3) > 0);
                    if let Some(p) = same {
                        let l = p.layer.as_ref().map(|l| Layer { pm: l.pm.clone(), x: l.x, y: l.y });
                        parts.push(Part { name: name.into(), parent: None, rect: p.rect, layer: l, clip: p.clip, under: p.under, lens: None, strip: None });
                    } else if dice(4) > 0 {
                        let (w, h) = (4 + dice(40), 4 + dice(20));
                        let (x, y) = (area.x + dice(130) as i32, area.y + dice(45) as i32);
                        let mut p = part(name, None, x, y, w, h, color.map(|c| if name > "b" { c } else { c / 2 }));
                        // A shadow around the box.
                        p.rect = RectF::new(x as f32 + 1.5, y as f32 + 1.0, w as f32 - 3.0, h as f32 - 2.0);
                        p.clip = (dice(4) == 0).then(|| RectF::new(20.0, 10.0, 90.0, 30.0));
                        p.layer = p.layer.filter(|_| dice(6) > 0);
                        p.under = dice(3) == 0;
                        parts.push(p);
                    }
                }
                if paged {
                    let mut page = part("page", None, 40, 15, 70, 30, color.map(|c| c / 3));
                    page.rect = RectF::new(41.5, 15.0, 66.0, 30.0);
                    for p in parts.iter_mut().filter(|p| matches!(&*p.name, "a" | "d")) {
                        p.parent = Some("page".into());
                    }
                    parts.insert(0, page);
                }
                Snapshot { root: Some(Layer { pm: root, x: area.x, y: area.y }), parts }
            };
            let old = side(None);
            let new = side(Some(&old));
            let from = [Side::Left, Side::Right, Side::Top, Side::Bottom][(round / 2 % 4) as usize];
            let t = if paged { Transition::slide(from).on("page") } else { Transition::fade() };
            let t = t.stagger(10 * (round % 3)).resize("c");
            let t = if round % 5 < 2 { t.through() } else { t };
            let mut a = Anim::new(&t, |v| v, t0, old, new, area, area, true, Motion::Full);
            let (mut last, mut ms, mut said) = (None, 0, 0);
            while ms < 400 {
                let now = t0 + Duration::from_millis(ms);
                let whole = a.compose(now).unwrap();
                a.last = last.as_ref().map(|pm: &Pixmap| (pm.data().as_ptr() as usize, said));
                let first = last.is_none();
                let (pm, only) = a.compose_into(now, last.take()).unwrap();
                smaller += u32::from(!first && only != area);
                again += u32::from(only.w == 0);
                said = a.told(now);
                let off = pm.data().iter().zip(whole.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                assert!(off <= 1, "round {round}, {ms} ms: off by {off}, over {only:?}");
                last = Some(pm);
                ms += 23;
            }
        }
        assert!(smaller > 1000, "{smaller}");
        assert!(again > 300, "{again} not drawn, for they were the last one again");
    }

    /// The end of the curve is slower than a pixel: it is over when nothing
    /// moves any more, and what it leaves is the last frame.
    #[test]
    fn it_ends_when_nothing_moves() {
        let t0 = Instant::now();
        let (w, h) = (30, 1000);
        let striped = |k: usize| {
            let mut pm = solid(w, h, [0, 0, 0, 255]);
            pm.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate().for_each(|(i, p)| (p[0], p[1]) = ((i / w as usize * k % 251) as u8, (i % 7 * 30) as u8));
            Snapshot::of(Layer { pm, x: 0, y: 0 })
        };
        let r = rect(0, 0, w, h);
        for t in [Transition::slide(Side::Bottom).through(), Transition::slide(Side::Left), Transition::fade()] {
            let mut a = Anim::new(&t.ms(240), |v| v, t0, striped(3), striped(5), r, r, true, Motion::Full);
            let over = (0..260).find(|ms| a.done(t0 + Duration::from_millis(*ms))).unwrap();
            assert!((205..236).contains(&over), "{over} ms");
            let (last, end) = (a.compose(t0 + Duration::from_millis(over)).unwrap(), a.compose(a.end()).unwrap());
            let off = last.data().iter().zip(end.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(off <= 1, "{}: off by {off}", a.label);
        }
    }

    #[test]
    fn leaving_buttons_fade_over_the_box_they_were_in() {
        let t0 = Instant::now();
        let r = rect(0, 0, 20, 10);
        let bar = || part("bar", None, 0, 0, 20, 10, [255, 255, 255, 255]);
        let old = Snapshot { root: None, parts: vec![bar(), part("mic", Some("bar"), 10, 0, 10, 10, [255, 0, 0, 255])] };
        let new = Snapshot { root: None, parts: vec![bar()] };
        let mut a = Anim::new(&Transition::fade(), |v| v, t0, old, new, r, r, true, Motion::Full);
        let f = a.compose(t0 + Duration::from_millis(10)).unwrap();
        let px = &f.data()[15 * 4..15 * 4 + 4];
        assert!(px[0] == 255 && px[1] < 128, "{px:?}");
    }

    #[test]
    fn rows_scrolled_out_of_their_viewport_slide_instead_of_popping() {
        let t0 = Instant::now();
        let r = rect(0, 0, 10, 40);
        let row = |y: i32, shown: bool| Part {
            name: "row".into(),
            parent: None,
            rect: RectF::new(0.0, y as f32, 10.0, 10.0),
            layer: shown.then(|| Layer { pm: solid(10, 10, [255, 255, 255, 255]), x: 0, y }),
            clip: Some(RectF::new(0.0, 0.0, 10.0, 20.0)),
            under: false,
            lens: None,
            strip: None,
        };
        let white = |f: &Pixmap| (0..40).filter(|y| f.data()[y * 10 * 4 + 3] == 255).collect::<Vec<_>>();
        let at = Duration::from_millis(30); // p = 0.386
        // At the bottom of the viewport, then scrolled below it: it goes
        // down 4 px of its 10 and the viewport cuts it.
        let old = Snapshot { root: None, parts: vec![row(10, true)] };
        let new = Snapshot { root: None, parts: vec![row(20, false)] };
        let mut a = Anim::new(&Transition::fade(), |v| v, t0, old, new, r, r, true, Motion::Full);
        assert_eq!(white(&a.compose(t0 + at).unwrap()), (14..20).collect::<Vec<_>>());
        // Scrolled back in: it comes up from below, 6 px to go.
        let old = Snapshot { root: None, parts: vec![row(20, false)] };
        let new = Snapshot { root: None, parts: vec![row(10, true)] };
        let mut a = Anim::new(&Transition::fade(), |v| v, t0, old, new, r, r, true, Motion::Full);
        assert_eq!(white(&a.compose(t0 + at).unwrap()), (16..20).collect::<Vec<_>>());
        assert_eq!(white(&a.compose(a.end()).unwrap()), (10..20).collect::<Vec<_>>());
        // Reduced motion: no movement, it fades in place.
        let old = Snapshot { root: None, parts: vec![row(20, false)] };
        let new = Snapshot { root: None, parts: vec![row(10, true)] };
        let mut a = Anim::new(&Transition::fade(), |v| v, t0, old, new, r, r, true, Motion::Reduced);
        let f = a.compose(t0 + at).unwrap();
        assert!(white(&f).is_empty() && f.data()[12 * 10 * 4 + 3] > 0);
    }

    #[test]
    fn unclipped_nudges_move_the_window_with_the_panel() {
        let t0 = Instant::now();
        let at = Duration::from_millis(30);
        let panel = || Snapshot::of(Layer { pm: solid(30, 10, [9, 9, 9, 255]), x: 0, y: 0 });
        let inked = |f: &Pixmap| (0..f.height() as usize).filter(|y| f.data()[y * 30 * 4 + 3] > 0).count();
        let r = rect(0, 0, 30, 10);
        let t = Transition::nudge(Side::Bottom, 6.0).unclipped();
        let mut a = Anim::new(&t, |v| v, t0, Snapshot::default(), panel(), r, r, true, Motion::Full);
        // The window covers the way up (6 px more below) and the panel is
        // whole on its way.
        assert_eq!(a.area(), rect(0, 0, 30, 16));
        assert_eq!(inked(&a.compose(t0 + at).unwrap()), 10);
        // Clipped (the default, out of the bar): its bottom is cut meanwhile.
        let t = Transition::nudge(Side::Bottom, 6.0);
        let mut a = Anim::new(&t, |v| v, t0, Snapshot::default(), panel(), r, r, true, Motion::Full);
        assert_eq!(a.area(), r);
        assert!(inked(&a.compose(t0 + at).unwrap()) < 10);
        // Closing: it sinks and the window follows it.
        let t = Transition::nudge(Side::Top, 6.0).unclipped();
        let a = Anim::new(&t, |v| v, t0, panel(), Snapshot::default(), r, r, true, Motion::Full);
        assert_eq!(a.area(), rect(0, 0, 30, 16));
        // Reduced motion: a fade in place.
        let a = Anim::new(&t, |v| v, t0, panel(), Snapshot::default(), r, r, true, Motion::Reduced);
        assert_eq!(a.area(), r);
    }

    #[test]
    fn named_elements_move_from_their_old_box_to_the_new_one() {
        let t0 = Instant::now();
        let bg = || Some(Layer { pm: solid(100, 100, [0, 0, 0, 255]), x: 0, y: 0 });
        let old = Snapshot { root: bg(), parts: vec![part("row", None, 0, 0, 10, 10, [255, 255, 255, 255])] };
        let new = Snapshot { root: bg(), parts: vec![part("row", None, 0, 80, 10, 10, [255, 255, 255, 255])] };
        let r = rect(0, 0, 100, 100);
        let mut a = Anim::new(&Transition::fade(), |v| v, t0, old, new, r, r, true, Motion::Full);
        let white_rows = |f: &Pixmap| -> Vec<usize> {
            (0..100).filter(|y| f.data()[y * 100 * 4] == 255).collect()
        };
        let f = a.compose(t0 + Duration::from_millis(100)).unwrap();
        // 87.5 % of 80 px down = 70.
        assert_eq!(white_rows(&f), (70..80).collect::<Vec<_>>());
        // Reduced motion: no movement, a crossfade at both places.
        let old = Snapshot { root: bg(), parts: vec![part("row", None, 0, 0, 10, 10, [255, 255, 255, 255])] };
        let new = Snapshot { root: bg(), parts: vec![part("row", None, 0, 80, 10, 10, [255, 255, 255, 255])] };
        let mut a = Anim::new(&Transition::fade(), |v| v, t0, old, new, r, r, true, Motion::Reduced);
        let f = a.compose(t0 + Duration::from_millis(100)).unwrap();
        assert!(f.data()[0] > 0 && f.data()[85 * 100 * 4] > 0);
        assert!(f.data()[40 * 100 * 4] == 0);
    }

    #[test]
    fn a_box_marked_under_slides_behind_the_rows_after_it() {
        let t0 = Instant::now();
        let r = rect(0, 0, 40, 10);
        // A grey selection box behind two white cells, moving from the
        // first cell to the second one.
        let snap = |x: i32, under: bool| Snapshot {
            root: None,
            parts: vec![
                Part { under, ..part("cursor", None, x, 0, 20, 10, [90, 90, 90, 255]) },
                part("a", None, 0, 2, 20, 6, [255, 255, 255, 255]),
                part("b", None, 20, 2, 20, 6, [255, 255, 255, 255]),
            ],
        };
        let at = |under: bool, ms: u64| {
            let mut a = Anim::new(&Transition::fade(), |v| v, t0, snap(0, under), snap(20, under), r, r, true, Motion::Full);
            a.compose(t0 + Duration::from_millis(ms)).unwrap()
        };
        let px = |f: &Pixmap, x: usize, y: usize| f.data()[(y * 40 + x) * 4];
        for ms in [40, 100, 190] {
            let f = at(true, ms);
            // Both cells stay whole on top; the box shows only around them.
            assert!((0..40).all(|x| px(&f, x, 4) == 255), "{ms} ms");
        }
        // The box keeps moving: at 100 ms its rim is past the middle.
        assert_eq!(px(&at(true, 100), 25, 0), 90);
        // Unmarked, it goes over the cells it passes (the workspace indicator).
        assert_eq!(px(&at(false, 100), 25, 4), 90);
    }

    #[test]
    fn a_resized_box_keeps_its_corners_and_fills_the_moving_box() {
        let t0 = Instant::now();
        // A 40x20 grey box with 4 px black corners (a stand-in for round ones).
        let boxed = |w: u32, h: u32| {
            let mut pm = solid(w, h, [90, 90, 90, 255]);
            for (cx, cy) in [(0, 0), (w - 4, 0), (0, h - 4), (w - 4, h - 4)] {
                for y in cy..cy + 4 {
                    for x in cx..cx + 4 {
                        pm.data_mut()[((y * w + x) * 4) as usize..((y * w + x) * 4 + 4) as usize].copy_from_slice(&[0, 0, 0, 255]);
                    }
                }
            }
            pm
        };
        let part = |h: u32| Part {
            name: "panel".into(),
            parent: None,
            rect: RectF::new(0.0, 0.0, 40.0, h as f32),
            layer: Some(Layer { pm: boxed(40, h), x: 0, y: 0 }),
            clip: None,
            under: false,
            lens: None,
            strip: None,
        };
        let old = Snapshot { root: None, parts: vec![part(20)] };
        let new = Snapshot { root: None, parts: vec![part(60)] };
        let r = rect(0, 0, 40, 60);
        let t = Transition::fade().resize("panel").ms(100);
        let mut a = Anim::new(&t, |v| v / 4.0, t0, old, new, rect(0, 0, 40, 20), r, true, Motion::Full);
        // Halfway in time: 87.5 % of the way, a 55 px tall box.
        let f = a.compose(t0 + Duration::from_millis(50)).unwrap();
        let px = |x: usize, y: usize| f.data()[(y * 40 + x) * 4..(y * 40 + x) * 4 + 4].to_vec();
        assert_eq!(px(1, 1), [0, 0, 0, 255]);
        assert_eq!(px(1, 53), [0, 0, 0, 255], "the bottom corner moved down with the box");
        assert_eq!(px(20, 30)[3], 255, "no hole in the middle");
        assert_eq!(px(20, 57)[3], 0, "nothing below the box");
        // The corners keep their size (6 px kept with these units).
        assert_eq!(px(5, 1), [90, 90, 90, 255]);
        assert_eq!(px(5, 52), [90, 90, 90, 255]);
    }

    #[test]
    fn unscaled_pictures_blend_and_crossfade_by_whole_pixels() {
        let red = Layer { pm: solid(4, 1, [255, 0, 0, 255]), x: 0, y: 0 };
        let blue = Layer { pm: solid(4, 1, [0, 0, 255, 255]), x: 0, y: 0 };
        let glass = Layer { pm: solid(4, 1, [0, 64, 0, 128]), x: 0, y: 0 };
        let all = RectF::new(-100.0, -100.0, 1000.0, 1000.0);
        let px = |pm: &Pixmap, x: usize| pm.data()[x * 4..x * 4 + 4].to_vec();
        let near = |a: Vec<u8>, b: [u8; 4]| a.iter().zip(b).all(|(a, b)| (*a as i32 - b as i32).abs() <= 1);
        // A quarter of the way: 3/4 red, 1/4 blue, still opaque.
        let mut out = Pixmap::new(4, 1).unwrap();
        crossfade_on(&mut out.as_mut(), (0, 0), &red, (0, 0), &blue, (0, 0), 0.25, all);
        assert!(near(px(&out, 1), [191, 0, 64, 255]), "{:?}", px(&out, 1));
        // Half see-through over opaque red; moved by a fraction: snaps.
        let mut out = Pixmap::new(4, 1).unwrap();
        draw_on(&mut out.as_mut(), (0, 0), &red, (0.0, 0.0), 1.0, 1.0, all, BlendMode::SourceOver);
        draw_on(&mut out.as_mut(), (0, 0), &glass, (1.4, 0.0), 1.0, 1.0, all, BlendMode::SourceOver);
        assert_eq!(px(&out, 0), [255, 0, 0, 255]);
        assert!(near(px(&out, 1), [127, 64, 0, 255]), "{:?}", px(&out, 1));
    }

    /// Laying a picture by runs, and leaving alone the rows two of them share,
    /// gives the very pixels that going one by one does.
    /// Eight pixels at a time or one by one: the same, to the bit.
    #[test]
    fn rows_are_laid_as_their_pixels() {
        let mut seed = 5u32;
        let mut any = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let mut row = |n: usize| -> Vec<u8> {
            let kind = any() % 4;
            (0..n)
                .flat_map(|_| {
                    let a = match kind {
                        0 => 255,
                        1 => 0,
                        _ => [0, 255, any() % 256][(any() % 3) as usize],
                    };
                    let mut c = || (any() % (a + 1)) as u8;
                    [c(), c(), c(), a as u8]
                })
                .collect()
        };
        for n in (1..70).chain([256, 300]) {
            for k in [1, 17, 128, 255, 256] {
                let (src, under) = (row(n), row(n));
                for plus in [false, true] {
                    let (mut a, mut b) = (under.clone(), under.clone());
                    if plus {
                        lay::<true>(&mut a, &src, k);
                        lay_each::<true>(&mut b, &src, k);
                    } else {
                        lay::<false>(&mut a, &src, k);
                        lay_each::<false>(&mut b, &src, k);
                    }
                    assert_eq!(a, b, "{n} pixels at {k}, summed: {plus}");
                }
            }
        }
    }

    /// The first and the last pixel that differ, wherever they are.
    #[test]
    fn the_ends_of_a_change_are_found() {
        for n in [1usize, 5, 64, 65, 300] {
            let a = vec![7u8; n * 4];
            assert_eq!(apart(&a, &a), None);
            for (i, j) in [(0, 0), (0, n - 1), (n / 2, n / 2), (n / 3, n - 1), (n - 1, n - 1)] {
                let mut b = a.clone();
                (b[i * 4 + 3], b[j * 4]) = (1, 2);
                assert_eq!(apart(&a, &b), Some((i, j)), "{n}");
            }
        }
    }

    #[test]
    fn runs_of_pixels_are_laid_as_each_of_them() {
        let mut seed = 9u32;
        let mut any = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        // Runs of all kinds: opaque, empty and see-through, premultiplied.
        let (w, h) = (97, 12);
        let mut picture = || {
            let mut pm = Pixmap::new(w, h).unwrap();
            let (mut left, mut a) = (0, 0);
            for px in pm.data_mut().chunks_exact_mut(4) {
                if left == 0 {
                    (left, a) = (1 + any() % 13, [0, 255, any() % 256][(any() % 3) as usize]);
                }
                left -= 1;
                let mut channel = || (any() % (a + 1)) as u8;
                px.copy_from_slice(&[channel(), channel(), channel(), a as u8]);
            }
            pm
        };
        let u32_at = |pm: &Pixmap, i: usize| u32::from_le_bytes(pm.data()[i * 4..i * 4 + 4].try_into().unwrap());
        let over = |s: u32, d: u32| s + scaled(d, 256 - (s >> 24));
        let all = RectF::new(-100.0, -100.0, 1000.0, 1000.0);
        for _ in 0..40 {
            let (under, a, mut b) = (picture(), picture(), picture());
            // Half of its rows are the same in both.
            let half = (w * h / 2) as usize * 4;
            b.data_mut()[..half].copy_from_slice(&a.data()[..half]);
            let (a, b) = (Layer { pm: a, x: 0, y: 0 }, Layer { pm: b, x: 0, y: 0 });
            let mut out = under.clone();
            blend_on(&mut out.as_mut(), (0, 0), &a, (0, 0), 1.0, all, false);
            assert!((0..(w * h) as usize).all(|i| u32_at(&out, i) == over(u32_at(&a.pm, i), u32_at(&under, i))));
            for p in [0.0, 0.3, 0.5, 1.0] {
                let mut out = under.clone();
                crossfade_on(&mut out.as_mut(), (0, 0), &a, (0, 0), &b, (0, 0), p, all);
                let kb = (p * 256.0f32).round() as u32;
                // To the nearest one, as `recolor::mix`.
                let two = |s: u32, t: u32| ((s & 0x00FF_00FF) * (256 - kb) + (t & 0x00FF_00FF) * kb + 0x0080_0080) >> 8 & 0x00FF_00FF;
                let mixed = |i: usize| {
                    let (s, t) = (u32_at(&a.pm, i), u32_at(&b.pm, i));
                    two(s, t) | two(s >> 8, t >> 8) << 8
                };
                assert!((0..(w * h) as usize).all(|i| u32_at(&out, i) == over(mixed(i), u32_at(&under, i))), "{p}");
            }
        }
    }

    #[test]
    fn entering_rows_ride_their_page_and_wait_their_turn() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let r = rect(0, 0, 100, 40);
        let page = |c| part("page", None, 0, 0, 100, 40, c);
        let old = Snapshot { root: None, parts: vec![page([255, 0, 0, 255])] };
        let new = Snapshot {
            root: None,
            parts: vec![
                page([0, 0, 255, 255]),
                part("r0", Some("page"), 0, 0, 100, 10, [0, 255, 0, 255]),
                part("r1", Some("page"), 0, 10, 100, 10, [0, 255, 0, 255]),
            ],
        };
        let t = Transition::slide(Side::Right).on("page").stagger(50);
        let mut a = Anim::new(&t, |v| v, t0, old, new, r, r, true, Motion::Full);
        assert_eq!(a.end(), t0 + ms(250));
        let f = a.compose(t0 + ms(40)).unwrap();
        let at = |x: usize, y: usize| f.data()[(y * 100 + x) * 4..(y * 100 + x) * 4 + 4].to_vec();
        // The first row already shows and moves with the new page...
        let g0 = at(99, 5)[1];
        assert!(g0 > 0);
        // ...the second still waits for its delay.
        assert_eq!(at(99, 15)[1], 0);
        // Left part of the window: still the old page.
        assert!(at(0, 5)[0] > 0 && at(0, 5)[1] == 0);
    }

    #[test]
    fn an_interrupted_page_change_keeps_the_sidebar_and_the_page_where_they_are() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let r = rect(0, 0, 100, 40);
        let white = [255, 255, 255, 255];
        let page = |rgba, row: &str| Snapshot {
            root: Some(Layer { pm: solid(100, 40, [0, 0, 0, 255]), x: 0, y: 0 }),
            parts: vec![
                part("nav", None, 0, 0, 20, 10, white),
                part("page", None, 20, 0, 80, 40, rgba),
                part(row, Some("page"), 20, 0, 80, 10, [0, 255, 0, 255]),
            ],
        };
        let t = Transition::nudge(Side::Bottom, 20.0).on("page").stagger(15);
        let mut a = Anim::new(&t, |v| v, t0, page([255, 0, 0, 255], "a"), page([0, 0, 255, 255], "b"), r, r, true, Motion::Full);
        let t1 = t0 + ms(60);
        let shown = a.compose(t1).unwrap();
        let now = a.freeze(t1);
        // The sidebar stays a named element, whole.
        assert_eq!(&*now.parts[0].name, "nav");
        assert_eq!(now.parts[0].layer.as_ref().unwrap().pm.data()[..4], white);
        // Another page right away: the first frame is the one on screen...
        let mut b = Anim::new(&t, |v| v, t1, now, page([0, 255, 255, 255], "c"), r, r, true, Motion::Full);
        b.still_root = true;
        assert_eq!(b.compose(t1).unwrap().data(), shown.data());
        // ...and the sidebar never fades.
        for k in [0, 20, 60, 120, 400] {
            let f = b.compose(t1 + ms(k)).unwrap();
            assert_eq!(f.data()[(5 * 100 + 5) * 4..][..4], white, "{k} ms");
        }
        // A page that paints nothing itself: its rows still show where they were.
        let bare = |row: &str| {
            let mut s = page([0, 0, 0, 0], row);
            s.parts[1].layer = None;
            s
        };
        let mut a = Anim::new(&t, |v| v, t0, bare("a"), bare("b"), r, r, true, Motion::Full);
        let shown = a.compose(t1).unwrap();
        let now = a.freeze(t1);
        let mut b = Anim::new(&t, |v| v, t1, now, bare("c"), r, r, true, Motion::Full);
        b.still_root = true;
        assert_eq!(b.compose(t1).unwrap().data(), shown.data());
    }

    #[test]
    fn a_title_beside_a_page_is_gone_before_the_next_one() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let r = rect(0, 0, 100, 40);
        let month = |title: &str, rgba: [u8; 4]| Snapshot {
            root: Some(Layer { pm: solid(100, 40, [0, 0, 0, 255]), x: 0, y: 0 }),
            parts: vec![part(title, None, 40, 0, 20, 8, rgba), part("days", None, 0, 10, 100, 30, [0, 0, 0, 255])],
        };
        let t = Transition::slide(Side::Right).on("days").ms(200);
        let mut a = Anim::new(&t, |v| v, t0, month("may", [255, 0, 0, 255]), month("june", [0, 0, 255, 255]), r, r, true, Motion::Full);
        let at = |f: &Pixmap, c: usize| (0..100).filter(|x| f.data()[x * 4 + c] > 2).map(|x| x as i32).collect::<Vec<_>>();
        let (mut red, mut blue) = (Vec::new(), Vec::new());
        for k in (0..=200).step_by(4) {
            let f = a.compose(t0 + ms(k)).unwrap();
            let (r, b) = (at(&f, 0), at(&f, 2));
            assert!(r.is_empty() || b.is_empty(), "both at {k} ms");
            red.extend(r.first().copied());
            blue.extend(b.first().copied());
        }
        // Out to the left, in from the right.
        assert!(red[0] == 40 && red.iter().rev().is_sorted() && red.last() < Some(&40), "{red:?}");
        assert!(blue[0] > 40 && blue.iter().rev().is_sorted() && blue.last() == Some(&40), "{blue:?}");
    }

    #[test]
    fn a_page_that_says_the_same_does_not_blink() {
        let t0 = Instant::now();
        let r = rect(0, 0, 40, 20);
        let page = |bg: [u8; 4], words: [u8; 4]| Snapshot {
            root: Some(Layer { pm: solid(40, 20, bg), x: 0, y: 0 }),
            parts: vec![part("words", None, 10, 5, 20, 10, words)],
        };
        let t = Transition::fade().on("words").through().ms(200);
        let red = [255, 0, 0, 255];
        let mut a = Anim::new(&t, |v| v, t0, page([0, 0, 0, 255], red), page([0, 0, 255, 255], red), r, r, true, Motion::Full);
        for ms in (0..=200).step_by(20) {
            let f = a.compose(t0 + Duration::from_millis(ms)).unwrap();
            assert_eq!(f.pixel(20, 10).unwrap().red(), 255, "{ms} ms");
        }
    }

    #[test]
    fn through_never_shows_two_pages_to_read_nor_none() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let r = rect(0, 0, 100, 40);
        // Pages with a red (old) or blue (new) label, the row "same" in both.
        let page = |rgba: [u8; 4], row: &str| Snapshot {
            root: Some(Layer { pm: solid(100, 40, [0, 0, 0, 255]), x: 0, y: 0 }),
            parts: vec![
                Part { rect: RectF::new(20.0, 0.0, 80.0, 40.0), ..part("page", None, 20, 0, 80, 10, rgba) },
                part(row, Some("page"), 20, 10, 80, 10, rgba),
                part("same", Some("page"), 20, 20, 80, 10, rgba),
            ],
        };
        let (red, blue, green) = ([255, 0, 0, 255], [0, 0, 255, 255], [0, 255, 0, 255]);
        // The most that shows of each color.
        let inked = |f: &Pixmap| {
            f.data().chunks_exact(4).fold([0; 3], |a, px| [a[0].max(px[0]), a[1].max(px[1]), a[2].max(px[2])])
        };
        let fine = |f: &Pixmap, k: u64| {
            let mut all = inked(f);
            all.sort_unstable();
            assert!(all[2] > 70, "nothing at {k} ms: {all:?}");
            assert!(all[1] < 110, "two at {k} ms: {all:?}");
        };
        let t = Transition::nudge(Side::Bottom, 20.0).on("page").stagger(5).through();
        for (motion, tr) in [(Motion::Full, &t), (Motion::Reduced, &t), (Motion::Full, &Transition::fade().on("page").through())] {
            let mut a = Anim::new(tr, |v| v, t0, page(red, "a"), page(blue, "b"), r, r, true, motion);
            for k in (0..=240).step_by(4) {
                fine(&a.compose(t0 + ms(k)).unwrap(), k);
            }
            assert_eq!(inked(&a.compose(t0 + ms(240)).unwrap()), [0, 0, 255]);
        }
        // A whole slide: side by side, opaque all the way.
        let push = Transition::slide(Side::Bottom).on("page").through();
        let mut a = Anim::new(&push, |v| v, t0, page(red, "a"), page(blue, "b"), r, r, true, Motion::Full);
        for k in (0..=240).step_by(4) {
            let f = a.compose(t0 + ms(k)).unwrap();
            assert!(f.data().chunks_exact(4).all(|px| [[0, 0, 0], [255, 0, 0], [0, 0, 255]].contains(&[px[0], px[1], px[2]])), "{k} ms");
            assert!(inked(&f)[0].max(inked(&f)[2]) == 255, "nothing at {k} ms");
        }
        // Interrupted while the new page comes in, and while the old one
        // leaves: it goes on from what is on screen.
        let mut a = Anim::new(&t, |v| v, t0, page(red, "a"), page(blue, "b"), r, r, true, Motion::Full);
        for t1 in [t0 + ms(90), t0 + ms(20)] {
            let shown = a.compose(t1).unwrap();
            let mut b = Anim::new(&t, |v| v, t1, a.freeze(t1), page(green, "c"), r, r, true, Motion::Full);
            b.still_root = true;
            assert_eq!(b.compose(t1).unwrap().data(), shown.data());
            for k in (0..=240).step_by(4) {
                fine(&b.compose(t1 + ms(k)).unwrap(), k);
            }
        }
    }

    /// On glass a page is only its words: when the next one can be read the last one is
    /// gone. With ink nothing of it is another.
    #[test]
    fn on_glass_a_page_is_not_read_through_the_other() {
        let t0 = Instant::now();
        let r = rect(0, 0, 100, 40);
        // Words on nothing: the pane is not theirs.
        let page = |x: i32, rgba: [u8; 4]| Snapshot {
            root: None,
            parts: vec![Part { rect: RectF::new(0.0, 0.0, 100.0, 40.0), ..part("page", None, x, 0, 40, 10, rgba) }],
        };
        let most = |glass: bool| {
            crate::theme::scoped_palette(glass.then_some(crate::theme::Palette::Glass));
            let t = Transition::nudge(Side::Right, 20.0).on("page").through();
            let mut a = Anim::new(&t, |v| v, t0, page(0, [255, 0, 0, 255]), page(50, [0, 0, 255, 255]), r, r, true, Motion::Full);
            crate::theme::scoped_palette(None);
            let both = (0..=240).map(|k| {
                let f = a.compose(t0 + Duration::from_millis(k)).unwrap();
                let ink = f.data().chunks_exact(4).fold([0; 2], |m, px| [m[0].max(px[0]), m[1].max(px[2])]);
                assert!(ink[0].max(ink[1]) > 20, "neither at {k} ms: {ink:?}");
                ink[0].min(ink[1])
            });
            both.max().unwrap()
        };
        let (ink, glass) = (most(false), most(true));
        assert!((70..110).contains(&ink), "{ink}");
        assert!(glass < 36, "both at {glass} of 255");
    }

    /// Two 40x10 rows with a white "ink" of 40x4, under it the black box of
    /// the picked one, whose ink is red on the box.
    fn picked(i: usize) -> Element<()> {
        use super::super::element::{column, overlay, Color, Shows, Style};
        let fill = |h: f32, c: Color| {
            overlay(vec![]).with(|s| *s = Style { width: Some(40.0), height: Some(h), background: Some(c), ..Style::new() })
        };
        let cell = |ink: Color| {
            overlay(vec![fill(4.0, ink).valign(super::super::element::Align::Center)]).with(|s| s.height = Some(10.0))
        };
        let (white, red) = (Color::rgb(255, 255, 255), Color::rgb(255, 0, 0));
        let slot = |j: usize| if i == j { fill(10.0, Color::rgb(0, 0, 0)).transition("box") } else { fill(10.0, Color::TRANSPARENT) };
        let row = |j: usize| {
            if i == j {
                overlay(vec![cell(white).shows(Shows::Moving), cell(red).shows(Shows::AtRest)])
            } else {
                overlay(vec![cell(white)])
            }
        };
        overlay(vec![
            column(vec![slot(0), slot(1)]),
            column(vec![cell(red), cell(red)]).transition_lens("lit", "box"),
            column(vec![row(0), row(1)]),
        ])
    }

    #[test]
    fn a_selection_turns_the_ink_of_the_rows_it_goes_over() {
        let px = |f: &Pixmap, y: usize| f.data()[(y * 40 + 20) * 4..][..4].to_vec();
        let (black, white, red) = (vec![0, 0, 0, 255], vec![255; 4], vec![255, 0, 0, 255]);
        // At rest: one ink on the box and the other out of it.
        let rest = crate::ui::render_pixmap(&picked(0), 40, 20, None).unwrap();
        assert_eq!((px(&rest, 1), px(&rest, 5), px(&rest, 15)), (black.clone(), red.clone(), white.clone()));
        assert_eq!(px(&rest, 11), vec![0; 4]);
        // On its way (87.5 %: from y = 8.75 to 18.75): the first row is back
        // to its own ink and the box takes the second one's as it goes.
        let frames = preview(Some(&picked(0)), &picked(1), 40, 20, &Transition::fade(), true, &[0, 100, 200]);
        assert_eq!(frames[0].data(), rest.data());
        let f = &frames[1];
        assert_eq!((px(f, 5), px(f, 10), px(f, 15)), (white.clone(), black, red.clone()));
        let end = crate::ui::render_pixmap(&picked(1), 40, 20, None).unwrap();
        assert_eq!(frames[2].data(), end.data());
        // Back before it lands: it goes on from where it is.
        let frames = preview_interrupted(&picked(0), &picked(1), &picked(0), 40, 20, &Transition::fade(), true, 40, &[0, 200]);
        assert_eq!(frames[0].data(), frames[1].data());
        assert_eq!(frames[2].data(), rest.data());
        // The pointer finds the rows.
        let mut cx = Ctx::default();
        let node = super::super::layout::Layouter::new(&mut cx, &ViewState::default()).layout(&picked(0), 40.0, 20.0);
        assert_eq!(super::super::layout::hit_test(&node, 20.0, 5.0).unwrap()[0], 2);
    }

    #[test]
    fn leaving_rows_can_go_one_after_another() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let r = rect(0, 0, 100, 30);
        let bg = || Some(Layer { pm: solid(100, 30, [0, 0, 0, 255]), x: 0, y: 0 });
        let rows = |n: usize| (0..n).map(|i| part(&format!("r{i}"), None, 0, i as i32 * 10, 100, 10, [255, 255, 255, 255])).collect();
        let old = Snapshot { root: bg(), parts: rows(3) };
        let new = Snapshot { root: bg(), parts: Vec::new() };
        let t = Transition::fade().stagger_out(50);
        let mut a = Anim::new(&t, |v| v, t0, old, new, r, r, true, Motion::Full);
        assert_eq!(a.end(), t0 + ms(300));
        let f = a.compose(t0 + ms(60)).unwrap();
        let red = |y: usize| f.data()[y * 100 * 4];
        // The first one is on its way out, the last one has not started.
        assert!(red(5) < red(15) && red(15) < red(25), "{} {} {}", red(5), red(15), red(25));
        assert_eq!(red(25), 255);
        // What comes in waits until they all left in turn.
        let old = Snapshot { root: bg(), parts: rows(3) };
        let new = Snapshot { root: bg(), parts: vec![part("empty", None, 0, 0, 100, 30, [0, 255, 0, 255])] };
        let a = Anim::new(&t, |v| v, t0, old, new, r, r, true, Motion::Full);
        assert_eq!(a.plan.delay, vec![ms(200)]);
        assert_eq!(a.end(), t0 + ms(400));
        // Without stagger_out they all go together.
        let old = Snapshot { root: bg(), parts: rows(3) };
        let mut a = Anim::new(&Transition::fade(), |v| v, t0, old, Snapshot { root: bg(), parts: Vec::new() }, r, r, true, Motion::Full);
        assert_eq!(a.end(), t0 + ms(200));
        let f = a.compose(t0 + ms(60)).unwrap();
        assert_eq!(f.data()[5 * 400], f.data()[25 * 400]);
    }

    #[test]
    fn without_a_compositor_a_card_over_nothing_slides_in_whole() {
        // A toast over a transparent window: X would hide it while it is
        // half transparent, so it comes in opaque and only moves.
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let r = rect(0, 0, 100, 20);
        let clear = || Some(Layer { pm: Pixmap::new(100, 20).unwrap(), x: 0, y: 0 });
        let old = Snapshot { root: clear(), parts: Vec::new() };
        let new = Snapshot { root: clear(), parts: vec![part("note", None, 0, 0, 100, 20, [9, 9, 9, 255])] };
        let t = Transition::nudge(Side::Left, 40.0);
        let mut a = Anim::new(&t, |v| v, t0, old, new, r, r, false, Motion::Full);
        let f = a.compose(t0 + ms(50)).unwrap();
        let alpha = |x: usize| f.data()[(10 * 100 + x) * 4 + 3];
        // Opaque where it already is; its right end has not arrived yet.
        assert_eq!(alpha(0), 255);
        assert_eq!(alpha(95), 0);
        // With a compositor it fades as it comes.
        let old = Snapshot { root: clear(), parts: Vec::new() };
        let new = Snapshot { root: clear(), parts: vec![part("note", None, 0, 0, 100, 20, [9, 9, 9, 255])] };
        let mut a = Anim::new(&t, |v| v, t0, old, new, r, r, true, Motion::Full);
        let f = a.compose(t0 + ms(50)).unwrap();
        let a0 = f.data()[(10 * 100) * 4 + 3];
        assert!(a0 > 0 && a0 < 255, "{a0}");
    }

    #[test]
    fn an_interruption_carries_named_elements_on_from_where_they_are() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let bg = || Some(Layer { pm: solid(100, 100, [0, 0, 0, 255]), x: 0, y: 0 });
        let row = |y| Snapshot { root: bg(), parts: vec![part("row", None, 0, y, 10, 10, [255, 255, 255, 255])] };
        let r = rect(0, 0, 100, 100);
        let a = Anim::new(&Transition::fade(), |v| v, t0, row(0), row(80), r, r, true, Motion::Full);
        // 87.5 % of the way down at half the time.
        let frozen = a.freeze(t0 + ms(100));
        assert_eq!(frozen.parts.len(), 1);
        assert_eq!(frozen.parts[0].rect, RectF::new(0.0, 70.0, 10.0, 10.0));
        // A new change back up starts from 70 px, not from 0 or 80.
        let t1 = t0 + ms(100);
        let mut b = Anim::new(&Transition::fade(), |v| v, t1, frozen, row(0), r, r, true, Motion::Full);
        b.still_root = true;
        let white = |f: &Pixmap| -> Vec<usize> { (0..100).filter(|y| f.data()[y * 100 * 4] == 255).collect() };
        assert_eq!(white(&b.compose(t1).unwrap()), (70..80).collect::<Vec<_>>());
        let mid = white(&b.compose(t1 + ms(100)).unwrap());
        assert!(mid.first().is_some_and(|&y| y > 0 && y < 70), "{mid:?}");
        assert_eq!(white(&b.compose(b.end()).unwrap()), (0..10).collect::<Vec<_>>());
    }

    #[test]
    fn a_box_that_stops_painting_fades_its_old_picture_out() {
        // The dot of a workspace that becomes the focused one: its slot
        // stays, the dot turns into a named pill drawn apart.
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let bg = || Some(Layer { pm: solid(100, 100, [0, 0, 0, 255]), x: 0, y: 0 });
        let old = Snapshot { root: bg(), parts: vec![part("ws-5", None, 0, 40, 10, 10, [255, 255, 255, 255])] };
        let mut slot = part("ws-5", None, 0, 40, 10, 10, [0, 0, 0, 0]);
        slot.layer = None;
        let new = Snapshot { root: bg(), parts: vec![slot] };
        let r = rect(0, 0, 100, 100);
        let mut a = Anim::new(&Transition::fade(), |v| v, t0, old, new, r, r, true, Motion::Full);
        let dot = |f: &Pixmap| f.data()[(45 * 100 + 5) * 4];
        assert_eq!(dot(&a.compose(t0).unwrap()), 255);
        let mid = dot(&a.compose(t0 + ms(60)).unwrap());
        assert!(mid > 0 && mid < 255, "{mid}");
        assert_eq!(dot(&a.compose(a.end()).unwrap()), 0);
        // Interrupted halfway, the next change starts from what showed.
        let frozen = a.freeze(t0 + ms(60));
        assert!(frozen.parts[0].layer.is_some());
        let mut again = part("ws-5", None, 0, 40, 10, 10, [0, 0, 0, 0]);
        again.layer = None;
        let mut b = Anim::new(&Transition::fade(), |v| v, t0 + ms(60), frozen, Snapshot { root: bg(), parts: vec![again] }, r, r, true, Motion::Full);
        b.still_root = true;
        assert_eq!(dot(&b.compose(t0 + ms(60)).unwrap()), mid);
    }

    #[test]
    fn the_ghost_takes_the_place_of_the_icon_it_lands_on() {
        // Workspaces 1 to 3 with an app icon (red) on 2 and 3: the ghost
        // (blue, named inside its button) goes from 1 to 3. The icon of 3
        // stays until the ghost gets there and is gone once it covers half
        // of it, and the icon of 1 comes back as the ghost leaves: no
        // faded copy beside the ghost.
        let t0 = Instant::now();
        let bg = || Some(Layer { pm: solid(60, 20, [0, 0, 0, 255]), x: 0, y: 0 });
        let red = [255, 0, 0, 255];
        let empty = |name: &str, x: i32| Part { layer: None, ..part(name, None, x, 0, 20, 20, [0, 0, 0, 0]) };
        let ghost = |on: &str, x: i32| part("ws-active", Some(on), x, 0, 20, 20, [0, 0, 255, 255]);
        let old = Snapshot {
            root: bg(),
            parts: vec![empty("ws-1", 0), ghost("ws-1", 0), part("ws-2", None, 20, 0, 20, 20, red), part("ws-3", None, 40, 0, 20, 20, red)],
        };
        let new = Snapshot {
            root: bg(),
            parts: vec![part("ws-1", None, 0, 0, 20, 20, red), part("ws-2", None, 20, 0, 20, 20, red), empty("ws-3", 40), ghost("ws-3", 40)],
        };
        let r = rect(0, 0, 60, 20);
        let mut a = Anim::new(&Transition::fade(), |v| v, t0, old, new, r, r, true, Motion::Full);
        // The moment the ghost has gone `p` of its way.
        let when = |a: &Anim, p: f32| a.start + a.dur.mul_f32(1.0 - (1.0 - p).cbrt());
        let red_at = |f: &Pixmap, x: usize| f.data()[(10 * 60 + x) * 4];
        let t = when(&a, 0.2);
        let f = a.compose(t).unwrap();
        assert_eq!(red_at(&f, 2), 0, "the icon of 1 shows while the ghost still covers it");
        assert_eq!(red_at(&f, 50), 255, "the icon of 3 fades before the ghost gets there");
        let t = when(&a, 0.45);
        assert_eq!(red_at(&a.compose(t).unwrap(), 50), 255, "the icon of 3 fades before the ghost gets there");
        let t = when(&a, 0.55);
        assert_eq!(red_at(&a.compose(t).unwrap(), 2), 255, "the icon of 1 isn't back once the ghost left");
        let t = when(&a, 0.8);
        assert_eq!(red_at(&a.compose(t).unwrap(), 58), 0, "a faded icon of 3 shows beside the ghost");
    }

    #[test]
    fn what_is_named_inside_a_growing_card_stays_over_it() {
        // The music card grows with a longer title (and moves up, the
        // popup keeps it centered): it moves (FLIP) and is drawn over the
        // rest, but its info column must stay over it.
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let card = |y, h| part("card", None, 0, y, 100, h, [60, 60, 60, 255]);
        let info = |y, h| part("info", Some("card"), 10, y, 50, h, [255, 255, 255, 255]);
        let old = Snapshot { root: None, parts: vec![card(10, 40), info(20, 10)] };
        let new = Snapshot { root: None, parts: vec![card(0, 60), info(10, 30)] };
        let r = rect(0, 0, 100, 60);
        let t = Transition::nudge(Side::Right, 24.0).on("info");
        let mut a = Anim::new(&t, |v| v, t0, old, new, r, r, true, Motion::Full);
        let at = |f: &Pixmap, x: usize, y: usize| f.data()[(y * 100 + x) * 4];
        assert_eq!(at(&a.compose(t0).unwrap(), 15, 25), 255, "the info is hidden under its card");
        assert_eq!(at(&a.compose(a.end()).unwrap(), 15, 35), 255);
        let mid = a.compose(t0 + ms(100)).unwrap();
        assert!((10..60).any(|x| at(&mid, x, 25) > 200), "the info is hidden under its card");
    }

    #[test]
    fn what_leaves_a_moving_card_is_not_hidden_under_it() {
        // The music card loses its volume row: it shrinks and moves down
        // (the popup keeps it centered), drawn over the rest. The row fades
        // where it was, over the card, from the first frame.
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let card = |y, h| part("card", None, 0, y, 100, h, [60, 60, 60, 255]);
        let row = part("row", Some("card"), 10, 45, 80, 10, [255, 255, 255, 255]);
        let old = Snapshot { root: None, parts: vec![card(0, 60), row] };
        let new = Snapshot { root: None, parts: vec![card(10, 50)] };
        let r = rect(0, 0, 100, 60);
        let mut a = Anim::new(&Transition::fade().resize("card"), |v| v, t0, old, new, r, r, true, Motion::Full);
        let at = |f: &Pixmap, x: usize, y: usize| f.data()[(y * 100 + x) * 4];
        assert_eq!(at(&a.compose(t0).unwrap(), 50, 50), 255, "the row is hidden under its card");
        assert!(at(&a.compose(t0 + ms(60)).unwrap(), 50, 50) > 70, "the row is hidden under its card");
        assert_eq!(at(&a.compose(a.end()).unwrap(), 50, 50), 60);
    }

    #[test]
    fn a_stack_without_a_panel_does_not_wipe_its_new_card_in() {
        // Two toasts become three: the window grows by one card, but with
        // nothing behind the cards there is no edge to grow, so the new one
        // shows whole from the start (sliding from the bar), not cut by the
        // window's height on its way.
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let clear = |h| Some(Layer { pm: Pixmap::new(100, h).unwrap(), x: 0, y: 0 });
        let card = |name: &str, y| part(name, None, 0, y, 100, 10, [9, 9, 9, 255]);
        let old = Snapshot { root: clear(20), parts: vec![card("a", 0), card("b", 10)] };
        let new = Snapshot { root: clear(30), parts: vec![card("a", 0), card("b", 10), card("c", 20)] };
        let t = Transition::nudge(Side::Left, 40.0);
        let mut a = Anim::new(&t, |v| v, t0, old, new, rect(0, 0, 100, 20), rect(0, 0, 100, 30), false, Motion::Full);
        let f = a.compose(t0 + ms(30)).unwrap();
        assert_eq!(f.height(), 30);
        // The bottom row of the new card is already there (on the left).
        assert_eq!(f.data()[(29 * 100) * 4 + 3], 255);
    }

    #[test]
    fn reopening_while_closing_plays_the_opening_from_the_same_spot() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let r = rect(0, 0, 40, 4);
        let pic = || Snapshot::of(Layer { pm: solid(40, 4, [255, 0, 0, 255]), x: 0, y: 0 });
        // Closing goes 20 px to the right; opening comes 20 px from the right.
        let mut close = Anim::new(&Transition::nudge(Side::Left, 20.0), |v| v, t0, pic(), Snapshot::default(), r, r, true, Motion::Full);
        close.closing = true;
        let t1 = t0 + ms(60);
        let shown = close.compose(t1).unwrap();
        let back = close.reverse(t1, 200);
        let mut open = Anim::new(&Transition::nudge(Side::Right, 20.0), |v| v, t1 - back, Snapshot::default(), pic(), r, r, true, Motion::Full);
        let next = open.compose(t1).unwrap();
        // Same place, same opacity (give or take a rounding).
        let first = |f: &Pixmap| (0..40).find(|&x| f.data()[x * 4 + 3] > 0);
        assert_eq!(first(&shown), first(&next));
        let a = |f: &Pixmap| f.data()[39 * 4 + 3] as i32;
        assert!((a(&shown) - a(&next)).abs() <= 3, "{} {}", a(&shown), a(&next));
        // Nothing done yet: no time back; all done: the whole opening.
        assert_eq!(close.reverse(t0, 200).as_millis(), 200);
        assert_eq!(close.reverse(close.end(), 200).as_millis(), 0);
    }

    #[test]
    fn a_frozen_frame_fades_where_it_is_instead_of_moving_again() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let r = rect(0, 0, 40, 4);
        let shown = Snapshot::of(Layer { pm: solid(40, 4, [255, 0, 0, 255]), x: 0, y: 0 });
        let new = Snapshot::of(Layer { pm: solid(40, 4, [0, 0, 255, 255]), x: 0, y: 0 });
        let mut a = Anim::new(&Transition::nudge(Side::Left, 20.0), |v| v, t0, shown, new, r, r, true, Motion::Full);
        a.still_root = true;
        let f = a.compose(t0 + ms(50)).unwrap();
        // The old frame still covers the left edge (it did not slide right).
        assert!(f.data()[0] > 0, "{:?}", &f.data()[..4]);
    }

    /// The drop stretches as it goes, is thinner then, never is out of its band and ends in
    /// its place for good.
    #[test]
    fn a_drop_stretches_and_settles() {
        let (from, to) = (RectF::new(100.0, 10.0, 90.0, 60.0), RectF::new(500.0, 10.0, 90.0, 60.0));
        for (from, to) in [(from, to), (to, from)] {
            let d = Drops::new(0, from, to, 1.25);
            let (band, mut longest) = (d.band(), 0.0f32);
            for ms in 0..=d.rests.as_millis() as u64 + 20 {
                let (r, up) = d.at(Duration::from_millis(ms));
                assert!((0.0..=1.0).contains(&up) && r.w >= 4.0, "{ms} ms: {r:?} {up}");
                assert!(band.intersect(&r).is_some_and(|i| (i.w - r.w).abs() < 0.01 && (i.h - r.h).abs() < 0.01), "{ms} ms: {r:?} is out of {band:?}");
                longest = longest.max(r.w);
            }
            assert!(longest > 1.5 * to.w, "it doesn't stretch: {longest}");
            assert_eq!(d.at(Duration::ZERO).0, from);
            assert_eq!(d.at(d.rests), (to, 0.0));
            // Nor does it jump there.
            let (last, up) = d.at(d.rests - Duration::from_millis(1));
            assert!((last.x - to.x).abs() < 0.6 && (last.right() - to.right()).abs() < 0.6 && up == 0.0, "{last:?}");
            assert!(d.rests < Duration::from_millis(900), "{:?}", d.rests);
        }
    }

    /// A page that goes by behind something is not drawn there, and is whole around it.
    #[test]
    fn a_page_is_cut_where_it_passes_behind_something() {
        let r = RectF::new(0.0, 0.0, 100.0, 80.0);
        for hole in [RectF::new(60.0, 0.0, 40.0, 20.0), RectF::new(20.0, 20.0, 30.0, 30.0), RectF::new(-5.0, 70.0, 400.0, 50.0), RectF::new(0.0, 0.0, 100.0, 80.0)] {
            let parts: Vec<_> = beside(r, hole).collect();
            for y in 0..80 {
                for x in 0..100 {
                    let at = (x as f32 + 0.5, y as f32 + 0.5);
                    let n = parts.iter().filter(|p| p.contains(at.0, at.1)).count();
                    assert_eq!(n, usize::from(!hole.contains(at.0, at.1)), "{hole:?} {at:?}");
                }
            }
        }
        // In a transition: the red page goes and the green one comes, behind the clear corner.
        let (page, corner) = (RectF::new(0.0, 0.0, 100.0, 80.0), RectF::new(60.0, 0.0, 40.0, 20.0));
        let snap = |c: [u8; 4]| {
            let part = |name: &str, rect: RectF, layer| Part { name: name.into(), parent: None, rect, layer, clip: None, under: false, lens: None, strip: None };
            let all = Layer { pm: solid(100, 80, c), x: 0, y: 0 };
            Snapshot { root: None, parts: vec![part("page", page, Some(all)), part("corner", corner, None)] }
        };
        let area = Rect { x: 0, y: 0, w: 100, h: 80 };
        let t = Transition::nudge(Side::Right, 30.0).on("page").through().around("corner").ms(200);
        let t0 = Instant::now();
        let mut a = Anim::new(&t, |v| v, t0, snap([200, 0, 0, 255]), snap([0, 200, 0, 255]), area, area, true, Motion::Full);
        for ms in [0, 20, 60, 100, 150] {
            let pm = a.compose(t0 + Duration::from_millis(ms)).unwrap();
            for (x, y) in [(61, 1), (80, 10), (99, 19)] {
                assert_eq!(pm.pixel(x, y).unwrap().alpha(), 0, "{ms} ms: something shows at {x},{y}");
            }
            assert!(pm.pixel(40, 60).unwrap().alpha() > 0, "{ms} ms");
        }
    }

    /// The tabs' box goes as a drop also when the page that comes has a lens of its own, and
    /// all the rest being there, only where it goes is drawn.
    #[test]
    fn the_box_of_the_tabs_is_the_drop_that_goes() {
        let (w, h) = (400u32, 100u32);
        let part = |name: &str, rect: RectF, c: [u8; 4], lens: Option<&str>| {
            let layer = Layer { pm: solid(rect.w as u32, rect.h as u32, c), x: rect.x as i32, y: rect.y as i32 };
            Part { name: name.into(), parent: None, rect, layer: Some(layer), clip: None, under: false, lens: lens.map(Into::into), strip: None }
        };
        let snap = |x: f32, page: [u8; 4], own: Option<&str>| {
            let mut parts = vec![part("page", RectF::new(0.0, 40.0, 400.0, 60.0), page, None)];
            if let Some(own) = own {
                parts.extend([part(own, RectF::new(10.0, 60.0, 40.0, 20.0), [9, 9, 9, 255], None), part("own-ink", RectF::new(0.0, 60.0, 90.0, 20.0), [8, 8, 8, 255], Some(own))]);
                parts.iter_mut().skip(1).for_each(|p| p.parent = Some("page".into()));
            }
            parts.push(part("mark", RectF::new(x, 0.0, 60.0, 30.0), [0, 0, 200, 255], None));
            parts.push(part("ink", RectF::new(0.0, 0.0, 400.0, 30.0), [200, 200, 0, 255], Some("mark")));
            Snapshot { root: Some(Layer { pm: Pixmap::new(w, h).unwrap(), x: 0, y: 0 }), parts }
        };
        let area = Rect { x: 0, y: 0, w, h };
        let t = Transition::nudge(Side::Right, 30.0).on("page").through().liquid().ms(200);
        let t0 = Instant::now();
        let mut a = Anim::new(&t, |v| v, t0, snap(20.0, [200, 0, 0, 255], None), snap(300.0, [0, 200, 0, 255], Some("own")), area, area, true, Motion::Full);
        assert_eq!(a.drops.len(), 1);
        let ms = Duration::from_millis;
        assert!(a.done(a.end()) && !a.done(t0 + ms(210)) && a.end() > t0 + ms(300));
        let (mut last, mut longest) = (None, 0);
        for at in (0..700).step_by(8) {
            let (pm, only) = a.compose_into(t0 + ms(at), last.take()).unwrap();
            // Along the middle of the strip: one run, as long as the drop is.
            let run = (0..w).filter(|x| pm.pixel(*x, 15).unwrap().alpha() > 0).count();
            longest = longest.max(run);
            if at > 216 {
                assert!(only.y + only.h as i32 <= 40 || only.h == 0, "{at} ms: {only:?}");
            }
            // As if it had been drawn all over again.
            assert!(pm == a.compose(t0 + ms(at)).unwrap(), "{at} ms");
            a.last = Some((pm.data().as_ptr() as usize, a.told(t0 + ms(at))));
            last = Some(pm);
        }
        assert!(longest > 90, "{longest}");
        let end = a.compose(a.end()).unwrap();
        assert_eq!((0..w).filter(|x| end.pixel(*x, 15).unwrap().alpha() > 0).collect::<Vec<_>>(), (300..360).collect::<Vec<_>>());
    }
}
