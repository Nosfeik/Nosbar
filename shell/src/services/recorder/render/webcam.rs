//! Where the webcam is at every moment: in its bubble, that may be smaller or
//! bigger while the view is close; all of the frame; or out of it. It goes
//! from one to another in a moment, but where the video is cut there.

use super::super::project::{CameraLook, Moment, MomentKind, Project};
use super::camera::{ease, mix, Camera, Card};
use super::layout::Laid;
use super::timeline::Span;

/// To go from one to another (ms of the video), as long as a zoom.
const EASE: f64 = 850.0;
/// Two closer than this are one right after the other.
const JOIN: f64 = 100.0;
/// As far as this from a cut, it is on it.
const EDGE: f64 = 50.0;
/// How round it is, in halves of its shortest side.
const CIRCLE: f64 = 1.0;
const ROUNDED: f64 = 0.32;
/// How much its size can change with the zoom.
pub const REACT: (f32, f32) = (0.1, 0.6);

/// The webcam as it is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub rect: Card,
    /// In halves of its shortest side.
    pub round: f64,
    /// Of what is in it.
    pub zoom: f64,
    /// How much there is of its shadow and of its halo.
    pub shadow: f64,
    pub halo: f64,
}

impl Pose {
    fn to(self, b: Pose, k: f64) -> Pose {
        let m = |a: f64, b: f64| a + (b - a) * k;
        Pose { rect: mix(self.rect, b.rect, k), round: m(self.round, b.round), zoom: m(self.zoom, b.zoom), shadow: m(self.shadow, b.shadow), halo: m(self.halo, b.halo) }
    }
}

/// On its way from one place to another; None is its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    pub from: Option<MomentKind>,
    pub to: Option<MomentKind>,
    /// Already with its pace.
    pub k: f64,
}

impl Turn {
    /// It stays.
    pub fn at(how: Option<MomentKind>) -> Turn {
        Turn { from: how, to: how, k: 0.0 }
    }

    /// How much of it is out, 0..1.
    pub fn gone(&self) -> f64 {
        let out = |w| f64::from(u8::from(w == Some(MomentKind::Hidden)));
        out(self.from) + (out(self.to) - out(self.from)) * self.k
    }
}

/// The moments of a clip, in order. `stacked`: it has a piece of the frame,
/// that it can leave and nothing else.
pub fn moments(p: &Project, clip: u32, stacked: bool) -> Vec<Moment> {
    let mut all: Vec<Moment> = p.moments.iter().filter(|m| m.clip == clip && m.len > 0 && !(stacked && m.how == MomentKind::Full)).cloned().collect();
    all.sort_by_key(|m| m.at);
    all
}

/// The moment of a recording that a picture is held from.
pub struct Held {
    /// Its place in the project, and in the spans the one that plays it.
    pub clip: usize,
    pub span: Option<usize>,
    pub at: f64,
    pub speed: f64,
}

/// The one of span `n`, if it is a picture that is held.
pub fn held(p: &Project, spans: &[Span], n: usize) -> Option<Held> {
    let s = p.clips[spans[n].clip].still?;
    let (clip, at) = (super::timeline::clip_index(p, s.clip)?, s.at as f64);
    let there = |n: usize| {
        let s = &spans[n];
        s.clip == clip && s.from <= at && at <= s.from + (s.end - s.start) * s.speed + 1.0
    };
    let span = n.checked_sub(1).filter(|b| there(*b)).or_else(|| (0..spans.len()).find(|i| there(*i)));
    Some(Held { clip, span, at, speed: span.map_or(1.0, |i| spans[i].speed) })
}

