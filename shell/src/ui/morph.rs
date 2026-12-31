//! The timeline of a panel (`ui::shape`): how its outline, its shadow and
//! its content stand at any moment. Pure state: the engine asks for a
//! `Frame` and shows it. Every change starts from what is on screen, so
//! interrupting it at any point is just another change.

use std::time::{Duration, Instant};

use super::element::Key;
use super::shape::{sideways, Drawn, Look, Outline};
use super::transition::{scaled_ms, Motion, Side};

/// Opening, and any change of size once open; closing.
const OPEN: u32 = 240;
const RESIZE: u32 = 220;
const CLOSE: u32 = 200;
/// Closing to open again at another side of the screen, or from the bar and not
/// from the edge over it.
const LEAVE: u32 = 140;
/// The content goes away and comes back (a new page does both in turn).
const HIDE: u32 = 70;
const SHOW: u32 = 170;
/// A box that doesn't come out of anything fades in and out.
const FADE: u32 = 90;
/// On opening it waits until the box is all there.
const WAIT: u32 = 50;
/// Out of the bar the box is there from the start, and grows with its content
/// in it: only what the bar had in its place goes first.
const LEAD: u32 = 16;
const COVER: u32 = 40;
/// Something else says when.
const NEVER: Duration = Duration::from_secs(3600);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Ease {
    Linear,
    OutQuad,
    /// The one of the transitions (`transition::ease_out`).
    OutCubic,
    OutQuart,
    /// OutQuart's pace with about 1% of overshoot.
    Spring,
    /// Slow at both ends (`recolor`).
    Both,
    /// What is left of that one when this much of it, of 65536, had gone: all of its way in it.
    Late(u16),
    /// Of an outline: each way at the pace of a spring of its own.
    Water(Water),
}

/// A swing that comes to rest, in a closed form: it is where it is at that
/// moment, however many frames there were.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spring {
    /// Seconds of a swing with nothing holding it.
    pub period: f32,
    /// 1.0: it never goes past its end.
    pub damping: f32,
}
impl Spring {
    const fn new(period: f32, damping: f32) -> Self {
        Self { period, damping }
    }
    /// How far from its end it is `t` seconds after it was `x` away, going at `v`.
    fn at(self, x: f32, v: f32, t: f32) -> f32 {
        if t <= 0.0 {
            return x;
        }
        let (w, z) = (std::f32::consts::TAU / self.period.max(1e-3), self.damping);
        if z < 0.999 {
            let d = w * (1.0 - z * z).sqrt();
            (-z * w * t).exp() * (x * (d * t).cos() + (v + z * w * x) / d * (d * t).sin())
        } else {
            (-w * t).exp() * (x + (v + w * x) * t)
        }
    }
    /// Seconds until it is nearer than what can be seen, for good.
    fn rests(self, x: f32, v: f32) -> f32 {
        const SEEN: f32 = 0.35;
        let (w, z) = (std::f32::consts::TAU / self.period.max(1e-3), self.damping.min(1.0));
        let far = (x.abs() + v.abs() / w).max(SEEN);
        // One that does not swing is slower at the end.
        let slow = if z < 0.999 { 1.0 / (1.0 - z * z).sqrt().max(0.2) } else { 1.0 + (far / SEEN).ln() };
        (far * slow / SEEN).ln().max(0.0) / (z * w)
    }
}

/// How a drop goes: first away from what it hangs from, and then along it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Water {
    deep: Spring,
    wide: Spring,
    /// Seconds the second one waits.
    lag: f32,
    /// It hangs from a side of the screen.
    aside: bool,
}
impl Water {
    /// A menu out of the bar, and a page out of the notch, that is heavier.
    const MENU: Self = Self { deep: Spring::new(0.36, 0.80), wide: Spring::new(0.40, 0.88), lag: 0.012, aside: false };
    const PAGE: Self = Self { deep: Spring::new(0.42, 0.86), wide: Spring::new(0.42, 0.86), lag: 0.0, aside: false };
    const SIZE: Self = Self { deep: Spring::new(0.34, 0.90), wide: Spring::new(0.34, 0.90), lag: 0.0, aside: false };
    const BACK: Self = Self { deep: Spring::new(0.26, 1.0), wide: Spring::new(0.26, 1.0), lag: 0.0, aside: false };

    /// At the speed of the animations, for what comes from that side.
    fn from(mut self, side: Side) -> Self {
        let k = scaled_ms(1000) as f32 / 1000.0;
        for s in [&mut self.deep, &mut self.wide] {
            s.period *= k;
        }
        (self.lag, self.aside) = (self.lag * k, sideways(side));
        self
    }
    /// When there is only that much of the way left, both ways.
    fn when(&self, left: f32) -> Duration {
        let near = |t: f32| self.deep.at(1.0, 0.0, t).max(self.wide.at(1.0, 0.0, t - self.lag)) <= left;
        // Five swings, however slow they are.
        let step = self.deep.period.max(self.wide.period) * 0.005;
        let t = (0..1000).map(|i| i as f32 * step).find(|t| near(*t)).unwrap_or(0.0);
        Duration::from_secs_f32(t)
    }
    /// The one of that part of an outline (`Outline::array`), and when it starts.
    fn of(&self, i: usize) -> (Spring, f32) {
        let deep = match i {
            0 | 2 => self.aside,
            1 | 3 => !self.aside,
            _ => false,
        };
        if deep { (self.deep, 0.0) } else { (self.wide, self.lag) }
    }
}
/// A drop is thicker than a pane, and lights up as it comes out: for this long.
const WET: u32 = 380;
/// What it says comes once there is only this much of its way left, or its sides
/// would cut it; and it is there when there is as little as that.
const ROOM: [f32; 2] = [0.13, 0.015];
/// What it says goes first, and then it: its sides would cut the words on their way.
const FIRST: u32 = 40;
/// The notch of a bar of glass has a rim, that would show in what comes out of it
/// or goes back there: it is only seen when they are one, for this long.
const ONE: u32 = 50;

impl Ease {
    pub(super) fn at(self, t: f32) -> f32 {
        let u = 1.0 - t.clamp(0.0, 1.0);
        match self {
            Ease::Linear => 1.0 - u,
            Ease::Both => (1.0 - u) * (1.0 - u) * (1.0 + 2.0 * u),
            Ease::Late(had) => {
                let had = f32::from(had) / 65536.0;
                ((Ease::Both.at(t) - had) / (1.0 - had)).max(0.0)
            }
            Ease::OutQuad => 1.0 - u * u,
            Ease::OutCubic => 1.0 - u.powi(3),
            Ease::OutQuart | Ease::Water(_) => 1.0 - u.powi(4),
            Ease::Spring => {
                const S: f32 = 0.35;
                // Quartic with a small push past the end that comes back.
                1.0 - u.powi(4) + S * 4.0 * u.powi(3) * (1.0 - u) * (1.0 - u)
            }
        }
    }
}

/// Values that go from one state to another in a given time.
#[derive(Clone, Copy, Debug)]
struct Track<const N: usize> {
    from: [f32; N],
    to: [f32; N],
    start: Instant,
    dur: Duration,
    ease: Ease,
    /// How fast it went when it set off, per second: water does not stop to turn.
    vel: [f32; N],
}

fn ms(v: u32) -> Duration {
    Duration::from_millis(u64::from(scaled_ms(v)))
}

impl<const N: usize> Track<N> {
    fn still(v: [f32; N], now: Instant) -> Self {
        Self { from: v, to: v, start: now, dur: Duration::ZERO, ease: Ease::Linear, vel: [0.0; N] }
    }

    fn at(&self, now: Instant) -> [f32; N] {
        if let Ease::Water(w) = self.ease {
            return self.swing(now, &w, |v| v);
        }
        self.along(now, |k| k)
    }

    fn swing(&self, now: Instant, w: &Water, step: impl Fn(f32) -> f32) -> [f32; N] {
        if self.done(now) {
            return self.to;
        }
        let t = now.saturating_duration_since(self.start).as_secs_f32();
        std::array::from_fn(|i| {
            let (spring, wait) = w.of(i);
            step(self.to[i] + spring.at(self.from[i] - self.to[i], self.vel[i], t - wait))
        })
    }

    /// `at` in steps of 1/`steps`, too small to see: the slow end of a
    /// movement takes a frame for each of them and not for every refresh.
    fn stepped(&self, now: Instant, steps: f32) -> [f32; N] {
        if let Ease::Water(w) = self.ease {
            // Its end is long: half as many steps.
            return self.swing(now, &w, |v| (v * steps * 0.5).round() / (steps * 0.5));
        }
        let most = self.from.iter().zip(&self.to).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        self.along(now, |k| if most > 0.0 { (k * most * steps).round() / (most * steps) } else { k })
    }

