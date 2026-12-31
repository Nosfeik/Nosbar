//! Numbers that glide to each new value instead of jumping: a slider moved
//! by a key or by another app, a meter with a new sample. The other half of
//! `transition` for things a snapshot crossfade can't move (the fill of a
//! slider grows, it doesn't fade).
//!
//! The view asks for the value to show at `transition::now()`; while some
//! value of a window still moves, `App::animating(window)` returns
//! `moving(window)` and the engine views it again each frame. Only the
//! changed area is repainted (the normal damage path). Nothing runs in idle.
//!
//! Keys are `"<window>/<what>"`. `forget(window)` when it opens, so a fresh
//! window shows the values as they are; `follow` instead of `value` while the
//! user drags it, or `touch(key)` where the drag only says its new values.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::transition::{self, lerp, Motion};

/// Length of a glide (a bit longer than a view transition: it's one value).
pub const DEFAULT_MS: u32 = 240;
/// This long after its end, a value nobody showed there is not on screen.
const LOST: Duration = Duration::from_secs(1);
/// After the user drags a value, changes that come back show at once.
const TOUCH_HOLD: Duration = Duration::from_millis(600);

/// How something with weight gets to where it goes: closed forms, asked for the time
/// of each frame. In seconds, 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    /// How long it takes to swing once if nothing held it.
    pub period: f32,
    /// 1.0 is the least with which it does not go past; under it, it comes back.
    pub damping: f32,
    /// It sets off this many ms after it is told, if it was still.
    pub after: u32,
}

impl Spring {
    /// What is left of the way after `t` seconds, and how fast it goes, of `x` that
    /// was left and moved at `v` when it set off.
    pub(super) fn left(self, x: f32, v: f32, t: f32) -> (f32, f32) {
        let w = std::f32::consts::TAU / self.period.max(0.02);
        let z = self.damping.clamp(0.1, 1.0);
        if z >= 0.999 {
            let (b, e) = (v + w * x, (-w * t).exp());
            return ((x + b * t) * e, (v - w * b * t) * e);
        }
        let d = w * (1.0 - z * z).sqrt();
        let (b, e) = ((v + z * w * x) / d, (-z * w * t).exp());
        let (sin, cos) = (d * t).sin_cos();
        let at = (x * cos + b * sin) * e;
        (at, (b * d * cos - x * d * sin) * e - z * w * at)
    }
    /// When it is `near` for good, of `far` that was left and moved at `v`.
    pub(super) fn rests(self, far: f32, v: f32, near: f32) -> f32 {
        let w = std::f32::consts::TAU / self.period.max(0.02);
        let z = self.damping.clamp(0.1, 1.0);
        let most = far.abs() + v.abs() / w;
        // One that does not swing is slower at its end than its envelope says.
        let slack = if z >= 0.999 { 1.6 } else { 1.0 };
        (most / near).max(1.0).ln() / (z * w) * slack
    }
}

struct Glide {
    from: f32,
    to: f32,
    start: Instant,
    dur: Duration,
    /// The view already showed `to` (the engine may stop asking).
    settled: bool,
    touched: Option<Instant>,
    /// Under the pointer (`follow`): `from` is what is left to catch up.
    chase: bool,
    /// It leaves slowly (`trail`); without full motion, not until the end.
    lags: Option<Motion>,
    /// It goes as this does, from the speed it had, and so much slower than it says.
    spring: Option<(Spring, f32, f32)>,
}

