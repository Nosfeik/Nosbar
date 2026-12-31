//! Another theme or another accent: every window goes from what it shows to
//! itself in the new colors, all of them in the same frames.
//!
//! What is dear is done before a window moves: they are painted in the
//! new colors one after another, a frame's worth at a time, while what they
//! showed stays on the screen. When the last one is there they all start, at
//! the same moment, or if one of them takes long the others do, and that one goes after them
//! (`first_go`, `Pace::after`). From then on a frame is two pictures mixed: nothing is
//! laid out, painted nor converted again. What changes in a window meanwhile
//! goes in its new picture and shows as much as that one does.
//!
//! When glass comes into the shell or goes it is not a mix: the ink drains (`Tide`). Nor is it
//! with another wallpaper, that comes in as a wave: the glass goes with it (`wave`).
//!
//! Without movement (`Motion`) it is the same with no time in between: they all
//! change in one frame, once they are all painted.

mod letters;
mod tide;
pub(crate) mod wave;

use std::cell::Cell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::morph::Ease;
use super::transition::{motion, scaled_ms, Motion};
use super::shape::Outline;
use super::Rect;
use letters::{Finder, Letters};
pub(crate) use letters::{Reads, Under};
pub(crate) use tide::{tides, Body, Pair, Tide};

/// How long it takes, before the speed of the animations.
const MS: u32 = 220;
/// When another comes in the middle of one: a color that is being chosen,
/// dragged from one to the next, is followed closely.
const HURRY: u32 = 90;

/// One that comes later than this, of the time it takes, does not go after the others.
const LATEST: f32 = 0.6;

/// Past its end by this much nobody asked for its last frame: a window that
/// does not show.
const LATE: Duration = Duration::from_millis(100);

/// From the order on, this long for all of the windows; then the ones that are painted may set off
/// (`first_go`). With Ajustes open it is painted in as long as all the rest, twice, and nothing
/// moved until it was.
const STARTS: Duration = Duration::from_millis(32);
/// And this long more for what is written in them to be found.
const LETTERS: Duration = Duration::from_millis(16);
/// One that has this much painted is there in a moment.
const ENDS: f32 = 0.66;

/// When the first windows of a change that was `asked` for then set off without the rest. `left`: how
/// much there is of each one that is still painted, None if it is not laid out either; `read`: what
/// is written in the others was found. None: not yet, whatever the time is.
///
/// They go together, in the same frames, and nothing that is not made of small pieces is left to do
/// between two of them: the view and the layout of a window are one, and the first pieces of a bar
/// are as long as two frames. A notice that had set off by itself lost them all, while the bar and
/// the dock were painted.
pub(crate) fn first_go(asked: Instant, left: &[Option<f32>], read: bool) -> Option<Instant> {
    match left {
        [Some(there)] if *there < ENDS => Some(asked + if read { STARTS } else { STARTS + LETTERS }),
        _ => None,
    }
}

/// How it goes, the same for every window and for the boxes of the panels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pace {
    pub dur: Duration,
    pub ease: Ease,
}

impl Pace {
    /// `hurry`: another change was on its way.
    pub fn new(hurry: bool) -> Self {
        let ms = |ms| if motion() == Motion::Full { Duration::from_millis(scaled_ms(ms).into()) } else { Duration::ZERO };
        // Slow at both ends: neither the start nor the end of it is a jump. In
        // the middle of one it was already on its way.
        if hurry { Self { dur: ms(HURRY), ease: Ease::OutQuad } } else { Self { dur: ms(MS), ease: Ease::Both } }
    }

    /// A window of it may set off before the others: they come after it (`after`).
    pub fn waits_for_none(&self) -> bool {
        self.ease == Ease::Both && !self.dur.is_zero()
    }

    /// Since when one goes that sets off `now`, when the first ones did at `since`, and how: from
    /// nothing, as fast as they do and with them at the end. Between the two there is never more
    /// than what they had gone when it came. (If that is most of it, it has its own time.)
    pub fn after(self, since: Instant, now: Instant) -> (Instant, Self) {
        let gone = now.saturating_duration_since(since);
        if !self.waits_for_none() || gone.is_zero() || gone > self.dur.mul_f32(LATEST) {
            return (now, self);
        }
        let had = self.ease.at(gone.as_secs_f32() / self.dur.as_secs_f32());
        (since, Self { ease: Ease::Late((had * 65536.0) as u16), ..self })
    }
}

/// From a theme (whether it is of glass, and light) to another: which way the ink
/// goes, true down. None: they are mixed, as from an ink to another.
///
/// Glass that turns light or dark has no ink to drain: it is the same pane, with the same
/// things written in the same places, in another light. With a level that ran over it the
/// control that had been pressed was as before until the level came to it, and was then in
/// the middle of its own way.
pub(crate) fn runs((glass, _): (bool, bool), to: (bool, bool)) -> Option<bool> {
    // Where there is ink the glass goes in from below, and it comes down over it.
    (glass != to.0).then_some(!to.0)
}

type After = std::collections::VecDeque<Box<dyn FnOnce()>>;
thread_local! {
    /// None: nobody comes back for them.
    static AFTER: std::cell::RefCell<Option<After>> = const { std::cell::RefCell::new(None) };
}

