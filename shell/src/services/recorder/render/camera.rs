//! The camera of the zooms: where the recording is drawn at every moment.
//! Each zoom grows the recording over the still background and holds; one
//! that follows keeps the pointer in view, moving only when it has to; two
//! close together glide from one to the other.

use std::sync::Mutex;

use super::super::project::Zoom;
use super::motion::{self, Motion};
use super::track::{self, STEP};

pub use super::motion::ease;

/// The recording on the output, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Two zooms closer than this do not go out in between.
const CLOSE: f64 = 1500.0;
/// Part of the view, from its middle, where the pointer moves alone.
const FREE: f64 = 0.42;
/// How calm the camera is behind it (ms).
const CALM: f64 = 300.0;

pub fn mix(a: Card, b: Card, k: f64) -> Card {
    let m = |a: f64, b: f64| a + (b - a) * k;
    Card { x: m(a.x, b.x), y: m(a.y, b.y), w: m(a.w, b.w), h: m(a.h, b.h) }
}

/// `base` grown `z` times with its point `c` as close to the middle of
/// `view` as it gets while it still covers `hole`.
pub fn look(base: Card, view: Card, hole: Card, z: f64, c: [f64; 2]) -> Card {
    let (w, h) = (base.w * z, base.h * z);
    // Nothing to spare: only the place that covers it, to the last bit.
    let axis = |mid: f64, c: f64, at: f64, side: f64, long: f64| (mid - c * long).min(at).max((at + side - long).min(at));
    Card { x: axis(view.x + view.w / 2.0, c[0], hole.x, hole.w, w), y: axis(view.y + view.h / 2.0, c[1], hole.y, hole.h, h), w, h }
}

struct Stop {
    at: f64,
    end: f64,
    /// Where the recording is while it holds: one place, or one every
    /// `STEP` ms from `at` on.
    cards: Vec<Card>,
    motion: Motion,
    /// It goes after the pointer.
    follow: bool,
    /// It comes from the one before.
    pan: Option<Pan>,
}

/// From a zoom to the next one, both after the pointer: where that is every
/// `STEP` ms from `at` on.
struct Pan {
    at: f64,
    hand: Vec<[f32; 2]>,
    /// When it sets off, for each speed that was asked for.
    begins: Mutex<Vec<(u64, f64)>>,
}

impl Pan {
    fn hand(&self, t: f64) -> [f64; 2] {
        let u = ((t - self.at) / STEP).clamp(0.0, self.hand.len() as f64 - 1.0);
        let (a, b) = (self.hand[u as usize], self.hand[(u as usize + 1).min(self.hand.len() - 1)]);
        [0, 1].map(|k| (f64::from(a[k]) + f64::from(b[k] - a[k]) * u.fract()).clamp(0.0, 1.0))
    }
}

/// On such a way the pointer is kept this far from the edges, in halves of
/// what is seen, and what that takes is done as softly as this (ms).
const HELD: f64 = 0.8;
const SOFT: f64 = 60.0;
/// It may set off this long before the first zoom ends (ms), to go with the
/// hand; and how finely that is looked for.
const EARLY: f64 = 900.0;
const LOOKED: f64 = 20.0;

/// Where it is on a path with a place every `step` ms, `t` ms into it.
fn along(cards: &[Card], t: f64, step: f64) -> Card {
    let u = (t / step).clamp(0.0, cards.len() as f64 - 1.0);
    let i = u as usize;
    mix(cards[i], cards[(i + 1).min(cards.len() - 1)], u.fract())
}

impl Stop {
    fn card(&self, t: f64) -> Card {
        along(&self.cards, t - self.at, STEP)
    }
}

/// How it goes after the pointer.
#[derive(Clone, Copy)]
struct Pace {
    /// A place every so many ms.
    step: f64,
    calm: f64,
}

/// Inside of a zoom, and with none in a frame the recording overflows: that
/// is all of the video, so it takes its time.
const ZOOMED: Pace = Pace { step: STEP, calm: CALM };
const PANNING: Pace = Pace { step: 25.0, calm: 450.0 };

pub struct Camera {
    pub base: Card,
    /// What is looked at: its middle is where a zoom puts its point.
    view: Card,
    /// What the recording never uncovers.
    hole: Card,
    stops: Vec<Stop>,
    /// Without a zoom, where it is every `PANNING.step` ms; empty: `base`.
    rest: Vec<Card>,
}