impl Glide {
    /// How fast it goes, in what it counts by second: only a spring says it.
    fn speed(&self, now: Instant) -> f32 {
        match self.spring {
            Some((s, v, k)) if !self.chase && now < self.start + self.dur && now > self.start => {
                -s.left(self.to - self.from, -v, now.saturating_duration_since(self.start).as_secs_f32() / k).1
            }
            _ => 0.0,
        }
    }
    fn at(&self, now: Instant) -> f32 {
        if self.dur.is_zero() {
            return self.to;
        }
        let p = transition::progress(self.start, Duration::ZERO, self.dur, now);
        if p >= 1.0 {
            self.to
        } else if let (Some((s, v, k)), false) = (self.spring, self.chase) {
            self.to - s.left(self.to - self.from, -v, now.saturating_duration_since(self.start).as_secs_f32() / k).0
        } else if let Some(motion) = self.lags {
            let t = now.saturating_duration_since(self.start).as_secs_f32() / self.dur.as_secs_f32();
            if motion == Motion::Full { lerp(self.from, self.to, t * t * (3.0 - 2.0 * t)) } else { self.from }
        } else if self.chase {
            self.to + self.from * (1.0 - p)
        } else {
            lerp(self.from, self.to, p)
        }
    }
}

thread_local! {
    static GLIDES: RefCell<HashMap<String, Glide>> = RefCell::new(HashMap::new());
    /// What each key of `anew` was about.
    static IDS: RefCell<HashMap<String, u64>> = RefCell::new(HashMap::new());
    static AT_REST: Cell<bool> = const { Cell::new(false) };
    static LANDS: Cell<bool> = const { Cell::new(false) };
}

/// Run `view` with every value it asks for already there, and there they stay:
/// something else takes the window to how it is now, all of it (`recolor`). One
/// that went on by itself under it would be seen to jump at its end.
pub(crate) fn landed<T>(yes: bool, view: impl FnOnce() -> T) -> T {
    let was = LANDS.replace(yes);
    let out = view();
    LANDS.set(was);
    out
}

thread_local! {
    static TICKING: Cell<bool> = const { Cell::new(false) };
}
/// Run `view` when the only thing new is the time: what it works out from the
/// model alone is what it was the last time.
pub(crate) fn only_time<T>(yes: bool, view: impl FnOnce() -> T) -> T {
    let was = TICKING.replace(yes);
    let out = view();
    TICKING.set(was);
    out
}
/// This view is only for a value on its way.
pub fn ticking() -> bool {
    TICKING.get()
}

/// Run `view` with every value already where it is going, to measure where
/// things will end up. The glides on screen are left alone.
pub fn at_rest<T>(view: impl FnOnce() -> T) -> T {
    let was = AT_REST.replace(true);
    let out = view();
    AT_REST.set(was);
    out
}

/// This view is only to measure (`at_rest`).
pub fn resting() -> bool {
    AT_REST.get()
}

/// The value of `key` to show now. The first time, with animations off or
/// reduced, and right after `touch`, it is `target`; when `target` changes
/// it glides there from what is on screen (ease-out, `ms`).
pub fn value(key: &str, target: f32, ms: u32) -> f32 {
    value_with(key, target, ms, transition::motion())
}

/// `value` for what goes after something else and must not be ahead of it, not
/// even by a frame: it leaves slowly. With reduced motion that one fades where
/// it is, and this waits there until it is gone.
pub fn trail(key: &str, target: f32, ms: u32) -> f32 {
    trail_with(key, target, ms, transition::motion())
}

fn trail_with(key: &str, target: f32, ms: u32, motion: Motion) -> f32 {
    if LANDS.get() {
        return value_with(key, target, ms, motion);
    }
    let now = transition::now();
    let goes = !AT_REST.get() && motion != Motion::Off && value_at(key, now).is_some();
    let new = GLIDES.with(|g| g.borrow().get(key).is_some_and(|gl| (gl.to - target).abs() > 1e-6));
    if goes && new {
        let dur = Duration::from_millis(u64::from(transition::scaled_ms(ms)));
        GLIDES.with(|g| {
            if let Some(gl) = g.borrow_mut().get_mut(key) {
                (gl.from, gl.to, gl.start, gl.dur, gl.chase, gl.lags, gl.spring) = (gl.at(now), target, now, dur, false, Some(motion), None);
            }
        });
    }
    value_with(key, target, ms, motion)
}

