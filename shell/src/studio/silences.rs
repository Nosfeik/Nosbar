//! The stretches where nobody speaks and nothing is done, out of the video in
//! one go: what they are on the timeline, how they are taken out and the
//! card where that is chosen. What finds them is `render/hush.rs`.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

use tiny_skia::Pixmap;

use super::app::{Job, Msg, Reply, Sel, Studio};
use super::cut::{self, Timed, LEAST};
use super::keys::Action;
use super::lanes::{self, Eye, Lane, Plan};
use super::side::{knob_to, rows, seconds, turn_to};
use super::view::working;
use crate::editor::view::{choice, choice_text, dim, label, named_button, Look};
use crate::editor::view_side::{card, INSIDE};
use crate::services::recorder::project::{Piece, Project, Zoom};
use crate::services::recorder::render::hush::{self, Least, Life};
use crate::settings::tr;
use crate::ui::{Align, Element};
use crate::views::notch::kit::{self, ic};

/// What is done to them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum How {
    Cut,
    Faster(f32),
}

/// The card while it is open.
#[derive(Clone, Debug)]
pub struct Silences {
    /// What there is in each clip, as far as it was listened to.
    pub life: BTreeMap<u32, Arc<Life>>,
    pub job: Option<Job>,
    pub least: Least,
    pub how: How,
}

/// Something on the card was changed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Set {
    Long(f32),
    Air(f32),
    Hand(bool),
    How(How),
    Stop,
    Do,
}

const LONG: (f32, f32) = (300.0, 4000.0);
const AIR: (f32, f32) = (50.0, 1000.0);
const FAST: (f32, f32) = (2.0, 8.0);

impl Default for Silences {
    fn default() -> Self {
        let least = Least { long: 800.0, air: 200.0, hand: true };
        Silences { life: BTreeMap::new(), job: None, least, how: How::Cut }
    }
}

// ---------------------------------------------------------------- arithmetic

/// The silences inside each piece, in the time of its clip. What would be
/// left of a piece at an end of it, too short to be one, goes with them.
fn holes(p: &Project, gaps: &BTreeMap<u32, Vec<(f64, f64)>>) -> Vec<Vec<(u64, u64)>> {
    let of = |x: &Piece| {
        let least = (LEAST * cut::speed(x)).ceil() as u64;
        let mut out: Vec<(u64, u64)> = vec![];
        for (a, b) in gaps.get(&x.clip).into_iter().flatten() {
            let (mut a, mut b) = ((a.ceil() as u64).max(x.from), (b.floor() as u64).min(x.to));
            if a < x.from + least {
                a = x.from;
            }
            if b + least > x.to {
                b = x.to;
            }
            if let Some(l) = out.last() {
                a = a.max(l.1 + least);
            }
            if b >= a + least {
                out.push((a, b));
            }
        }
        out
    };
    p.timeline.iter().map(of).collect()
}

/// Where something of the timeline is after a change: old and new times, in
/// order. Between two it goes in proportion; what was cut out is one moment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Moved(Vec<(f64, f64)>);

impl Moved {
    pub fn at(&self, t: f64) -> f64 {
        let i = self.0.partition_point(|x| x.0 <= t);
        let Some(&(o0, n0)) = i.checked_sub(1).and_then(|i| self.0.get(i)) else { return t };
        match self.0.get(i) {
            Some(&(o1, n1)) => n0 + (n1 - n0) * (t - o0) / (o1 - o0).max(1e-9),
            None => n0 + t - o0,
        }
    }
}

/// `p` without its silences, or with them faster, and where everything is
/// then. None: nothing else would be left.
fn without(p: &Project, holes: &[Vec<(u64, u64)>], how: How) -> Option<(Project, Moved)> {
    let mut q = Project { timeline: vec![], ..p.clone() };
    let mut moved = Moved(vec![(0.0, 0.0)]);
    let (mut old, mut new) = (0.0, 0.0);
    for (x, holes) in p.timeline.iter().zip(holes) {
        let mut put = |from: u64, to: u64, silent: bool| {
            if from >= to {
                return;
            }
            let mut part = Piece { from, to, ..x.clone() };
            old += cut::dur(&part);
            match how {
                How::Cut if silent => {}
                How::Faster(v) if silent => {
                    part.speed = v.max(part.speed);
                    new += cut::dur(&part);
                    q.timeline.push(part);
                }
                _ => {
                    new += cut::dur(&part);
                    q.timeline.push(part);
                }
            }
            moved.0.push((old, new));
        };
        let mut from = x.from;
        for (a, b) in holes {
            put(from, *a, false);
            put(*a, *b, true);
            from = *b;
        }
        put(from, x.to, false);
    }
    if q.timeline.is_empty() {
        return None;
    }
    // They are in the time of the video, and what they were put on is not
    // where it was. A song goes on through the cuts.
    for s in &mut q.sounds {
        s.at = moved.at(s.at as f64).round().max(0.0) as u64;
    }
    if how == How::Cut {
        for (x, holes) in p.timeline.iter().zip(holes) {
            holes.iter().for_each(|h| glide(&mut q.zooms, x.clip, *h));
        }
    }
    Some((q, moved))
}

