//! Zooms worth having, from what the pointer did: where it clicked, where
//! it worked for a while and where the zoom key was pressed. One goes on
//! while the pointer is still busy there and lets go when it leaves, or goes
//! along with it to the next one if that is soon. Few and long enough to be
//! read; a click on the way to somewhere else is not one.

use super::super::project::Zoom;
use super::track::Log;

/// Before the first click of a group, and the least after the last (ms).
const LEAD: f64 = 600.0;
/// It begins when the hand sets off for that click, if it is no nearer and no
/// farther than this from it.
const TRIP: (f64, f64) = (350.0, 900.0);
/// Between two samples of a hand that does not stop.
const FLOWS: f64 = 90.0;
/// The same after the zoom key, or after moving without a click.
const TAIL: f64 = 1500.0;
/// The pointer that stays where it clicked: this long after the last thing
/// it did, and this long if what it is over is being written on.
const REST: f64 = 2500.0;
const TYPING: f64 = 10_000.0;
/// Out of what the zoom shows for longer than this, it left; back before
/// this, it is the same zoom.
const GONE: f64 = 1200.0;
const BACK: f64 = 3000.0;
/// Out and in again in less than this is a jolt: it waits for the next one.
const WAITS: f64 = 2000.0;
/// Shorter than this it does not count as working in one place.
const WORK: f64 = 3500.0;
const SHORTEST: f64 = 2200.0;
/// Less than this between two zooms is a hurry.
const APART: f64 = 800.0;
/// From this weight on it was no accident: two clicks a second apart.
const SURE: f64 = 2.5;
/// Three zooms do not begin in less than two of these.
const PACE: f64 = 2500.0;
/// Of what a zoom shows, how much what it is about may take.
const USED: f32 = 0.8;
/// Something too big for the zoom that was asked for gets one this close.
const FAR: f32 = 1.4;

#[derive(Clone, Debug)]
struct Spot {
    from: f64,
    to: f64,
    /// What it was all about: x0, y0, x1, y1.
    area: [f32; 4],
    clicks: u32,
    mark: bool,
    /// A mark that says where: the pointer is somewhere else.
    still: bool,
    /// How long before it its zoom begins, on its own.
    lead: f64,
}

impl Spot {
    fn at(t: f64, p: [f32; 2], clicks: u32) -> Spot {
        Spot { from: t, to: t, area: [p[0], p[1], p[0], p[1]], clicks, mark: false, still: false, lead: LEAD }
    }

    fn middle(&self) -> [f32; 2] {
        [(self.area[0] + self.area[2]) / 2.0, (self.area[1] + self.area[3]) / 2.0]
    }

    fn join(&mut self, o: &Spot) {
        if o.from < self.from {
            self.lead = o.lead;
        }
        self.from = self.from.min(o.from);
        self.to = self.to.max(o.to);
        let (a, b) = (self.area, o.area);
        self.area = [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])];
        self.clicks += o.clicks;
        self.mark |= o.mark;
        self.still |= o.still;
    }

    fn with(&self, o: &Spot) -> Spot {
        let mut s = self.clone();
        s.join(o);
        s
    }

    fn side(&self) -> f32 {
        (self.area[2] - self.area[0]).max(self.area[3] - self.area[1])
    }

    /// How sure it is that it was worth a look.
    fn weight(&self) -> f64 {
        (self.to - self.from) / 1000.0 + self.clicks as f64 + if self.mark { 100.0 } else { 0.0 }
    }

    /// When its zoom begins, on its own.
    fn start(&self) -> f64 {
        (self.from - if self.mark && self.clicks == 0 { 150.0 } else { self.lead }).max(0.0)
    }
}

/// What a zoom of `scale` shows, and how the pointer goes in and out of it.
struct Eye<'a> {
    log: &'a Log,
    scale: f32,
}

