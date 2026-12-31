//! How the camera of the zooms moves: how it goes from one place to the
//! next and, in a zoom that goes after the pointer, where it looks and since
//! when. Nothing here is late: what the hand does next is already written.

use super::track::{self, STEP};

/// The way a zoom comes in, goes on and goes out.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Motion {
    /// The only one there was: always `EASE`, slow to start. A project from
    /// then keeps it.
    #[default]
    Classic,
    /// A spring let go that comes to rest without going past, this stiff
    /// (1/ms): off at once, and long to settle.
    Spring(f64),
}

/// The ones to choose from, as they are written down, and how stiff. Half of
/// the way in 305, 210 and 140 ms; nine tenths in 710, 485 and 325.
const NAMED: [(&str, f64); 3] = [("calm", 0.0055), ("normal", 0.008), ("quick", 0.012)];
/// What a new video has if nothing else is said.
pub const NEW: &str = "normal";

/// To get in and out of a zoom, and to go between two (ms of the video).
pub const EASE: f64 = 850.0;
/// A spring is at rest here (stiffness by time): less than a pixel away.
const REST: f64 = 9.0;
/// And here it looks like it: what is left is under 3 %.
const HOME: f64 = 5.4;

/// Gets going, then takes its time to settle.
pub fn ease(t: f64) -> f64 {
    let u = 1.0 - (1.0 - t.clamp(0.0, 1.0)).powf(1.5);
    u * u * u * (u * (u * 6.0 - 15.0) + 10.0)
}

impl Motion {
    pub fn of(name: &str) -> Motion {
        NAMED.iter().find(|n| n.0 == name).map_or(Motion::Classic, |n| Motion::Spring(n.1))
    }

    /// How much of the way is done `t` ms after it began, 0..=1.
    pub fn step(self, t: f64) -> f64 {
        let Motion::Spring(k) = self else { return ease(t / EASE) };
        let left = |x: f64| (1.0 + x) * (-x).exp();
        match k * t {
            x if x <= 0.0 => 0.0,
            x if x >= REST => 1.0,
            x => (1.0 - left(x)) / (1.0 - left(REST)),
        }
    }

    /// How long it takes to look like it is there.
    pub fn home(self) -> f64 {
        if let Motion::Spring(k) = self { HOME / k } else { EASE }
    }

    /// How many times faster it is in a zoom of `len`: one too short to come
    /// in and go out at its pace does it at the one it has time for.
    pub fn hurry(self, len: f64, speed: f64) -> f64 {
        (self.home() * speed / (len * 0.45).max(1.0)).max(1.0)
    }

    /// How long before its end a zoom of `len` begins to go out, to be out by
    /// then.
    pub fn leaves(self, len: f64, speed: f64) -> f64 {
        (self.home() * speed).min(len * 0.45)
    }

    /// How much of a zoom on its own there is `since` ms after it began and
    /// `left` before it ends, while the clip plays at `speed`.
    pub fn share(self, since: f64, left: f64, speed: f64) -> f64 {
        let out = self.leaves(since + left, speed).max(1.0);
        if self == Motion::Classic {
            return if since < left { ease(since / out) } else { 1.0 - ease(1.0 - left / out) };
        }
        let pace = self.hurry(since + left, speed) / speed;
        self.step(since * pace) * (1.0 - self.step((out - left) * pace))
    }
}

/// Part of the view, from its middle, where the pointer goes alone.
const FREE: f64 = 0.5;
/// Less than this of half of the view, in `QUIET` ms: the hand is resting.
const STILL: f64 = 0.06;
const QUIET: usize = 15;
/// It looks at where the hand is going, this far ahead at most (samples, and
/// parts of half of the view).
const AHEAD: usize = 112;
const REACH: f64 = 0.9;
/// It sets off with the hand, and not when that leaves the middle: this long
/// before at most (samples).
const EARLY: usize = 44;
/// A smaller correction than this is not worth a move.
const WORTH: f64 = 0.12;
/// The first thing done in a zoom is between these two (samples).
const FIRST: (usize, usize) = (38, 150);

fn far(a: [f64; 2], b: [f64; 2], half: [f64; 2]) -> f64 {
    (0..2).map(|k| (a[k] - b[k]).abs() / half[k]).fold(0.0, f64::max)
}