    fn along(&self, now: Instant, step: impl Fn(f32) -> f32) -> [f32; N] {
        if self.done(now) {
            return self.to;
        }
        // Before a change without a way there: no time over no time is not a number.
        if self.dur.is_zero() {
            return self.from;
        }
        let t = now.saturating_duration_since(self.start).as_secs_f32() / self.dur.as_secs_f32();
        let k = step(self.ease.at(t));
        std::array::from_fn(|i| self.from[i] + (self.to[i] - self.from[i]) * k)
    }

    fn done(&self, now: Instant) -> bool {
        now >= self.start + self.dur
    }

    /// How much of the way is done.
    fn share(&self, now: Instant) -> f32 {
        if self.dur.is_zero() { 0.0 } else { self.ease.at(now.saturating_duration_since(self.start).as_secs_f32() / self.dur.as_secs_f32()) }
    }

    /// Head for `to` from where it is, `wait` from now.
    fn go(&mut self, to: [f32; N], now: Instant, wait: Duration, dur: Duration, ease: Ease) {
        let from = self.at(now);
        let (mut dur, mut vel) = (dur, [0.0; N]);
        if let Ease::Water(w) = ease {
            const BIT: Duration = Duration::from_millis(2);
            if let Some(before) = now.checked_sub(BIT).filter(|b| *b >= self.start && !self.done(now)) {
                let was = self.at(before);
                vel = std::array::from_fn(|i| (from[i] - was[i]) / BIT.as_secs_f32());
            }
            let rests = (0..N).map(|i| {
                let (s, wait) = w.of(i);
                s.rests(from[i] - to[i], vel[i]) + wait
            });
            dur = Duration::from_secs_f32(rests.fold(0.0, f32::max));
        }
        *self = if from == to && vel == [0.0; N] { Self::still(to, now) } else { Self { from, to, start: now + wait, dur, ease, vel } };
    }
}

/// Where the panel should be and look like, as the tree now says.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Target {
    pub outline: Outline,
    pub look: Look,
    pub home: Outline,
    pub merges: bool,
    pub page: Key,
    /// The element that stays from page to page, and where it ends from the
    /// edge of the panel it is at (`Shape::still`).
    pub still: Option<(Key, f32)>,
    /// `Shape::on_bar`.
    pub on_bar: bool,
    /// How far the content slides in, whole pixels, and from which side.
    pub slide: f32,
    pub from: Side,
    /// `Shape::glides`.
    pub glides: bool,
}

/// What to show at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Frame {
    pub drawn: Drawn,
    /// Where the content goes from its place in the layout.
    pub shift: (i32, i32),
    /// How much the fill covers the content (1 = nothing of it shows).
    pub veil: f32,
    /// The veil starts this far from the panel's corner.
    pub veil_from: (f32, f32),
    /// How far it is on its way to another look, 0..=1; None: it is there.
    pub share: Option<f32>,
    /// That look.
    pub end: Look,
}

#[derive(Debug)]
pub(crate) struct Morph {
    target: Target,
    motion: Motion,
    outline: Track<8>,
    look: Track<14>,
    lift: Track<1>,
    alpha: Track<1>,
    cover: Track<1>,
    veil: Track<1>,
    slide: Track<1>,
    /// The content painted is of another page: it goes once it is covered.
    stale: bool,
    /// Where the target was when the content showing was painted.
    base: Outline,
    /// The content rides on the left edge (its rail stays), not the middle.
    left: bool,
    /// Beside a bar that stands: the content rides on the top edge (its box
    /// changed size around it), not the middle.
    top: bool,
    /// A transition of the content places it (`play`): the box only cuts it.
    apart: bool,
    veil_from: f32,
    closing: bool,
    /// Of glass: when it began to come out.
    wet: Option<Instant>,
    /// At another side of the screen: once it closes here it opens there.
    next: Option<Box<Target>>,
}

fn look_array(l: &Look) -> [f32; 14] {
    let s = l.shadow.unwrap_or(super::element::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, color: Default::default(), inset: false });
    let c = |c: super::element::Color| [c.r, c.g, c.b, c.a].map(f32::from);
    let ([a, b, d, e], [f, g, h, i]) = (c(l.fill), c(l.border.1));
    [a, b, d, e, f, g, h, i, l.border.0, f32::from(s.color.a), s.y, s.blur, s.spread, f32::from(l.ring.1.a)]
}

fn look_from(v: [f32; 14], like: &Look) -> Look {
    let c = |i: usize| super::element::Color {
        r: v[i].round() as u8,
        g: v[i + 1].round() as u8,
        b: v[i + 2].round() as u8,
        a: v[i + 3].round() as u8,
    };
    Look {
        fill: c(0),
        border: (v[8], c(4)),
        ring: (like.ring.0, super::element::Color { a: v[13].round() as u8, ..like.ring.1 }),
        shadow: like.shadow.map(|s| super::element::Shadow {
            color: super::element::Color { a: v[9].round() as u8, ..s.color },
            y: v[10],
            blur: v[11],
            spread: v[12],
            ..s
        }),
        rim: like.rim,
    }
}

impl Morph {
    /// The panel comes out of its home; its content is painted.
    pub fn open(target: Target, motion: Motion, now: Instant) -> Self {
        let mut m = Self {
            motion,
            outline: Track::still(target.home.array(), now),
            look: Track::still(look_array(&target.look), now),
            lift: Track::still([0.0], now),
            alpha: Track::still([0.0], now),
            cover: Track::still([0.0], now),
            veil: Track::still([1.0], now),
            slide: Track::still([target.slide], now),
            stale: false,
            base: target.outline,
            left: false,
            top: false,
            apart: false,
            veil_from: 0.0,
            closing: false,
            wet: None,
            next: None,
            target,
        };
        m.enter(now);
        m
    }

    fn enter(&mut self, now: Instant) {
        self.closing = false;
        self.top = false;
        self.apart = false;
        self.wet = (self.motion == Motion::Full && self.glass()).then_some(now);
        let to = self.target.outline.array();
        match self.motion {
            Motion::Off => {
                self.outline = Track::still(to, now);
                self.stale = false;
                for t in [&mut self.lift, &mut self.alpha, &mut self.cover] {
                    *t = Track::still([1.0], now);
                }
                for t in [&mut self.veil, &mut self.slide] {
                    *t = Track::still([0.0], now);
                }
            }
            Motion::Reduced => {
                self.outline = Track::still(to, now);
                self.lift = Track::still([1.0], now);
                self.cover = Track::still([1.0], now);
                // One after the other: a veil on a clear box would show.
                self.alpha.go([1.0], now, Duration::ZERO, ms(FADE), Ease::Linear);
                self.show(now, ms(FADE));
            }
            Motion::Full => {
                let ease = if self.glass() { Ease::Water(self.water()) } else { Ease::Spring };
                self.outline.go(to, now, Duration::ZERO, ms(OPEN), ease);
                self.lift.go([1.0], now, Duration::ZERO, ms(OPEN), Ease::OutQuart);
                let (fade, wait) = if self.target.merges { (0, LEAD) } else { (WAIT, WAIT) };
                self.cover.go([1.0], now, Duration::ZERO, ms(if self.glass() { COVER / 3 } else { COVER }), Ease::Linear);
                self.alpha.go([1.0], now, Duration::ZERO, ms(fade), Ease::Linear);
                self.show(now, if self.glass() { self.water().when(ROOM[0]) } else { ms(wait) });
            }
        }
    }

    /// How it comes out.
    fn water(&self) -> Water {
        let page = matches!(self.target.from, Side::Top) && self.target.outline.y0 <= 0.5;
        if page { Water::PAGE } else { Water::MENU }.from(self.target.from)
    }

    /// It moves as water does.
    fn glass(&self) -> bool {
        self.target.look.rim > 0.0
    }

    /// How thick it is, and how lit (`shape::Through`).
    fn through(&self, now: Instant) -> super::shape::Through {
        let none = super::shape::Through::default();
        let Some(t) = self.wet.map(|w| now.saturating_duration_since(w).as_secs_f32() / ms(WET).as_secs_f32().max(1e-3)).filter(|t| *t < 1.0) else { return none };
        // It comes up in a moment, and goes with what is left of the way.
        let up = (t / 0.08).min(1.0);
        let (at, to, from) = (self.outline.at(now), self.outline.to, self.outline.from);
        let i = if sideways(self.target.from) { 1 } else { 0 };
        let left = |v: &[f32; 8]| ((v[i + 2] - v[i]) - (to[i + 2] - to[i])).abs();
        let most = left(&from);
        let swell = if self.closing || most < 1.0 { 0.0 } else { (left(&at) / most).min(1.0) * up };
        let step = |v: f32| (v * 24.0).round() / 24.0;
        super::shape::Through { swell: step(swell), glow: step(0.9 * up * (-t * 2.4).exp() * (1.0 - t)), ..none }
    }