/// `value` of what has weight: it goes as `spring` does, keeps the speed it had when it
/// is told to go somewhere else on its way, and is there once it is `near` for good.
pub fn spring(key: &str, target: f32, spring: Spring, near: f32) -> f32 {
    spring_with(key, target, spring, near, transition::motion())
}

fn spring_with(key: &str, target: f32, spring: Spring, near: f32, motion: Motion) -> f32 {
    let now = transition::now();
    if motion == Motion::Full && !AT_REST.get() && !LANDS.get() && target.is_finite() && value_at(key, now).is_some() {
        GLIDES.with(|g| {
            let mut g = g.borrow_mut();
            let Some(gl) = g.get_mut(key) else { return };
            let held = gl.touched.is_some_and(|t| now.saturating_duration_since(t) < TOUCH_HOLD);
            if held || (gl.to - target).abs() <= 1e-6 {
                return;
            }
            let slow = (transition::scaled_ms(1000) as f32 / 1000.0).max(0.01);
            let (from, v) = (gl.at(now), gl.speed(now) * slow);
            let wait = if gl.settled || now >= gl.start + gl.dur { spring.after } else { 0 };
            let dur = Duration::from_secs_f32(spring.rests(target - from, v, near) * slow);
            (gl.from, gl.to, gl.start, gl.dur) = (from, target, now + Duration::from_millis(u64::from(wait)).mul_f32(slow), dur);
            (gl.settled, gl.chase, gl.lags, gl.spring) = (false, false, None, Some((spring, v, slow)));
        });
    }
    value_with(key, target, 0, motion)
}

fn value_with(key: &str, target: f32, ms: u32, motion: Motion) -> f32 {
    // A share of nothing (0/0) would never get there and keep the bar awake.
    let target = if target.is_finite() { target } else { 0.0 };
    if AT_REST.get() {
        return target;
    }
    let now = transition::now();
    GLIDES.with(|g| {
        let mut g = g.borrow_mut();
        let Some(gl) = g.get_mut(key) else {
            g.insert(
                key.to_owned(),
                Glide { from: target, to: target, start: now, dur: Duration::ZERO, settled: true, touched: None, chase: false, lags: None, spring: None },
            );
            return target;
        };
        if LANDS.get() {
            (gl.from, gl.to, gl.start, gl.dur, gl.settled, gl.chase, gl.lags, gl.spring) = (target, target, now, Duration::ZERO, true, false, None, None);
            return target;
        }
        if gl.chase {
            // Let go: from what is on screen, wherever it was going.
            (gl.from, gl.to, gl.dur, gl.chase) = (gl.at(now), gl.at(now), Duration::ZERO, false);
        }
        // (NaN after a `touch` before the first value: always a change.)
        if !((gl.to - target).abs() <= 1e-6) {
            let held = gl.touched.is_some_and(|t| now.saturating_duration_since(t) < TOUCH_HOLD);
            let instant = held || motion != Motion::Full || ms == 0;
            gl.from = if instant { target } else { gl.at(now) };
            gl.to = target;
            gl.start = now;
            (gl.lags, gl.spring) = (None, None);
            gl.dur = if instant { Duration::ZERO } else { Duration::from_millis(u64::from(transition::scaled_ms(ms))) };
        }
        let v = gl.at(now);
        gl.settled = now >= gl.start + gl.dur;
        v
    })
}

/// `value` while the user drags it. Where the pointer is right away, but for
/// the distance there was at the press: that is caught up in `ms` instead of
/// jumped, also if the pointer moves meanwhile.
pub fn follow(key: &str, target: f32, ms: u32) -> f32 {
    follow_with(key, target, ms, transition::motion())
}