/// What a change tells to others (the desktop, the browser) and nobody sees in the shell: the turn
/// that takes the change in has enough with it, and each of these goes in one of the next.
pub fn after(f: impl FnOnce() + 'static) {
    let left = AFTER.with_borrow_mut(|all| match all {
        Some(all) => { all.push_back(Box::new(f)); None }
        None => Some(f),
    });
    if let Some(f) = left {
        f();
    }
}
/// This thread comes back for them (`next_after`), or it does not any more: the ones there are go now.
pub(crate) fn comes_back(does: bool) {
    let left = AFTER.replace(does.then(After::new));
    left.into_iter().flatten().for_each(|f| f());
}
pub(crate) fn has_after() -> bool {
    AFTER.with_borrow(|all| all.as_ref().is_some_and(|a| !a.is_empty()))
}
pub(crate) fn next_after() {
    let f = AFTER.with_borrow_mut(|all| all.as_mut()?.pop_front());
    if let Some(f) = f {
        f();
    }
}

/// A rectangle of a surface: x, y, w, h.
pub(crate) type Area = (usize, usize, usize, usize);

/// How the new picture comes in, when it is not little by little in all of it at once.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Run {
    Ink(Tide),
    Wall(wave::Passing),
}
impl Run {
    /// Where a window at `at` of its output, `area` of it, is not the same at `p` as at `was`.
    pub fn changes(&self, was: f32, p: f32, at: (i32, i32), (x, y, w, h): Area) -> Option<Area> {
        match self {
            Self::Ink(tide) => {
                let row = |v: i32| (v - at.1).clamp(y as i32, (y + h) as i32) as usize;
                let (a, b) = tide.rows(was, p);
                let (a, b) = (row(a), row(b));
                (a < b).then_some((x, a, w, b - a))
            }
            Self::Wall(wave) => wave.changes(was, p, at, (x, y, w, h)),
        }
    }
    /// `area` of the pictures at `p`, in `out`: rows of `stride` pixels that have the window
    /// at `pad`.
    pub fn draw(&self, p: f32, of: &Pair, area: Area, out: &mut [u8], stride: usize, pad: (usize, usize)) {
        match self {
            Self::Ink(tide) => tide.draw(p, of, area, out, stride, pad),
            Self::Wall(wave) => wave.draw(p, of, area, out, stride, pad),
        }
    }
}

/// What a window has ahead when it sets off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Way {
    /// It is as it was.
    Same,
    /// It changes at once: there (None: everywhere).
    At(Option<Area>),
    Goes { moved: bool },
}

/// The change of one window.
pub(crate) struct Recolor {
    /// What it showed, four bytes a pixel in the order of its buffers, and
    /// where on the output.
    old: Arc<Vec<u8>>,
    at: Rect,
    /// None: some window is not painted yet.
    start: Option<Instant>,
    pace: Pace,
    /// Where the two pictures differ.
    area: Area,
    run: Option<Run>,
    /// What is written in it, that turns when it reads (`Letters`).
    letters: Option<Letters>,
    /// Who looks for them while it waits, and for a window that is there.
    finder: Option<(Finder, Rect)>,
    found: Option<(Letters, Rect)>,
    /// What was painted again while they were looked for.
    touched: Vec<Area>,
    /// What was under its content in the theme of `old`.
    under: Under,
    /// How far `run` was in its last frame; none yet: all of it is new.
    was: Cell<Option<f32>>,
    /// The screen does not have all of `old`.
    owes: bool,
    /// The box in it that moved on after `old` was painted: where it was, and where it is now; and
    /// whether what is in it goes with its lower edge (glass: `views::notch::note`), or stays.
    edges: Option<(Outline, Outline, bool)>,
}

/// From which pixel of a line of `old` each one of it comes when a box that went from `was` to `is`
/// (its two ends in it) has moved: what is by an end goes with it, `keeps` px deep. What is between
/// them stays, or goes with the second end (`rides`); past where there is some, the last one of it.
fn from_there(n: usize, was: (f32, f32), is: (f32, f32), keeps: f32, rides: bool) -> Vec<u32> {
    let keeps = keeps.min((was.1 - was.0) / 2.0).max(0.0).round() as i32;
    let whole = |v: (f32, f32)| (v.0.round() as i32, v.1.round() as i32);
    let ((a, z), (da, dz)) = (whole(was), (is.0.round() as i32 - was.0.round() as i32, is.1.round() as i32 - was.1.round() as i32));
    let (first, last) = (a + keeps, z - keeps);
    let one = |v: i32| match v {
        _ if v - da <= first => v - da,
        _ if rides || v - dz >= last => (v - dz).max(first),
        _ => v.clamp(first, last),
    };
    (0..n as i32).map(|v| one(v).clamp(0, (n as i32 - 1).max(0)) as u32).collect()
}

impl Recolor {
    pub fn new(old: Vec<u8>, at: Rect, pace: Pace) -> Self {
        let old = Arc::new(old);
        Self { old, at, start: None, pace, area: (0, 0, 0, 0), run: None, letters: None, finder: None, found: None, touched: Vec::new(), under: Under::Nothing, was: Cell::new(None), owes: false, edges: None }
    }

    /// Something of what it is said to show was not handed over yet, or it was in the middle
    /// of another change, that goes on between two frames: all of it is, whatever is the
    /// same in the new picture. The bar of a second monitor that had not been asked for a
    /// frame kept the wallpaper of before, and what was painted later came out in patches.
    pub fn owing(self, owes: bool) -> Self {
        Self { owes, ..self }
    }