impl Camera {
    /// `base`: the recording without zoom on a `canvas` this big, that it
    /// grows over.
    #[cfg(test)]
    pub fn new(base: Card, canvas: (f64, f64), clip: u32, zooms: &[Zoom], pointer: Option<&dyn Fn(f64) -> [f32; 2]>) -> Camera {
        Camera::through(base, (Card { x: 0.0, y: 0.0, w: canvas.0, h: canvas.1 }, base), clip, zooms, pointer)
    }

    /// `base`: the recording without zoom; `view` and `hole`, of
    /// `Laid::view`. `pointer`: where the pointer is at a time of the clip,
    /// if there is one.
    pub fn through(base: Card, (view, hole): (Card, Card), clip: u32, zooms: &[Zoom], pointer: Option<&dyn Fn(f64) -> [f32; 2]>) -> Camera {
        let mut cam = Camera { base, view, hole, stops: vec![], rest: vec![] };
        let mut mine: Vec<&Zoom> = zooms.iter().filter(|z| z.clip == clip && z.len > 0 && z.scale.is_finite() && z.scale > 1.0).collect();
        mine.sort_by_key(|z| z.at);
        for (i, z) in mine.iter().enumerate() {
            let at = z.at as f64;
            // One on top of the next: until that one starts.
            let end = mine.get(i + 1).map_or(z.at + z.len, |n| (z.at + z.len).min(n.at)) as f64;
            if end <= at {
                continue;
            }
            let scale = (z.scale as f64).min(16.0);
            let motion = Motion::of(&z.motion);
            let cards = match pointer.filter(|_| z.follow) {
                Some(p) if motion == Motion::Classic => cam.follow(scale, at, end, ZOOMED, p),
                Some(p) => cam.after(scale, at, end, motion, p),
                None => {
                    let safe = |v: f32| if v.is_finite() { v as f64 } else { 0.5 };
                    vec![cam.look(scale, [safe(z.x), safe(z.y)])]
                }
            };
            // As far as they can be and still be one after the other.
            let last = cam.stops.last().filter(|a| a.follow && z.follow && motion != Motion::Classic && at - a.end < CLOSE * f64::from(*super::timeline::SPEEDS.end()));
            let pan = pointer.zip(last).map(|(p, a)| {
                let from = a.at;
                let n = ((end - from) / STEP).ceil() as usize + 1;
                Pan { at: from, hand: (0..n).map(|i| p(from + i as f64 * STEP)).collect(), begins: Mutex::default() }
            });
            cam.stops.push(Stop { at, end, cards, motion, follow: z.follow, pan });
        }
        cam
    }

    /// For a recording bigger than its hole: also without a zoom, what
    /// `target` does stays in view, for the `len` ms of the clip.
    pub fn pan(&mut self, len: f64, target: &dyn Fn(f64) -> [f32; 2]) {
        self.rest = self.follow(1.0, 0.0, len.max(1.0), PANNING, target);
    }

    /// Without a zoom it stays at `card`: where it was when it was held.
    pub fn hold(&mut self, card: Card) {
        self.rest = vec![card];
    }

    /// Where it is without a zoom.
    fn idle(&self, t: f64) -> Card {
        if self.rest.is_empty() { self.base } else { along(&self.rest, t, PANNING.step) }
    }

    fn look(&self, z: f64, c: [f64; 2]) -> Card {
        look(self.base, self.view, self.hole, z, c)
    }

    /// The point of the recording that `card` has in the middle.
    fn middle(&self, card: Card) -> [f64; 2] {
        let v = self.view;
        [(v.x + v.w / 2.0 - card.x) / card.w, (v.y + v.h / 2.0 - card.y) / card.h]
    }