/// What the camera looks at and since which sample: `p`, the pointer every
/// `STEP` ms of the zoom; `half`, of what is seen, in parts of the recording;
/// `seen`, the nearest middle there can be to a point. And the sample from
/// which the pointer has to be in view.
fn aims(p: &[[f64; 2]], half: [f64; 2], seen: &dyn Fn([f64; 2]) -> [f64; 2]) -> (Vec<(usize, [f64; 2])>, usize) {
    let last = p.len() - 1;
    let on = |i: usize| p[i.min(last)];
    let quiet = |i: usize| far(on(i), on(i + QUIET), half).max(far(on(i), on(i + QUIET / 2), half)) < STILL;
    // It comes in on what is done first, not on where the hand comes from.
    let shake = |i: &usize| far(on(i.saturating_sub(7)), on(i + 7), half);
    let first = (FIRST.0.min(last)..=FIRST.1.min(last)).min_by(|a, b| shake(a).total_cmp(&shake(b))).unwrap_or(0);
    let mut at = seen(on(first));
    let mut out = vec![(0, at)];
    let mut i = first;
    while i <= last {
        if far(on(i), at, half) <= FREE {
            i += 1;
            continue;
        }
        let j = (i..=last).find(|j| quiet(*j) || j - i >= AHEAD || far(on(*j), on(i), half) > REACH).unwrap_or(last);
        let to = seen(on(j));
        if far(to, at, half) > WORTH {
            let mut from = i;
            while from > 3 && i - from < EARLY && far(on(from), on(from - 3), half) > STILL * 3.0 / QUIET as f64 {
                from -= 1;
            }
            out.push((from.max(out[out.len() - 1].0 + 1), to));
            at = to;
        }
        i = j.max(i + 1);
    }
    (out, first)
}