    /// There is a box in it that moves by itself, and was at `was` (of the output) in `old`: `rides`
    /// says where it goes. `hangs`: what is in it hangs from its lower edge.
    pub fn moving(self, was: Option<Outline>, hangs: bool) -> Self {
        Self { edges: was.map(|o| (o, o, hangs)), ..self }
    }

    /// The box in it is at `is` in the new picture, and the old one goes with it: it stood still
    /// under the other, with its outline inside.
    pub fn rides(&mut self, is: Option<Outline>) {
        if let Some((e, is)) = self.edges.as_mut().zip(is) {
            e.1 = is;
        }
    }

    /// From which column and from which row of `old` each one is, if its box is not where it was.
    fn ridden(&self) -> Option<(Vec<u32>, Vec<u32>)> {
        let (was, is, hangs) = self.edges?;
        let near = |a: f32, b: f32| (a - b).abs() < 0.5;
        if near(was.x0, is.x0) && near(was.x1, is.x1) && near(was.y0, is.y0) && near(was.y1, is.y1) {
            return None;
        }
        let (dx, dy) = (-self.at.x as f32, -self.at.y as f32);
        let (was, is) = (was.moved((dx, dy)), is.moved((dx, dy)));
        let keeps = was.r.max(was.joint).max(is.joint);
        // What is in it is in the middle of it.
        Some((from_there(self.at.w as usize, (was.x0, was.x1), (is.x0, is.x1), keeps, false), from_there(self.at.h as usize, (was.y0, was.y1), (is.y0, is.y1), keeps, hangs)))
    }

    /// With what is under its content and is not in `old`.
    pub fn over(self, under: Under) -> Self {
        Self { under, ..self }
    }

    /// It begins to be painted in its new colors, to be at `at`; `of`: a dark theme turns light or
    /// the other way, and what is written in it is looked for meanwhile, to be read all the way.
    pub fn paints(&mut self, at: Rect, of: Option<Reads>) {
        (self.finder, self.found) = (None, None);
        self.touched.clear();
        if let Some(of) = of.filter(|_| self.waits() && self.pace.ease == Ease::Both && !self.pace.dur.is_zero()) {
            let of = Reads { was: self.under.clone(), ..of };
            self.finder = Finder::start(self.old.clone(), self.at, at, of).map(|f| (f, at));
        }
    }

    /// The next rows of it, and whether they are the last.
    pub fn painted(&mut self, rows: &[u8], last: bool) {
        let Some((f, _)) = &mut self.finder else { return };
        f.take(rows.to_vec());
        if last {
            f.all();
        }
    }

    /// What is written in it is still looked for: until when it is waited for.
    pub fn reading(&self) -> Option<Instant> {
        self.finder.as_ref().and_then(|(f, _)| f.until())
    }

    /// Take what was found.
    pub fn read(&mut self) {
        if let Some((all, at)) = self.finder.as_ref().and_then(|(f, at)| Some((f.found().ok()?, *at))) {
            (self.finder, self.found) = (None, all.map(|l| (l, at)));
            std::mem::take(&mut self.touched).into_iter().for_each(|a| self.unread(Some(a)));
        }
    }

    /// Something else is painted there: it is not what was read. None: all of it.
    pub fn unread(&mut self, area: Option<Area>) {
        let Some(area) = area else {
            (self.letters, self.finder, self.found) = (None, None, None);
            return;
        };
        if self.finder.is_some() {
            self.touched.push(area);
        }
        self.letters.iter_mut().chain(self.found.iter_mut().map(|(l, _)| l)).for_each(|l| l.forget(area));
    }

    pub fn pace(&self) -> Pace {
        self.pace
    }

    /// Whether one that comes now hurries: this one shows already, and not if
    /// both were asked for at once.
    pub fn hurries(&self) -> bool {
        !self.waits() || self.pace.ease == Ease::OutQuad
    }

    /// It is not on its way yet: what shows is as it was.
    pub fn waits(&self) -> bool {
        self.start.is_none()
    }

    pub fn owes(&self) -> bool {
        self.owes
    }

    /// Whether a window that is at `geom` waits, and where what shows of it is: in another
    /// theme what is in it may start elsewhere, and it went there before its colors did.
    pub fn shows_at(of: Option<&Self>, geom: Rect) -> (bool, Rect) {
        of.filter(|r| r.waits()).map_or((false, geom), |r| (true, r.at))
    }

    /// It does not come in all at once but so.
    pub fn runs(&mut self, run: Run) {
        self.run = Some(run);
    }

    /// It takes as long as that.
    pub fn paced(&mut self, pace: Pace) {
        self.pace = pace;
    }

    /// What it shows while it waits, and where that is on the output.
    pub fn showing(&self) -> &[u8] {
        &self.old
    }
    pub fn shows(&self) -> Rect {
        self.at
    }
    /// A part of that was painted again: `px`, as big as it.
    pub fn redrawn(&mut self, area: Area, px: &[u8]) {
        let (x, y, w, h) = area;
        let stride = self.at.w as usize * 4;
        let old = Arc::make_mut(&mut self.old);
        for (row, from) in (y..y + h).zip(px.chunks_exact(w * 4)) {
            old[row * stride + x * 4..][..w * 4].copy_from_slice(from);
        }
        if self.touched.last() != Some(&area) {
            self.unread(Some(area));
        }
    }