    fn follow(&self, z: f64, at: f64, end: f64, pace: Pace, pointer: &dyn Fn(f64) -> [f32; 2]) -> Vec<Card> {
        let step = pace.step;
        let n = ((end - at) / step).ceil() as usize + 1;
        // Half of what is seen, in parts of the recording.
        let half = [self.view.w / 2.0 / (self.base.w * z), self.view.h / 2.0 / (self.base.h * z)];
        let p: Vec<[f64; 2]> = (0..n).map(|i| pointer(at + i as f64 * step).map(|v| v.clamp(0.0, 1.0) as f64)).collect();
        // It starts on what the pointer does first, not on where it enters.
        let first = &p[..((700.0 / step) as usize).min(n)];
        let mean = |k: usize| first.iter().map(|p| p[k]).sum::<f64>() / first.len() as f64;
        let mut c = [mean(0), mean(1)];
        let mut path: Vec<[f32; 2]> = p
            .iter()
            .map(|p| {
                for k in 0..2 {
                    c[k] = c[k].clamp(p[k] - half[k] * FREE, p[k] + half[k] * FREE);
                }
                // Only what can be looked at: against an edge it stays put.
                self.middle(self.look(z, c)).map(|v| v as f32)
            })
            .collect();
        track::soften(&mut path, pace.calm / step);
        // Calm, but not to the point of losing it.
        let mut lost = false;
        for (c, p) in path.iter_mut().zip(&p) {
            for k in 0..2 {
                let keep = (c[k] as f64).clamp(p[k] - half[k] * 0.86, p[k] + half[k] * 0.86) as f32;
                lost |= keep != c[k];
                c[k] = keep;
            }
        }
        if lost {
            track::soften(&mut path, 60.0 / step);
        }
        path.iter().map(|c| self.look(z, c.map(|v| v as f64))).collect()
    }

    /// The same with a spring: it looks at one thing and, when the hand goes
    /// to another, at that one.
    fn after(&self, z: f64, at: f64, end: f64, motion: Motion, pointer: &dyn Fn(f64) -> [f32; 2]) -> Vec<Card> {
        let n = ((end - at) / STEP).ceil() as usize + 1;
        let half = [self.view.w / 2.0 / (self.base.w * z), self.view.h / 2.0 / (self.base.h * z)];
        let p: Vec<[f64; 2]> = (0..n).map(|i| pointer(at + i as f64 * STEP).map(|v| v.clamp(0.0, 1.0) as f64)).collect();
        let seen = |c: [f64; 2]| self.middle(self.look(z, c));
        motion::after(&p, half, motion, &seen).into_iter().map(|c| self.look(z, c)).collect()
    }

    /// Where the recording is at `t` (ms of the clip) while it plays at
    /// `speed`: the camera takes the same time whatever that is.
    pub fn at(&self, t: f64, speed: f64) -> Card {
        if self.stops.iter().any(|s| s.motion != Motion::Classic) { self.held(t, speed) } else { self.classic(t, speed) }
    }

    /// `sprung`, with the pointer in view on the way from one zoom to the
    /// next, also with a hand that nothing can go with.
    fn held(&self, t: f64, speed: f64) -> Card {
        let card = self.sprung(t, speed);
        let soft = SOFT * speed;
        let on = |i: usize| {
            let s = &self.stops[i];
            let (from, to) = (self.begins(i, speed) - 2.0 * soft, s.at + s.motion.home() * speed);
            (from - soft < t && t < to + soft).then_some((s.pan.as_ref()?, from, to))
        };
        let Some((pan, from, to)) = (1..self.stops.len()).filter(|i| self.goes_on(*i, speed)).find_map(on) else { return card };
        // How far the middle has to go at `u` for it to be seen. Nothing is
        // asked for at the two ends.
        let push = |u: f64| -> [f64; 2] {
            let (c, half) = self.seen(self.sprung(u, speed));
            let (p, much) = (pan.hand(u), ((u - from) / soft).min((to - u) / soft).clamp(0.0, 1.0));
            [0, 1].map(|k| (c[k].clamp(p[k] - half[k] * HELD, p[k] + half[k] * HELD) - c[k]) * much)
        };
        const N: i32 = 6;
        let (mut by, mut all) = ([0.0; 2], 0.0);
        for i in -N..=N {
            let w = 1.0 - f64::from(i.abs()) / f64::from(N + 1);
            let p = push(t + soft * f64::from(i) / f64::from(N));
            by = [by[0] + p[0] * w, by[1] + p[1] * w];
            all += w;
        }
        if by == [0.0; 2] {
            return card;
        }
        let c = self.middle(card);
        self.look(card.w / self.base.w, [c[0] + by[0] / all, c[1] + by[1] / all])
    }

    /// The point `card` has in the middle, and half of what is seen of it.
    fn seen(&self, card: Card) -> ([f64; 2], [f64; 2]) {
        (self.middle(card), [self.view.w / 2.0 / card.w, self.view.h / 2.0 / card.h])
    }

    /// Stop `i` comes right after another one: there is a way between them,
    /// and not out and in again.
    fn goes_on(&self, i: usize, speed: f64) -> bool {
        self.stops[i].pan.is_some() && self.stops[i].at - self.stops[i - 1].end < CLOSE * speed
    }