/// What it is doing at `at` of the clip that plays in span `n`, whose moments
/// are `all`.
pub fn turn(all: &[Moment], spans: &[Span], n: usize, at: f64) -> Turn {
    if all.is_empty() {
        return Turn::at(None);
    }
    let end = |s: &Span| s.from + (s.end - s.start) * s.speed;
    let s = &spans[n];
    let (edge, join, to) = (EDGE * s.speed, JOIN * s.speed, end(s));
    // One piece goes on where the other one ends: nobody sees that cut.
    let seam = |a: usize, b: usize| spans.get(a).zip(spans.get(b)).is_some_and(|(a, b)| a.clip == b.clip && (end(a) - b.from).abs() < 1.0);
    let (before, after) = (n > 0 && seam(n - 1, n), seam(n, n + 1));
    // The ones on this piece. A side that is on a cut, or past it, is not
    // seen coming or going.
    let mine: Vec<(f64, f64, &Moment)> = all
        .iter()
        .filter_map(|m| {
            let (a, b) = (m.at as f64, (m.at + m.len) as f64);
            if b <= s.from + edge || a >= to - edge {
                return None;
            }
            let cut_in = a <= s.from + edge && !(before && a < s.from - edge);
            let cut_out = b >= to - edge && !(after && b > to + edge);
            Some((if cut_in { f64::MIN } else { a }, if cut_out { f64::MAX } else { b }, m))
        })
        .collect();
    let Some(i) = mine.partition_point(|m| m.0 <= at).checked_sub(1) else { return Turn::at(None) };
    let (a, b, m) = mine[i];
    let how = Some(m.how);
    let long = (EASE * s.speed).min(m.len as f64 * 0.45).max(1e-6);
    if at < a + long {
        let last = i.checked_sub(1).map(|i| &mine[i]).filter(|l| a - l.1 <= join);
        return Turn { from: last.map(|l| l.2.how), to: how, k: ease((at - a) / long) };
    }
    if mine.get(i + 1).is_some_and(|next| next.0 - b <= join) || at <= b - long {
        return Turn::at(how);
    }
    if at >= b { Turn::at(None) } else { Turn { from: how, to: None, k: ease((at - b + long) / long) } }
}

fn fine(v: f32, lo: f32, hi: f32) -> f64 {
    f64::from(if v.is_finite() { v.clamp(lo, hi) } else { lo })
}

/// The bubble without a zoom, on whole pixels: it does not move, and it can
/// be sharp. `of`: the size of the part of the webcam that is used.
pub fn rest(c: &CameraLook, laid: &Laid, of: (f64, f64), (w, h): (f64, f64)) -> Card {
    let short = w.min(h);
    let bw = (fine(c.size, 0.02, 1.0) * short).round().max(8.0);
    let bh = if c.shape != "rounded" { bw } else { (bw * of.1 / of.0).round().clamp(8.0, h) };
    let margin = fine(c.margin, 0.0, 0.4) * short;
    let axis = |at: f32, side: f64, long: f64| {
        let (lo, hi) = (margin + long / 2.0, side - margin - long / 2.0);
        let mid = if lo > hi { side / 2.0 } else { (fine(at, -1.0, 2.0) * side).clamp(lo, hi) };
        (mid - long / 2.0).round()
    };
    laid.bubble(Card { x: axis(c.x, w, bw), y: axis(c.y, h, bh), w: bw, h: bh })
}

/// The part of the way between its two ends that `at` is, for something as
/// long as `long`.
fn part((lo, hi): (f64, f64), at: f64, long: f64) -> f64 {
    let free = hi - lo - long;
    if free > 0.5 { ((at - lo) / free).clamp(0.0, 1.0) } else { 0.5 }
}

/// `r` as many times its size as `by`. What it is close to it stays as close
/// to: in a corner it grows from the corner, in the middle from its middle.
/// It is on no whole pixel, or it would shake.
fn sized(r: Card, by: f64, x: (f64, f64), y: (f64, f64)) -> Card {
    if by == 1.0 {
        return r;
    }
    // Never more than what there is.
    let by = if by > 1.0 { by.min((x.1 - x.0) / r.w).min((y.1 - y.0) / r.h).max(1.0) } else { by };
    let (w, h) = (r.w * by, r.h * by);
    Card { x: r.x + (r.w - w) * part(x, r.x, r.w), y: r.y + (r.h - h) * part(y, r.y, r.h), w, h }
}