    fn show(&mut self, now: Instant, wait: Duration) {
        if self.stale {
            // It is of another page: covered first (`painted` goes on).
            self.veil.go([1.0], now, Duration::ZERO, ms(HIDE), Ease::Linear);
            return;
        }
        // Something of it shows already: go on from there.
        let wait = if self.veil.at(now)[0] < 1.0 { Duration::ZERO } else { wait };
        let drop = self.glass() && self.motion == Motion::Full && !wait.is_zero();
        let water = if let Ease::Water(w) = self.outline.ease { w } else { self.water() };
        let show = if drop { water.when(ROOM[1]).saturating_sub(water.when(ROOM[0])) } else { ms(SHOW) };
        self.veil.go([0.0], now, wait, show, if drop { Ease::Both } else { Ease::OutQuad });
        if self.motion == Motion::Full {
            self.slide.go([0.0], now, wait, ms(SHOW), Ease::OutQuart);
        } else {
            self.slide = Track::still([0.0], now);
        }
    }

    /// The tree was laid out again. True when the content of the new one
    /// has to wait until the old one is covered (`ready`).
    pub fn update(&mut self, target: Target, motion: Motion, now: Instant) {
        self.motion = motion;
        if self.target.page != target.page || self.target.outline != target.outline {
            self.join(now);
        }
        if self.target.from != target.from || self.target.outline.hangs_apart(&target.outline) {
            if motion == Motion::Off {
                *self = Self::open(target, motion, now);
                return;
            }
            if !self.closing {
                self.close(motion, now);
                self.outline.dur = self.outline.dur.min(ms(LEAVE));
                self.lift.dur = self.lift.dur.min(ms(LEAVE));
            }
            self.next = Some(Box::new(target));
            return;
        }
        if self.closing {
            // Opened again on its way home.
            self.next = None;
            self.stale |= self.target.page != target.page;
            self.target = target;
            self.look = Track::still(look_array(&self.target.look), now);
            self.enter(now);
            return;
        }
        if self.target == target {
            return;
        }
        let new_page = self.target.page != target.page || self.target.look.fill != target.look.fill;
        if new_page {
            // The rail only stays put if the box is where it was painted:
            // half way through an opening everything fades.
            let still = matches!((&self.target.still, &target.still), (Some(a), Some(b)) if a == b)
                && self.target.look.fill == target.look.fill
                && (self.left || self.top || self.outline.done(now))
                && self.veil.at(now)[0] < 1.0;
            let aside = sideways(target.from);
            (self.left, self.top) = (still && !aside, still && aside);
            self.veil_from = if still { target.still.as_ref().map_or(0.0, |s| s.1) } else { 0.0 };
            if self.motion == Motion::Off {
                self.stale = false;
                self.veil = Track::still([0.0], now);
            } else {
                self.stale = true;
                let left = 1.0 - self.veil.at(now)[0];
                self.veil.go([1.0], now, Duration::ZERO, ms(HIDE).mul_f32(left), Ease::Linear);
            }
        }
        // Another theme, or a line around it: without animations it is there.
        let fade = if self.motion == Motion::Off { Duration::ZERO } else { ms(RESIZE) };
        self.look.go(look_array(&target.look), now, Duration::ZERO, fade, Ease::Linear);
        if self.target.outline != target.outline {
            self.top |= !new_page && self.outline.done(now);
            let to = target.outline.array();
            if target.glides && !new_page {
                // What is left of an opening ends where it is by then.
                self.outline.to = to;
            } else if self.motion == Motion::Full {
                // What is left of an opening is never cut short.
                let left = (self.outline.start + self.outline.dur).saturating_duration_since(now);
                let ease = if target.look.rim > 0.0 { Ease::Water(Water::SIZE.from(target.from)) } else { Ease::OutQuart };
                self.outline.go(to, now, Duration::ZERO, ms(RESIZE).max(left), ease);
            } else {
                self.outline = Track::still(to, now);
            }
        }
        self.target = target;
    }

    /// `update` for the same page in other colors: the box waits in its own
    /// until `color` says, and nothing covers the content. False: it can't be
    /// only that.
    pub fn repaint(&mut self, target: Target, now: Instant) -> bool {
        if self.closing || self.stale || self.next.is_some() || self.target.page != target.page || self.target.outline != target.outline {
            return false;
        }
        let from = self.look.at(now);
        self.look = Track { from, to: look_array(&target.look), start: now + NEVER, dur: Duration::ZERO, ease: Ease::Linear, vel: [0.0; 14] };
        self.target = target;
        true
    }

    /// The box goes to the colors of `repaint` from `now` on.
    pub fn color(&mut self, now: Instant, pace: super::recolor::Pace) {
        (self.look.start, self.look.dur, self.look.ease) = (now, pace.dur, pace.ease);
    }

    /// What shows is the content of `page` on this color, or what is left of
    /// it: a change in it may play. Going to another page is the panel's.
    pub fn shows(&self, page: &Key, fill: super::element::Color, now: Instant) -> bool {
        !self.stale && !self.closing && !self.covered(now) && self.target.page == *page && self.target.look.fill == fill
    }

    /// `update` when a transition of the content takes it there: the box goes
    /// at the pace of one `dur` long (None: of the one that plays), and the
    /// content stands where the tree puts it.
    pub fn play(&mut self, target: Target, motion: Motion, dur: Option<Duration>, now: Instant) {
        let was = self.outline;
        let to = target.outline.array();
        self.update(target, motion, now);
        if let Some(target) = self.next.take() {
            *self = Self::open(*target, Motion::Off, now);
            return;
        }
        if motion == Motion::Full && was.to != to {
            let left = (was.start + was.dur).saturating_duration_since(now);
            self.outline = was;
            self.outline.go(to, now, Duration::ZERO, dur.unwrap_or_default().max(left), Ease::OutCubic);
        }
        self.painted(now);
        self.apart = true;
    }

    /// What `play` set off at `was` starts with its first picture, at `at`.
    pub fn begin(&mut self, was: Instant, at: Instant) {
        if self.outline.start == was {
            self.outline.start = at;
        }
        if self.look.start == was {
            self.look.start = at;
        }
    }

    /// The content that stood on its own rides on the box again, from where
    /// they are.
    fn join(&mut self, now: Instant) {
        if std::mem::take(&mut self.apart) {
            self.base = Outline::from_array(self.outline.at(now), self.target.from);
        }
    }

    /// The content of the current tree may be painted: the one showing is of
    /// the same page, or covered.
    pub fn ready(&self, now: Instant) -> bool {
        if self.next.is_some() {
            return self.outline.done(now) && self.alpha.done(now) && self.covered(now);
        }
        !self.stale || self.covered(now)
    }

    /// None of the content shows.
    pub fn covered(&self, now: Instant) -> bool {
        self.veil.at(now)[0] >= 1.0
    }

    /// The content was painted for the current target.
    pub fn painted(&mut self, now: Instant) {
        if let Some(next) = self.next.take() {
            *self = Self::open(*next, self.motion, now);
            return;
        }
        self.base = self.target.outline;
        if std::mem::take(&mut self.stale) && !self.closing {
            if self.motion == Motion::Full {
                self.slide = Track::still([self.target.slide], now);
            }
            self.show(now, self.room(now));
        }
    }

    /// How long until what another page says has room: on its way to a bigger one its
    /// sides would cut it.
    fn room(&self, now: Instant) -> Duration {
        let Ease::Water(w) = self.outline.ease else { return Duration::ZERO };
        let long = |v: &[f32; 8], i: usize| v[i + 2] - v[i];
        let grows = |i: usize| long(&self.outline.at(now), i) < long(&self.outline.to, i) * (1.0 - ROOM[0]);
        if self.motion != Motion::Full || !(grows(0) || grows(1)) {
            return Duration::ZERO;
        }
        (self.outline.start + w.when(ROOM[0])).saturating_duration_since(now)
    }