    /// When it sets off for stop `i`: when that begins, or with the hand if
    /// it goes there before. The last moment that has the pointer in view all
    /// the way; or, if it is too fast for any, the one that loses it least.
    fn begins(&self, i: usize, speed: f64) -> f64 {
        let s = &self.stops[i];
        let Some(pan) = s.pan.as_ref().filter(|_| self.goes_on(i, speed)) else { return s.at };
        let id = speed.to_bits();
        let known = || pan.begins.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(b) = known().iter().find(|b| b.0 == id) {
            return b.1;
        }
        let a = &self.stops[i - 1];
        let first = ((a.at + a.end) / 2.0).max(a.end - EARLY * speed);
        let step = LOOKED * speed;
        let to = s.at + s.motion.home() * speed;
        let far = |from: f64| {
            let n = ((to - first) / step) as usize;
            let out = |u: f64| {
                let ((c, half), p) = (self.seen(self.way(u, speed, Some((i, from)))), pan.hand(u));
                (0..2).map(|k| (p[k] - c[k]).abs() / half[k]).fold(0.0, f64::max)
            };
            (0..=n).map(|k| out(first + k as f64 * step)).fold(0.0, f64::max)
        };
        let mut best = (f64::INFINITY, s.at);
        for k in 0..=((s.at - first) / step).max(0.0) as usize {
            let from = s.at - k as f64 * step;
            let far = far(from);
            if far < best.0 - 1e-3 {
                best = (far, from);
            }
            if far <= HELD {
                break;
            }
        }
        known().push((id, best.1));
        best.1
    }

    /// Each move goes on from wherever the one before has it, so none of them
    /// stops short: there is one when a zoom begins and, unless another comes
    /// soon, one to be out when it ends.
    fn sprung(&self, t: f64, speed: f64) -> Card {
        self.way(t, speed, None)
    }

    /// `other`: a stop, and when it would set off for it.
    fn way(&self, t: f64, speed: f64, other: Option<(usize, f64)>) -> Card {
        let go = |from: Card, to: Card, k: f64| if k >= 1.0 { to } else { mix(from, to, k) };
        let mut card = self.idle(t);
        for (i, s) in self.stops.iter().enumerate() {
            // It may set off for the next one before that begins.
            let from = match other {
                Some((n, from)) if n == i => from,
                Some((n, _)) if n < i => break,
                _ if s.at - (EARLY + CLOSE) * speed > t => break,
                _ => self.begins(i, speed),
            };
            if from > t {
                break;
            }
            let pace = s.motion.hurry(s.end - s.at, speed) / speed;
            card = go(card, s.card(t), s.motion.step((t - from) * pace));
            let out = s.end - s.motion.leaves(s.end - s.at, speed);
            if t > out && self.stops.get(i + 1).is_none_or(|n| n.at - s.end >= CLOSE * speed) {
                card = go(card, self.idle(t), s.motion.step((t - out) * pace));
            }
        }
        card
    }

    fn classic(&self, t: f64, speed: f64) -> Card {
        let i = self.stops.partition_point(|s| s.at <= t);
        let (now, next) = (i.checked_sub(1).map(|i| &self.stops[i]), self.stops.get(i));
        let ease_ms = motion::EASE * speed;
        let close = |a: &Stop, b: &Stop| b.at - a.end < CLOSE * speed;
        // From when to when it goes from `a` to `b`.
        let glide = |a: &Stop, b: &Stop| {
            let (mid, half) = ((a.end + b.at) / 2.0, (b.at - a.end).max(ease_ms) / 2.0);
            ((mid - half).max((a.at + a.end) / 2.0), (mid + half).min((b.at + b.end) / 2.0))
        };
        let part = |(from, to): (f64, f64)| ease((t - from) / (to - from).max(1e-6));
        let short = |s: &Stop| ease_ms.min((s.end - s.at) * 0.45);
        if let (Some(a), Some(b)) = (now, next) {
            if close(a, b) {
                let g = glide(a, b);
                if t >= g.0 {
                    return mix(a.card(t), b.card(t), part(g));
                }
            }
        }
        let Some(s) = now else { return self.idle(t) };
        if let Some(before) = i.checked_sub(2).map(|i| &self.stops[i]).filter(|a| close(a, s)) {
            let g = glide(before, s);
            if t < g.1 {
                return mix(before.card(t), s.card(t), part(g));
            }
        } else if t < s.at + short(s) {
            return mix(self.idle(t), s.card(t), part((s.at, s.at + short(s))));
        }
        if next.is_some_and(|b| close(s, b)) || t < s.end - short(s) {
            return s.card(t);
        }
        mix(s.card(t), self.idle(t), part((s.end - short(s), s.end)))
    }