/// How many times its size it is while the view is as close as it gets.
fn reaction(c: &CameraLook) -> f64 {
    let by = fine(c.react_by, REACT.0, REACT.1);
    match c.react.as_str() {
        "shrink" => 1.0 - by,
        "grow" => 1.0 + by,
        _ => 1.0,
    }
}

/// It does not move in all of the video.
pub fn still(c: &CameraLook, moments: &[Moment]) -> bool {
    moments.is_empty() && reaction(c) == 1.0
}

/// Where it is. None: it is not seen. `near`: how much of a zoom there is
/// (`Camera::near`). `of`: the size of the part of the webcam that is used.
pub fn pose(c: &CameraLook, laid: &Laid, near: impl FnOnce() -> f64, turn: Turn, of: (f64, f64), (w, h): (f64, f64)) -> Option<Pose> {
    let short = w.min(h);
    if let Some(piece) = laid.camera {
        // It leaves by the side it is on, with its shadow.
        let k = turn.gone();
        let away = if piece.y < laid.card.y { -(piece.y + piece.h) - short * 0.1 } else { h - piece.y + short * 0.1 };
        let rect = if k > 0.0 { Card { y: piece.y + away * k, ..piece } } else { piece };
        return (k < 1.0).then_some(Pose { rect, round: 0.0, zoom: fine(c.zoom, 1.0, 8.0), shadow: 1.0, halo: 0.0 });
    }
    let margin = fine(c.margin, 0.0, 0.4) * short;
    let (x, y) = ((margin, w - margin), laid.reach(margin));
    let base = rest(c, laid, of, (w, h));
    let by = reaction(c);
    let rect = if by == 1.0 { base } else { sized(base, 1.0 + (by - 1.0) * near(), x, y) };
    let own = Pose { rect, round: if c.shape == "rounded" { ROUNDED } else { CIRCLE }, zoom: fine(c.zoom, 1.0, 8.0), shadow: 1.0, halo: 1.0 };
    let of = |how| match how {
        None => own,
        // A bit more than all of it: its edges are not seen.
        Some(MomentKind::Full) => Pose { rect: Card { x: -1.0, y: -1.0, w: w + 2.0, h: h + 2.0 }, round: 0.0, zoom: 1.0, shadow: 1.0, halo: 0.0 },
        Some(MomentKind::Hidden) => {
            let (px, py) = (rect.x + rect.w * part(x, base.x, base.w), rect.y + rect.h * part(y, base.y, base.h));
            Pose { rect: Card { x: px, y: py, w: 0.0, h: 0.0 }, shadow: 0.0, halo: 0.0, ..own }
        }
    };
    let now = if turn.from == turn.to { of(turn.from) } else { of(turn.from).to(of(turn.to), turn.k) };
    // Less than this of it is a dot.
    (now.rect.w.min(now.rect.h) >= 2.0).then_some(now)
}