    /// Every window is painted: they all set off at `now`. This one goes to
    /// `new`, at `at`.
    pub fn set_off(&mut self, new: &[u8], at: Rect, now: Instant) -> Way {
        let moved = self.at != at;
        self.start = Some(now);
        self.follow(at);
        self.finder = None;
        self.letters = self.found.take().filter(|(_, to)| *to == at).map(|(l, _)| l);
        if self.old.len() != new.len() {
            return Way::At(None);
        }
        match changed(&self.old, new, at.w as usize) {
            Some(area) => self.area = area,
            None if moved || self.owes => return Way::At(None),
            None => return Way::Same,
        }
        let moved = moved || self.owes;
        match self.pace.dur.is_zero() {
            true => Way::At((!moved).then_some(self.area)),
            false => Way::Goes { moved },
        }
    }

    #[cfg(test)]
    fn letters_for(&mut self, new: &[u8], at: Rect, of: &Reads) {
        self.found = Some((Letters::find(&self.old, new, at, of), at));
    }

    /// It is not going to happen: what still shows.
    pub fn undone(self) -> (Vec<u8>, Rect) {
        (Arc::unwrap_or_clone(self.old), self.at)
    }

    /// The window is somewhere else, or of another size.
    pub fn follow(&mut self, at: Rect) {
        if self.at == at {
            return;
        }
        self.old = Arc::new(placed(&self.old, self.at, at));
        self.letters = None;
        self.was.set(None);
        self.at = at;
        self.area = (0, 0, at.w as usize, at.h as usize);
    }

    /// The content changed there.
    pub fn include(&mut self, (x, y, w, h): Area) {
        self.unread(Some((x, y, w, h)));
        let (ax, ay, aw, ah) = self.area;
        let (x0, y0) = (ax.min(x), ay.min(y));
        let (x1, y1) = ((ax + aw).max(x + w).min(self.at.w as usize), (ay + ah).max(y + h).min(self.at.h as usize));
        self.area = (x0, y0, x1 - x0, y1 - y0);
    }

    pub fn area(&self) -> Area {
        self.area
    }

    /// What of it is not as in the last frame, that at `now` is this one: all, or
    /// what the ink or the wave went over.
    pub fn changes(&self, now: Instant) -> Vec<Area> {
        let Some((run, p)) = self.run.zip(self.along(now)) else { return vec![self.area] };
        let Some(was) = self.was.replace(Some(p)) else { return vec![self.area] };
        run.changes(was, p, (self.at.x, self.at.y), self.area).into_iter().collect()
    }

    /// It goes on as `runs` said: a frame is only some of it.
    pub fn flows(&self) -> bool {
        self.run.is_some()
    }

    fn along(&self, now: Instant) -> Option<f32> {
        let t = now.saturating_duration_since(self.start?).as_secs_f32() / self.pace.dur.as_secs_f32().max(f32::EPSILON);
        Some(self.pace.ease.at(t))
    }

    /// How much of the new picture shows at `now`, of `WHOLE`. None: all of it.
    pub fn share(&self, now: Instant) -> Option<u16> {
        let start = self.start?;
        let t = now.saturating_duration_since(start).as_secs_f32() / self.pace.dur.as_secs_f32().max(f32::EPSILON);
        (t < 1.0).then(|| (self.pace.ease.at(t) * f32::from(WHOLE)).round() as u16)
    }

    /// When it is over at the latest, whatever the compositor asks for.
    pub fn deadline(&self) -> Option<Instant> {
        Some(self.start? + self.pace.dur + LATE)
    }

    /// The mix of both in its area, in a buffer `stride` pixels wide that has
    /// the window at `pad`.
    pub fn draw(&self, new: &[u8], share: u16, out: &mut [u8], stride: usize, pad: (usize, usize)) {
        self.draw_in(self.area, new, share, None, false, out, stride, pad);
    }

    /// The same in a part of it. At `now` what it `runs` is where it is; `over`: `Pair`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_in(&self, (x, y, w, h): Area, new: &[u8], share: u16, now: Option<Instant>, over: bool, out: &mut [u8], stride: usize, pad: (usize, usize)) {
        let own = self.at.w as usize;
        if self.old.len() != new.len() {
            return;
        }
        if let Some((run, p)) = self.run.zip(now.and_then(|now| self.along(now))) {
            let of = Pair { old: &self.old, new, at: (self.at.x, self.at.y), wide: own, over };
            return run.draw(p, &of, (x, y, w, h), out, stride, pad);
        }
        let wide = stride * 4;
        let first = (y + pad.1) * wide;
        let Some(out) = out.get_mut(first..).filter(|_| h > 0) else { return };
        let end = out.len().min(h * wide);
        let (old, letters, ridden) = (&self.old[..], &self.letters, self.ridden());
        // A big one by several: it was half of what a frame of the change took.
        super::crew::each(super::crew::bands(&mut out[..end], wide, w * h), |(n, band)| {
            let mut there = vec![0u8; if ridden.is_some() { w * 4 } else { 0 }];
            for (row, out) in (y + n..).zip(band.chunks_mut(wide)) {
                let from = (row * own + x) * 4;
                if let Some((across, down)) = &ridden {
                    let Some(line) = down.get(row).and_then(|r| old.get(*r as usize * own * 4..(*r as usize + 1) * own * 4)) else { return };
                    let line = line.as_chunks::<4>().0;
                    there.as_chunks_mut::<4>().0.iter_mut().zip(&across[x..]).for_each(|(to, from)| *to = line[*from as usize]);
                    let to = (x + pad.0) * 4;
                    let (Some(out), Some(b)) = (out.get_mut(to..to + w * 4), new.get(from..from + w * 4)) else { return };
                    mix(out, &there, b, share);
                    continue;
                }
                let to = (x + pad.0) * 4;
                let (Some(out), Some(a), Some(b)) = (out.get_mut(to..to + w * 4), old.get(from..from + w * 4), new.get(from..from + w * 4)) else { return };
                mix(out, a, b, share);
                if let Some(l) = letters {
                    l.row(row, x, share, out);
                }
            }
        });
    }

    /// What shows of it at `now`, with `new` as the window's own picture: where
    /// another change starts from.
    pub fn shown(mut self, new: Option<&[u8]>, at: Rect, now: Instant) -> (Vec<u8>, Rect) {
        let (Some(_), Some(new)) = (self.start, new) else { return self.undone() };
        self.follow(at);
        if self.old.len() != new.len() {
            return (new.to_vec(), at);
        }
        let mut out = new.to_vec();
        if let Some(share) = self.share(now) {
            self.draw_in(self.area, new, share, Some(now), false, &mut out, at.w as usize, (0, 0));
        }
        (out, at)
    }
}