impl Eye<'_> {
    /// The zoom on `s` has `p` in view. The recorder's own controls never are:
    /// going to them is leaving.
    fn sees(&self, s: &Spot, p: [f32; 2]) -> bool {
        let half = 0.5 / self.scale;
        // Against an edge the picture stops, not the middle.
        let mid = s.middle().map(|v| v.clamp(half, 1.0 - half));
        (0..2).all(|k| (p[k] - mid[k]).abs() <= half) && !self.log.on_own(p)
    }

    /// Both can be seen at once, with some room around.
    fn fits(&self, a: &Spot, b: &Spot) -> bool {
        a.with(b).side() <= USED / self.scale
    }

    /// How long nothing happens after `t` before it is over.
    fn rest(&self, s: &Spot, t: f64) -> f64 {
        if s.clicks == 0 && !s.mark {
            return TAIL;
        }
        // Writing hides the pointer; before, it is the one of a text.
        let i = self.log.shapes.partition_point(|x| x.0 <= t + REST);
        let writes = i.checked_sub(1).is_some_and(|i| ["text", "none"].contains(&self.log.shapes[i].1.as_str()));
        if writes && s.clicks > 0 { TYPING } else { REST }
    }

    /// Until when it goes on being about `s`, no later than `until`: the
    /// pointer is in view and does something now and then.
    fn stays(&self, s: &Spot, until: f64) -> f64 {
        let (mut last, mut left) = (s.to, None);
        for &(t, p) in &self.log.moves[self.log.moves.partition_point(|m| m.0 <= s.to)..] {
            if t >= until {
                break;
            }
            match left {
                Some(l) if t - l > GONE => return l,
                None if t - last > self.rest(s, last) => break,
                _ => {}
            }
            if self.sees(s, p) {
                (last, left) = (t, None);
            } else {
                left.get_or_insert(t);
            }
        }
        left.unwrap_or_else(|| (last + self.rest(s, last)).min(until))
    }

    /// Since when the pointer was already there, before `s` began.
    fn came(&self, s: &Spot) -> f64 {
        let before = &self.log.moves[..self.log.moves.partition_point(|m| m.0 < s.from)];
        let out = before.iter().rposition(|m| !self.sees(s, m.1));
        before.get(out.map_or(0, |i| i + 1)).map_or(s.from, |m| m.0)
    }
}

/// How long before a click at `t` the hand set off for it.
fn trip(log: &Log, t: f64) -> f64 {
    let m = &log.moves[..log.moves.partition_point(|m| m.0 < t)];
    // It may stop a little on the thing before pressing.
    let Some(last) = m.last().filter(|m| t - m.0 < TRIP.0) else { return LEAD };
    let from = m.windows(2).rev().take_while(|w| w[1].0 - w[0].0 < FLOWS && t - w[0].0 <= TRIP.1 + FLOWS).last().map_or(last.0, |w| w[0].0);
    // Moving since long before: nobody knows when it made up its mind.
    if t - from > TRIP.1 { LEAD } else { (t - from).max(TRIP.0) }
}

/// Every click, on its own.
fn clicked(log: &Log) -> Vec<Spot> {
    let one = |c: &super::track::Click| {
        let mut one = Spot { lead: trip(log, c.down), ..Spot::at(c.down, [c.x, c.y], 1) };
        // Something dragged is seen from one end to the other.
        if c.up - c.down > 150.0 {
            one.join(&Spot::at(c.up, log.at(c.up), 0));
        }
        one
    };
    log.clicks.iter().filter(|c| !log.is_own(c)).map(one).collect()
}

/// Stretches where it kept moving inside a small area.
fn worked(log: &Log) -> Vec<Spot> {
    let m = &log.moves;
    let mut out = vec![];
    let mut i = 0;
    while i < m.len() {
        if log.on_own(m[i].1) {
            i += 1;
            continue;
        }
        let mut s = Spot::at(m[i].0, m[i].1, 0);
        let (mut j, mut walk) = (i + 1, 0.0f32);
        while j < m.len() && m[j].0 - m[j - 1].0 < 1200.0 && !log.on_own(m[j].1) {
            let grown = s.with(&Spot::at(m[j].0, m[j].1, 0));
            if grown.side() > 0.16 {
                break;
            }
            walk += (m[j].1[0] - m[j - 1].1[0]).abs() + (m[j].1[1] - m[j - 1].1[1]).abs();
            s = grown;
            j += 1;
        }
        // Standing still or crossing over is not working.
        if s.to - s.from >= WORK && walk > 0.25 {
            out.push(s);
            i = j;
        } else {
            i += ((j - i) / 4).max(1);
        }
    }
    out
}