/// The webcam's bubble, or its piece, at `t` of the video, in 0..1 of the
/// frame, for the handles of the editor. None: nothing plays there, or it is
/// somewhere else. `shape`: how wide its video is for its height.
pub fn seen(p: &Project, t: f64, shape: f64) -> Option<[f32; 4]> {
    let time = super::timeline::Timeline::new(p);
    let span = time.at(t)?;
    let n = time.spans.iter().position(|s| std::ptr::eq(s, span))?;
    let (w, h) = super::size(p);
    let laid = super::layout::lay(p, span.clip, w, h);
    let clip = p.clips[span.clip].id;
    let at = span.clip_time(t);
    let mine = |i: usize| moments(p, p.clips[i].id, laid.camera.is_some());
    let own = mine(span.clip);
    let held = held(p, &time.spans, n);
    let turn = match held.as_ref().filter(|_| own.is_empty()) {
        Some(h) => h.span.map_or(Turn::at(None), |m| turn(&mine(h.clip), &time.spans, m, h.at)),
        None => turn(&own, &time.spans, n, at),
    };
    if turn != Turn::at(None) {
        return None;
    }
    // How close it gets does not depend on where it looks.
    let motion = |z: &super::super::project::Zoom| if z.motion.is_empty() { p.motion.clone() } else { z.motion.clone() };
    let zooms: Vec<_> = p.zooms.iter().map(|z| super::super::project::Zoom { scale: laid.scale(f64::from(z.scale)) as f32, follow: false, motion: motion(z), ..z.clone() }).collect();
    let near = |id: u32, at: f64, speed: f64| Camera::through(laid.card, laid.view(), id, &zooms, None).near(at, speed);
    let near = || match (near(clip, at, span.speed), &held) {
        (0.0, Some(h)) => near(p.clips[h.clip].id, h.at, h.speed),
        (own, _) => own,
    };
    let part = super::plan::crop(p.camera.crop);
    let size = (f64::from(w), f64::from(h));
    let r = pose(&p.camera, &laid, near, turn, (part[2] * shape, part[3]), size)?.rect;
    Some([r.x / size.0, r.y / size.1, r.w / size.0, r.h / size.1].map(|v| v as f32))
}

/// How far the place of the bubble goes for each bit it is moved where it is
/// seen, across and down: when it is smaller it has more room to go.
pub fn pace(p: &Project, clip: Option<u32>, now: [f32; 4], shape: f64) -> [f32; 2] {
    let clip = p.clips.iter().position(|c| Some(c.id) == clip).unwrap_or(0);
    let (w, h) = super::size(p);
    let (laid, size) = (super::layout::lay(p, clip, w, h), (f64::from(w), f64::from(h)));
    let part = super::plan::crop(p.camera.crop);
    let base = rest(&p.camera, &laid, (part[2] * shape, part[3]), size);
    let margin = fine(p.camera.margin, 0.0, 0.4) * size.0.min(size.1);
    let y = laid.reach(margin);
    let by = |free: f64, was: f64, is: f64| if free - was > 0.5 { ((free - was) / (free - is).max(1.0)).max(0.0) as f32 } else { 1.0 };
    [by(size.0 - 2.0 * margin, base.w, f64::from(now[2]) * size.0), by(y.1 - y.0, base.h, f64::from(now[3]) * size.1)]
}

#[cfg(test)]
mod tests {
    use super::super::super::project::{Clip, Piece, Zoom};
    use super::super::layout::lay;
    use super::super::timeline::Timeline;
    use super::*;

    const SIZE: (f64, f64) = (1920.0, 1080.0);
    const OF: (f64, f64) = (1280.0, 720.0);

    fn project() -> Project {
        Project {
            clips: vec![Clip { id: 1, dir: "/a".into(), file: "screen.mkv".into(), width: 1920, height: 1080, fps: 60.0, len: 20_000, camera: true, ..Default::default() }],
            timeline: vec![Piece { clip: 1, to: 20_000, ..Default::default() }],
            ..Default::default()
        }
    }

    fn moment(at: u64, len: u64, how: MomentKind) -> Moment {
        Moment { clip: 1, at, len, how }
    }

    fn on(p: &Project, near: f64, turn: Turn) -> Option<Pose> {
        pose(&p.camera, &lay(p, 0, 1920, 1080), || near, turn, OF, SIZE)
    }