fn follow_with(key: &str, target: f32, ms: u32, motion: Motion) -> f32 {
    if AT_REST.get() {
        return target;
    }
    let now = transition::now();
    let shown = value_at(key, now).unwrap_or(target);
    GLIDES.with(|g| {
        let mut g = g.borrow_mut();
        let gl = g.entry(key.to_owned()).or_insert(Glide {
            from: 0.0,
            to: target,
            start: now,
            dur: Duration::ZERO,
            settled: true,
            touched: None,
            chase: false,
            lags: None,
            spring: None,
        });
        if !gl.chase {
            let dur = if motion == Motion::Full { transition::scaled_ms(ms) } else { 0 };
            (gl.from, gl.start, gl.chase) = (shown - target, now, true);
            gl.dur = Duration::from_millis(u64::from(dur));
        }
        gl.to = target;
        gl.settled = now >= gl.start + gl.dur;
        gl.at(now)
    })
}

fn value_at(key: &str, now: Instant) -> Option<f32> {
    GLIDES.with(|g| g.borrow().get(key).map(|gl| gl.at(now)).filter(|v| v.is_finite()))
}

/// What is on screen for `key` right now: for something outside of the
/// window that goes along with it.
pub fn shown(key: &str) -> Option<f32> {
    value_at(key, transition::now())
}

/// `key` is on its way, or was not shown yet where it ends.
pub fn glides(key: &str) -> bool {
    GLIDES.with(|g| g.borrow().get(key).is_some_and(|gl| !gl.settled))
}

/// `value` that moves in steps of `step` ms: for data that keeps coming on
/// its own, where most of the frames in between are not worth painting.
pub fn paced(key: &str, target: f32, ms: u32, step: u32) -> f32 {
    paced_with(key, target, ms, step, transition::motion())
}

fn paced_with(key: &str, target: f32, ms: u32, step: u32, motion: Motion) -> f32 {
    let v = value_with(key, target, ms, motion);
    let now = transition::now();
    GLIDES.with(|g| match g.borrow().get(key) {
        Some(gl) if !gl.settled => {
            let step = Duration::from_millis(u64::from(step.max(1)));
            // Already on its first step in the first frame.
            let steps = now.saturating_duration_since(gl.start).as_nanos() / step.as_nanos() + 1;
            gl.at(gl.start + step * steps as u32)
        }
        _ => v,
    })
}

/// Glide `key` from `from` to `to`, starting now: a window that opens on
/// a change shows the old value first. At once without full motion.
pub fn glide(key: &str, from: f32, to: f32, ms: u32) {
    let instant = transition::motion() != Motion::Full || ms == 0 || LANDS.get();
    let dur = if instant { Duration::ZERO } else { Duration::from_millis(u64::from(transition::scaled_ms(ms))) };
    let glide = Glide { from: if instant { to } else { from }, to, start: transition::now(), dur, settled: instant, touched: None, chase: false, lags: None, spring: None };
    GLIDES.with(|g| g.borrow_mut().insert(key.to_owned(), glide));
}

/// How much shows (0..=1) of something that says another thing whenever `id`
/// is another: it starts over from nothing. The first one is there at once.
pub fn anew(key: &str, id: u64, ms: u32) -> f32 {
    if AT_REST.get() {
        return 1.0;
    }
    let was = IDS.with(|m| {
        let mut m = m.borrow_mut();
        match m.get_mut(key) {
            Some(was) => Some(std::mem::replace(was, id)),
            None => m.insert(key.to_owned(), id),
        }
    });
    if was.is_some_and(|was| was != id) {
        glide(key, 0.0, 1.0, ms);
    }
    value(key, 1.0, ms)
}

/// The user moves this value (a slider being dragged): no glide meanwhile.
pub fn touch(key: &str) {
    let now = transition::now();
    GLIDES.with(|g| {
        let mut g = g.borrow_mut();
        match g.get_mut(key) {
            Some(gl) => {
                gl.touched = Some(now);
                // Stop where it is: the pointer takes over.
                gl.from = gl.at(now);
                gl.to = gl.from;
                gl.dur = Duration::ZERO;
            }
            None => {
                g.insert(
                    key.to_owned(),
                    Glide { from: 0.0, to: f32::NAN, start: now, dur: Duration::ZERO, settled: true, touched: Some(now), chase: false, lags: None, spring: None },
                );
            }
        }
    })
}