/// What a zoom takes to come in, and to go.
const EASE: u64 = 850;

/// A zoom that comes in or goes while nothing happens would do it in a jump
/// with that taken out: it does it right after.
fn glide(zooms: &mut [Zoom], clip: u32, (a, b): (u64, u64)) {
    let least = 2 * EASE;
    let of = |z: &Zoom| z.clip == clip;
    let comes = zooms.iter().position(|z| of(z) && z.at > a && z.at < b && z.end() >= b + least);
    let goes = zooms.iter().position(|z| of(z) && z.at < a && z.end() > a && z.end() < b + EASE);
    // Both: from one to the other, half and half.
    let (there, back) = if comes.is_some() && goes.is_some() { (b + EASE / 2, b + EASE / 2) } else { (b, b + EASE) };
    if let Some(i) = goes {
        let next = zooms.iter().enumerate().filter(|(n, z)| of(z) && Some(*n) != comes && z.at >= zooms[i].end()).map(|(_, z)| z.at).min();
        let (at, end) = (zooms[i].at, back.min(next.unwrap_or(u64::MAX)).max(zooms[i].end()));
        zooms[i].place(at, end - at);
    }
    if let Some(i) = comes {
        let end = zooms[i].end();
        zooms[i].place(there, end - there);
    }
}

// ---------------------------------------------------------------- the card

impl Studio {
    /// It is heard whether somebody speaks in it, or seen if something is done.
    pub(super) fn has_silences(&self) -> bool {
        let p = &self.p;
        p.clips.iter().any(|c| hush::heard(c) && !self.missing.contains(&c.id) && p.timeline.iter().any(|x| x.clip == c.id))
    }

    /// Open the card, or close it.
    pub(super) fn show_silences(&mut self) {
        if self.close_silences() {
            return;
        }
        self.play(false);
        self.select(Sel::None);
        (self.panel, self.picker, self.letters) = (true, None, None);
        let job = Job { done: 0.0, since: Instant::now(), stop: Arc::default() };
        let stop = job.stop.clone();
        self.silences = Some(Silences { job: Some(job), ..Default::default() });
        let on = cut::playing(&self.p);
        let clips: Vec<_> = self.p.clips.iter().filter(|c| on.contains(&c.id) && hush::heard(c) && !self.missing.contains(&c.id)).cloned().collect();
        self.work(move |tell| {
            let n = clips.len().max(1) as f32;
            for (i, c) in clips.iter().enumerate() {
                let life = hush::listen(c, c.len, &|v| tell(Reply::Listening((i as f32 + v) / n)), &stop);
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                tell(Reply::Life(c.id, life));
            }
            tell(Reply::Listening(2.0));
        });
    }

    /// True if it was there.
    pub(super) fn close_silences(&mut self) -> bool {
        let Some(s) = self.silences.take() else { return false };
        if let Some(j) = s.job {
            j.stop.store(true, Ordering::Relaxed);
        }
        true
    }

    pub(super) fn listening(&mut self, v: f32) {
        if let Some(s) = &mut self.silences {
            match &mut s.job {
                Some(_) if v > 1.5 => s.job = None,
                Some(j) => j.done = v.clamp(0.0, 1.0),
                None => {}
            }
        }
    }

    pub(super) fn learned(&mut self, clip: u32, life: Result<Life, String>) {
        match life {
            Ok(l) => {
                if let Some(s) = &mut self.silences {
                    s.life.insert(clip, Arc::new(l));
                }
            }
            Err(e) if e.is_empty() => {}
            Err(e) => self.say(e, true),
        }
    }