    #[test]
    fn a_picture_that_is_held_has_it_where_it_was() {
        let mut p = project();
        (p.camera.react, p.camera.react_by) = ("shrink".into(), 0.4);
        p.zooms = vec![Zoom { clip: 1, at: 4_000, len: 6_000, scale: 2.0, x: 0.5, y: 0.5, ..Default::default() }];
        let mut held = p.clone();
        assert_eq!(crate::studio::cut::freeze(&mut held, 7_000.0, 2_000), Some(1));
        let (was, away) = (seen(&p, 6_999.0, 1.6).unwrap(), seen(&p, 1_000.0, 1.6).unwrap());
        assert!(was[2] < away[2] * 0.7);
        for t in [6_999.0, 7_001.0, 8_000.0, 8_999.0, 9_001.0] {
            assert_eq!(seen(&held, t, 1.6), Some(was), "{t}");
        }
        // All of the frame, and so it stays: it does not go back and forth.
        p.moments = vec![moment(5_000, 6_000, MomentKind::Full)];
        assert_eq!(crate::studio::cut::freeze(&mut p, 7_000.0, 2_000), Some(1));
        for t in [6_000.0, 6_999.0, 7_001.0, 8_999.0, 9_001.0, 10_000.0] {
            assert_eq!(seen(&p, t, 1.6), None, "{t}");
        }
        assert!(seen(&p, 14_000.0, 1.6).is_some());
        // Unless something is asked for there.
        let id = p.clips[1].id;
        p.moments.push(Moment { clip: id, at: 500, len: 1_000, how: MomentKind::Hidden });
        assert!(seen(&p, 7_100.0, 1.6).is_some());
    }

    #[test]
    fn it_changes_from_where_it_is_and_does_not_shake() {
        let still = Turn::at(None);
        for shape in ["circle", "rounded"] {
            for (x, y) in [(0.9, 0.86), (0.0, 0.0), (0.5, 0.5), (0.1, 1.0), (0.3, 0.7)] {
                let mut p = project();
                (p.camera.x, p.camera.y, p.camera.shape) = (x, y, shape.into());
                let base = on(&p, 1.0, still).unwrap().rect;
                assert_eq!([base.x, base.y, base.w, base.h].map(f64::fract), [0.0; 4]);
                for (how, by) in [("shrink", 0.6), ("grow", 1.4)] {
                    (p.camera.react, p.camera.react_by) = (how.into(), 0.4);
                    assert_eq!(on(&p, 0.0, still).unwrap().rect, base, "without a zoom it is as it was");
                    let end = on(&p, 1.0, still).unwrap().rect;
                    assert!((end.w / base.w - by).abs() < 1e-6 && (end.h / base.h - by).abs() < 1e-6, "{end:?}");
                    let m = 0.03 * 1080.0 - 1.0;
                    assert!(end.x >= m && end.y >= m && end.x + end.w <= 1920.0 - m && end.y + end.h <= 1080.0 - m, "{end:?}");
                    // As far from the edge it is at as it was.
                    if (x, y) == (0.0, 0.0) {
                        assert!((end.x - base.x).abs() < 0.5 && (end.y - base.y).abs() < 0.5);
                    }
                    if (x, y) == (0.5, 0.5) {
                        assert!((end.x + end.w / 2.0 - base.x - base.w / 2.0).abs() < 1.0);
                    }
                    // Every step of the way is as big as the one before it:
                    // no edge goes back, or waits for a whole pixel.
                    let path: Vec<Card> = (0..=2000).map(|i| on(&p, f64::from(i) / 2000.0, still).unwrap().rect).collect();
                    for side in [|c: &Card| c.x, |c: &Card| c.y, |c: &Card| c.x + c.w, |c: &Card| c.y + c.h] {
                        let step = (side(&path[2000]) - side(&path[0])) / 2000.0;
                        assert!(path.windows(2).all(|w| (side(&w[1]) - side(&w[0]) - step).abs() < 1e-6), "{shape} {x} {y} {how}");
                    }
                }
            }
        }
        // As big as it fits and no more.
        let mut p = project();
        (p.camera.size, p.camera.react, p.camera.react_by) = (0.8, "grow".into(), 0.6);
        let r = on(&p, 1.0, still).unwrap().rect;
        assert!(r.h <= 1080.0 * 0.94 + 1.0 && r.y >= 32.0, "{r:?}");
    }