fn in_window(key: &str, window: &str) -> bool {
    key.strip_prefix(window).is_some_and(|rest| rest.starts_with('/'))
}

/// Some value of `window` has not reached its target on screen yet. One the
/// view stopped asking for halfway (what it moved is gone) doesn't count.
pub fn moving(window: &str) -> bool {
    let now = transition::now();
    GLIDES.with(|g| g.borrow().iter().any(|(k, gl)| !gl.settled && now < gl.start + gl.dur + LOST && in_window(k, window)))
}

/// Some other value than `key` is between where it was and where it goes.
pub fn moving_but(window: &str, key: &str) -> bool {
    let now = transition::now();
    GLIDES.with(|g| g.borrow().iter().any(|(k, gl)| k != key && !gl.settled && now < gl.start + gl.dur && in_window(k, window)))
}

/// Drop the values of `window` (it opens again: no glide from old values).
pub fn forget(window: &str) {
    GLIDES.with(|g| g.borrow_mut().retain(|k, _| !in_window(k, window)));
    IDS.with(|m| m.borrow_mut().retain(|k, _| !in_window(k, window)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::transition::set_now;

    /// The process-wide setting is shared with other tests: pass it here.
    fn value(key: &str, target: f32, ms: u32) -> f32 {
        value_with(key, target, ms, Motion::Full)
    }

    fn at(t0: Instant, ms: u64) {
        set_now(Some(t0 + Duration::from_millis(ms)));
    }

    #[test]
    fn a_change_of_colors_takes_every_value_with_it() {
        let t0 = Instant::now();
        at(t0, 0);
        assert_eq!((value("land/a", 0.0, 200), value("land/b", 0.0, 200)), (0.0, 0.0));
        value("land/a", 10.0, 200);
        at(t0, 50);
        // One half way, one that sets off now, one that waits for another.
        let seen = landed(true, || (value("land/a", 10.0, 200), value("land/b", 5.0, 200), trail_with("land/b", 5.0, 200, Motion::Full), anew("land/c", 1, 200)));
        assert_eq!(seen, (10.0, 5.0, 5.0, 1.0));
        assert!(!moving("land"), "nothing of it goes on under it");
        at(t0, 60);
        assert_eq!((value("land/a", 10.0, 200), value("land/b", 5.0, 200)), (10.0, 5.0));
        assert!(value("land/a", 0.0, 200) > 9.0, "and then they glide again");
        set_now(None);
    }

    /// Something with weight: it goes past where it stops and comes back, never jumps,
    /// also when it is sent back on its way, and is at rest when it says so.
    #[test]
    fn a_spring_keeps_its_speed_and_ends() {
        let t0 = Instant::now();
        let s = Spring { period: 0.3, damping: 0.78, after: 20 };
        let go = |target: f32| spring_with("spring/x", target, s, 0.002, Motion::Full);
        at(t0, 0);
        assert_eq!(go(0.0), 0.0);
        let (mut was, mut step, mut most) = (0.0f32, 0.0f32, 0.0f32);
        let mut still = None;
        for ms in 0..1500 {
            at(t0, ms);
            let v = go(if ms < 60 { 1.0 } else { 3.0 });
            let by = v - was;
            // From one ms to the next its speed changes little: no corner anywhere.
            assert!(ms < 2 || (by - step).abs() < 0.004, "{ms}: {was} {v}");
            (most, step, was) = (most.max(v), by, v);
            if ms > 60 && !moving("spring") && still.is_none() {
                still = Some(ms);
            }
        }
        assert!(most > 3.01 && most < 3.2, "{most}");
        assert!(still.is_some_and(|ms| ms < 700) && was == 3.0, "{still:?} {was}");
        // It waits only when it was still.
        go(0.0);
        at(t0, 1505);
        assert_eq!(go(0.0), 3.0);
        at(t0, 1540);
        assert!(go(0.0) < 3.0);
        // Without motion it is there.
        assert_eq!(spring_with("spring/x", 7.0, s, 0.002, Motion::Reduced), 7.0);
        assert!(!moving("spring"));
        set_now(None);
    }

    #[test]
    fn another_thing_starts_over_but_the_first_one() {
        let t0 = Instant::now();
        let k = "anew/page";
        at(t0, 0);
        assert_eq!(anew(k, 1, 200), 1.0);
        assert_eq!(anew(k, 2, 200), 0.0);
        at(t0, 60);
        let half = anew(k, 2, 200);
        assert!(half > 0.0 && half < 1.0 && moving("anew"), "{half}");
        assert_eq!(anew(k, 3, 200), 0.0);
        at(t0, 300);
        assert_eq!(anew(k, 3, 200), 1.0);
        assert!(!moving("anew"));
        // A window that opens again shows what there is.
        forget("anew");
        assert_eq!(anew(k, 4, 200), 1.0);
        set_now(None);
    }

    #[test]
    fn a_paced_value_moves_in_steps_and_ends_on_time() {
        let t0 = Instant::now();
        let mut seen = Vec::new();
        for ms in 0..=250 {
            at(t0, ms);
            seen.push(paced_with("paced/x", if ms == 0 { 0.0 } else { 1.0 }, 200, 40, Motion::Full));
        }
        let last = *seen.last().unwrap();
        seen.dedup();
        assert!(last == 1.0 && !moving("paced") && seen.len() == 6 && seen.is_sorted(), "{seen:?}");
        set_now(None);
    }

    #[test]
    fn values_glide_settle_and_follow_the_pointer() {
        let t0 = Instant::now();
        at(t0, 0);
        let k = "tw-test/volume";
        // First value: as it is.
        assert_eq!(value(k, 0.2, 200), 0.2);
        assert!(!moving("tw-test"));
        // A new one glides from there, ease-out (87.5 % at half time).
        assert_eq!(value(k, 0.6, 200), 0.2);
        assert!(moving("tw-test") && !moving("tw") && !moving("other"));
        at(t0, 100);
        assert!((value(k, 0.6, 200) - 0.55).abs() < 1e-4);
        // Interrupted: from what is shown, no jump.
        at(t0, 120);
        let shown = value(k, 0.6, 200);
        let back = value(k, 0.0, 200);
        assert!((back - shown).abs() < 1e-6, "{back} {shown}");
        at(t0, 330);
        assert!(moving("tw-test"));
        assert_eq!(value(k, 0.0, 200), 0.0);
        // Shown at its target: the engine can stop.
        assert!(!moving("tw-test"));
        // Dragged: changes follow at once, then glide again later.
        touch(k);
        assert_eq!(value(k, 0.4, 200), 0.4);
        assert!(!moving("tw-test"));
        at(t0, 2000);
        assert_eq!(value(k, 0.8, 200), 0.4);
        assert!(moving("tw-test"));
        forget("tw-test");
        assert!(!moving("tw-test"));
        assert_eq!(value(k, 0.1, 200), 0.1);
        set_now(None);
    }

    #[test]
    fn a_press_far_away_catches_up_and_then_there_is_no_delay() {
        let t0 = Instant::now();
        let k = "tw-follow/x";
        at(t0, 0);
        value(k, 0.2, 200);
        let follow = |v| follow_with(k, v, 100, Motion::Full);
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-5, "{a} {b}");
        // No jump, also with the pointer already moving.
        near(follow(0.8), 0.2);
        let mut last = 0.2;
        for ms in 1..=100 {
            at(t0, ms);
            let v = follow(0.8 + ms as f32 / 1000.0);
            assert!((0.0..0.03).contains(&(v - last)), "{ms}: {last} {v}");
            last = v;
        }
        assert!(!moving("tw-follow"));
        assert_eq!((follow(0.5), follow(0.1), shown(k)), (0.5, 0.1, Some(0.1)));
        // Let go there: it stays, and what comes next glides.
        assert_eq!(value(k, 0.1, 200), 0.1);
        assert!(!moving("tw-follow"));
        assert_eq!(value(k, 0.9, 200), 0.1);
        assert!(moving("tw-follow"));
        // Taken again halfway, and let go before it caught up.
        at(t0, 200);
        let v = value(k, 0.9, 200);
        near(follow(0.3), v);
        at(t0, 230);
        let v = follow(0.3);
        near(value(k, 0.3, 200), v);
        assert_eq!(follow_with("tw-follow/y", 0.4, 100, Motion::Off), 0.4);
        set_now(None);
    }

    #[test]
    fn measuring_moves_nothing() {
        let t0 = Instant::now();
        at(t0, 0);
        value("tw-rest/x", 0.0, 200);
        value("tw-rest/x", 1.0, 200);
        at(t0, 60);
        let shown = value("tw-rest/x", 1.0, 200);
        assert_eq!(at_rest(|| (value("tw-rest/x", 1.0, 200), value("tw-rest/new", 7.0, 200))), (1.0, 7.0));
        assert_eq!(value("tw-rest/x", 1.0, 200), shown);
        assert!(shown < 1.0 && moving("tw-rest"));
        forget("tw-rest");
        set_now(None);
    }

    /// What trails never gets ahead of what it goes after, started together or
    /// some frames before it; and it rests at its end like any other.
    #[test]
    fn what_trails_is_never_ahead() {
        let t0 = Instant::now();
        let k = "tw-trail/x";
        let trail = |v| trail_with(k, v, 240, Motion::Full);
        at(t0, 0);
        assert_eq!(trail(0.0), 0.0, "the first one is there at once");
        for ms in 0..=300 {
            at(t0, ms);
            let v = trail(1.0);
            // `Ease::OutQuart` in 200 ms, 16 ms later.
            let u = 1.0 - (ms.saturating_sub(16) as f32 / 200.0).min(1.0);
            assert!(v <= 1.0 - u.powi(4) + 0.02, "{ms}: {v}");
            assert_eq!(moving("tw-trail"), ms < 240, "{ms}");
        }
        assert_eq!(trail(1.0), 1.0);
        // Turned around half way: from where it is.
        at(t0, 1000);
        trail(0.0);
        at(t0, 1100);
        let was = trail(0.0);
        assert!((value(k, 1.0, 100) - was).abs() < 1e-5 && was < 0.9);
        at(t0, 1150);
        assert!(value(k, 1.0, 100) > was + 0.5 * (1.0 - was), "and with the ease of the others");
        forget("tw-trail");
        // Without movement it waits, and with none at all there is no wait.
        for (motion, half) in [(Motion::Reduced, 0.0), (Motion::Off, 1.0)] {
            at(t0, 0);
            trail_with(k, 0.0, 240, motion);
            trail_with(k, 1.0, 240, motion);
            at(t0, 120);
            assert_eq!(trail_with(k, 1.0, 240, motion), half);
            at(t0, 240);
            assert_eq!(trail_with(k, 1.0, 240, motion), 1.0);
            assert!(!moving("tw-trail"));
            forget("tw-trail");
        }
        set_now(None);
    }

    #[test]
    fn a_value_left_halfway_lets_the_window_sleep() {
        let t0 = Instant::now();
        at(t0, 0);
        value("tw-lost/x", 0.0, 200);
        value("tw-lost/x", 1.0, 200);
        at(t0, 900);
        assert!(moving("tw-lost"), "a slow frame still gets to the end");
        at(t0, 1300);
        assert!(!moving("tw-lost"));
        set_now(None);
    }

    #[test]
    fn reduced_or_no_motion_jumps() {
        let t0 = Instant::now();
        for m in [Motion::Reduced, Motion::Off] {
            at(t0, 0);
            let k = "tw-motion/meter";
            assert_eq!(value_with(k, 0.1, 200, m), 0.1);
            assert_eq!(value_with(k, 0.9, 200, m), 0.9);
            assert!(!moving("tw-motion"));
            forget("tw-motion");
        }
        set_now(None);
    }
}