    fn holes(&self) -> Vec<Vec<(u64, u64)>> {
        let Some(s) = &self.silences else { return vec![] };
        holes(&self.p, &s.life.iter().map(|(id, l)| (*id, l.gaps(s.least))).collect())
    }

    /// Where they are on the timeline.
    pub(super) fn silent(&self) -> Vec<(f64, f64)> {
        let mut start = 0.0;
        let mut out = vec![];
        for (x, holes) in self.p.timeline.iter().zip(self.holes()) {
            let at = |c: u64| start + (c - x.from) as f64 / cut::speed(x);
            out.extend(holes.into_iter().map(|(a, b)| (at(a), at(b))));
            start += cut::dur(x);
        }
        out
    }

    pub(super) fn set_silences(&mut self, set: Set) {
        let Some(s) = &mut self.silences else { return };
        let step = |v: f32, by: f32| f64::from((v / by).round() * by);
        match set {
            Set::Long(v) => s.least.long = step(v, 100.0),
            Set::Air(v) => s.least.air = step(v, 50.0),
            Set::Hand(on) => s.least.hand = on,
            Set::How(How::Faster(v)) => s.how = How::Faster((v * 2.0).round() / 2.0),
            Set::How(How::Cut) => s.how = How::Cut,
            Set::Stop => drop(self.close_silences()),
            Set::Do => self.do_silences(),
        }
    }

    /// Out with them: one step to go back from.
    pub(super) fn do_silences(&mut self) {
        let Some(s) = self.silences.as_ref().filter(|s| s.job.is_none()) else { return };
        let (how, n) = (s.how, self.silent().len());
        if n == 0 {
            return;
        }
        let Some((p, moved)) = without(&self.p, &self.holes(), how) else {
            self.say(tr("No quedaría nada", "Nothing would be left"), true);
            return;
        };
        let less = cut::length(&self.p) - cut::length(&p);
        let at = moved.at(self.at);
        self.close_silences();
        self.put("silences", p);
        self.go_to(at);
        self.say(format!("{n} · −{}", seconds(less)), false);
    }
}

fn to(set: Set) -> Msg {
    Msg::Silences(set)
}

pub fn page(st: &Studio, s: &Silences) -> Element<Msg> {
    let found = st.silent();
    let long: f64 = found.iter().map(|(a, b)| b - a).sum();
    let fast = matches!(s.how, How::Faster(_));
    let cells = vec![(choice_text(tr("Cortar", "Cut")), "", to(Set::How(How::Cut))), (choice_text(tr("Acelerar", "Speed up")), "", to(Set::How(How::Faster(4.0))))];
    let ms = |v: f64| if v < 1000.0 { format!("{v:.0} ms") } else { seconds(v) };
    let mut knobs = vec![
        knob_to(ic::DURATION, tr("Desde", "From"), s.least.long as f32, LONG, ms(s.least.long), "st_hush_long", |v| to(Set::Long(v))),
        knob_to(ic::SILENCE_AIR, tr("Margen", "Margin"), s.least.air as f32, AIR, ms(s.least.air), "st_hush_air", |v| to(Set::Air(v))),
    ];
    if let How::Faster(v) = s.how {
        knobs.push(knob_to(ic::SPEED, tr("Velocidad", "Speed"), v, FAST, lanes::times(v), "st_hush_speed", |v| to(Set::How(How::Faster(v)))));
    }
    let mut all = vec![choice("st_hush_how", INSIDE, 34.0, cells, Some(usize::from(fast))), rows(knobs)];
    if s.life.values().any(|l| !l.hand.is_empty()) {
        all.push(turn_to(ic::POINTER, tr("Conservar si se mueve el puntero", "Keep while the pointer moves"), s.least.hand, "st_hush_hand", |on| to(Set::Hand(on))));
    }
    all.push(match &s.job {
        Some(j) => working(j.done, INSIDE, 36.0, to(Set::Stop), "st_hush_stop"),
        None => {
            let name = if fast { tr("Acelerar", "Speed up") } else { tr("Cortar", "Cut") };
            let icon = if fast { ic::SPEED } else { ic::SILENCES };
            named_button(icon, &format!("{name} {}", found.len()), 36.0, Look::On, (!found.is_empty()).then(|| to(Set::Do)), "st_hush_go", "Enter").halign(Align::Fill)
        }
    });
    let total = (!found.is_empty()).then(|| dim(label(seconds(long), 13.0)).valign(Align::Center));
    card(Action::Silences.name(), total, all)
}