    #[test]
    fn a_moment_comes_and_goes_little_by_little() {
        let p = project();
        let time = Timeline::new(&p);
        let all = [moment(4_000, 5_000, MomentKind::Full)];
        let at = |t: f64| on(&p, 0.0, turn(&all, &time.spans, 0, t)).unwrap();
        let own = on(&p, 0.0, Turn::at(None)).unwrap();
        assert_eq!((at(3_999.0), at(9_000.0)), (own, own));
        let full = at(6_000.0);
        assert!(full.rect.x < 0.0 && full.rect.x + full.rect.w > 1920.0 && full.rect.y < 0.0 && (full.round, full.halo) == (0.0, 0.0));
        assert_eq!((at(4_850.0).rect, at(8_149.0).rect), (full.rect, full.rect));
        let mut last = own.rect;
        for i in 0..=600 {
            let r = at(3_900.0 + f64::from(i) * 10.0).rect;
            assert!((r.w - last.w).abs() < 80.0 && (r.x - last.x).abs() < 80.0, "a jump at {i}");
            last = r;
        }
        // Out: it goes into the corner it is in.
        let all = [moment(4_000, 5_000, MomentKind::Hidden)];
        let at = |t: f64| on(&p, 0.0, turn(&all, &time.spans, 0, t));
        assert_eq!((at(6_000.0), at(9_000.0)), (None, Some(own)));
        let half = at(4_250.0).unwrap();
        assert!(half.rect.w < own.rect.w && half.shadow < 1.0 && half.rect.x > own.rect.x && half.rect.y > own.rect.y);
    }

    #[test]
    fn one_after_another_do_not_go_through_the_bubble() {
        let p = project();
        let time = Timeline::new(&p);
        let all = [moment(2_000, 3_000, MomentKind::Full), moment(5_040, 3_000, MomentKind::Hidden)];
        let at = |t: f64| turn(&all, &time.spans, 0, t);
        assert_eq!((at(4_900.0), at(5_020.0)), (Turn::at(Some(MomentKind::Full)), Turn::at(Some(MomentKind::Full))));
        let t = at(5_400.0);
        assert_eq!((t.from, t.to), (Some(MomentKind::Full), Some(MomentKind::Hidden)));
        assert!(t.k > 0.0 && t.k < 1.0 && t.gone() == t.k);
        assert_eq!(at(9_000.0), Turn::at(None));
    }

    #[test]
    fn on_a_cut_it_is_there_at_once() {
        let mut p = project();
        let all = [moment(0, 3_000, MomentKind::Full), moment(6_000, 6_000, MomentKind::Full)];
        let (full, own) = (Turn::at(Some(MomentKind::Full)), Turn::at(None));
        // The video begins with it.
        let time = Timeline::new(&p);
        assert_eq!(turn(&all, &time.spans, 0, 0.0), full);
        // From 0 to 8 s, and from 10 s on: it is not seen coming or going there.
        let piece = |from, to| Piece { clip: 1, from, to, ..Default::default() };
        p.timeline = vec![piece(0, 8_000), piece(10_000, 20_000)];
        let time = Timeline::new(&p);
        assert_eq!((turn(&all, &time.spans, 0, 7_999.0), turn(&all, &time.spans, 1, 10_000.0)), (full, full));
        assert!(turn(&all, &time.spans, 0, 6_300.0).k > 0.0 && turn(&all, &time.spans, 1, 11_800.0).k > 0.0);
        // A cut where nothing was taken out changes nothing in the middle of
        // the way; one on its side does.
        p.timeline = vec![piece(0, 6_300), piece(6_300, 12_000), piece(12_000, 20_000)];
        let time = Timeline::new(&p);
        let (a, b) = (turn(&all, &time.spans, 0, 6_299.0), turn(&all, &time.spans, 1, 6_301.0));
        assert!(a.to == b.to && (a.k - b.k).abs() < 0.02 && a.k > 0.0, "{a:?} {b:?}");
        assert_eq!((turn(&all, &time.spans, 1, 11_990.0), turn(&all, &time.spans, 2, 12_000.0)), (full, own));
        // As fast in the video whatever the speed.
        p.timeline = vec![Piece { speed: 2.0, ..piece(0, 20_000) }];
        let fast = turn(&all[1..], &Timeline::new(&p).spans, 0, 6_000.0 + 300.0 * 2.0);
        p.timeline = vec![piece(0, 20_000)];
        let usual = turn(&all[1..], &Timeline::new(&p).spans, 0, 6_300.0);
        assert!((fast.k - usual.k).abs() < 1e-9);
    }