    /// Go back home; `done` says when it is there.
    pub fn close(&mut self, motion: Motion, now: Instant) {
        self.motion = motion;
        self.closing = true;
        self.next = None;
        self.join(now);
        self.left = false;
        self.top &= !self.outline.done(now);
        self.veil_from = 0.0;
        self.veil.go([1.0], now, Duration::ZERO, ms(if self.glass() && motion == Motion::Full { FIRST + 15 } else { HIDE }), Ease::Linear);
        if motion == Motion::Full {
            // Into the notch at the pace of the notch, that gets narrower as this does.
            let notch = self.target.home.shelf != [0.0; 2];
            let ease = if self.glass() && !notch { Ease::Water(Water::BACK.from(self.target.from)) } else { Ease::OutQuart };
            // One that is still on its way turns at once.
            let far = self.outline.at(now).iter().zip(&self.outline.to).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            let first = if self.glass() && far < 2.0 { FIRST } else { 0 };
            self.outline.go(self.target.home.array(), now, ms(first), ms(CLOSE), ease);
            self.lift.go([0.0], now, ms(first), ms(CLOSE), Ease::OutQuart);
            if self.target.merges {
                // Back in the notch of a bar that goes on at both sides, there is nothing of it to
                // see: it is gone before those sides are, or its square corners would stay alone.
                let beside = self.target.home.shelf.iter().all(|s| *s > 0.0);
                let (wait, show) = if self.glass() { (first + CLOSE - if beside { ONE } else { ONE / 2 }, ONE) } else { (CLOSE - 120, 120) };
                self.cover.go([0.0], now, ms(wait), ms(show), Ease::Linear);
            } else {
                self.alpha.go([0.0], now, ms(HIDE), ms(FADE), Ease::Linear);
            }
        } else {
            self.alpha.go([0.0], now, ms(HIDE), ms(FADE), Ease::Linear);
        }
    }

    /// Its home is there now: what is left of the way back ends on it.
    pub fn land(&mut self, home: Outline) {
        if !self.closing {
            return;
        }
        let home = Outline { shelf: self.target.home.shelf, ..home };
        if self.motion == Motion::Full {
            self.outline.to = home.array();
        }
        self.target.home = home;
    }

    /// Its size changes frame by frame in the tree.
    pub fn glides(&self) -> bool {
        self.target.glides
    }

    pub fn moving(&self, now: Instant) -> bool {
        self.stale
            || self.next.is_some()
            || self.wet.is_some_and(|w| now < w + ms(WET))
            || !(self.outline.done(now)
                && self.look.done(now)
                && [&self.lift, &self.alpha, &self.cover, &self.veil, &self.slide].iter().all(|t| t.done(now)))
    }

    /// The bar is black along it as far as it goes, and not a pixel more: only
    /// away from the bar it goes past its end.
    fn along(&self, mut v: [f32; 8]) -> [f32; 8] {
        let ends = if sideways(self.target.from) { [1, 3] } else { [0, 2] };
        for i in ends {
            let (a, b) = (self.outline.from[i], self.outline.to[i]);
            v[i] = v[i].clamp(a.min(b), a.max(b));
        }
        v
    }

    /// Everything the outline may reach from now on, to size its surface.
    pub fn reach(&self, now: Instant) -> [Outline; 3] {
        let (a, b) = (self.outline.at(now), self.outline.to);
        // The overshoot past the end.
        let k = if matches!(self.outline.ease, Ease::Water(_)) { 0.08 } else { 0.03 };
        let past = std::array::from_fn(|i| b[i] + (b[i] - self.outline.from[i]) * k);
        [a, b, past].map(|v| Outline::from_array(v, self.target.from))
    }

    /// The middle of the outline, along (`i` 0) or down (1), for what it says to go with. Not
    /// of its steps, that are of each side by itself: what is written goes by whole pixels, and
    /// the least of them at half of one made it tremble. Nor past its end, for the same.
    fn middle(&self, i: usize, now: Instant) -> f32 {
        self.goes_as(|v| (v[i] + v[i + 2]) / 2.0, now)
    }
    /// The same of a side of it.
    fn side(&self, i: usize, now: Instant) -> f32 {
        self.goes_as(|v| v[i], now)
    }
    fn goes_as(&self, of: impl Fn(&[f32; 8]) -> f32, now: Instant) -> f32 {
        let (from, to) = (of(&self.outline.from), of(&self.outline.to));
        if (from - to).abs() < 1.0 { to } else { of(&self.outline.at(now)).clamp(from.min(to), from.max(to)) }
    }