    /// How much of a zoom there is at `t`: 0 without one, 1 while it holds
    /// and on the way to one that is close. It goes with the recording, so
    /// what goes by it has the same motion. A zoom that hardly gets closer
    /// is less than one.
    pub fn near(&self, t: f64, speed: f64) -> f64 {
        const WHOLE: f64 = 0.25;
        let Some(i) = self.stops.partition_point(|s| s.at <= t).checked_sub(1) else { return 0.0 };
        let (s, now) = (&self.stops[i], self.at(t, speed).w / self.base.w - 1.0);
        let by = |s: &Stop| s.cards[0].w / self.base.w - 1.0;
        let much = |s: &Stop| (by(s) / WHOLE).min(1.0);
        let close = |a: &Stop, b: &Stop| b.at - a.end < CLOSE * speed;
        // The one it comes from, or the one it goes to.
        let other = if t < (s.at + s.end) / 2.0 {
            i.checked_sub(1).map(|i| &self.stops[i]).filter(|a| close(a, s))
        } else {
            self.stops.get(i + 1).filter(|b| close(s, b))
        };
        let part = |v: f64, long: f64| if long.abs() > 1e-9 { (v / long).clamp(0.0, 1.0) } else { 0.0 };
        match other {
            Some(o) => much(s) + (much(o) - much(s)) * part(now - by(s), by(o) - by(s)),
            None => much(s) * part(now, by(s)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANVAS: (f64, f64) = (1920.0, 1200.0);
    const BASE: Card = Card { x: 96.0, y: 60.0, w: 1728.0, h: 1080.0 };

    fn zoom(at: u64, len: u64, scale: f32, x: f32, y: f32) -> Zoom {
        Zoom { clip: 1, at, len, scale, x, y, ..Default::default() }
    }

    fn cam(zooms: &[Zoom]) -> Camera {
        Camera::new(BASE, CANVAS, 1, zooms, None)
    }

    #[test]
    fn eases_in_holds_and_eases_out() {
        let c = cam(&[zoom(1000, 4000, 2.0, 0.5, 0.5)]);
        assert_eq!(c.at(0.0, 1.0), BASE);
        assert_eq!(c.at(999.0, 1.0), BASE);
        let hold = c.at(3000.0, 1.0);
        assert_eq!((hold.w, hold.h), (BASE.w * 2.0, BASE.h * 2.0));
        // Its middle in the middle.
        assert!((hold.x + hold.w / 2.0 - CANVAS.0 / 2.0).abs() < 1e-6);
        assert_eq!(c.at(2000.0, 1.0), hold);
        assert_eq!(c.at(4100.0, 1.0), hold);
        assert_eq!(c.at(5000.0, 1.0), BASE);
        let half = c.at(1300.0, 1.0);
        assert!(half.w > BASE.w && half.w < hold.w);
        // Another clip's zoom is not of this one.
        assert_eq!(Camera::new(BASE, CANVAS, 2, &[zoom(0, 4000, 2.0, 0.5, 0.5)], None).at(2000.0, 1.0), BASE);
    }

    #[test]
    fn it_never_shows_more_background_nor_jumps() {
        let c = cam(&[zoom(1000, 3000, 2.5, 0.02, 0.98), zoom(4600, 2500, 1.6, 0.9, 0.1), zoom(9000, 700, 3.0, 0.3, 0.3)]);
        let mut last = c.at(0.0, 1.0);
        for i in 1..6000 {
            let now = c.at(i as f64 * 2.0, 1.0);
            assert!(now.x <= BASE.x + 1e-6 && now.y <= BASE.y + 1e-6, "{now:?}");
            assert!(now.x + now.w >= BASE.x + BASE.w - 1e-6 && now.y + now.h >= BASE.y + BASE.h - 1e-6);
            for (a, b) in [(last.x, now.x), (last.y, now.y), (last.w, now.w)] {
                assert!((a - b).abs() < 60.0, "a jump at {i}: {last:?} {now:?}");
            }
            last = now;
        }
    }

    #[test]
    fn close_zooms_glide_far_ones_go_out() {
        let near = cam(&[zoom(0, 2000, 2.0, 0.2, 0.2), zoom(2800, 2000, 2.0, 0.8, 0.8)]);
        for t in 1000..3800 {
            assert!((near.at(t as f64, 1.0).w - BASE.w * 2.0).abs() < 1e-6, "went out at {t}");
        }
        assert!(near.at(1500.0, 1.0).x > near.at(3700.0, 1.0).x);
        let far = cam(&[zoom(0, 2000, 2.0, 0.2, 0.2), zoom(3600, 2000, 2.0, 0.8, 0.8)]);
        assert_eq!(far.at(2800.0, 1.0), BASE);
        // One over the other: the second takes over where it starts.
        let over = cam(&[zoom(0, 5000, 2.0, 0.2, 0.2), zoom(2000, 2000, 3.0, 0.8, 0.8)]);
        assert!((over.at(3000.0, 1.0).w - BASE.w * 3.0).abs() < 1e-6);
    }

    #[test]
    fn how_near_it_is_goes_with_the_recording() {
        let c = cam(&[zoom(1000, 3000, 2.0, 0.5, 0.5), zoom(4600, 2500, 3.0, 0.9, 0.1), zoom(12_000, 3000, 1.1, 0.3, 0.3)]);
        assert_eq!((c.near(0.0, 1.0), c.near(1000.0, 1.0), c.near(9000.0, 1.0)), (0.0, 0.0, 0.0));
        // Coming in, as much as the recording has grown.
        for t in [1100.0, 1300.0, 1500.0, 1700.0] {
            let grown = c.at(t, 1.0).w / BASE.w - 1.0;
            assert!((c.near(t, 1.0) - grown).abs() < 1e-9, "{t}");
        }
        // From one to the other there is no less of it.
        assert!((0..300).all(|i| (c.near(2000.0 + f64::from(i) * 14.0, 1.0) - 1.0).abs() < 1e-9));
        assert!((c.near(13_500.0, 1.0) - 0.4).abs() < 1e-6, "a gentle one");
        let all: Vec<f64> = (0..9000).map(|i| c.near(f64::from(i) * 2.0, 1.0)).collect();
        assert!(all.windows(2).all(|w| (w[0] - w[1]).abs() < 0.02), "a jump");
    }

    #[test]
    fn faster_pieces_do_not_hurry_the_camera() {
        for motion in ["", "normal"] {
            let c = cam(&[Zoom { motion: motion.into(), ..zoom(1000, 8000, 2.0, 0.5, 0.5) }]);
            // 300 ms of the video after it starts, at each speed.
            let slow = c.at(1300.0, 1.0);
            let fast = c.at(1000.0 + 300.0 * 4.0, 4.0);
            assert!((slow.w - fast.w).abs() < 1e-6);
        }
    }

    /// Of a project from before there was a choice, as it was then drawn.
    #[test]
    fn the_old_curve_is_still_the_old_one() {
        let c = cam(&[zoom(1000, 4000, 2.0, 0.5, 0.5), zoom(5600, 3000, 2.0, 0.5, 0.5)]);
        let k = |t: f64| (c.at(t, 1.0).w / BASE.w - 1.0) * 1000.0;
        assert_eq!([1000.0, 1200.0, 1400.0, 1600.0, 1850.0, 5300.0, 8000.0, 8300.0, 8600.0].map(|t| k(t).round()), OLD);
    }
    const OLD: [f64; 9] = [0.0, 207.0, 708.0, 969.0, 1000.0, 1000.0, 670.0, 66.0, 0.0];

    fn sprung(zooms: &[Zoom]) -> Camera {
        cam(&zooms.iter().enumerate().map(|(i, z)| Zoom { motion: ["quick", "calm", "normal"][i % 3].into(), ..z.clone() }).collect::<Vec<_>>())
    }

    #[test]
    fn springs_go_on_from_one_to_the_next_and_uncover_nothing() {
        let c = sprung(&[zoom(1000, 3000, 2.5, 0.02, 0.98), zoom(4600, 1900, 1.6, 0.9, 0.1), zoom(6500, 700, 3.0, 0.3, 0.3), zoom(9900, 3000, 2.0, 0.5, 0.5)]);
        assert_eq!((c.at(1000.0, 1.0), c.at(9900.0, 1.0)), (BASE, BASE));
        // All in, to the last bit.
        assert_eq!(c.at(12_000.0, 1.0).w, BASE.w * 2.0);
        assert!((c.at(4000.0, 1.0).w - BASE.w * 2.5).abs() < 1e-6, "the next one is close: it waits");
        // Out when it ends, or as good as: one this short too.
        assert!(c.at(7200.0, 1.0).w < BASE.w * 1.07 && c.at(12_900.0, 1.0).w < BASE.w * 1.03);
        let (mut last, mut v) = (c.at(0.0, 1.0), 0.0);
        for i in 1..7500 {
            let now = c.at(i as f64 * 2.0, 1.0);
            assert!(now.x <= BASE.x + 1e-6 && now.y <= BASE.y + 1e-6, "{now:?}");
            assert!(now.x + now.w >= BASE.x + BASE.w - 1e-6 && now.y + now.h >= BASE.y + BASE.h - 1e-6);
            // Neither a jump nor a change of mind: its speed goes on too.
            let w = now.w - last.w;
            // The one of 700 ms has to hurry.
            let (far, most) = if (3250..3650).contains(&i) { (45.0, 4.0) } else { (40.0, 1.6) };
            assert!(w.abs() < far && (w - v).abs() < most, "at {}: {v} {w}", i * 2);
            (last, v) = (now, w);
        }
    }

    #[test]
    fn the_pointer_is_seen_all_the_way_from_one_zoom_to_the_next() {
        // It works in a corner, crosses the screen and goes on in the other.
        for (motion, takes, gap) in [("calm", 350.0, 0), ("normal", 250.0, 0), ("normal", 300.0, 700), ("quick", 250.0, 300)] {
            let hand = |t: f64| {
                let k = ease((t - 3900.0) / takes) as f32;
                [0.12 + 0.76 * k, 0.15 + 0.7 * k]
            };
            let z = |at: u64, len, x, y| Zoom { follow: true, motion: motion.into(), ..zoom(at, len, 2.4, x, y) };
            let all = [z(500, 3500, 0.12, 0.15), z(4000 + gap, 4000, 0.88, 0.85)];
            let c = Camera::new(BASE, CANVAS, 1, &all, Some(&hand));
            let out = |t: f64, card: Card| {
                let p = hand(t).map(f64::from);
                let (x, y) = ((card.x + p[0] * card.w) / CANVAS.0 - 0.5, (card.y + p[1] * card.h) / CANVAS.1 - 0.5);
                x.abs().max(y.abs()) * 2.0
            };
            let times = || (3000..7000).step_by(4).map(f64::from);
            assert!(times().any(|t| out(t, c.way(t, 1.0, Some((1, 4000.0 + gap as f64)))) > 1.3), "{motion}: nothing to hold");
            let worst = times().map(|t| out(t, c.at(t, 1.0))).fold(0.0, f64::max);
            assert!(worst < 0.95, "{motion} {gap}: {worst}");
            // Without a jerk, and as it was before and after.
            let v: Vec<f64> = times().map(|t| c.at(t, 1.0).x).collect();
            let jerk = v.windows(3).map(|w| (w[2] - 2.0 * w[1] + w[0]).abs()).fold(0.0, f64::max);
            assert!(jerk < 9.0, "{motion} {gap}: a jerk of {jerk}");
            // Before the hand goes it stays, and it ends up where it did.
            assert_eq!(c.at(2900.0, 1.0), c.stops[0].card(2900.0));
            assert_eq!(c.at(6900.0, 1.0), c.stops[1].card(6900.0));
        }
    }

    #[test]
    fn a_spring_goes_with_the_hand_and_waits_with_it() {
        let hand = |t: f64| [(0.3 + 0.05 * ease((t - 1500.0) / 300.0)) as f32, (0.3 + 0.35 * ease((t - 4000.0) / 500.0)) as f32];
        let z = Zoom { follow: true, motion: "normal".into(), ..zoom(0, 9000, 2.0, 0.0, 0.0) };
        let c = Camera::new(BASE, CANVAS, 1, &[z], Some(&hand));
        let y = |t: f64| c.at(t, 1.0).y;
        // A little way off does not move it, not even a bit.
        assert_eq!((y(1400.0), c.at(1400.0, 1.0).x), (y(3900.0), c.at(3900.0, 1.0).x));
        // It has gone most of the way when the hand gets there, and it stops.
        let k = |t: f64| (y(t) - y(3900.0)) / (y(6000.0) - y(3900.0));
        assert!(k(4100.0) > 0.02 && k(4500.0) > 0.7, "{} {}", k(4100.0), k(4500.0));
        assert_eq!(y(6000.0), y(7000.0));
    }

    #[test]
    fn a_window_stays_covered_and_the_zoom_looks_through_it() {
        // The screen across a tall frame.
        let hole = Card { x: 65.0, y: 663.0, w: 950.0, h: 594.0 };
        let c = Camera::through(hole, (hole, hole), 1, &[zoom(1000, 3000, 2.0, 0.5, 0.5), zoom(6000, 3000, 2.0, 0.0, 1.0)], None);
        assert_eq!((c.at(0.0, 1.0), c.at(5000.0, 1.0)), (hole, hole));
        let mid = c.at(2500.0, 1.0);
        assert!((mid.x + mid.w / 2.0 - 540.0).abs() < 1e-6 && (mid.y + mid.h / 2.0 - 960.0).abs() < 1e-6);
        let corner = c.at(7500.0, 1.0);
        assert!((corner.x - hole.x).abs() < 1e-6 && (corner.y + corner.h - hole.y - hole.h).abs() < 1e-6);
    }

    #[test]
    fn what_overflows_the_frame_goes_after_the_pointer() {
        let hole = Card { x: 0.0, y: 0.0, w: 1080.0, h: 1920.0 };
        let base = Card { x: -996.0, y: 0.0, w: 3072.0, h: 1920.0 };
        let hand = |t: f64| [(0.1 + 0.8 * ease((t - 3000.0) / 700.0)) as f32, 0.5];
        let mut c = Camera::through(base, (hole, hole), 1, &[zoom(9000, 3000, 1.5, 0.9, 0.5)], Some(&hand));
        assert_eq!(c.at(100.0, 1.0), base);
        c.pan(14_000.0, &hand);
        let mut last = c.at(0.0, 1.0);
        for i in 0..1400 {
            let t = i as f64 * 10.0;
            let now = c.at(t, 1.0);
            assert!(now.x <= 1e-6 && now.x + now.w >= 1080.0 - 1e-6 && now.y.abs() < 1e-6 || now.h > 1920.0, "{t}: {now:?}");
            let x = now.x + f64::from(hand(t)[0]) * now.w;
            // A trip of 2400 px in 700 ms: it may brush the edge.
            assert!((-8.0..=1088.0).contains(&x), "lost at {t}: {x}");
            assert!((now.x - last.x).abs() < 70.0, "a jump at {t}");
            last = now;
        }
        // Against the edge of the recording it stays put.
        assert!(c.at(500.0, 1.0).x.abs() < 1e-3 && c.at(500.0, 1.0).w == base.w);
    }

    #[test]
    fn following_keeps_the_pointer_and_its_calm() {
        // Small work around a point, a trip across, then more work.
        let hand = |t: f64| {
            let wob = [(t / 90.0).sin() * 0.03, (t / 70.0).cos() * 0.03];
            let k = ease((t - 4000.0) / 900.0);
            [(0.25 + 0.5 * k + wob[0]) as f32, (0.3 + 0.4 * k + wob[1]) as f32]
        };
        let z = Zoom { follow: true, ..zoom(0, 9000, 2.0, 0.0, 0.0) };
        let c = Camera::new(BASE, CANVAS, 1, &[z], Some(&hand));
        let seen: Vec<Card> = (0..1000).map(|i| c.at(900.0 + i as f64 * 7.0, 1.0)).collect();
        for (i, card) in seen.iter().enumerate() {
            let p = hand(900.0 + i as f64 * 7.0);
            let (x, y) = (card.x + p[0] as f64 * card.w, card.y + p[1] as f64 * card.h);
            assert!(x > 0.0 && x < CANVAS.0 && y > 0.0 && y < CANVAS.1, "lost at {i}: {x} {y}");
        }
        // While it works in one place the camera does not move at all.
        let still = &seen[50..380];
        assert!(still.windows(2).all(|w| (w[0].x - w[1].x).abs() < 0.35), "it shakes");
        // And it speeds up little by little.
        let v: Vec<f64> = seen.windows(2).map(|w| w[1].x - w[0].x).collect();
        assert!(v.windows(2).all(|w| (w[0] - w[1]).abs() < 1.0), "a jerk");
    }
}