    #[test]
    fn stacked_it_can_only_leave() {
        let mut p = project();
        super::super::super::formats::choose(&mut p, "reels");
        assert_eq!(p.frame.layout, "stack");
        p.moments = vec![moment(1_000, 3_000, MomentKind::Full), moment(6_000, 4_000, MomentKind::Hidden)];
        let all = moments(&p, 1, true);
        assert_eq!((all.len(), all[0].how, moments(&p, 1, false).len()), (1, MomentKind::Hidden, 2));
        let (w, h) = super::super::size(&p);
        for above in [false, true] {
            p.frame.above = above;
            let l = lay(&p, 0, w, h);
            let at = |k: f64| pose(&p.camera, &l, || 1.0, Turn { from: None, to: Some(MomentKind::Hidden), k }, OF, (f64::from(w), f64::from(h)));
            assert_eq!(at(0.0).map(|q| q.rect), l.camera);
            let r = at(0.99).unwrap().rect;
            assert!(if above { r.y + r.h < 0.0 } else { r.y > f64::from(h) }, "{r:?}");
            assert_eq!(at(1.0), None);
        }
    }

    #[test]
    fn the_handles_are_where_it_is_drawn() {
        let mut p = project();
        p.zooms = vec![Zoom { clip: 1, at: 2_000, len: 5_000, scale: 2.0, x: 0.5, y: 0.5, follow: true, ..Default::default() }];
        let shape = 16.0 / 9.0;
        let (rest, zoomed) = (seen(&p, 0.0, shape).unwrap(), seen(&p, 4_000.0, shape).unwrap());
        assert_eq!(rest, zoomed);
        (p.camera.react, p.camera.react_by) = ("shrink".into(), 0.5);
        let zoomed = seen(&p, 4_000.0, shape).unwrap();
        assert!((zoomed[2] / rest[2] - 0.5).abs() < 1e-3 && seen(&p, 0.0, shape) == Some(rest));
        // Moved, it goes as far as the pointer.
        (p.camera.x, p.camera.y) = (0.4, 0.4);
        for (react, by) in [("shrink", 0.5), ("grow", 0.4)] {
            (p.camera.react, p.camera.react_by) = (react.into(), by);
            let was = seen(&p, 4_000.0, shape).unwrap();
            let pace = pace(&p, Some(1), was, shape);
            let mut q = p.clone();
            (q.camera.x, q.camera.y) = (0.4 + 0.2 * pace[0], 0.4 + 0.1 * pace[1]);
            let now = seen(&q, 4_000.0, shape).unwrap();
            assert!((now[0] - was[0] - 0.2).abs() < 2e-3 && (now[1] - was[1] - 0.1).abs() < 2e-3, "{react} {was:?} {now:?}");
        }
        p.moments = vec![moment(0, 1_000, MomentKind::Full), moment(3_000, 2_000, MomentKind::Hidden)];
        assert_eq!((seen(&p, 500.0, shape), seen(&p, 4_000.0, shape)), (None, None));
        assert!(seen(&p, 10_000.0, shape).is_some());
    }
}