    pub fn frame(&self, now: Instant) -> Frame {
        let from = self.target.from;
        let outline = self.outline.stepped(now, 8.0);
        let outline = Outline::from_array(if self.target.on_bar { self.along(outline) } else { outline }, from);
        let cover = self.cover.at(now)[0];
        let hole = (self.target.merges && cover < 1.0).then_some((self.target.home, cover));
        let look = if self.look.done(now) { self.target.look } else { look_from(self.look.at(now), &self.target.look) };
        // The content goes with the box: with the edge it comes from, and
        // along it with the middle or with where it starts.
        let (o, b) = (&outline, &self.base);
        // On glass, that hides nothing of it, not past its end with what the box bounces.
        let side = |i: usize, stepped: f32| if self.glass() { self.side(i, now) } else { stepped };
        let (left, top, right) = (side(0, o.x0) - b.x0, side(1, o.y0) - b.y0, side(2, o.x1) - b.x1);
        let middle = if self.glass() {
            (self.middle(0, now) - (b.x0 + b.x1) / 2.0, self.middle(1, now) - (b.y0 + b.y1) / 2.0)
        } else {
            ((o.x0 + o.x1 - b.x0 - b.x1) / 2.0, (o.y0 + o.y1 - b.y0 - b.y1) / 2.0)
        };
        let (dx, dy) = match from {
            Side::Left => (left, if self.top { top } else { middle.1 }),
            Side::Right => (right, if self.top { top } else { middle.1 }),
            _ => (if self.left { left } else { middle.0 }, top),
        };
        let (dx, dy) = if self.apart { (0.0, 0.0) } else { (dx, dy) };
        let (away, slide) = (from.inward(), self.slide.at(now)[0]);
        Frame {
            drawn: Drawn { outline, look, lift: self.lift.stepped(now, 128.0)[0], alpha: self.alpha.at(now)[0], hole, on_bar: self.target.on_bar, through: self.through(now) },
            shift: ((dx - away.0 * slide).round() as i32, (dy - away.1 * slide).round() as i32),
            veil: self.veil.at(now)[0],
            veil_from: if sideways(from) { (0.0, self.veil_from) } else { (self.veil_from, 0.0) },
            share: (!self.look.done(now)).then(|| self.look.share(now)),
            end: self.target.look,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::element::Color;
    use super::*;

    const HOME: Outline = Outline { x0: 1000.0, y0: 0.0, x1: 1300.0, y1: 40.0, r: 20.0, joint: 16.0, edge: Side::Top, shelf: [0.0; 2] };

    fn page(name: &str, w: f32, h: f32) -> Target {
        Target {
            outline: Outline { x0: 1150.0 - w / 2.0, y0: 0.0, x1: 1150.0 + w / 2.0, y1: h, r: 28.0, joint: 16.0, edge: Side::Top, shelf: [0.0; 2] },
            look: Look { fill: Color::hex(0), border: (0.0, Color::hex(0)), ring: (0.0, Color::hex(0)), shadow: None, rim: 0.0 },
            home: HOME,
            merges: true,
            page: name.into(),
            still: None,
            on_bar: false,
            slide: 8.0,
            from: Side::Top,
            glides: false,
        }
    }

    fn dash(name: &str, w: f32) -> Target {
        Target { still: Some(("rail".into(), 64.0)), ..page(name, w, 400.0) }
    }

    fn at(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    /// What is written goes one way: it never trembles by a pixel as the box settles.
    #[test]
    fn the_content_never_goes_back() {
        for off in [0.0, 0.5, 0.75, 1.0, 40.0, -91.5] {
            for w in [300.5, 421.0, 600.0] {
                let mut to = page("a", w, 90.0);
                (to.outline.x0, to.outline.x1) = (to.outline.x0 + off, to.outline.x1 + off);
                to.look.rim = 1.25;
                let t0 = Instant::now();
                let mut m = Morph::open(to, Motion::Full, t0);
                for way in 0..2 {
                    let from = at(t0, way * 1500);
                    if way == 1 {
                        m.close(Motion::Full, from);
                    }
                    let all: Vec<i32> = (0..1000).map(|i| m.frame(from + Duration::from_micros(i * 1100)).shift.0).collect();
                    let turns = all.windows(2).filter(|w| w[0] != w[1]).map(|w| (w[1] - w[0]).signum()).collect::<Vec<_>>();
                    assert!(turns.windows(2).all(|w| w[0] == w[1]), "{off} {w} {way}: {turns:?}");
                }
            }
        }
        // Nor down and up with the bounce of its box, that comes out of the dock.
        let of = |o: Outline| Outline { y0: 900.0 - o.y1, y1: 900.0, edge: Side::Bottom, ..o };
        let to = page("a", 250.0, 160.0);
        let to = Target { outline: of(to.outline), home: of(to.home), look: Look { rim: 1.25, ..to.look }, slide: 0.0, from: Side::Bottom, on_bar: true, ..to };
        let t0 = Instant::now();
        let m = Morph::open(to, Motion::Full, t0);
        let all: Vec<i32> = (0..1000).map(|i| m.frame(t0 + Duration::from_micros(i * 1100)).shift.1).collect();
        assert!(all[0] > 50 && all.windows(2).all(|w| w[1] <= w[0]) && all[999] == 0, "{all:?}");
    }

    #[test]
    fn other_colors_never_cover_the_content() {
        let t0 = Instant::now();
        let dark = dash("a", 600.0);
        let light = Target { look: Look { fill: Color::hex(0xffffff), ..dark.look }, ..dark.clone() };
        let mut m = Morph::open(dark.clone(), Motion::Full, t0);
        // It may still be opening.
        for open in [200, 900] {
            let now = at(t0, open);
            let (shift, veil) = (m.frame(now).shift, m.frame(now).veil);
            let (to, from) = if m.target.look.fill == light.look.fill { (&dark, 255) } else { (&light, 0) };
            assert!(m.repaint(to.clone(), now) && m.ready(now));
            // The other windows are being painted.
            let f = m.frame(at(now, 1));
            assert_eq!(f.drawn.look.fill.r, from);
            assert!((f.shift.0 - shift.0).abs() <= 1 && (f.veil - veil).abs() < 0.1);
            let go = at(now, 8);
            m.color(go, super::super::recolor::Pace { dur: Duration::from_millis(220), ease: Ease::Both });
            let mut last = from;
            for ms in (0..220).step_by(4) {
                let f = m.frame(at(go, ms));
                assert!(f.veil <= veil, "{ms} ms: nothing goes over it");
                let share = Ease::Both.at(ms as f32 / 220.0);
                let want = (f32::from(from) + (255.0 - 2.0 * f32::from(from)) * share).round() as u8;
                assert!(f.drawn.look.fill.r.abs_diff(want) <= 1, "{ms} ms: with its content");
                assert!(f.drawn.look.fill.r.abs_diff(last) < 8);
                last = f.drawn.look.fill.r;
            }
            assert_eq!(m.frame(at(go, 220)).drawn.look, to.look);
        }
        assert!(!m.moving(at(t0, 1400)));
        // Another page as well: that is the panel's.
        assert!(!m.repaint(Target { page: "b".into(), ..light }, at(t0, 1400)));
    }

    /// Every step of 4 ms from `from` to `to`: nothing jumps.
    fn smooth(m: &Morph, t0: Instant, from: u64, to: u64) {
        let mut last = m.frame(at(t0, from));
        for t in (from + 4..to).step_by(4) {
            let f = m.frame(at(t0, t));
            for (a, b) in last.drawn.outline.array().iter().zip(f.drawn.outline.array()) {
                assert!((a - b).abs() < 75.0, "{t} ms: {last:?} -> {f:?}");
            }
            assert!((last.veil - f.veil).abs() < 0.1, "{t} ms");
            last = f;
        }
    }

    #[test]
    fn a_track_read_before_it_starts_is_a_number() {
        let (t, late) = (Instant::now(), Duration::from_millis(20));
        assert_eq!(Track::still([7.0], t + late).at(t), [7.0]);
        let mut track = Track::still([0.0], t);
        track.go([1.0], t, late, Duration::ZERO, Ease::Spring);
        assert_eq!([track.at(t), track.stepped(t, 8.0), track.at(t + late)], [[0.0], [0.0], [1.0]]);
    }

    #[test]
    fn opens_from_its_home_and_ends_exactly_on_the_page() {
        let t = Instant::now();
        let m = Morph::open(page("a", 900.0, 420.0), Motion::Full, t);
        let f = m.frame(t);
        assert_eq!((f.drawn.outline, f.drawn.hole, f.veil), (HOME, Some((HOME, 0.0)), 1.0));
        smooth(&m, t, 0, 300);
        // A little past the end, never much.
        let most = (0..300).map(|i| m.frame(at(t, i)).drawn.outline.y1).fold(0.0, f32::max);
        assert!(most > 421.0 && most < 428.0, "{most}");
        let f = m.frame(at(t, 300));
        assert_eq!((f.drawn.outline, f.drawn.hole, f.veil, f.shift), (page("a", 900.0, 420.0).outline, None, 0.0, (0, 0)));
        assert!(!m.moving(at(t, 300)) && m.moving(at(t, 200)));
    }

    fn wet(t: Target) -> Target {
        Target { look: Look { rim: 11.0, ..t.look }, ..t }
    }

    /// Glass moves as water: it goes a little past where it stops, and what it
    /// says waits until there is room for it.
    #[test]
    fn glass_comes_out_as_a_drop() {
        let t = Instant::now();
        let m = Morph::open(wet(page("a", 900.0, 420.0)), Motion::Full, t);
        let f = m.frame(t);
        assert_eq!((f.drawn.outline, f.drawn.through), (HOME, Default::default()));
        smooth(&m, t, 0, 900);
        let frames: Vec<Frame> = (0..900).map(|i| m.frame(at(t, i))).collect();
        let most = frames.iter().map(|f| f.drawn.outline.y1).fold(0.0, f32::max);
        assert!(most > 420.2 && most < 432.0, "{most}");
        for (i, f) in frames.iter().enumerate() {
            let o = f.drawn.outline;
            assert!(f.veil >= 1.0 || (o.y1 > 420.0 * 0.6 && o.x1 - o.x0 > 900.0 * 0.6), "{i} ms: words in a drop of {o:?}");
        }
        // It is thick and bright on its way, and a pane at the end.
        assert!(frames[30..80].iter().all(|f| f.drawn.through.swell > 0.3 && f.drawn.through.glow > 0.3));
        let last = &frames[899];
        assert_eq!((last.drawn.outline, last.drawn.through, last.veil), (page("a", 900.0, 420.0).outline, Default::default(), 0.0));
        assert!(!m.moving(at(t, 899)));
    }

    /// From a page to a wider one: its words come when there is room for them, and not
    /// before; to a smaller one, as soon as they can.
    #[test]
    fn a_bigger_page_of_glass_has_room_for_what_it_says() {
        let t = Instant::now();
        let mut m = Morph::open(wet(page("a", 500.0, 420.0)), Motion::Full, t);
        for (name, w, at_once) in [("b", 1200.0, false), ("c", 500.0, true)] {
            let t = at(t, if at_once { 4000 } else { 2000 });
            m.update(wet(page(name, w, 420.0)), Motion::Full, t);
            let ready = (0..400).find(|i| m.ready(at(t, *i))).unwrap();
            m.painted(at(t, ready));
            let frames: Vec<Frame> = (ready..900).map(|i| m.frame(at(t, i))).collect();
            let first = frames.iter().find(|f| f.veil < 1.0).unwrap().drawn.outline;
            assert!(first.x1 - first.x0 > w * 0.85, "{name}: {first:?}");
            assert_eq!(frames.iter().position(|f| f.veil < 1.0).unwrap() < 8, at_once, "{name}");
            assert_eq!(frames.last().unwrap().veil, 0.0);
        }
    }

    #[test]
    fn water_that_turns_does_not_stop_first() {
        let t = Instant::now();
        let mut m = Morph::open(wet(page("a", 900.0, 420.0)), Motion::Full, t);
        let y = |m: &Morph, i: u64| m.outline.at(at(t, i))[3];
        let speed = y(&m, 80) - y(&m, 78);
        assert!(speed > 2.0);
        m.update(wet(page("a", 900.0, 620.0)), Motion::Full, at(t, 80));
        assert!((y(&m, 82) - y(&m, 80) - speed).abs() < speed * 0.35, "{} {speed}", y(&m, 82) - y(&m, 80));
        // Back without going past its home, and what it says goes before it moves.
        let now = at(t, 1500);
        m.close(Motion::Full, now);
        let (first, then) = (m.frame(at(now, 38)), m.frame(at(now, 60)));
        assert!(first.veil > 0.6 && first.drawn.outline == page("a", 900.0, 620.0).outline && then.veil >= 1.0, "{first:?} {then:?}");
        let least = (0..900).map(|i| m.frame(at(now, i)).drawn.outline.y1).fold(f32::MAX, f32::min);
        assert!(least >= HOME.y1 - 0.13, "{least}");
        assert_eq!(m.frame(at(now, 899)).drawn.outline, HOME);
        assert!(!m.moving(at(now, 899)));
    }

    #[test]
    fn with_less_motion_glass_does_not_swing() {
        let t = Instant::now();
        for motion in [Motion::Reduced, Motion::Off] {
            let mut m = Morph::open(wet(page("a", 900.0, 420.0)), motion, t);
            m.update(wet(page("a", 900.0, 620.0)), motion, at(t, 400));
            assert!((400..600).all(|i| (m.frame(at(t, i)).drawn.outline.y1, m.frame(at(t, i)).drawn.through) == (620.0, Default::default())));
        }
    }

    /// However the frames fall, it is at the same place at the same moment, and
    /// at the end it is there.
    #[test]
    fn a_spring_comes_to_rest() {
        for s in [Spring::new(0.36, 0.80), Spring::new(0.26, 1.0), Spring::new(0.46, 0.66)] {
            for (x, v) in [(500.0, 0.0), (-300.0, 4000.0), (0.0, -2500.0)] {
                assert_eq!(s.at(x, v, 0.0), x);
                let end = s.rests(x, v);
                assert!(end < 1.4, "{s:?} {end}");
                assert!((0..200).all(|i| s.at(x, v, end + i as f32 * 0.004).abs() <= 0.45), "{s:?} {x} {v}: {}", s.at(x, v, end));
            }
        }
    }

    #[test]
    fn it_comes_out_of_the_bar_with_its_content_in_it() {
        let t = Instant::now();
        let m = Morph::open(page("a", 900.0, 420.0), Motion::Full, t);
        for i in 0..300 {
            let f = m.frame(at(t, i));
            let (bar, content) = (f.drawn.hole.map_or(0.0, |h| 1.0 - h.1), 1.0 - f.veil);
            // Not a big empty box, nor what the bar had under the content.
            assert!(f.drawn.outline.y1 < 210.0 || content > 0.15, "{i} ms: {f:?}");
            assert!(bar.min(content) < 0.2, "{i} ms: {bar} {content}");
        }
        assert_eq!(m.frame(at(t, u64::from(LEAD + SHOW))).veil, 0.0);
    }

    #[test]
    fn a_clear_box_never_shows_its_content() {
        for (motion, merges) in [(Motion::Full, true), (Motion::Full, false), (Motion::Reduced, true), (Motion::Reduced, false)] {
            let t = Instant::now();
            let mut m = Morph::open(Target { merges, ..page("a", 900.0, 420.0) }, motion, t);
            let sound = |m: &Morph, i| {
                let f = m.frame(at(t, i));
                assert!(f.drawn.alpha >= 1.0 || f.veil >= 1.0, "{motion:?} {merges} {i} ms: {f:?}");
            };
            (0..400).for_each(|i| sound(&m, i));
            m.close(motion, at(t, 400));
            (400..440).for_each(|i| sound(&m, i));
            // Opened again half way, and closed for good.
            m.update(Target { merges, ..page("a", 900.0, 420.0) }, motion, at(t, 440));
            (440..500).for_each(|i| sound(&m, i));
            m.close(motion, at(t, 500));
            (500..900).for_each(|i| sound(&m, i));
            assert!(!m.moving(at(t, 900)));
        }
    }

    #[test]
    fn the_surface_has_room_for_the_whole_way() {
        let t = Instant::now();
        let m = Morph::open(page("a", 900.0, 420.0), Motion::Full, t);
        let room = m.reach(t);
        for i in 0..300 {
            let o = m.frame(at(t, i)).drawn.outline;
            assert!(room.iter().any(|r| r.x0 <= o.x0) && room.iter().any(|r| r.y1 >= o.y1), "{i} {o:?}");
        }
    }

    #[test]
    fn the_slow_end_does_not_draw_every_frame() {
        let t = Instant::now();
        let mut m = Morph::open(page("a", 900.0, 420.0), Motion::Full, t);
        let t = at(t, 400);
        m.close(Motion::Full, t);
        // At 240 Hz.
        let frames: Vec<Outline> = (0..48).map(|i| m.frame(t + Duration::from_micros(i * 4167)).drawn.outline).collect();
        let drawn = |r: std::ops::Range<usize>| frames[r].windows(2).filter(|w| w[0] != w[1]).count();
        assert_eq!(drawn(0..24), 23);
        assert!(drawn(36..48) <= 6, "{}", drawn(36..48));
    }

    /// The content of a transition is placed on its own; the box cuts it and
    /// gets there with it.
    #[test]
    fn a_box_goes_along_with_the_transition_in_it() {
        use crate::ui::transition::{ease_out, lerp};
        let (t, dur) = (Instant::now(), Duration::from_millis(200));
        // Beside the edge of the screen: only its left side moves.
        let hung = |w: f32| {
            let mut t = page("a", w, 300.0);
            (t.outline.x0, t.outline.x1) = (2000.0 - w, 2000.0);
            t
        };
        let mut m = Morph::open(hung(300.0), Motion::Full, t);
        let (go, first) = (at(t, 400), at(t, 406));
        assert!(m.shows(&"a".into(), Color::hex(0), go) && !m.shows(&"b".into(), Color::hex(0), go));
        assert!(!m.shows(&"a".into(), Color::hex(0), at(t, 10)), "nothing of it shows yet");
        m.play(hung(600.0), Motion::Full, Some(dur), go);
        m.begin(go, first);
        for i in 0..=260u64 {
            let f = m.frame(at(first, i));
            let x0 = lerp(1700.0, 1400.0, ease_out(i as f32 / 200.0));
            assert!((f.drawn.outline.x0 - x0).abs() < 0.2, "{i} ms: {} {x0}", f.drawn.outline.x0);
            assert_eq!((f.shift, f.veil), ((0, 0), 0.0));
        }
        assert!(!m.moving(at(first, 200)));
        // Another change half way: the box goes on from where it is.
        let half = at(first, 1000);
        m.play(hung(300.0), Motion::Full, Some(dur), half);
        let was = m.frame(at(half, 60)).drawn.outline.x0;
        m.play(hung(500.0), Motion::Full, None, at(half, 60));
        assert!((m.frame(at(half, 60)).drawn.outline.x0 - was).abs() < 0.2);
        assert_eq!(m.frame(at(half, 200)).drawn.outline.x0, 1500.0);
        // Closed then: the content stays where it was in the box.
        m.close(Motion::Full, at(half, 100));
        assert_eq!(m.frame(at(half, 100)).shift, (0, 0));
    }

    /// A fold that opens in the tree: the box is there on each frame.
    #[test]
    fn a_box_that_glides_in_the_tree_never_lags() {
        let t = Instant::now();
        let hung = |h: f32| Target { glides: true, ..page("a", 300.0, h) };
        let mut m = Morph::open(page("a", 300.0, 300.0), Motion::Full, t);
        for i in 0..=200u64 {
            m.update(hung(300.0 + i as f32), Motion::Full, at(t, 400 + i));
            let f = m.frame(at(t, 400 + i));
            assert_eq!((f.drawn.outline.y1, f.shift, f.veil), (300.0 + i as f32, (0, 0), 0.0));
        }
        assert!(!m.moving(at(t, 600)));
        // Half way through its opening: that one goes on, to the new place.
        let mut m = Morph::open(page("a", 300.0, 300.0), Motion::Full, t);
        let was = m.frame(at(t, 100)).drawn.outline.y1;
        m.update(hung(301.0), Motion::Full, at(t, 100));
        assert!((m.frame(at(t, 100)).drawn.outline.y1 - was).abs() < 2.0);
        assert_eq!(m.frame(at(t, 300)).drawn.outline.y1, 301.0);
    }

    #[test]
    fn typing_only_changes_the_height() {
        let t = Instant::now();
        let mut m = Morph::open(page("a", 500.0, 400.0), Motion::Full, t);
        m.update(page("a", 500.0, 200.0), Motion::Full, at(t, 400));
        assert!(m.ready(at(t, 400)), "the same page paints at once");
        m.painted(at(t, 400));
        for i in 400..700 {
            let f = m.frame(at(t, i));
            assert_eq!((f.drawn.outline.x0, f.drawn.outline.x1, f.veil, f.shift), (900.0, 1400.0, 0.0, (0, 0)));
        }
        assert_eq!(m.frame(at(t, 700)).drawn.outline.y1, 200.0);
    }

    #[test]
    fn another_page_waits_until_the_last_one_is_covered() {
        let t = Instant::now();
        let mut m = Morph::open(page("a", 500.0, 400.0), Motion::Full, t);
        let t = at(t, 400);
        m.update(page("b", 900.0, 300.0), Motion::Full, t);
        assert!(!m.ready(at(t, 30)) && m.frame(at(t, 35)).veil > 0.3);
        assert!(m.ready(at(t, 80)) && m.moving(at(t, 1000)), "it moves until it is painted");
        m.painted(at(t, 80));
        smooth(&m, t, 80, 400);
        assert_eq!(m.frame(at(t, 400)).veil, 0.0);
    }

    #[test]
    fn the_rail_stays_on_the_left_edge() {
        let t = Instant::now();
        let mut m = Morph::open(dash("a", 1000.0), Motion::Full, t);
        let t = at(t, 400);
        m.update(dash("b", 700.0), Motion::Full, t);
        for i in (0..400).step_by(4) {
            if i == 80 {
                assert!(m.ready(at(t, i)));
                m.painted(at(t, i));
            }
            let f = m.frame(at(t, i));
            assert_eq!(f.veil_from, (64.0, 0.0));
            let base = if i < 80 { 650.0 } else { 800.0 };
            assert!((base + f.shift.0 as f32 - f.drawn.outline.x0).abs() <= 0.5, "{i} ms {f:?}");
        }
        // Changed in the middle of the opening, all of it fades.
        let mut m = Morph::open(dash("a", 1000.0), Motion::Full, t);
        m.update(dash("b", 700.0), Motion::Full, at(t, 100));
        assert_eq!(m.frame(at(t, 100)).veil_from, (0.0, 0.0));
    }

    #[test]
    fn closing_goes_home_and_opening_again_carries_on() {
        let t = Instant::now();
        let mut m = Morph::open(page("a", 900.0, 420.0), Motion::Full, t);
        m.close(Motion::Full, at(t, 120));
        smooth(&m, t, 120, 400);
        let f = m.frame(at(t, 400));
        assert_eq!((f.drawn.outline, f.drawn.hole, f.veil), (HOME, Some((HOME, 0.0)), 1.0));
        assert!(!m.moving(at(t, 400)));
        // Again half way: from where it was, to another page.
        let mut m = Morph::open(page("a", 900.0, 420.0), Motion::Full, t);
        m.close(Motion::Full, at(t, 300));
        let before = m.frame(at(t, 350));
        m.update(page("b", 500.0, 300.0), Motion::Full, at(t, 350));
        let after = m.frame(at(t, 350));
        assert!(before.drawn.outline.array().iter().zip(after.drawn.outline.array()).all(|(a, b)| (a - b).abs() < 0.1));
        assert_eq!(before.veil, after.veil);
        assert!(!m.ready(at(t, 351)) && m.ready(at(t, 450)));
        m.painted(at(t, 450));
        assert_eq!(m.frame(at(t, 900)).drawn.outline, page("b", 500.0, 300.0).outline);
        assert!(!m.moving(at(t, 900)));
    }

    /// Next to a bar on the left (or its mirror): out of a pill at its height.
    fn aside(name: &str, from: Side, y0: f32, w: f32, h: f32) -> Target {
        let x = |a: f32, b: f32| if from == Side::Left { (a, b) } else { (1600.0 - b, 1600.0 - a) };
        let ((x0, x1), (h0, h1)) = (x(48.0, 48.0 + w), x(40.0, 76.0));
        Target {
            outline: Outline { x0, y0, x1, y1: y0 + h, r: 20.0, joint: 0.0, edge: from, shelf: [0.0; 2] },
            home: Outline { x0: h0, y0: 500.0, x1: h1, y1: 536.0, r: 18.0, joint: 0.0, edge: from, shelf: [0.0; 2] },
            merges: false,
            from,
            ..page(name, w, h)
        }
    }

    #[test]
    fn beside_a_bar_it_comes_out_and_goes_back_sideways() {
        for from in [Side::Left, Side::Right] {
            let t = Instant::now();
            let p = aside("a", from, 418.0, 300.0, 200.0);
            let mut m = Morph::open(p.clone(), Motion::Full, t);
            assert_eq!(m.frame(t).drawn.outline, p.home);
            smooth(&m, t, 0, 300);
            // The content keeps to the bar's edge of the box and to its
            // middle, and slides away from the bar.
            for i in (0..240).step_by(20) {
                let f = m.frame(at(t, i));
                let (o, b) = (f.drawn.outline, p.outline);
                let edge = if from == Side::Left { o.x0 - b.x0 } else { b.x1 - o.x1 };
                let shift = if from == Side::Left { f.shift.0 } else { -f.shift.0 } as f32;
                assert!((-8.5..=0.5).contains(&(shift - edge)), "{i} ms: {f:?}");
                assert!((f.shift.1 as f32 - (o.y0 + o.y1 - b.y0 - b.y1) / 2.0).abs() <= 0.5, "{i} ms: {f:?}");
            }
            let f = m.frame(at(t, 300));
            assert_eq!((f.drawn.outline, f.shift), (p.outline, (0, 0)));
            m.close(Motion::Full, at(t, 400));
            smooth(&m, t, 400, 700);
            assert_eq!(m.frame(at(t, 700)).drawn.outline, p.home);
        }
    }

    #[test]
    fn beside_a_bar_a_page_that_grows_stays_where_it_starts() {
        let t = Instant::now();
        let mut m = Morph::open(aside("a", Side::Left, 418.0, 300.0, 200.0), Motion::Full, t);
        m.frame(at(t, 300));
        // It grows around its pill: up and down.
        m.update(aside("a", Side::Left, 318.0, 300.0, 400.0), Motion::Full, at(t, 400));
        m.painted(at(t, 400));
        smooth(&m, t, 400, 700);
        for i in (400..700).step_by(20) {
            let f = m.frame(at(t, i));
            assert!((f.shift.1 as f32 - (f.drawn.outline.y0 - 318.0)).abs() <= 0.5, "{i} ms: {f:?}");
        }
    }

    #[test]
    fn it_opens_out_of_an_edge_with_no_height() {
        let t = Instant::now();
        let edge = Outline { y1: 0.0, ..HOME };
        let mut m = Morph::open(Target { home: edge, ..page("a", 900.0, 420.0) }, Motion::Full, t);
        assert_eq!(m.frame(t).drawn.outline.y1, 0.0);
        smooth(&m, t, 0, 300);
        m.close(Motion::Full, at(t, 400));
        smooth(&m, t, 400, 700);
        assert_eq!(m.frame(at(t, 700)).drawn.outline.y1, 0.0);
    }

    /// Hanging from a side of a screen of 1600: out of its edge.
    fn strip(name: &str, from: Side, w: f32, h: f32) -> Target {
        let x = |w: f32| if from == Side::Left { (0.0, w) } else { (1600.0 - w, 1600.0) };
        let on = |w: f32| Outline { x0: x(w).0, y0: 500.0 - h / 2.0, x1: x(w).1, y1: 500.0 + h / 2.0, r: 28.0, joint: 16.0, edge: from, shelf: [0.0; 2] };
        Target { outline: on(w), home: on(0.0), from, ..page(name, w, h) }
    }

    #[test]
    fn it_opens_out_of_a_side_with_no_width() {
        for from in [Side::Left, Side::Right] {
            let t = Instant::now();
            let p = strip("a", from, 80.0, 400.0);
            let mut m = Morph::open(p.clone(), Motion::Full, t);
            for i in 0..700 {
                if i == 400 {
                    m.close(Motion::Full, at(t, i));
                }
                let o = m.frame(at(t, i)).drawn.outline;
                assert_eq!(if from == Side::Left { o.x0 } else { o.x1 }, if from == Side::Left { 0.0 } else { 1600.0 }, "{i}: it keeps to its edge");
                assert_eq!((o.y0, o.y1), (300.0, 700.0));
                assert!(o.r <= o.x1 - o.x0 && o.joint <= o.x1 - o.x0);
            }
            assert_eq!(m.frame(at(t, 399)).drawn.outline, p.outline);
            let o = m.frame(at(t, 700)).drawn.outline;
            assert_eq!(o.x1 - o.x0, 0.0);
        }
    }

    #[test]
    fn another_side_opens_once_this_one_is_gone() {
        let t = Instant::now();
        let (top, side) = (page("a", 900.0, 420.0), strip("b", Side::Right, 80.0, 400.0));
        let mut m = Morph::open(top.clone(), Motion::Full, t);
        let go = at(t, 400);
        m.update(side.clone(), Motion::Full, go);
        let when = (0..400).find(|i| m.ready(at(go, *i))).expect("it gets there");
        assert_eq!(when, u64::from(LEAVE));
        for i in 0..when {
            assert_eq!(m.frame(at(go, i)).drawn.outline.y0, 0.0, "still the first one");
        }
        m.painted(at(go, when));
        let o = m.frame(at(go, when)).drawn.outline;
        assert_eq!((o.x0, o.y0, o.x1, o.y1, o.edge), (1600.0, 300.0, 1600.0, 700.0, Side::Right));
        assert_eq!(m.frame(at(go, when + 300)).drawn.outline, side.outline);
        // Back before it was gone: it opens again from where it was.
        let mut m = Morph::open(top.clone(), Motion::Full, t);
        m.update(side.clone(), Motion::Full, go);
        let was = m.frame(at(go, 40)).drawn.outline;
        m.update(top.clone(), Motion::Full, at(go, 40));
        assert!((m.frame(at(go, 40)).drawn.outline.y1 - was.y1).abs() < 0.2);
        assert!(m.ready(at(go, 40)), "what is painted is this page");
        assert_eq!(m.frame(at(go, 400)).drawn.outline, top.outline);
        // Closed meanwhile, it does not come out again.
        m.update(side.clone(), Motion::Full, at(go, 500));
        m.close(Motion::Full, at(go, 520));
        assert!(!m.moving(at(go, 900)) && m.frame(at(go, 900)).drawn.outline == HOME);
        // Without motion, at once.
        let mut m = Morph::open(top, Motion::Off, t);
        m.update(side.clone(), Motion::Off, go);
        assert!(m.ready(go) && !m.moving(go));
        assert_eq!(m.frame(go).drawn.outline, side.outline);
    }

    /// Out of an icon of the top bar, and then out of the notch: a box between
    /// the two would go over the bar.
    #[test]
    fn from_the_bar_to_the_edge_of_the_screen_it_goes_back_first() {
        let t = Instant::now();
        let at_bar = |v: Outline| Outline { y0: 44.0, y1: v.y1 + 44.0, ..v };
        let mut strip = page("strip", 400.0, 60.0);
        (strip.outline, strip.home) = (at_bar(strip.outline), Outline { y1: 44.0, ..at_bar(HOME) });
        let mut m = Morph::open(strip.clone(), Motion::Full, t);
        let go = at(t, 400);
        m.update(page("b", 900.0, 420.0), Motion::Full, go);
        for i in 0..u64::from(LEAVE) {
            assert_eq!(m.frame(at(go, i)).drawn.outline.y0, 44.0, "{i}");
        }
        assert!(m.ready(at(go, u64::from(LEAVE))));
        m.painted(at(go, u64::from(LEAVE)));
        assert_eq!(m.frame(at(go, 200)).drawn.outline.y0, 0.0);
        // From one icon to another it only goes along the bar.
        let mut m = Morph::open(strip.clone(), Motion::Full, t);
        let mut other = strip;
        (other.page, other.outline.x0) = ("other".into(), 900.0);
        m.update(other, Motion::Full, go);
        assert!(m.next.is_none());
    }

    #[test]
    fn beside_a_bar_the_tabs_on_top_stay() {
        let t = Instant::now();
        let tab = |name: &str| Target { still: Some(("rail".into(), 80.0)), ..aside(name, Side::Left, 100.0, 600.0, 900.0) };
        let mut m = Morph::open(tab("a"), Motion::Full, t);
        m.update(tab("b"), Motion::Full, at(t, 400));
        let f = m.frame(at(t, 440));
        assert!(f.veil > 0.0 && f.veil_from == (0.0, 80.0) && f.shift == (0, 0), "{f:?}");
    }

    /// It hangs from the bar, which is black as far as it goes along it: it
    /// never goes past either end, and still springs away from the bar.
    #[test]
    fn on_the_bar_it_never_goes_past_its_ends() {
        for from in [Side::Left, Side::Right] {
            let t = Instant::now();
            let base = aside("a", from, 100.0, 600.0, 900.0);
            let edge = if from == Side::Left { base.outline.x0 } else { base.outline.x1 };
            let outline = Outline { joint: 16.0, ..base.outline };
            let home = Outline { x0: edge, x1: edge, joint: 16.0, ..base.home };
            let mut m = Morph::open(Target { outline, home, on_bar: true, merges: true, ..base }, Motion::Full, t);
            let mut far = 0.0_f32;
            for i in 0..700 {
                if i == 400 {
                    m.close(Motion::Full, at(t, i));
                }
                let o = m.frame(at(t, i)).drawn.outline;
                assert!(o.y0 >= outline.y0 && o.y1 <= outline.y1, "{i}: {o:?}");
                assert_eq!(if from == Side::Left { o.x0 } else { o.x1 }, edge, "{i}: it keeps to the bar");
                far = far.max(o.x1 - o.x0);
            }
            assert!(far > 603.0, "{far}");
        }
    }

    /// The pointer stays over the closed notch, which grows for it: the
    /// panel ends on its new size, without a jump on the way.
    #[test]
    fn closing_ends_on_a_home_that_moves() {
        let t = Instant::now();
        let mut m = Morph::open(page("a", 900.0, 420.0), Motion::Full, t);
        m.land(Outline { x0: 0.0, x1: 1.0, ..HOME });
        assert_eq!(m.target.home, HOME);
        m.close(Motion::Full, at(t, 400));
        let mut last = m.frame(at(t, 400)).drawn.outline;
        for i in 0..=240 {
            let grown = 44.0 * i as f32 / 240.0;
            let (x, w) = (HOME.x0 - grown, HOME.x1 - HOME.x0 + 2.0 * grown);
            m.land(Outline { x0: x, x1: x + w, ..HOME });
            let f = m.frame(at(t, 400 + i)).drawn;
            assert!((f.outline.x0 - last.x0).abs() < 12.0, "{i}: {last:?} {f:?}");
            if let Some((hole, _)) = f.hole {
                assert_eq!((hole.x0, hole.x1), (x, x + w));
            }
            last = f.outline;
        }
        assert_eq!((last.x0, last.x1), (HOME.x0 - 44.0, HOME.x1 + 44.0));
    }

    #[test]
    fn a_popup_fades_in_whole_and_its_content_waits_for_it() {
        let t = Instant::now();
        let pop = Target { merges: false, ..page("a", 300.0, 200.0) };
        let mut m = Morph::open(pop, Motion::Full, t);
        for i in 0..400 {
            let f = m.frame(at(t, i));
            assert!(f.drawn.hole.is_none() && (f.veil == 1.0 || f.drawn.alpha == 1.0), "{i} {f:?}");
        }
        m.close(Motion::Full, at(t, 400));
        assert_eq!(m.frame(at(t, 650)).drawn.alpha, 0.0);
    }

    /// The theme changes under an open menu, or a line comes around it.
    #[test]
    fn without_animations_a_color_does_not_fade() {
        let t = Instant::now();
        let from = page("a", 300.0, 300.0);
        let mut m = Morph::open(from.clone(), Motion::Off, t);
        for look in [Look { ring: (1.0, Color::hex(0xff0000)), ..from.look }, Look { fill: Color::hex(0xffffff), ..from.look }] {
            m.update(Target { look, ..from.clone() }, Motion::Off, at(t, 10));
            assert!(!m.moving(at(t, 10)) && m.frame(at(t, 10)).drawn.look.fill == look.fill, "{look:?}");
        }
    }

    #[test]
    fn reduced_only_fades_and_off_is_instant() {
        let t = Instant::now();
        let p = page("a", 900.0, 420.0);
        let mut m = Morph::open(p.clone(), Motion::Reduced, t);
        let f = m.frame(t);
        assert_eq!((f.drawn.outline, f.drawn.alpha, f.shift), (p.outline, 0.0, (0, 0)));
        m.close(Motion::Reduced, at(t, 400));
        assert_eq!(m.frame(at(t, 450)).drawn.outline, p.outline);
        let mut m = Morph::open(p, Motion::Off, t);
        assert!(!m.moving(t));
        m.update(page("b", 500.0, 300.0), Motion::Off, t);
        assert!(m.ready(t) && !m.moving(t));
        assert_eq!((m.frame(t).drawn.outline.y1, m.frame(t).veil), (300.0, 0.0));
    }
}