/// The middle of the view every `STEP` ms, for a pointer at `p`.
pub fn after(p: &[[f64; 2]], half: [f64; 2], motion: Motion, seen: &dyn Fn([f64; 2]) -> [f64; 2]) -> Vec<[f64; 2]> {
    if p.is_empty() {
        return vec![];
    }
    let (aims, first) = aims(p, half, seen);
    let done = |i: usize, a: &(usize, [f64; 2])| if i < a.0 { 0.0 } else { motion.step((i - a.0) as f64 * STEP) };
    let mut from = 0;
    let mut path: Vec<[f32; 2]> = (0..p.len())
        .map(|i| {
            while aims.get(from + 1).is_some_and(|a| done(i, a) >= 1.0) {
                from += 1;
            }
            let mut c = aims[from].1;
            for a in aims[from + 1..].iter().take_while(|a| a.0 <= i) {
                let k = done(i, a);
                c = [0, 1].map(|x| c[x] + (a.1[x] - c[x]) * k);
            }
            c.map(|v| v as f32)
        })
        .collect();
    // The hand can be faster than any of them: never lost.
    let mut lost = false;
    for (c, p) in path.iter_mut().zip(p).skip(first) {
        for k in 0..2 {
            let keep = (c[k] as f64).clamp(p[k] - half[k] * 0.86, p[k] + half[k] * 0.86) as f32;
            lost |= keep != c[k];
            c[k] = keep;
        }
    }
    if lost {
        track::soften(&mut path, 60.0 / STEP);
    }
    path.into_iter().map(|c| c.map(|v| v as f64)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [&str; 3] = ["calm", "normal", "quick"];

    #[test]
    fn a_spring_goes_off_at_once_and_never_past() {
        for m in ALL.map(Motion::of) {
            let v: Vec<f64> = (0..3000).map(|t| m.step(t as f64)).collect();
            assert_eq!((v[0], v[2999]), (0.0, 1.0));
            assert!(v.windows(2).all(|w| w[1] >= w[0] && w[1] - w[0] < 0.006), "{m:?}");
            // Half of it soon, the rest slowly.
            let at = |k: f64| v.iter().position(|x| *x >= k).unwrap() as f64;
            assert!((2.2..2.5).contains(&(at(0.9) / at(0.5))), "{m:?}");
        }
        let half = |m: Motion| (0..).find(|t| m.step(*t as f64) >= 0.5).unwrap();
        let [calm, normal, quick] = ALL.map(|n| half(Motion::of(n)));
        assert!(quick < normal && normal < calm && normal < half(Motion::Classic));
        assert_eq!([calm, normal, quick], [305, 210, 140]);
        assert_eq!((Motion::of(""), Motion::of("?"), Motion::of(NEW)), (Motion::Classic, Motion::Classic, Motion::Spring(0.008)));
    }

    #[test]
    fn it_is_out_when_the_zoom_ends() {
        for m in ALL.map(Motion::of) {
            assert_eq!(m.share(0.0, 5000.0, 1.0), 0.0);
            assert_eq!(m.share(2500.0, 2500.0, 1.0), 1.0);
            assert!(m.share(5000.0, 0.0, 1.0) < 0.031, "{m:?}");
            // As fast on the screen, whatever the clip does.
            assert!((m.share(300.0, 9000.0, 1.0) - m.share(1200.0, 36_000.0, 4.0)).abs() < 1e-9);
        }
        assert_eq!((Motion::Classic.share(0.0, 5000.0, 1.0), Motion::Classic.share(5000.0, 0.0, 1.0)), (0.0, 0.0));
    }

    #[test]
    fn a_short_one_comes_and_goes_inside_of_itself() {
        for m in ALL.map(Motion::of) {
            for len in [400.0, 900.0, 1300.0, 4000.0] {
                for speed in [1.0, 2.0] {
                    assert!(m.share(len, 0.0, speed) < 0.031, "{m:?} {len}");
                    assert!(m.share(len * 0.52, len * 0.48, speed) > 0.96, "{m:?} {len}");
                }
            }
            assert_eq!(m.hurry(5000.0, 1.0), 1.0);
        }
    }

    const HALF: [f64; 2] = [0.28, 0.28];

    fn edge(c: [f64; 2]) -> [f64; 2] {
        c.map(|v| v.clamp(HALF[0], 1.0 - HALF[0]))
    }

    /// A hand that goes to each place at its time (ms), in 400 ms, and rests.
    fn hand(places: &[(f64, [f64; 2])], len: f64) -> Vec<[f64; 2]> {
        (0..(len / STEP) as usize)
            .map(|i| {
                let t = i as f64 * STEP;
                places.windows(2).fold(places[0].1, |p, w| {
                    let k = ease((t - w[1].0) / 400.0);
                    if k > 0.0 { [0, 1].map(|x| w[0].1[x] + (w[1].1[x] - w[0].1[x]) * k) } else { p }
                })
            })
            .collect()
    }

    #[test]
    fn it_looks_again_when_the_hand_goes_and_not_before() {
        let p = hand(&[(0.0, [0.4, 0.4]), (2000.0, [0.45, 0.45]), (4000.0, [0.45, 0.65])], 6000.0);
        let (to, _) = aims(&p, HALF, &edge);
        // A little way off is nothing; the next one is.
        assert_eq!(to.len(), 2, "{to:?}");
        assert_eq!(to[0], (0, [0.4, 0.4]));
        assert!((to[1].1[1] - 0.65).abs() < 0.03, "where it goes, not where it is: {to:?}");
        let ms = to[1].0 as f64 * STEP;
        assert!((3990.0..4200.0).contains(&ms), "with the hand: {ms}");
        let c = after(&p, HALF, Motion::of("normal"), &edge);
        assert!(c[..490].iter().all(|v| (v[0] - 0.4).abs() < 1e-6 && (v[1] - 0.4).abs() < 1e-6));
        assert!((c[740][1] - to[1].1[1]).abs() < 1e-3);
    }

    #[test]
    fn it_comes_in_on_what_is_done_first() {
        // It begins while the hand is still on its way to the click.
        let p = hand(&[(0.0, [0.8, 0.8]), (10.0, [0.3, 0.35])], 4000.0);
        let (to, _) = aims(&p, HALF, &edge);
        assert_eq!(to.len(), 1, "{to:?}");
        assert!((to[0].1[0] - 0.3).abs() < 0.02 && (to[0].1[1] - 0.35).abs() < 0.02, "{to:?}");
        // At the edge there is nothing else to look at.
        let p = hand(&[(0.0, [0.02, 0.5]), (2000.0, [0.2, 0.5])], 4000.0);
        assert_eq!(aims(&p, HALF, &edge).0, [(0, [0.28, 0.5])]);
    }

    #[test]
    fn it_never_loses_the_hand_nor_jumps() {
        let fast = hand(&[(0.0, [0.1, 0.1]), (1500.0, [0.9, 0.9]), (2600.0, [0.1, 0.9]), (3400.0, [0.9, 0.1])], 5000.0);
        // Dragging something across for three seconds.
        let slow: Vec<[f64; 2]> = (0..625).map(|i| [0.1 + 0.8 * (i as f64 * STEP / 3000.0 - 0.3).clamp(0.0, 1.0), 0.5]).collect();
        for p in [&fast, &slow] {
            for m in ALL.map(Motion::of) {
                let c = after(p, HALF, m, &edge);
                assert!(c.iter().zip(p).skip(160).all(|(c, p)| far(*c, *p, HALF) < 1.0), "{m:?}");
                let v: Vec<f64> = c.windows(2).map(|w| w[1][0] - w[0][0]).collect();
                assert!(v.windows(2).all(|w| (w[0] - w[1]).abs() < 0.006), "a jerk: {m:?}");
            }
        }
        assert!(after(&[], HALF, Motion::Classic, &edge).is_empty());
        assert_eq!(after(&[[0.5, 0.5]], HALF, Motion::of("quick"), &edge), [[0.5, 0.5]]);
    }
}