/// `old`, a picture at `was`, cut to `at` and clear where it was not.
fn placed(old: &[u8], was: Rect, at: Rect) -> Vec<u8> {
    let mut out = vec![0; at.w as usize * at.h as usize * 4];
    let (x0, x1) = (was.x.max(at.x), (was.x + was.w as i32).min(at.x + at.w as i32));
    let (y0, y1) = (was.y.max(at.y), (was.y + was.h as i32).min(at.y + at.h as i32));
    let n = (x1 - x0).max(0) as usize * 4;
    for y in y0..y1 {
        let from = ((y - was.y) as usize * was.w as usize + (x0 - was.x).max(0) as usize) * 4;
        let to = ((y - at.y) as usize * at.w as usize + (x0 - at.x).max(0) as usize) * 4;
        if let (Some(a), Some(b)) = (old.get(from..from + n), out.get_mut(to..to + n)) {
            b.copy_from_slice(a);
        }
    }
    out
}

/// Around what is not the same in two pictures `w` pixels wide.
fn changed(a: &[u8], b: &[u8], w: usize) -> Option<Area> {
    let line = w * 4;
    if line == 0 {
        return None;
    }
    let mut rows = a.chunks_exact(line).zip(b.chunks_exact(line)).enumerate().filter(|(_, (a, b))| a != b).peekable();
    let y0 = rows.peek()?.0;
    let (mut x0, mut x1, mut y1) = (w, 0, y0);
    for (y, (a, b)) in rows {
        y1 = y + 1;
        let apart = |x: &usize| a[x * 4..x * 4 + 4] != b[x * 4..x * 4 + 4];
        x0 = (0..x0).find(apart).unwrap_or(x0);
        x1 = (x1..w).rev().find(apart).map_or(x1, |x| x + 1);
    }
    Some((x0, y0, x1 - x0, y1 - y0))
}

/// All of the new picture (`mix`).
pub(crate) const WHOLE: u16 = 256;

/// `a` with `share` of `b` over it: both opaque stay opaque, and premultiplied
/// pixels stay so.
pub(crate) fn mix(out: &mut [u8], a: &[u8], b: &[u8], share: u16) {
    let share = share.min(WHOLE);
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: the processor has it.
        let done = unsafe { mix_avx2(out, a, b, share) };
        return mix_each(&mut out[done..], &a[done..], &b[done..], share);
    }
    mix_each(out, a, b, share);
}

fn mix_each(out: &mut [u8], a: &[u8], b: &[u8], share: u16) {
    for ((o, a), b) in out.iter_mut().zip(a).zip(b) {
        *o = ((u16::from(*a) * (WHOLE - share) + u16::from(*b) * share + 128) >> 8) as u8;
    }
}