/// They are seen on the pieces they are in, and on their sound.
pub fn marks(st: &Studio, eye: Eye, plan: &Plan, k: f32) -> Vec<Element<Msg>> {
    let Some(s) = &st.silences else { return vec![] };
    let wide = st.lane_w.get();
    let seen: Vec<(f32, f32)> = st.silent().into_iter().map(|(a, b)| (eye.x(a), eye.x(b))).filter(|(a, b)| *b > 0.0 && *a < wide).collect();
    if seen.is_empty() {
        return vec![];
    }
    let (veil, ink) = match s.how {
        How::Cut => (kit::bg().alpha(0.8), kit::alarm()),
        How::Faster(_) => (kit::bg().alpha(0.45), kit::accent()),
    };
    let rows = plan.rows.iter().filter(|r| matches!(r.lane, Lane::Video | Lane::System | Lane::Mic));
    let one = |r: &lanes::Row| {
        let (seen, top) = (seen.clone(), r.lane == Lane::Video);
        let gen = crate::editor::view::hash_of((seen.iter().map(|x| (x.0.to_bits(), x.1.to_bits())).collect::<Vec<_>>(), top, k.to_bits(), [veil, ink].map(|c| (c.r, c.g, c.b, c.a))));
        lanes::lane_canvas(gen, *r, move |w, h| {
            let mut pm = Pixmap::new(w, h)?;
            let line = (3.0 * k).round().max(1.0) as i32;
            for (a, b) in &seen {
                let (a, b) = ((a * k).round() as i32, ((b * k).round() as i32).max((a * k).round() as i32 + 1));
                lanes::fill(&mut pm, [a, 0, b, h as i32], veil);
                if top {
                    lanes::fill(&mut pm, [a, 0, b, line], ink);
                }
            }
            Some(pm)
        })
    };
    rows.map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::recorder::project::{Annot, Line, Sound};
    use crate::studio::cut::shown;
    use crate::studio::cut::tests::project;

    fn found(v: &[(u32, &[(f64, f64)])]) -> BTreeMap<u32, Vec<(f64, f64)>> {
        v.iter().map(|(id, g)| (*id, g.to_vec())).collect()
    }

    fn pieces(p: &Project) -> Vec<(u32, u64, u64, f32)> {
        p.timeline.iter().map(|x| (x.clip, x.from, x.to, x.speed)).collect()
    }

    #[test]
    fn they_are_cut_out_of_the_pieces_they_are_in() {
        // Two clips: 10 s, and 8 s at double speed.
        let p = project();
        let gaps = found(&[(1, &[(0.0, 1_000.0), (4_000.0, 6_000.0), (9_950.0, 9_960.0)]), (2, &[(3_000.0, 7_900.0)])]);
        let (q, moved) = without(&p, &holes(&p, &gaps), How::Cut).unwrap();
        // What was left at the end of the last one was too short to stay.
        assert_eq!(pieces(&q), [(1, 1_000, 4_000, 1.0), (1, 6_000, 10_000, 1.0), (2, 0, 3_000, 2.0)]);
        assert_eq!(cut::length(&q), 8_500.0);
        assert_eq!([0.0, 500.0, 1_000.0, 3_000.0, 5_000.0, 7_000.0, 10_000.0, 14_000.0].map(|t| moved.at(t)), [0.0, 0.0, 0.0, 2_000.0, 3_000.0, 4_000.0, 7_000.0, 8_500.0]);
        // Again there is nothing to take out.
        assert!(holes(&q, &gaps).iter().all(Vec::is_empty));
        // Nothing but silence.
        assert!(without(&p, &holes(&p, &found(&[(1, &[(0.0, 10_000.0)]), (2, &[(0.0, 8_000.0)])])), How::Cut).is_none());
    }

    #[test]
    fn a_picture_that_is_held_is_not_a_silence() {
        let mut p = project();
        p.clips.iter_mut().for_each(|c| c.cursor = true);
        cut::freeze(&mut p, 5_000.0, 2_000).unwrap();
        let listened: Vec<bool> = p.clips.iter().map(hush::heard).collect();
        assert_eq!(listened, [true, true, false]);
        // It goes on through a silence that it was taken from.
        let gaps = found(&[(1, &[(4_000.0, 6_000.0)])]);
        let (q, _) = without(&p, &holes(&p, &gaps), How::Cut).unwrap();
        assert_eq!(pieces(&q)[..3], [(1, 0, 4_000, 1.0), pieces(&p)[1], (1, 6_000, 10_000, 1.0)]);
    }

    #[test]
    fn or_played_faster() {
        let p = project();
        let gaps = found(&[(1, &[(4_000.0, 8_000.0)]), (2, &[(2_000.0, 6_000.0)])]);
        let (q, moved) = without(&p, &holes(&p, &gaps), How::Faster(4.0)).unwrap();
        assert_eq!(pieces(&q), [(1, 0, 4_000, 1.0), (1, 4_000, 8_000, 4.0), (1, 8_000, 10_000, 1.0), (2, 0, 2_000, 2.0), (2, 2_000, 6_000, 4.0), (2, 6_000, 8_000, 2.0)]);
        assert_eq!((moved.at(6_000.0), moved.at(8_000.0)), (4_500.0, 5_000.0));
        // One that was faster already stays so, and doing it twice is as once.
        let (r, _) = without(&q, &holes(&q, &gaps), How::Faster(3.0)).unwrap();
        assert_eq!(pieces(&r), pieces(&q));
    }

    #[test]
    fn everything_stays_on_its_moment() {
        let mut p = project();
        p.zooms = vec![Zoom { clip: 1, at: 6_500, len: 2_000, scale: 2.0, ..Default::default() }];
        p.annots = vec![Annot { clip: 1, at: 7_000, len: 1_000, ..Default::default() }];
        p.captions.lines = vec![Line { clip: 1, at: 3_000, len: 500, ..Default::default() }, Line { clip: 2, at: 1_000, len: 500, ..Default::default() }];
        let sound = |at| Sound { at, from: 0, to: 60_000, volume: 1.0, ..Default::default() };
        // On something said, in a silence, from the start and past the end.
        p.sounds = vec![sound(7_200), sound(5_000), sound(0), sound(15_000)];
        let gaps = found(&[(1, &[(4_000.0, 6_000.0)])]);
        let (q, moved) = without(&p, &holes(&p, &gaps), How::Cut).unwrap();
        let on = |p: &Project| {
            let v = [shown(p, &p.zooms), shown(p, &p.annots), shown(p, &p.captions.lines)];
            v.iter().flatten().map(|s| (s.from, s.to)).collect::<Vec<_>>()
        };
        assert_eq!(on(&q), on(&p).into_iter().map(|(a, b)| (moved.at(a), moved.at(b))).collect::<Vec<_>>());
        assert_eq!(on(&q)[0], (4_500.0, 6_500.0));
        assert_eq!(q.sounds.iter().map(|s| s.at).collect::<Vec<_>>(), [5_200, 4_000, 0, 13_000]);
        assert!(q.sounds.iter().all(|s| s.to == 60_000));
    }

    #[test]
    fn a_zoom_does_not_come_in_with_a_jump() {
        let z = |at, len| Zoom { clip: 1, at, len, ..Default::default() };
        let hole = (4_000, 6_000);
        let after = |v: Vec<Zoom>| {
            let mut v = v;
            glide(&mut v, 1, hole);
            v.iter().map(|z| (z.at, z.end())).collect::<Vec<_>>()
        };
        // It begins while nothing happens: when something does.
        assert_eq!(after(vec![z(5_500, 4_000)]), [(6_000, 9_500)]);
        // It ends there: it goes after it, as far as the next one lets.
        assert_eq!(after(vec![z(1_000, 4_000)]), [(1_000, 6_850)]);
        assert_eq!(after(vec![z(1_000, 4_000), z(6_300, 3_000)]), [(1_000, 6_300), (6_300, 9_300)]);
        // From one to another.
        assert_eq!(after(vec![z(1_000, 3_500), z(5_000, 4_000)]), [(1_000, 6_425), (6_425, 9_000)]);
        // Over all of it, or somewhere else: as it was.
        assert_eq!(after(vec![z(1_000, 7_000), z(9_000, 1_000)]), [(1_000, 8_000), (9_000, 10_000)]);
        // Seen only while nothing happened: not seen any more.
        assert_eq!(after(vec![z(4_200, 1_500)]), [(4_200, 5_700)]);
    }
}