/// Where the zoom key was pressed.
fn marks(log: &Log, len: f64) -> Vec<Spot> {
    let mut said = None;
    let mut out = vec![];
    for (t, about) in &log.marks {
        // Pressed with the keys while the pointer was still on the button: it
        // is about the same as the ones before.
        let about = about.or(said.filter(|_| log.on_own(log.at(*t))));
        said = about.or(said);
        // The key says "from here": what comes next is what matters.
        let mut s = Spot::at(*t, about.unwrap_or_else(|| log.at(*t)), 0);
        s.join(&Spot::at((*t + 1800.0).min(len), about.unwrap_or_else(|| log.at(*t + 600.0)), 0));
        s.mark = true;
        s.still = about.is_some();
        out.push(s);
    }
    out
}

/// `scale`: how close they get, if what they are about fits.
pub fn suggest(log: &Log, clip: u32, len: f64, scale: f32) -> Vec<Zoom> {
    let mut spots = clicked(log);
    spots.extend(worked(log));
    spots.extend(marks(log, len));
    choose(log, spots, clip, len, scale)
}

/// Where something was done nearest to `t`, no further than `within`: a click,
/// or writing, which hides the pointer. Only what is `seen`, as part of the
/// video, and not on the recorder's own controls.
pub fn nearest(log: &Log, t: f64, within: f64, seen: impl Fn(f64) -> bool) -> Option<[f32; 2]> {
    let clicks = log.clicks.iter().filter(|c| !log.is_own(c)).map(|c| (c.down, [c.x, c.y]));
    let written = log.shapes.iter().enumerate().filter(|(_, s)| s.1 == "none").map(|(i, s)| {
        let end = log.shapes.get(i + 1).map_or(f64::MAX, |n| n.0);
        let at = t.clamp(s.0, end);
        (at, log.at(at))
    });
    clicks
        .chain(written)
        .filter(|(at, p)| (at - t).abs() <= within && seen(*at) && p.iter().all(|v| (0.0..=1.0).contains(v)))
        .min_by(|a, b| (a.0 - t).abs().total_cmp(&(b.0 - t).abs()))
        .map(|x| x.1)
}

/// One for each time the zoom key was pressed. They were asked for: they are
/// the user's, not suggestions.
pub fn marked(log: &Log, clip: u32, len: f64, scale: f32) -> Vec<Zoom> {
    choose(log, marks(log, len), clip, len, scale).into_iter().map(|z| Zoom { auto: false, ..z }).collect()
}