/// `mix_each`, 32 bytes at a time: how many it did.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn mix_avx2(out: &mut [u8], a: &[u8], b: &[u8], share: u16) -> usize {
    use std::arch::x86_64::*;
    let n = out.len().min(a.len()).min(b.len()) / 32 * 32;
    let (ka, kb) = (_mm256_set1_epi16((WHOLE - share) as i16), _mm256_set1_epi16(share as i16));
    let (half, zero) = (_mm256_set1_epi16(128), _mm256_setzero_si256());
    let mut i = 0;
    while i < n {
        // SAFETY: the three are at least `n` long.
        unsafe {
            let va = _mm256_loadu_si256(a.as_ptr().add(i).cast());
            let vb = _mm256_loadu_si256(b.as_ptr().add(i).cast());
            let lo = _mm256_add_epi16(_mm256_mullo_epi16(_mm256_unpacklo_epi8(va, zero), ka), _mm256_mullo_epi16(_mm256_unpacklo_epi8(vb, zero), kb));
            let hi = _mm256_add_epi16(_mm256_mullo_epi16(_mm256_unpackhi_epi8(va, zero), ka), _mm256_mullo_epi16(_mm256_unpackhi_epi8(vb, zero), kb));
            let lo = _mm256_srli_epi16::<8>(_mm256_add_epi16(lo, half));
            let hi = _mm256_srli_epi16::<8>(_mm256_add_epi16(hi, half));
            _mm256_storeu_si256(out.as_mut_ptr().add(i).cast(), _mm256_packus_epi16(lo, hi));
        }
        i += 32;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(w: usize, h: usize, at: impl Fn(usize, usize) -> [u8; 4]) -> Vec<u8> {
        (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).flat_map(|(x, y)| at(x, y)).collect()
    }

    fn rect(x: i32, y: i32, w: u32, h: u32) -> Rect {
        Rect { x, y, w, h }
    }

    fn pace(ms: u64) -> Pace {
        Pace { dur: Duration::from_millis(ms), ease: Ease::Both }
    }

    /// A color dragged from one to the next, a step every 30 ms.
    #[test]
    fn it_keeps_up_with_a_color_that_is_being_chosen() {
        let (at, mut now) = (rect(0, 0, 4, 4), Instant::now());
        let mut shows = [0, 0, 0, 255].repeat(16);
        for step in 1..=20u8 {
            let new = [step * 10, 0, 0, 255].repeat(16);
            let mut r = Recolor::new(shows, at, Pace::new(step > 1));
            r.set_off(&new, at, now);
            now += Duration::from_millis(30);
            shows = r.shown(Some(&new), at, now).0;
            assert!(step < 6 || step * 10 - shows[0] <= 15, "{step}: {} behind", step * 10 - shows[0]);
        }
    }

    #[test]
    fn the_mix_is_exact_at_both_ends_and_never_leaves_them() {
        let a: Vec<u8> = (0..=255).cycle().take(4 * 77).collect();
        let b: Vec<u8> = (0..=255).rev().cycle().take(4 * 77).collect();
        let mut out = vec![0; a.len()];
        mix(&mut out, &a, &b, 0);
        assert_eq!(out, a);
        mix(&mut out, &a, &b, WHOLE);
        assert_eq!(out, b);
        for share in 0..=WHOLE {
            mix(&mut out, &a, &b, share);
            let mut one = vec![0; a.len()];
            mix_each(&mut one, &a, &b, share);
            assert_eq!(out, one, "{share}: both ways of doing it are the same");
            assert!(out.iter().zip(&a).zip(&b).all(|((o, a), b)| (a.min(b)..=a.max(b)).contains(&o)));
        }
        let (dark, light) = ([17, 18, 20, 255].repeat(20), [246, 247, 250, 255].repeat(20));
        let mut out = vec![0; dark.len()];
        for share in 0..=WHOLE {
            mix(&mut out, &dark, &light, share);
            assert!(out.chunks_exact(4).all(|p| p[3] == 255), "{share}: opaque all the way");
        }
    }

    #[test]
    fn only_what_differs_is_mixed() {
        let old = picture(40, 30, |_, _| [9, 9, 9, 255]);
        let new = picture(40, 30, |x, y| if (5..12).contains(&x) && (3..20).contains(&y) { [200, 1, 2, 255] } else { [9, 9, 9, 255] });
        let (t0, at) = (Instant::now(), rect(10, 10, 40, 30));
        let mut r = Recolor::new(old.clone(), at, pace(200));
        assert!(r.waits() && r.share(t0).is_none());
        assert!(r.set_off(&new, at, t0) == Way::Goes { moved: false } && !r.waits());
        assert_eq!(r.area(), (5, 3, 7, 17));
        assert_eq!(r.share(t0), Some(0));
        assert_eq!(r.share(t0 + Duration::from_millis(100)), Some(128));
        assert_eq!(r.share(t0 + Duration::from_millis(200)), None);
        r.include((0, 25, 3, 2));
        assert_eq!(r.area(), (0, 3, 12, 24));
        // With nothing else, nothing moves.
        assert_eq!(Recolor::new(old.clone(), at, pace(200)).set_off(&old, at, t0), Way::Same);
        // Without time it is there.
        assert_eq!(Recolor::new(old, at, pace(0)).set_off(&new, at, t0), Way::At(Some((5, 3, 7, 17))));
    }

    #[test]
    fn it_goes_up_all_the_way_and_every_window_is_at_the_same_point() {
        let t0 = Instant::now();
        let (a, b) = (rect(0, 0, 8, 8), rect(100, 40, 20, 4));
        let mut both = [a, b].map(|at| {
            let n = (at.w * at.h) as usize;
            let mut r = Recolor::new([0, 0, 0, 255].repeat(n), at, pace(220));
            assert_eq!(r.set_off(&[255; 4].repeat(n), at, t0), Way::Goes { moved: false });
            r
        });
        let mut last = 0;
        for ms in 0..220 {
            let now = t0 + Duration::from_millis(ms);
            let share = both[0].share(now).unwrap();
            assert_eq!(both[1].share(now), Some(share));
            assert!(share >= last && share - last <= 3, "{ms} ms: {last} -> {share}");
            last = share;
        }
        assert!(both.iter_mut().all(|r| r.share(t0 + Duration::from_millis(220)).is_none()));
    }

    /// A window that is painted after the others set off: it starts from what it showed, goes with
    /// them, never behind by more than what they had gone when it came, and ends when they do.
    #[test]
    fn one_that_comes_after_the_others_ends_with_them() {
        let (t0, at) = (Instant::now(), rect(0, 0, 4, 4));
        let (old, new) = ([0, 0, 0, 255].repeat(16), [255; 4].repeat(16));
        let ms = |v: u64| t0 + Duration::from_millis(v);
        let first = |t: u64| Ease::Both.at(t as f32 / 220.0) * 256.0;
        for late in (4..=132).step_by(4) {
            let (start, how) = pace(220).after(t0, ms(late));
            let mut r = Recolor::new(old.clone(), at, pace(220));
            assert_eq!(r.set_off(&new, at, start), Way::Goes { moved: false });
            r.paced(how);
            let had = first(late);
            let mut last = 0.0;
            for t in late..220 {
                let share = f32::from(r.share(ms(t)).expect("on its way"));
                assert!(share >= last && share - last < 12.0, "{late}: at {t} ms from {last} to {share}");
                assert!((-1.0..=had + 1.0).contains(&(first(t) - share)), "{late}: at {t} ms it is at {share} and the others at {}", first(t));
                last = share;
            }
            assert!(r.share(ms(late)) == Some(0) && r.share(ms(220)).is_none(), "{late}");
        }
        // With most of it gone it takes its own time; and with no time there is nothing to go after.
        assert_eq!(pace(220).after(t0, ms(150)), (ms(150), pace(220)));
        assert_eq!(pace(0).after(t0, ms(40)), (ms(40), pace(0)));
        assert_eq!(pace(220).after(t0, t0), (t0, pace(220)));
    }

    /// The first ones set off once what is left is one window that is laid out, and has most of it to
    /// be painted; if not, all of them do at once when they are there.
    #[test]
    fn the_first_ones_set_off_with_one_left_and_nothing_long_to_do() {
        let t0 = Instant::now();
        let at = |left: &[Option<f32>], read| first_go(t0, left, read).map(|t| t - t0);
        assert_eq!(at(&[Some(0.0)], true), Some(STARTS));
        assert_eq!(at(&[Some(0.4)], false), Some(STARTS + LETTERS));
        for left in [&[][..], &[None], &[Some(0.8)], &[Some(0.0), Some(0.0)], &[Some(0.0), None]] {
            assert_eq!(at(left, true), None, "{left:?}");
        }
        // The first frame of it is on the screen some 5 ms after they do.
        assert!(STARTS + LETTERS < Duration::from_millis(50));
    }

    #[test]
    fn a_change_half_way_starts_from_what_shows() {
        let t0 = Instant::now();
        let at = rect(0, 0, 4, 4);
        let (dark, light) = ([0, 0, 0, 255].repeat(16), [255; 4].repeat(16));
        let mut r = Recolor::new(dark.clone(), at, pace(200));
        r.set_off(&light, at, t0);
        let (old, _) = r.shown(Some(&light), at, t0 + Duration::from_millis(100));
        assert!(old.chunks_exact(4).all(|p| p == [128, 128, 128, 255]), "{:?}", &old[..4]);
        // Before it starts, what shows is the old one.
        let (old, _) = Recolor::new(dark.clone(), at, pace(200)).shown(Some(&light), at, t0);
        assert_eq!(old, dark);
    }

    /// A bar whose monitor asked for no frame in all of a change, and another change that
    /// goes to the same colors: what its screen has is the one of before both.
    #[test]
    fn what_was_never_handed_over_is_not_forgotten() {
        let (t0, at) = (Instant::now(), rect(0, 0, 4, 4));
        let (city, gray) = ([200, 40, 40, 255].repeat(16), [190; 4].repeat(16));
        let mut r = Recolor::new(city, at, pace(200));
        r.set_off(&gray, at, t0);
        // It is over, and nothing of it was handed over.
        let now = t0 + Duration::from_millis(400);
        let (shows, _) = r.shown(Some(&gray), at, now);
        assert_eq!(shows, gray, "it says that it is there");
        let again = |owes: bool| Recolor::new(shows.clone(), at, pace(200)).owing(owes).set_off(&gray, at, now);
        assert_eq!((again(false), again(true)), (Way::Same, Way::At(None)), "all of it is handed over");
        // And one that goes elsewhere is so whole too.
        assert_eq!(Recolor::new(shows, at, pace(200)).owing(true).set_off(&[9; 4].repeat(16), at, now), Way::Goes { moved: true });
    }

    /// Glass has its page some pixels lower: until the change sets off what shows is still
    /// where it was, whatever its window says.
    #[test]
    fn what_waits_stays_where_it_was() {
        let (was, is) = (rect(400, 5, 8, 8), rect(400, 0, 8, 9));
        let mut r = Recolor::new(vec![0; 8 * 8 * 4], was, pace(200));
        assert_eq!(Recolor::shows_at(Some(&r), is), (true, was));
        r.set_off(&[7; 8 * 9 * 4], is, Instant::now());
        assert_eq!((Recolor::shows_at(Some(&r), is), Recolor::shows_at(None, is)), ((false, is), (false, is)));
    }

    #[test]
    fn what_nobody_sees_goes_in_a_later_turn() {
        let done = std::rc::Rc::new(Cell::new(0));
        let one = || { let d = done.clone(); after(move || d.set(d.get() + 1)) };
        one();
        assert_eq!((done.get(), has_after()), (1, false), "nobody comes back: now");
        comes_back(true);
        (0..3).for_each(|_| one());
        assert_eq!((done.get(), has_after()), (1, true));
        next_after();
        assert_eq!(done.get(), 2);
        // And none is lost at the end.
        comes_back(false);
        assert_eq!((done.get(), has_after()), (4, false));
    }

    /// Whether they are mixed or the ink drains.
    #[test]
    fn a_change_takes_as_long_with_glass_as_between_inks() {
        let (t0, at) = (Instant::now(), rect(0, 0, 4, 40));
        let of = |tide: bool| {
            let mut r = Recolor::new([0, 0, 0, 255].repeat(160), at, Pace::new(false));
            if tide {
                r.runs(Run::Ink(Tide { from: 0.0, deep: 40.0, foot: false, drag: 1.0, size: (4.0, 100.0), scale: 1.0, down: false }));
            }
            r.set_off(&[255; 4].repeat(160), at, t0);
            (0..600).find(|ms| r.share(t0 + Duration::from_millis(*ms)).is_none())
        };
        assert_eq!(of(true), of(false));
    }

    /// A notice that falls, or goes, while it changes color: half way there is one outline and not
    /// two. The old picture has a line around its box, and what is in it hangs from the lower one on
    /// glass, and from the upper one in ink: it is seen once.
    #[test]
    fn the_old_picture_goes_with_the_edge_of_its_box() {
        const W: usize = 60;
        const H: usize = 50;
        let (t0, at) = (Instant::now(), rect(100, 7, W as u32, H as u32));
        let place = |(x0, x1, y1): (i32, i32, i32)| Outline { x0: 100.0 + x0 as f32, y0: 7.0, x1: 100.0 + x1 as f32, y1: 7.0 + y1 as f32, r: 5.0, joint: 4.0, edge: super::super::Side::Top, shelf: [0.0; 2] };
        // A box that hangs, its line and a mark 12 px over its lower edge, or 12 px down.
        let draw = |(x0, x1, y1): (i32, i32, i32), fill: u8, line: u8, hangs: bool| picture(W, H, move |x, y| {
            let (x, y) = (x as i32, y as i32);
            let v = match () {
                _ if x < x0 || x >= x1 || y >= y1 => 0,
                _ if x == x0 || x == x1 - 1 || y == y1 - 1 => line,
                _ if y == (if hangs { y1 - 12 } else { 12 }) && (28..32).contains(&x) => 200,
                _ => fill,
            };
            [v, v, v, 255]
        });
        let ways = [((20, 40, 24), (12, 48, 41)), ((12, 48, 41), (17, 43, 28)), ((20, 40, 24), (20, 40, 30)), ((15, 45, 30), (15, 45, 30))];
        for ((was, is), hangs) in ways.into_iter().flat_map(|w| [(w, true), (w, false)]) {
            let (old, new) = (draw(was, 40, 90, hangs), draw(is, 100, 150, hangs));
            let mut r = Recolor::new(old, at, pace(200)).moving(Some(place(was)), hangs);
            r.set_off(&new, at, t0);
            r.include((0, 0, W, H));
            r.rides(Some(place(is)));
            let mut out = vec![0; new.len()];
            r.draw(&new, 128, &mut out, W, (0, 0));
            // The same as a box that had been painted there in the old colors.
            let mut whole = vec![0; new.len()];
            mix(&mut whole, &draw(is, 40, 90, hangs), &new, 128);
            let far = (0..W * H).find(|i| out[i * 4] != whole[i * 4]);
            assert_eq!(far.map(|i| (i % W, i / W, out[i * 4], whole[i * 4])), None, "{was:?} to {is:?}, {hangs}");
        }
    }

    #[test]
    fn a_window_that_moved_keeps_its_old_picture_in_its_place() {
        let mut r = Recolor::new(picture(4, 4, |x, y| [x as u8, y as u8, 0, 255]), rect(10, 10, 4, 4), pace(200));
        r.follow(rect(8, 11, 5, 4));
        let px = |x: usize, y: usize| &r.old[(y * 5 + x) * 4..][..4];
        assert_eq!(px(0, 0), [0; 4]);
        assert_eq!(px(2, 0), [0, 1, 0, 255]);
        assert_eq!(px(4, 2), [2, 3, 0, 255]);
        assert_eq!(px(4, 3), [0; 4]);
        assert_eq!(r.area(), (0, 0, 5, 4));
    }

    /// What a frame of it may cost: everything that is open at once on a
    /// 2560x1600 panel, with room to spare (0.6 ms where it was written).
    #[test]
    fn a_frame_of_everything_open_is_cheap() {
        use crate::ui::bench::{crowd, worked};
        let sizes = [(2560, 70), (1400, 205), (1220, 1000), (1410, 540), (500, 160)];
        let t0 = Instant::now();
        let all: Vec<(Recolor, Vec<u8>, Vec<u8>)> = sizes
            .iter()
            .map(|&(w, h)| {
                let (at, n) = (rect(0, 0, w, h), (w * h) as usize);
                let new = [246, 247, 250, 255].repeat(n);
                let mut r = Recolor::new([17, 18, 20, 255].repeat(n), at, pace(220));
                r.set_off(&new, at, t0);
                (r, new, vec![0; n * 4])
            })
            .collect();
        let mut all = all;
        let mut each: Vec<Duration> = (0..30)
            .map(|i| {
                let t = worked();
                for (r, new, out) in &mut all {
                    let w = r.at.w as usize;
                    r.draw(new, 5 + i * 8, out, w, (0, 0));
                }
                worked() - t
            })
            .collect();
        each.sort();
        eprintln!("a frame of a change of theme: median {:?}, worst {:?}", each[15], each[29]);
        // The median: the machine that runs this may be doing something else.
        #[cfg(target_arch = "x86_64")]
        assert!(!std::arch::is_x86_feature_detected!("avx2") || each[15] < Duration::from_millis(4).mul_f32(crowd()), "{:?}", each[15]);
    }
}
