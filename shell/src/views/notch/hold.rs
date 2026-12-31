//! A value that is changed here and belongs to a service: what is under the
//! finger against what the service answers. On screen it follows the pointer
//! and glides to what comes from anywhere else; what the service says back
//! doesn't count until it is let go, or it would jump to where it was.
//!
//! Whoever has a slider keeps a `Hold` for it, says where the pointer is on it
//! (`pieces::Track::at`) and tells the service what `tell` gives.

use super::kit as k;
use crate::ui::transition::{self, Motion};
use crate::ui::{tween, ScrollDir};

/// To catch up with a press far from the value.
const CATCH_MS: u32 = 120;
/// To turn its eyes.
const LOOK_MS: u32 = 160;
/// For its number to come or go.
const LOUD_MS: u32 = 120;

#[derive(Clone, Copy, Debug, Default)]
pub struct Hold {
    /// Under the pointer.
    pub grab: bool,
    /// From the pointer to the value: it was taken without moving it.
    off: f32,
    /// The value on screen while it is changed here and until the service
    /// says the same.
    pub held: Option<f32>,
    /// The last the service was told, in its units.
    pub sent: Option<i64>,
    /// Its number is on screen: it was moved here a moment ago.
    loud: bool,
    /// Where it was moved here a moment ago: 1 up, -1 down.
    look: f32,
    /// It was silent and it was raised: the service was told.
    pub woke: bool,
}

pub fn percent(v: f32) -> i64 {
    (v * 100.0).round() as i64
}

/// `v` a step of the wheel away, on the next multiple of `by` (percent).
pub fn stepped(v: f32, dir: ScrollDir, by: i64) -> f32 {
    let v = percent(v);
    let to = if dir == ScrollDir::Up { (v.div_euclid(by) + 1) * by } else { (v - 1).div_euclid(by) * by };
    to as f32 / 100.0
}

impl Hold {
    // ------------------------------------------------------------ on screen

    /// Where it goes on screen when the service is at `level`: something
    /// `silent` is at 0, whatever its level.
    pub fn aim(&self, level: f32, silent: bool) -> f32 {
        if silent && !self.woke { 0.0 } else { self.held.unwrap_or(level) }
    }

    /// The value to draw on the way to `to` (`aim`). `key` is its glide.
    pub fn shown(&self, key: &str, to: f32) -> f32 {
        if self.grab { tween::follow(key, to, CATCH_MS) } else { tween::value(key, to, k::MS) }
    }

    /// Where the ghost looks: the way it goes, and ahead when it has arrived.
    /// `left`: from what is drawn to `aim`.
    pub fn eyes(&self, key: &str, left: f32) -> f32 {
        let to = match self.look {
            _ if transition::motion() != Motion::Full => 0.0,
            0.0 if left.abs() > 0.004 => left.signum(),
            way => way,
        };
        tween::value(&format!("{key}-look"), to, LOOK_MS)
    }

    /// How much of its number shows, 0..=1: only while it is moved here.
    pub fn loud(&self, key: &str) -> f32 {
        tween::value(&format!("{key}-loud"), if self.loud { 1.0 } else { 0.0 }, LOUD_MS)
    }

    // ------------------------------------------------------------- the finger

    /// The button goes down where it would be `v`, with the ghost drawn at
    /// `seen` on its way to `aim`. `taken`: on the ghost, or on what is as good
    /// to take it by. The value to `put`; None if it stays where it is.
    pub fn down(&mut self, v: f32, (seen, aim): (f32, f32), taken: bool) -> Option<f32> {
        self.grab = true;
        self.off = if taken { seen - v } else { 0.0 };
        let arrived = (aim - seen).abs() < 0.002;
        (!(taken && arrived)).then_some(v + self.off)
    }
    /// The pointer goes to where it would be `v`: the value to `put`, if it is
    /// held.
    pub fn moved(&self, v: f32) -> Option<f32> {
        self.grab.then_some(v + self.off)
    }
    /// The button comes up. True if it was held.
    pub fn up(&mut self) -> bool {
        std::mem::take(&mut self.grab)
    }

    /// `v` is on screen from now on; it was going to `from`.
    pub fn put(&mut self, v: f32, from: f32) {
        (self.held, self.loud) = (Some(v), true);
        if (v - from).abs() > 1e-4 {
            self.look = (v - from).signum();
        }
    }
    /// Another one is moved now: one number at a time.
    pub fn calm(&mut self) {
        (self.loud, self.look) = (false, 0.0);
    }

    // ------------------------------------------------------------ the service

    /// What to tell the service, once: `due` is where it has to be.
    pub fn tell(&mut self, due: Option<i64>) -> Option<i64> {
        let v = due.filter(|v| self.sent != Some(*v))?;
        self.sent = Some(v);
        Some(v)
    }

    /// The service says it is at `now`, or `silent`: a value it confirms is let
    /// go. `due`: where it had to be in the end.
    pub fn confirm(&mut self, now: Option<f32>, silent: bool, due: Option<i64>) {
        self.woke &= silent;
        let there = self.sent == due && !self.woke;
        if !self.grab && there && self.held.zip(now).is_some_and(|(h, n)| percent(h) == percent(n)) {
            (self.held, self.sent) = (None, None);
        }
    }

    /// The service had time to answer: what it says is the truth.
    pub fn settle(&mut self) {
        self.look = 0.0;
        if !self.grab {
            *self = Self::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The wheel goes to the multiples, from between two of them too.
    #[test]
    fn the_wheel_goes_by_whole_steps() {
        for (v, up, down) in [(0.40, 0.45, 0.35), (0.42, 0.45, 0.40), (0.0, 0.05, -0.05), (0.99, 1.0, 0.95)] {
            assert_eq!((stepped(v, ScrollDir::Up, 5), stepped(v, ScrollDir::Down, 5)), (up, down), "{v}");
        }
    }

    /// What a slider does: taken by its ghost it does not move; it is told
    /// once; an old answer does not take it back and the right one lets it go.
    #[test]
    fn it_is_the_fingers_until_the_service_agrees() {
        let mut h = Hold::default();
        assert_eq!((h.moved(0.9), h.aim(0.4, false)), (None, 0.4));
        assert_eq!(h.down(0.42, (0.4, 0.4), true), None);
        let to = h.moved(0.62).unwrap();
        assert!((to - 0.6).abs() < 1e-6, "{to}");
        h.put(to, 0.4);
        let due = |h: &Hold| h.held.map(|v| percent(v));
        assert_eq!((h.tell(due(&h)), h.tell(due(&h))), (Some(60), None));
        // Still under the finger, whatever is said.
        h.confirm(Some(0.6), false, due(&h));
        assert!(h.held.is_some() && h.up() && !h.up());
        h.confirm(Some(0.4), false, due(&h));
        assert!((h.aim(0.4, false) - 0.6).abs() < 1e-6);
        h.confirm(Some(0.6), false, due(&h));
        assert!(h.held.is_none() && h.sent.is_none());
        // Pressed out of the ghost: there, at once.
        assert_eq!(h.down(0.1, (0.6, 0.6), false), Some(0.1));
    }

    #[test]
    fn something_silent_is_at_nothing_until_it_wakes() {
        let mut h = Hold { held: Some(0.3), ..Hold::default() };
        assert_eq!(h.aim(0.8, true), 0.0);
        h.woke = true;
        assert_eq!(h.aim(0.8, true), 0.3);
        h.settle();
        assert!(!h.woke && h.held.is_none());
    }
}