fn choose(log: &Log, mut spots: Vec<Spot>, clip: u32, len: f64, scale: f32) -> Vec<Zoom> {
    let eye = Eye { log, scale: if scale.is_finite() { scale.clamp(1.1, 8.0) } else { 2.0 } };
    spots.sort_by(|a, b| a.from.total_cmp(&b.from));
    // One place while it goes on there, or if it is soon back.
    let mut all: Vec<Spot> = vec![];
    for s in spots {
        match all.last_mut() {
            Some(l) if eye.fits(l, &s) && s.from - eye.stays(l, s.from) < BACK => l.join(&s),
            _ => all.push(s),
        }
    }
    // Going from one side of the screen to the other every second: the one
    // that matters most stays, the others are the way there. Two that both
    // matter can follow each other, if there is time to look at the first.
    let room = |a: &Spot, b: &Spot| {
        (a.mark && b.mark)
            || b.from - a.to >= LEAD + APART
            || (a.weight().min(b.weight()) >= SURE && b.start() - a.start() >= SHORTEST && b.from - a.to >= LEAD)
    };
    let mut kept: Vec<Spot> = vec![];
    for s in all {
        while kept.last().is_some_and(|l| !room(l, &s) && l.weight() < s.weight()) {
            kept.pop();
        }
        if kept.last().is_none_or(|l| room(l, &s)) {
            kept.push(s);
        }
        // Never from one to another to another without a rest.
        while let [.., a, b, c] = &kept[..] {
            if c.start() - a.start() >= 2.0 * PACE || [a, b, c].iter().all(|s| s.mark) {
                break;
            }
            // The one in between, unless another matters less.
            let (u, v, w) = (a.weight(), b.weight(), c.weight());
            let least = if v <= u.min(w) { 2 } else if u < w { 3 } else { 1 };
            kept.remove(kept.len() - least);
        }
    }
    let mut out: Vec<Zoom> = vec![];
    let mut before = f64::MIN;
    for (i, s) in kept.iter().enumerate() {
        let mut from = s.start();
        // Straight from the one before: it goes along with the pointer.
        if from - before < BACK {
            from = eye.came(s).max(before).min(from);
        }
        let from = from.max(before);
        let next = kept.get(i + 1).map_or(len, Spot::start);
        let least = if s.clicks > 0 { LEAD } else { TAIL };
        let to = eye.stays(s, next).max(s.to + least).max(from + SHORTEST).min(next).min(len);
        if to - from < 1000.0 {
            continue;
        }
        if from - before < WAITS {
            if let Some(l) = out.last_mut() {
                l.len = from.round() as u64 - l.at;
            }
        }
        before = to;
        let [x, y] = s.middle().map(|v| v.clamp(0.0, 1.0));
        // As close as it was asked for, or as what it is about lets.
        let close = (USED / (s.side() + 0.04)).clamp(FAR.min(eye.scale), eye.scale);
        out.push(Zoom {
            clip,
            at: from.round() as u64,
            len: (to - from).round() as u64,
            scale: (close * 20.0).round() / 20.0,
            x,
            y,
            // The hand is what it is about, also for what it does later on.
            follow: !s.still,
            auto: true,
            ..Zoom::default()
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::recorder::render::track::Click;

    fn click(t: f64, x: f32, y: f32) -> Click {
        Click { down: t, up: t + 80.0, x, y }
    }

    fn log(clicks: &[Click], marks: &[f64]) -> Log {
        let mut moves = vec![(0.0, [0.5, 0.5])];
        moves.extend(clicks.iter().map(|c| (c.down, [c.x, c.y])));
        Log { moves, clicks: clicks.to_vec(), marks: marks.iter().map(|t| (*t, None)).collect(), shapes: vec![], own: vec![], keys: vec![] }
    }

    fn of(log: &Log, clip: u32) -> Vec<Zoom> {
        suggest(log, clip, 20_000.0, 2.2)
    }

    #[test]
    fn clicks_in_one_place_are_one_zoom() {
        let z = of(&log(&[click(3000.0, 0.2, 0.3), click(4000.0, 0.22, 0.31), click(6000.0, 0.25, 0.35)], &[]), 4);
        assert_eq!(z.len(), 1, "{z:?}");
        assert_eq!((z[0].clip, z[0].auto, z[0].at), (4, true, 2400));
        assert!(z[0].at + z[0].len > 7000);
        assert!((z[0].x - 0.225).abs() < 0.01 && z[0].scale >= 1.4 && z[0].scale <= 2.2);
    }

    #[test]
    fn far_places_are_two_and_a_hurry_is_none_in_between() {
        let z = of(&log(&[click(3000.0, 0.2, 0.3), click(9000.0, 0.8, 0.8)], &[]), 1);
        assert_eq!(z.len(), 2, "{z:?}");
        // Three corners in a second and a half: not three zooms.
        let z = of(&log(&[click(3000.0, 0.1, 0.1), click(3600.0, 0.9, 0.1), click(4300.0, 0.1, 0.9)], &[]), 1);
        assert_eq!(z.len(), 1, "{z:?}");
        // Work here, then work there: both, without going back in between.
        let z = of(&log(&[click(3000.0, 0.8, 0.3), click(4000.0, 0.8, 0.35), click(5500.0, 0.2, 0.7), click(6500.0, 0.2, 0.7)], &[]), 1);
        assert_eq!(z.len(), 2, "{z:?}");
        assert!(z.windows(2).all(|w| w[0].at + w[0].len <= w[1].at));
    }

    #[test]
    fn every_mark_is_one() {
        let z = of(&log(&[click(2900.0, 0.9, 0.9)], &[3000.0, 5500.0, 12_000.0]), 1);
        assert!(z.iter().any(|z| z.at <= 3000 && z.at + z.len >= 4500), "{z:?}");
        assert!(z.iter().any(|z| z.at <= 5500 && z.at + z.len >= 6500), "{z:?}");
        assert!(z.iter().any(|z| z.at <= 12_000 && z.at + z.len >= 13_500 && z.follow), "{z:?}");
    }

    #[test]
    fn a_mark_is_a_zoom_from_the_start() {
        let mut l = log(&[click(2900.0, 0.9, 0.9)], &[6000.0]);
        l.marks.push((12_000.0, Some([0.3, 0.8])));
        l.moves.push((11_900.0, [0.5, 0.01]));
        let z = marked(&l, 7, 20_000.0, 2.2);
        assert_eq!(z.len(), 2, "nothing for the click: {z:?}");
        assert!(z.iter().all(|z| !z.auto && z.clip == 7));
        assert!(z[0].at <= 6000 && z[0].at + z[0].len >= 7500 && z[0].follow);
        // Made with the button of the notch: what it was about, not the notch.
        assert_eq!((z[1].x, z[1].y, z[1].follow), (0.3, 0.8, false));
        assert!(marked(&Log::default(), 1, 20_000.0, 2.2).is_empty());
    }

    #[test]
    fn moving_around_is_not_a_reason_working_is() {
        // Across the screen and back, all the time.
        let wander: Vec<_> = (0..2000).map(|i| (i as f64 * 8.0, [0.5 + 0.45 * (i as f32 / 60.0).sin(), 0.5 + 0.3 * (i as f32 / 90.0).cos()])).collect();
        assert!(suggest(&Log { moves: wander, ..Default::default() }, 1, 16_000.0, 2.2).is_empty());
        // Going over a line of text for five seconds.
        let read: Vec<_> = (0..625).map(|i| (4000.0 + i as f64 * 8.0, [0.3 + 0.05 * (i as f32 / 40.0).sin(), 0.6])).collect();
        let z = suggest(&Log { moves: read, ..Default::default() }, 1, 16_000.0, 2.2);
        assert_eq!(z.len(), 1);
        assert!(suggest(&Log::default(), 1, 16_000.0, 2.2).is_empty());
    }

    fn ends(z: &Zoom) -> f64 {
        (z.at + z.len) as f64
    }

    /// The pointer going from `a` to `b` in `ms`, a sample each 16.
    fn go(t: f64, ms: f64, a: [f32; 2], b: [f32; 2]) -> Vec<(f64, [f32; 2])> {
        let n = (ms / 16.0) as usize;
        (0..=n).map(|i| (t + i as f64 * 16.0, [0, 1].map(|k| a[k] + (b[k] - a[k]) * i as f32 / n as f32))).collect()
    }

    #[test]
    fn it_holds_while_the_pointer_is_busy_there_and_lets_go_when_it_leaves() {
        // One click, and it stays where it is: a while, not until the end.
        let still = of(&log(&[click(3000.0, 0.3, 0.3)], &[]), 1);
        assert_eq!(still.len(), 1);
        assert_eq!((still[0].at, ends(&still[0])), (2400, 3000.0 + REST));
        assert_eq!((still[0].scale, still[0].x, still[0].follow), (2.2, 0.3, true));
        // It goes on around there for six seconds, then to the other corner.
        let mut l = log(&[click(3000.0, 0.3, 0.3)], &[]);
        for i in 0..6 {
            let (a, b) = if i % 2 == 0 { ([0.3, 0.3], [0.4, 0.35]) } else { ([0.4, 0.35], [0.3, 0.3]) };
            l.moves.extend(go(3100.0 + i as f64 * 1000.0, 900.0, a, b));
        }
        l.moves.extend(go(9100.0, 400.0, [0.3, 0.3], [0.95, 0.95]));
        let z = of(&l, 1);
        assert_eq!(z.len(), 1, "{z:?}");
        assert!((9100.0..10_000.0).contains(&ends(&z[0])), "{z:?}");
        // Away and back at once is not leaving.
        l.moves.truncate(l.moves.len() - 1);
        l.moves.extend(go(9600.0, 300.0, [0.9, 0.9], [0.3, 0.3]));
        assert!(ends(&of(&l, 1)[0]) > 12_000.0);
        // Over a text that is being written, for longer.
        let mut l = log(&[click(3000.0, 0.3, 0.3)], &[]);
        l.shapes = vec![(2900.0, "text".into()), (3600.0, "none".into())];
        assert_eq!(ends(&of(&l, 1)[0]), 3000.0 + TYPING);
    }

    #[test]
    fn the_nearest_thing_that_was_done() {
        let mut l = log(&[click(3000.0, 0.2, 0.3), click(6000.0, 0.8, 0.7)], &[]);
        l.moves = vec![(0.0, [0.5, 0.5]), (9000.0, [0.6, 0.4])];
        let on = |l: &Log, t| nearest(l, t, 2000.0, |_| true);
        assert_eq!((on(&l, 1000.0), on(&l, 4400.0), on(&l, 4600.0)), (Some([0.2, 0.3]), Some([0.2, 0.3]), Some([0.8, 0.7])));
        assert_eq!((on(&l, 900.0), on(&l, 8100.0)), (None, None));
        // One that was cut out of the video is not there.
        assert_eq!(nearest(&l, 4400.0, 2000.0, |t| t > 5000.0), Some([0.8, 0.7]));
        // Writing, for as long as it goes on.
        l.shapes = vec![(9000.0, "none".into()), (20_000.0, "default".into())];
        assert_eq!((on(&l, 15_000.0), on(&l, 21_000.0), on(&l, 22_100.0)), (Some([0.6, 0.4]), Some([0.6, 0.4]), None));
        // Stopping the recording is not something it shows.
        l.own = vec![(6000.0, [0.8, 0.7])];
        assert_eq!(on(&l, 5500.0), None);
    }

    #[test]
    fn a_burst_is_one_and_two_places_are_two() {
        let burst: Vec<Click> = (0..8).map(|i| click(3000.0 + i as f64 * 600.0, 0.2 + 0.01 * (i % 3) as f32, 0.3)).collect();
        assert_eq!(of(&log(&burst, &[]), 1).len(), 1);
        // The same place a while later is the same zoom; much later, another.
        let twice = |t| of(&log(&[click(3000.0, 0.2, 0.3), click(t, 0.25, 0.3)], &[]), 1);
        assert_eq!((twice(8_000.0).len(), twice(14_000.0).len()), (1, 2));
        // From one to the other without going out: the second begins when the
        // pointer gets there, not when it clicks.
        let mut l = log(&[click(3000.0, 0.2, 0.2), click(7000.0, 0.8, 0.8)], &[]);
        l.moves = go(2000.0, 900.0, [0.4, 0.4], [0.2, 0.2]);
        l.moves.extend(go(4800.0, 500.0, [0.2, 0.2], [0.8, 0.8]));
        let z = of(&l, 1);
        assert_eq!(z.len(), 2, "{z:?}");
        assert!(ends(&z[0]) < 5200.0 && z[1].at < 5400 && ends(&z[0]) <= z[1].at as f64, "{z:?}");
    }

    #[test]
    fn somewhere_else_all_the_time_is_not_one_each() {
        let corners = [[0.1, 0.1], [0.9, 0.9], [0.1, 0.9], [0.9, 0.1]];
        let clicks: Vec<Click> = (0..22).map(|i| click(1000.0 + i as f64 * 2400.0, corners[i % 4][0], corners[i % 4][1])).collect();
        let z = suggest(&log(&clicks, &[]), 1, 54_000.0, 2.2);
        assert!((8..=16).contains(&z.len()), "{}", z.len());
        assert!(z.windows(3).all(|w| w[2].at - w[0].at >= 6500), "{z:?}");
    }

    #[test]
    fn as_close_as_it_was_asked_for_if_it_fits() {
        let l = log(&[click(3000.0, 0.3, 0.3)], &[]);
        for s in [1.2, 2.2, 4.0] {
            assert_eq!(suggest(&l, 1, 20_000.0, s)[0].scale, s);
        }
        // Dragged from one side to the other: farther, and after it.
        let mut l = log(&[Click { down: 3000.0, up: 6000.0, x: 0.1, y: 0.5 }], &[]);
        l.moves.push((5990.0, [0.9, 0.5]));
        let z = &of(&l, 1)[0];
        assert_eq!((z.scale, z.follow), (FAR, true));
    }

    #[test]
    fn the_recorders_controls_are_not_a_place() {
        // Pressed there, moved around there, and pressed again to stop.
        let mut l = log(&[click(3000.0, 0.5, 0.01), click(12_000.0, 0.52, 0.01)], &[]);
        l.moves = (0..1000).map(|i| (3000.0 + i as f64 * 9.0, [0.5 + 0.05 * (i as f32 / 20.0).sin(), 0.02])).collect();
        assert!(!of(&l, 1).is_empty());
        l.own = vec![(3100.0, [0.5, 0.01]), (12_100.0, [0.52, 0.01])];
        assert!(of(&l, 1).is_empty(), "{:?}", of(&l, 1));
        // Going to them is leaving what was being looked at.
        let mut l = log(&[click(3000.0, 0.5, 0.2)], &[]);
        l.moves.extend(go(4000.0, 200.0, [0.5, 0.2], [0.5, 0.01]));
        l.moves.extend((0..500).map(|i| (4200.0 + i as f64 * 9.0, [0.5 + 0.02 * (i as f32 / 20.0).sin(), 0.01])));
        assert!(ends(&of(&l, 1)[0]) > 8000.0);
        l.own = vec![(8800.0, [0.5, 0.01])];
        assert!(ends(&of(&l, 1)[0]) < 5000.0);
    }

    /// A recording of 54 s, with fewer samples: seven
    /// clicks, a rest of a quarter of a minute and the zoom button pressed over
    /// and over at the end.
    #[test]
    fn a_real_recording() {
        let log = Log::parse(include_str!("fixtures/clicks.jsonl"));
        assert_eq!((log.clicks.len(), log.marks.len()), (7, 18));
        let clicks = Log { marks: vec![], ..log.clone() };
        let z = suggest(&clicks, 1, 54_448.0, 2.2);
        let when: Vec<_> = z.iter().map(|z| (z.at / 100, (z.at + z.len) / 100)).collect();
        assert_eq!(when, [(122, 153), (153, 178), (178, 293), (438, 460)]);
        // Every click is in one, and is seen in it.
        for c in &log.clicks {
            let on = z.iter().find(|z| z.at as f64 <= c.down && ends(z) >= c.down).unwrap();
            let half = 0.5 / on.scale;
            let seen = |p: f32, at: f32| (p - at.clamp(half, 1.0 - half)).abs() <= half;
            assert!(seen(c.x, on.x) && seen(c.y, on.y) && on.follow, "{c:?} {on:?}");
        }
        // The button, seventeen times: one zoom.
        let own = marked(&log, 1, 54_448.0, 2.2);
        assert_eq!(own.len(), 1, "{own:?}");
        assert!(!own[0].auto && !own[0].follow && own[0].at / 100 == 431);
    }
}
