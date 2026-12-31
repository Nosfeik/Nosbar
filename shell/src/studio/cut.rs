//! The timeline as arithmetic: where each thing of a project falls on it and
//! what cutting, moving and stretching do to the model. No drawing, no files.
//!
//! The pieces play one after the other. Zooms, annotations and captions are
//! in the time of their clip: one shows wherever a piece of that clip plays
//! it, which may be twice, once or never.

use std::path::Path;

use crate::services::recorder::project::{Annot, Clip, Line, Moment, Piece, Project, Sound, Still, Zoom};
use crate::services::recorder::render::keys::Stroke;
use crate::services::recorder::spoken;

/// Nothing is shorter than this on the timeline, ms.
pub const LEAST: f64 = 100.0;
pub const SPEEDS: (f32, f32) = (0.25, 8.0);
/// A new zoom, annotation or caption, ms.
pub const NEW: u64 = 2000;

/// How long a piece plays, ms.
pub fn dur(p: &Piece) -> f64 {
    p.to.saturating_sub(p.from) as f64 / speed(p)
}

pub fn speed(p: &Piece) -> f64 {
    let s = if p.speed.is_finite() && p.speed > 0.0 { p.speed } else { 1.0 };
    f64::from(s.clamp(SPEEDS.0, SPEEDS.1))
}

/// Start and end of each piece on the timeline.
pub fn spans(p: &Project) -> Vec<(f64, f64)> {
    let mut at = 0.0;
    p.timeline
        .iter()
        .map(|piece| {
            let from = at;
            at += dur(piece);
            (from, at)
        })
        .collect()
}

pub fn length(p: &Project) -> f64 {
    p.timeline.iter().map(dur).sum()
}

/// The piece that plays at `t` and the time of its clip then. The last one
/// also has its end.
pub fn at(p: &Project, t: f64) -> Option<(usize, f64)> {
    let t = t.max(0.0);
    let all = spans(p);
    let i = all.iter().position(|s| t < s.1).or_else(|| all.len().checked_sub(1))?;
    Some((i, in_clip(p, i, t)))
}

/// Clip time of timeline time `t` in piece `i` (may fall out of it).
pub fn in_clip(p: &Project, i: usize, t: f64) -> f64 {
    let start: f64 = p.timeline[..i].iter().map(dur).sum();
    let piece = &p.timeline[i];
    piece.from as f64 + (t - start) * speed(piece)
}

/// Timeline time of clip time `c` in piece `i`.
pub fn on_line(p: &Project, i: usize, c: f64) -> f64 {
    let start: f64 = p.timeline[..i].iter().map(dur).sum();
    let piece = &p.timeline[i];
    start + (c - piece.from as f64) / speed(piece)
}

/// Something with a stretch of a clip.
pub trait Timed {
    fn clip(&self) -> u32;
    fn at(&self) -> u64;
    fn len(&self) -> u64;
    fn place(&mut self, at: u64, len: u64);
    fn end(&self) -> u64 {
        self.at() + self.len()
    }
    /// Not a stretch: all of the video.
    fn all(&self) -> bool {
        false
    }
}
macro_rules! timed {
    ($($t:ty $({$($more:tt)*})?),*) => {$(impl Timed for $t {
        fn clip(&self) -> u32 { self.clip }
        fn at(&self) -> u64 { self.at }
        fn len(&self) -> u64 { self.len }
        fn place(&mut self, at: u64, len: u64) { (self.at, self.len) = (at, len) }
        $($($more)*)?
    })*};
}
timed!(Zoom, Moment, Stroke, Annot { fn all(&self) -> bool { self.all } });

impl Timed for Line {
    fn clip(&self) -> u32 {
        self.clip
    }
    fn at(&self) -> u64 {
        self.at
    }
    fn len(&self) -> u64 {
        self.len
    }
    fn place(&mut self, at: u64, len: u64) {
        // Taken by its start or by its end, its words are said when they
        // were; moved, they go with it.
        if at + len == self.end() {
            spoken::from_start(self, at);
        }
        (self.at, self.len) = (at, len);
    }
}

/// A stretch of the timeline where one of those shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    pub item: usize,
    pub piece: usize,
    pub from: f64,
    pub to: f64,
    /// Nothing of it shows before in the clip, or after: that end is where
    /// it can be taken from, even if its own is in what was cut out.
    pub starts: bool,
    pub ends: bool,
}

/// Where each of `items` shows, in the order of the timeline.
pub fn shown<T: Timed>(p: &Project, items: &[T]) -> Vec<Shown> {
    let mut out = Vec::new();
    let mut start = 0.0;
    // What a piece plays of something.
    let part = |piece: &Piece, it: &T| {
        let (a, b) = (it.at().max(piece.from), it.end().min(piece.to));
        (it.clip() == piece.clip && a < b).then_some((a, b))
    };
    for (i, piece) in p.timeline.iter().enumerate() {
        let s = speed(piece);
        for (n, it) in items.iter().enumerate().filter(|(_, it)| !it.all()) {
            let Some((a, b)) = part(piece, it) else { continue };
            let (first, last) = p.timeline.iter().filter_map(|x| part(x, it)).fold((a, b), |f, x| (f.0.min(x.0), f.1.max(x.1)));
            out.push(Shown {
                item: n,
                piece: i,
                from: start + (a - piece.from) as f64 / s,
                to: start + (b - piece.from) as f64 / s,
                starts: a == first,
                ends: b == last,
            });
        }
        start += dur(piece);
    }
    if start > 0.0 {
        let whole = |(n, _)| Shown { item: n, piece: 0, from: 0.0, to: start, starts: true, ends: true };
        out.extend(items.iter().enumerate().filter(|(_, it)| it.all()).map(whole));
    }
    out.sort_by(|a, b| a.from.total_cmp(&b.from));
    out
}

/// The same, and on the pictures that are held with them there.
pub fn shown_held<T: Timed>(p: &Project, items: &[T]) -> Vec<Shown> {
    let mut out = shown(p, items);
    for (i, (piece, (from, to))) in p.timeline.iter().zip(spans(p)).enumerate() {
        let Some(s) = p.clips.iter().find(|c| c.id == piece.clip).and_then(|c| c.still) else { continue };
        let on = |it: &T| !it.all() && it.clip() == s.clip && it.at() <= s.at && s.at < it.end();
        out.extend(items.iter().enumerate().filter(|(_, it)| on(it)).map(|(item, _)| Shown { item, piece: i, from, to, starts: false, ends: false }));
    }
    out.sort_by(|a, b| a.from.total_cmp(&b.from));
    out
}

/// The time of clip `id` that is seen at `t` of the timeline, if it is: also
/// the one that is held.
pub fn when(p: &Project, t: f64, id: u32) -> Option<f64> {
    let (n, c) = at(p, t)?;
    let clip = p.timeline[n].clip;
    if clip == id {
        return Some(c);
    }
    p.clips.iter().find(|x| x.id == clip)?.still.filter(|s| s.clip == id).map(|s| s.at as f64)
}

/// The row each stretch goes in so that none covers another, and how many
/// rows that takes; past `most` they share the last.
pub fn rows(spans: &[(f64, f64)], most: usize) -> (Vec<usize>, usize) {
    let mut ends: Vec<f64> = Vec::new();
    let mut by_start: Vec<usize> = (0..spans.len()).collect();
    by_start.sort_by(|a, b| spans[*a].0.total_cmp(&spans[*b].0));
    let mut out = vec![0; spans.len()];
    for i in by_start {
        let (from, to) = spans[i];
        let row = match ends.iter().position(|e| *e <= from + 0.5) {
            Some(r) => r,
            None if ends.len() < most.max(1) => {
                ends.push(0.0);
                ends.len() - 1
            }
            None => ends.len() - 1,
        };
        ends[row] = ends[row].max(to);
        out[i] = row;
    }
    (out, ends.len())
}

// ---------------------------------------------------------------- pieces

/// Cut the piece at `t` in two. The second one, None if there is no room.
pub fn split(p: &mut Project, t: f64) -> Option<usize> {
    let (i, c) = at(p, t)?;
    let c = c.round() as u64;
    let least = (LEAST * speed(&p.timeline[i])) as u64;
    let piece = &p.timeline[i];
    if c < piece.from + least || c + least > piece.to {
        return None;
    }
    let mut second = piece.clone();
    second.from = c;
    p.timeline[i].to = c;
    p.timeline.insert(i + 1, second);
    Some(i + 1)
}

pub(super) fn clip_len(p: &Project, clip: u32) -> u64 {
    p.clips.iter().find(|c| c.id == clip).map_or(u64::MAX, |c| c.len)
}

/// Move the start (or the end) of piece `i` to clip time `c`.
pub fn trim(p: &mut Project, i: usize, start: bool, c: f64) {
    if is_still(p, i) {
        along_with(p, i, |p| trimmed(p, i, start, c));
    } else {
        trimmed(p, i, start, c);
    }
}

fn trimmed(p: &mut Project, i: usize, start: bool, c: f64) {
    let Some(piece) = p.timeline.get(i) else { return };
    let least = (LEAST * speed(piece)).ceil() as u64;
    let c = c.round().max(0.0) as u64;
    let len = clip_len(p, piece.clip);
    let piece = &mut p.timeline[i];
    if start {
        piece.from = c.min(piece.to.saturating_sub(least));
    } else {
        piece.to = c.clamp((piece.from + least).min(len), len.max(piece.from + 1));
    }
}

/// What goes out starts (or ends) at `t`. The other end stays, unless there
/// would be nothing left between them; from one end to the other there are no
/// marks.
pub fn mark(p: &mut Project, end: bool, t: f64) {
    let long = length(p);
    let (mut a, mut b) = crate::services::recorder::render::range(p, long);
    if end {
        b = t.clamp(LEAST.min(long), long);
        a = if a > b - LEAST { 0.0 } else { a };
    } else {
        a = t.clamp(0.0, (long - LEAST).max(0.0));
        b = if b < a + LEAST { long } else { b };
    }
    p.export.range = (a >= 0.5 || b <= long - 0.5).then(|| [a.round() as u64, b.round() as u64]);
}

pub fn set_speed(p: &mut Project, i: usize, v: f32) {
    if let Some(piece) = p.timeline.get_mut(i) {
        // Steps the hand can hit, and 1 is exactly 1.
        let v = v.clamp(SPEEDS.0, SPEEDS.1);
        let step = if v < 2.0 { 0.05 } else { 0.25 };
        piece.speed = ((v / step).round() * step * 100.0).round() / 100.0;
    }
}

/// Take piece `i` to before the one that is `to` now (the length: the end).
/// Where it ends up.
pub fn reorder(p: &mut Project, i: usize, to: usize) -> usize {
    if i >= p.timeline.len() {
        return i;
    }
    let piece = p.timeline.remove(i);
    let to = if to > i { to - 1 } else { to }.min(p.timeline.len());
    p.timeline.insert(to, piece);
    to
}

/// Where a piece let go of at `t` goes: before the one whose middle is after.
pub fn slot(p: &Project, t: f64) -> usize {
    spans(p).iter().position(|(a, b)| t < (a + b) / 2.0).unwrap_or(p.timeline.len())
}

pub fn remove_piece(p: &mut Project, i: usize) {
    if is_still(p, i) {
        along_with(p, i, |p| drop(p.timeline.remove(i)));
    } else if i < p.timeline.len() {
        p.timeline.remove(i);
    }
}

/// `how` changes how long piece `i` is: the sounds that were added after it
/// go with the video. Only for a held picture, that came in the same way.
fn along_with(p: &mut Project, i: usize, how: impl FnOnce(&mut Project)) {
    let (end, was) = (spans(p)[i].1, length(p));
    how(p);
    let by = length(p) - was;
    p.sounds.iter_mut().filter(|s| s.at as f64 + 0.5 >= end).for_each(|s| s.at = (s.at as f64 + by).round().max(0.0) as u64);
}

/// How long a picture is held to start with, ms.
pub const FREEZE: u64 = 2000;
/// What a held one can be stretched to, each way.
const HELD: u64 = 600_000;

pub fn is_still(p: &Project, i: usize) -> bool {
    let clip = p.timeline.get(i).map(|x| x.clip);
    p.clips.iter().any(|c| Some(c.id) == clip && c.still.is_some())
}

/// Hold the picture that is seen at `t` for `long` ms: a piece of its own,
/// silent, that is as any other. What goes with the video from there on goes
/// later. Its place; None where one is held already.
pub fn freeze(p: &mut Project, t: f64, long: u64) -> Option<usize> {
    let (mut i, c) = at(p, t)?;
    let piece = p.timeline[i].clone();
    let clip = p.clips.iter().find(|x| x.id == piece.clip).filter(|x| x.still.is_none())?.clone();
    let (mut at, least) = (c.round() as u64, (LEAST * speed(&piece)) as u64);
    if at < piece.from + least {
        at = piece.from;
    } else if split(p, t).is_some() {
        i += 1;
    } else {
        // Past the last frame there is nothing to see.
        at = piece.to.saturating_sub((1000.0 / clip.fps.max(1.0)).ceil() as u64).max(piece.from);
        i += 1;
    }
    // The ones that were taken out of the video.
    let gone: Vec<u32> = p.clips.iter().filter(|c| c.still.is_some() && p.timeline.iter().all(|x| x.clip != c.id)).map(|c| c.id).collect();
    gone.into_iter().for_each(|id| forget(p, id));
    let id = p.clips.iter().map(|c| c.id + 1).max().unwrap_or(1);
    let still = Some(Still { clip: clip.id, at, len: clip.len });
    p.clips.push(Clip { id, len: 2 * HELD, system: None, mic: None, still, ..clip });
    let from = spans(p).get(i).map_or_else(|| length(p), |s| s.0);
    p.sounds.iter_mut().filter(|s| s.at as f64 + 0.5 >= from.max(1.0)).for_each(|s| s.at += long);
    p.timeline.insert(i, Piece { clip: id, from: HELD, to: HELD + long, ..Piece::default() });
    Some(i)
}

/// Piece `i`, which is held, for `long` ms.
pub fn hold(p: &mut Project, i: usize, long: f64) {
    if let Some(x) = p.timeline.get(i) {
        let c = x.from as f64 + long * speed(x);
        trim(p, i, false, c);
    }
}

/// Put `clip` after piece `after` (None: at the end), whole. Its piece.
pub fn add_clip(p: &mut Project, mut clip: Clip, after: Option<usize>) -> usize {
    // The same recording again is the same clip.
    let known = p.clips.iter().find(|c| c.dir == clip.dir && c.file == clip.file && c.still.is_none()).map(|c| c.id);
    let id = known.unwrap_or_else(|| p.clips.iter().map(|c| c.id + 1).max().unwrap_or(1));
    let to = clip.len;
    if known.is_none() {
        clip.id = id;
        p.clips.push(clip);
    }
    let i = after.map_or(p.timeline.len(), |i| (i + 1).min(p.timeline.len()));
    p.timeline.insert(i, Piece { clip: id, from: 0, to, ..Piece::default() });
    i
}

/// The clip `id` is `file` now, which is as `new` says. What does not fit in
/// a shorter one is cut. False: it was that already.
pub fn refit(p: &mut Project, id: u32, file: &Path, new: &Clip) -> bool {
    let Some(c) = p.clips.iter_mut().find(|c| c.id == id) else { return false };
    let was = c.clone();
    let still = was.still;
    let dir = file.parent().unwrap_or(Path::new(""));
    if file.file_name().is_some_and(|n| *n == *was.file) {
        // The recording is somewhere else, with all that goes with it.
        c.dir = dir.to_string_lossy().into_owned();
        c.camera = dir.join("camera.mkv").is_file();
        c.cursor = dir.join("cursor.jsonl").is_file();
    } else {
        c.file = file.to_string_lossy().into_owned();
        (c.system, c.mic) = if still.is_some() { (None, None) } else { (new.system, new.mic) };
    }
    (c.width, c.height, c.fps) = (new.width, new.height, new.fps);
    match &mut c.still {
        // It goes on for as long as it did.
        Some(s) => (s.at, s.len) = (s.at.min(new.len.saturating_sub(LEAST as u64)), new.len),
        None => c.len = new.len,
    }
    let len = c.len;
    if *c == was {
        return false;
    }
    for x in p.timeline.iter_mut().filter(|x| x.clip == id) {
        x.to = x.to.min(len);
        x.from = x.from.min(x.to.saturating_sub(LEAST as u64));
    }
    fn within<T: Timed>(items: &mut Vec<T>, id: u32, len: u64) {
        items.retain(|i| i.clip() != id || i.at() + (LEAST as u64) < len);
        for i in items.iter_mut().filter(|i| i.clip() == id && i.end() > len) {
            let at = i.at();
            i.place(at, len - at);
        }
    }
    within(&mut p.zooms, id, len);
    within(&mut p.moments, id, len);
    within(&mut p.annots, id, len);
    within(&mut p.captions.lines, id, len);
    // What was held of it is of the same video.
    let its = |c: &Clip| c.still.is_some_and(|s| s.clip == id) && (&c.dir, &c.file) == (&was.dir, &was.file);
    let held: Vec<u32> = p.clips.iter().filter(|c| its(c)).map(|c| c.id).collect();
    for id in held {
        refit(p, id, file, new);
    }
    true
}

/// Do without the clip `id`; not if it is all there is.
pub fn without(p: &mut Project, id: u32) -> bool {
    if p.timeline.iter().all(|x| x.clip == id) {
        return false;
    }
    p.timeline.retain(|x| x.clip != id);
    forget(p, id);
    true
}

/// Nothing is left of the clip `id`, that does not play.
fn forget(p: &mut Project, id: u32) {
    p.zooms.retain(|z| z.clip != id);
    p.moments.retain(|m| m.clip != id);
    p.annots.retain(|a| a.clip != id);
    p.captions.lines.retain(|l| l.clip != id);
    p.clips.retain(|c| c.id != id);
}

// ---------------------------------------------------------------- zooms, annotations, captions

/// Room for something at clip time `c` between its neighbours of the same
/// clip: from where to where. `skip`: itself.
pub(super) fn room<T: Timed>(items: &[T], clip: u32, c: u64, skip: Option<usize>, len: u64) -> (u64, u64) {
    let others = items.iter().enumerate().filter(|(n, it)| Some(*n) != skip && it.clip() == clip).map(|(_, it)| it);
    let (mut lo, mut hi) = (0, len);
    for it in others {
        if it.end() <= c || (it.at() < c && it.end() > c) {
            lo = lo.max(it.end());
        } else {
            hi = hi.min(it.at());
        }
    }
    (lo, hi.max(lo))
}

/// The stretch of a clip under `a`..`b` of the timeline, inside the piece
/// `a` is on.
pub fn stretch(p: &Project, a: f64, b: f64) -> Option<(u32, u64, u64)> {
    let (i, from) = at(p, a)?;
    let piece = &p.timeline[i];
    let to = in_clip(p, i, b);
    let (lo, hi) = (from.min(to).max(piece.from as f64), from.max(to).min(piece.to as f64));
    Some((piece.clip, lo.round() as u64, hi.round() as u64))
}

/// A zoom from `a` to `b` of the timeline; None where there is no room.
pub fn add_zoom(p: &mut Project, a: f64, b: f64, scale: f32) -> Option<usize> {
    let (clip, at, end) = stretch(p, a.min(b), a.max(b))?;
    let (lo, hi) = room(&p.zooms, clip, at, None, clip_len(p, clip));
    let (at, end) = (at.clamp(lo, hi), end.clamp(lo, hi));
    if ((end - at) as f64) < LEAST {
        return None;
    }
    let follow = p.clips.iter().any(|c| c.id == clip && c.cursor);
    p.zooms.push(Zoom { clip, at, len: end - at, scale, x: 0.5, y: 0.5, follow, ..Zoom::default() });
    Some(p.zooms.len() - 1)
}

/// A new zoom of `new` with `t` in its middle, or as near as there is room
/// for: only the next one, or the end, makes it shorter.
pub fn zoom_at(p: &mut Project, t: f64, new: f64, scale: f32) -> Option<usize> {
    if zoom_under(p, t).is_some() {
        return None;
    }
    let (i, c) = at(p, t)?;
    let piece = &p.timeline[i];
    let before = room(&p.zooms, piece.clip, c as u64, None, clip_len(p, piece.clip)).0;
    let from = (t - new / 2.0).max(on_line(p, i, before.max(piece.from) as f64));
    add_zoom(p, from, from + new, scale)
}

/// The zoom there is at `t`.
pub fn zoom_under(p: &Project, t: f64) -> Option<usize> {
    let (i, c) = at(p, t)?;
    p.zooms.iter().position(|z| z.clip == p.timeline[i].clip && z.at as f64 <= c && c < z.end() as f64)
}

/// Where a new zoom of `new` at `t` would show; None over another one, past
/// the end or without room.
pub fn zoom_free(p: &Project, t: f64, new: f64) -> Option<(f64, f64)> {
    if !(0.0..length(p)).contains(&t) {
        return None;
    }
    let mut q = p.clone();
    let n = zoom_at(&mut q, t, new, 2.0)?;
    let all = shown(&q, &q.zooms);
    let its = || all.iter().filter(|s| s.item == n);
    its().find(|s| s.from <= t && t < s.to).or_else(|| its().next()).map(|s| (s.from, s.to))
}

/// The caption there is at `t`.
pub fn line_under(p: &Project, t: f64) -> Option<usize> {
    let (i, c) = at(p, t)?;
    p.captions.lines.iter().position(|l| l.clip == p.timeline[i].clip && l.at as f64 <= c && c < l.end() as f64)
}

/// A caption that says `text` from `a` to `b` of the timeline; None where
/// there is no room.
pub fn add_line(p: &mut Project, a: f64, b: f64, text: &str) -> Option<usize> {
    let (clip, at, end) = stretch(p, a.min(b), a.max(b))?;
    let (lo, hi) = room(&p.captions.lines, clip, at, None, clip_len(p, clip));
    let (at, end) = (at.clamp(lo, hi), end.clamp(lo, hi));
    if ((end - at) as f64) < LEAST {
        return None;
    }
    p.captions.lines.push(Line { clip, at, len: end - at, text: text.into(), own: true, ..Line::default() });
    Some(p.captions.lines.len() - 1)
}

/// Where a new caption of `new` from `t` on would show; None over another
/// one, past the end or without room.
pub fn line_free(p: &Project, t: f64, new: f64) -> Option<(f64, f64)> {
    if !(0.0..length(p)).contains(&t) || line_under(p, t).is_some() {
        return None;
    }
    let mut q = p.clone();
    let n = add_line(&mut q, t, t + new, "")?;
    let all = shown(&q, &q.captions.lines);
    all.iter().find(|s| s.item == n && s.from <= t + 0.5 && t < s.to).map(|s| (s.from, s.to))
}

/// What is being done to a stretch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Start,
    End,
    Whole,
}

/// Move `part` of item `n` so that it is at clip time `c` (the start of it,
/// for `Whole`). `alone`: it does not go over the others.
pub fn shift<T: Timed>(items: &mut [T], n: usize, part: Part, c: f64, clip_len: u64, alone: bool) {
    let Some(it) = items.get(n) else { return };
    let (clip, at, end, len) = (it.clip(), it.at(), it.end(), it.len());
    let (lo, hi) = if alone { room(items, clip, at, Some(n), clip_len) } else { (0, clip_len) };
    let least = LEAST as u64;
    let c = c.round().max(0.0) as u64;
    let it = &mut items[n];
    match part {
        Part::Start => {
            let at = c.max(lo).min(end.saturating_sub(least));
            it.place(at, end - at);
        }
        Part::End => {
            let end = c.min(hi).max(at + least);
            it.place(at, end - at);
        }
        Part::Whole => it.place(c.clamp(lo, hi.saturating_sub(len).max(lo)), len),
    }
}

/// The piece something held by its end is over at `t`. On the line between
/// two, an end is of the one before and a start of the one after.
fn over(all: &[(f64, f64)], t: f64, end: bool) -> usize {
    all.iter().rposition(|s| if end { t > s.0 + 1e-6 } else { t >= s.0 - 1e-6 }).unwrap_or(0)
}

/// The clip time that is at `t` of the timeline for something of piece `i`
/// that is taken there. What was cut out on the way is skipped; where the
/// clip does not go on (another one, or a part of before) it stops.
pub fn along(p: &Project, i: usize, t: f64, end: bool) -> f64 {
    let all = spans(p);
    let clip = p.timeline[i].clip;
    let to = over(&all, t, end);
    let within = |n: usize| in_clip(p, n, t.clamp(all[n].0, all[n].1));
    let mut c = within(i);
    let way: Vec<usize> = if to > i { (i + 1..=to).collect() } else { (to..i).rev().collect() };
    for n in way {
        let x = &p.timeline[n];
        let on = if to > i { x.from as f64 + 0.5 > c } else { (x.to as f64) < c + 0.5 };
        if x.clip == clip && on {
            c = within(n);
        }
    }
    c
}

/// Clip time at `t` for something of piece `i` that is moved whole.
pub fn under(p: &Project, i: usize, t: f64) -> f64 {
    let all = spans(p);
    let n = over(&all, t, false);
    let same = p.timeline[n].clip == p.timeline[i].clip;
    if same { in_clip(p, n, t.clamp(all[n].0, all[n].1)) } else { along(p, i, t, false) }
}

/// How long an annotation lasts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lasts {
    Some,
    Clip,
    Video,
}

/// Clips there are on the timeline.
pub fn playing(p: &Project) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    for x in &p.timeline {
        if !out.contains(&x.clip) {
            out.push(x.clip);
        }
    }
    out
}

pub fn lasts(p: &Project, n: usize) -> Lasts {
    let a = &p.annots[n];
    match () {
        () if a.all => Lasts::Video,
        () if a.at == 0 && a.end() >= clip_len(p, a.clip) => Lasts::Clip,
        () => Lasts::Some,
    }
}

/// Make annotation `n` last that; `t` is the playhead, for a moment of it.
pub fn set_lasts(p: &mut Project, n: usize, how: Lasts, t: f64) {
    let Some((i, c)) = at(p, t) else { return };
    let piece = p.timeline[i].clone();
    let a = &p.annots[n];
    // Its own clip, unless that one is not seen now.
    let clip = if how == Lasts::Some || a.all { piece.clip } else { a.clip };
    let len = clip_len(p, clip);
    let a = &mut p.annots[n];
    (a.clip, a.all) = (clip, how == Lasts::Video);
    match how {
        Lasts::Some => {
            let from = (c as u64).saturating_sub(NEW / 2).max(piece.from).min(len.saturating_sub(NEW));
            a.place(from, NEW.min(len - from));
        }
        _ => a.place(0, len),
    }
}

/// An annotation of all the video is taken by one end to `t`: a stretch of
/// each clip that is still under it. What was not taken off stays covered.
pub fn unroll(p: &mut Project, n: usize, end: bool, t: f64) {
    let all = spans(p);
    if all.is_empty() {
        return;
    }
    let i = over(&all, t, end);
    let clip = p.timeline[i].clip;
    let c = in_clip(p, i, t.clamp(all[i].0, all[i].1)).round() as u64;
    let (mut left, mut off) = (p.timeline[..i].to_vec(), p.timeline[i + 1..].to_vec());
    if !end {
        std::mem::swap(&mut left, &mut off);
    }
    // What a clip has that does not play is covered too, unless some of it
    // plays on the side that is let go of.
    let whole = |id: u32| !off.iter().any(|x| x.clip == id);
    let (piece, len) = (&p.timeline[i], clip_len(p, clip));
    let (first, last) = if whole(clip) { (0, len) } else { (piece.from, piece.to) };
    let least = LEAST as u64;
    let mut parts = vec![(clip, if end { (first, c.max(first + least)) } else { (c.min(last.saturating_sub(least)), last) })];
    for x in &left {
        let part = if x.clip != clip && whole(x.clip) { (0, clip_len(p, x.clip)) } else { (x.from, x.to) };
        if !parts.iter().any(|(id, (a, b))| *id == x.clip && part.0 >= *a && part.1 <= *b) {
            parts.push((x.clip, part));
        }
    }
    let a = Annot { all: false, ..p.annots[n].clone() };
    let mut made: Vec<Annot> = parts.into_iter().map(|(clip, (from, to))| Annot { clip, at: from, len: to - from, ..a.clone() }).collect();
    p.annots[n] = made.remove(0);
    p.annots.extend(made);
}

/// Less than this of a suggestion is not worth keeping, ms.
const SCRAP: u64 = 1500;

/// `found` instead of the suggestions there were for `clip`: only where the
/// user has no zoom of their own, or what those leave of each.
pub fn suggest(p: &mut Project, clip: u32, found: Vec<Zoom>) -> usize {
    p.zooms.retain(|z| !(z.auto && z.clip == clip));
    let mut n = 0;
    for mut z in found {
        z.auto = true;
        z.clip = clip;
        let whole = z.len;
        // The longest stretch of it that is free.
        let mut left = vec![(z.at, z.end())];
        for o in p.zooms.iter().filter(|o| o.clip == clip) {
            left = left.into_iter().flat_map(|(a, b)| [(a, b.min(o.at)), (a.max(o.end()), b)]).filter(|(a, b)| a < b).collect();
        }
        let Some((a, b)) = left.into_iter().max_by_key(|(a, b)| b - a) else { continue };
        if b - a >= SCRAP.min(whole) {
            z.place(a, b - a);
            p.zooms.push(z);
            n += 1;
        }
    }
    n
}

// ---------------------------------------------------------------- sounds

/// Move or trim a sound to timeline time `t`. `len`: how long its file is.
pub fn shift_sound(s: &mut Sound, part: Part, t: f64, len: u64) {
    let t = t.round().max(0.0) as u64;
    let least = LEAST as u64;
    let long = s.to.saturating_sub(s.from);
    match part {
        Part::Whole => s.at = t,
        Part::Start => {
            // The end stays where it is; no earlier than the file starts.
            let end = s.at + long;
            let first = s.at.saturating_sub(s.from);
            let at = t.clamp(first, end.saturating_sub(least).max(first));
            s.from = s.from + at - s.at.min(at) - (s.at - s.at.min(at));
            s.at = at;
        }
        Part::End => {
            let to = s.from + t.saturating_sub(s.at).max(least);
            s.to = to.min(len.max(s.from + least));
        }
    }
}

/// The nearest of `marks` within `reach` of `t`.
pub fn snap(t: f64, marks: &[f64], reach: f64) -> Option<f64> {
    marks.iter().copied().filter(|m| (m - t).abs() <= reach).min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs()))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn clip(id: u32, len: u64) -> Clip {
        Clip { id, dir: format!("/c{id}"), file: "screen.mkv".into(), width: 1920, height: 1080, fps: 60.0, len, cursor: true, ..Clip::default() }
    }

    /// Two clips: 10 s of the first, then 4 s of the second at double speed.
    pub fn project() -> Project {
        Project {
            clips: vec![clip(1, 10_000), clip(2, 8_000)],
            timeline: vec![Piece { clip: 1, from: 0, to: 10_000, ..Default::default() }, Piece { clip: 2, from: 0, to: 8_000, speed: 2.0, ..Default::default() }],
            ..Default::default()
        }
    }

    #[test]
    fn times_go_both_ways() {
        let p = project();
        assert_eq!(length(&p), 14_000.0);
        assert_eq!(spans(&p), [(0.0, 10_000.0), (10_000.0, 14_000.0)]);
        assert_eq!(at(&p, 2_500.0), Some((0, 2_500.0)));
        assert_eq!(at(&p, 11_000.0), Some((1, 2_000.0)));
        // The end is the end of the last one; before the start, the start.
        assert_eq!(at(&p, 99_000.0).map(|x| x.0), Some(1));
        assert_eq!(at(&p, -5.0), Some((0, 0.0)));
        assert_eq!(on_line(&p, 1, 2_000.0), 11_000.0);
        assert_eq!(at(&Project::default(), 0.0), None);
        // A broken speed plays as recorded.
        assert_eq!(dur(&Piece { to: 100, speed: 0.0, ..Default::default() }), 100.0);
    }

    #[test]
    fn a_split_leaves_the_picture_as_it_was() {
        let mut p = project();
        assert_eq!(split(&mut p, 12_000.0), Some(2));
        assert_eq!((p.timeline[1].to, p.timeline[2].from, p.timeline[2].speed), (4_000, 4_000, 2.0));
        assert_eq!(length(&p), 14_000.0);
        // Not next to an edge.
        assert_eq!(split(&mut p, 10_010.0), None);
        assert_eq!(p.timeline.len(), 3);
    }

    #[test]
    fn a_held_picture_is_a_piece_like_any_other() {
        let mut p = project();
        let sound = |at| Sound { at, to: 500, volume: 1.0, ..Default::default() };
        p.sounds = vec![sound(0), sound(3_999), sound(4_000), sound(12_000)];
        assert_eq!(freeze(&mut p, 4_000.0, 2_000), Some(1));
        assert_eq!(p.timeline.iter().map(|x| x.clip).collect::<Vec<_>>(), [1, 3, 1, 2]);
        assert_eq!((spans(&p)[1], length(&p)), ((4_000.0, 6_000.0), 16_000.0));
        assert_eq!((p.clips[2].still, p.clips[2].mic, p.clips[2].dir.as_str()), (Some(Still { clip: 1, at: 4_000, len: 10_000 }), None, "/c1"));
        assert_eq!(p.sounds.iter().map(|s| s.at).collect::<Vec<_>>(), [0, 3_999, 6_000, 14_000]);
        // What was there then is on it too, and has its ends where it had them.
        p.annots = vec![Annot { clip: 1, at: 3_000, len: 2_000, ..Default::default() }];
        assert_eq!(shown_held(&p, &p.annots).iter().map(|s| (s.piece, s.from, s.to, s.starts, s.ends)).collect::<Vec<_>>(), [
            (0, 3_000.0, 4_000.0, true, false),
            (1, 4_000.0, 6_000.0, false, false),
            (2, 6_000.0, 7_000.0, false, true)
        ]);
        assert_eq!([3_500.0, 5_000.0, 7_000.0, 15_000.0].map(|t| when(&p, t, 1)), [Some(3_500.0), Some(4_000.0), Some(5_000.0), None]);
        // Not what is held already.
        assert_eq!((is_still(&p, 1), freeze(&mut p, 5_000.0, 2_000)), (true, None));
        // As long as it is wanted, by either end, and split.
        hold(&mut p, 1, 3_500.0);
        assert_eq!(dur(&p.timeline[1]), 3_500.0);
        let c = in_clip(&p, 1, 3_000.0);
        trim(&mut p, 1, true, c);
        assert_eq!(dur(&p.timeline[1]), 4_500.0);
        // What was added after it goes along, there and back.
        assert_eq!(p.sounds.iter().map(|s| s.at).collect::<Vec<_>>(), [0, 3_999, 8_500, 16_500]);
        let mut q = p.clone();
        remove_piece(&mut q, 1);
        assert_eq!(q.sounds.iter().map(|s| s.at).collect::<Vec<_>>(), [0, 3_999, 4_000, 12_000]);
        // Something can be put on it.
        let z = add_zoom(&mut p, 5_000.0, 6_000.0, 2.0).unwrap();
        assert_eq!((p.zooms[z].clip, shown(&p, &p.zooms)[0].from), (3, 5_000.0));
        assert_eq!(split(&mut p, 6_000.0), Some(2));
        // Out of the video, the next one does not carry it along.
        p.timeline.retain(|x| x.clip != 3);
        assert_eq!(freeze(&mut p, 99_000.0, 1_000), Some(3));
        assert_eq!((p.clips.len(), p.zooms.len(), p.timeline[3].clip), (3, 0, 3));
        // The last picture there is; and the first one, before all of it.
        assert_eq!(p.clips[2].still.unwrap().at, 7_983);
        assert_eq!((freeze(&mut p, 50.0, 1_000), p.clips[3].still.unwrap().at), (Some(0), 0));
    }

    #[test]
    fn a_held_picture_goes_with_its_recording() {
        let mut p = project();
        freeze(&mut p, 4_000.0, 2_000);
        let new = Clip { id: 1, width: 1280, height: 720, fps: 30.0, len: 3_000, system: Some(0), ..Clip::default() };
        assert!(refit(&mut p, 1, Path::new("/other/video.mp4"), &new));
        let c = &p.clips[2];
        assert_eq!((c.file.as_str(), c.width, c.system, c.still.unwrap().at, c.still.unwrap().len), ("/other/video.mp4", 1280, None, 2_900, 3_000));
        assert_eq!(dur(&p.timeline[1]), 2_000.0);
        // The same recording once more is its clip, not what is held of it.
        let i = add_clip(&mut p, Clip { dir: "/c2".into(), file: "screen.mkv".into(), len: 8_000, ..Clip::default() }, None);
        assert_eq!(p.timeline[i].clip, 2);
    }

    #[test]
    fn trims_stay_in_the_clip_and_leave_something() {
        let mut p = project();
        trim(&mut p, 0, true, 3_000.0);
        trim(&mut p, 0, false, 99_000.0);
        assert_eq!((p.timeline[0].from, p.timeline[0].to), (3_000, 10_000));
        trim(&mut p, 0, true, -50.0);
        assert_eq!(p.timeline[0].from, 0);
        trim(&mut p, 0, false, 0.0);
        assert_eq!(p.timeline[0].to, 100);
        // Twice as fast: the least is twice as long in the clip.
        trim(&mut p, 1, true, 7_999.0);
        assert_eq!(p.timeline[1].from, 7_800);
        trim(&mut p, 9, true, 0.0);
    }

    #[test]
    fn speeds_are_round_and_bounded() {
        let mut p = project();
        for (v, want) in [(0.1, 0.25), (1.02, 1.0), (1.337, 1.35), (3.3, 3.25), (20.0, 8.0)] {
            set_speed(&mut p, 0, v);
            assert_eq!(p.timeline[0].speed, want);
        }
    }

    #[test]
    fn pieces_go_where_they_are_let_go_of() {
        let mut p = project();
        split(&mut p, 5_000.0);
        // [1a 0-5, 1b 5-10, 2 10-14]
        assert_eq!((slot(&p, 1_000.0), slot(&p, 7_000.0), slot(&p, 9_000.0), slot(&p, 13_000.0)), (0, 1, 2, 3));
        assert_eq!(reorder(&mut p, 0, 3), 2);
        assert_eq!(p.timeline.iter().map(|p| (p.clip, p.from)).collect::<Vec<_>>(), [(1, 5_000), (2, 0), (1, 0)]);
        assert_eq!(reorder(&mut p, 2, 0), 0);
        // Where it is already: nothing.
        assert_eq!(reorder(&mut p, 1, 1), 1);
        assert_eq!(reorder(&mut p, 1, 2), 1);
        remove_piece(&mut p, 0);
        remove_piece(&mut p, 7);
        assert_eq!(p.timeline.len(), 2);
    }

    #[test]
    fn the_same_recording_is_one_clip() {
        let mut p = project();
        assert_eq!(add_clip(&mut p, clip(7, 8_000), Some(0)), 1);
        assert_eq!((p.clips.len(), p.timeline[1].clip), (3, 3));
        let again = Clip { id: 40, ..clip(2, 8_000) };
        assert_eq!(add_clip(&mut p, again, None), 3);
        assert_eq!((p.clips.len(), p.timeline[3].clip), (3, 2));
    }

    #[test]
    fn a_stretch_shows_where_its_clip_plays() {
        let mut p = project();
        p.zooms = vec![Zoom { clip: 1, at: 4_000, len: 2_000, ..Default::default() }, Zoom { clip: 2, at: 0, len: 2_000, ..Default::default() }];
        let s = shown(&p, &p.zooms);
        assert_eq!((s[0].from, s[0].to, s[0].starts, s[0].ends), (4_000.0, 6_000.0, true, true));
        assert_eq!((s[1].from, s[1].to), (10_000.0, 11_000.0));
        // Cut through the middle and out of order: twice, each half.
        split(&mut p, 5_000.0);
        reorder(&mut p, 0, 2);
        let s = shown(&p, &p.zooms);
        assert_eq!(s.iter().map(|s| (s.item, s.from, s.to, s.starts, s.ends)).collect::<Vec<_>>(), [
            (0, 0.0, 1_000.0, false, true),
            (0, 9_000.0, 10_000.0, true, false),
            (1, 10_000.0, 11_000.0, true, true),
        ]);
        // Trimmed away: nowhere.
        p.timeline.clear();
        assert!(shown(&p, &p.zooms).is_empty());
    }

    /// A blur from second 2 to 6 of a clip that plays 0-4 and 7-10: its end
    /// is in what was cut out.
    fn hidden_end() -> Project {
        let mut p = project();
        p.annots = vec![Annot { clip: 1, at: 2_000, len: 4_000, ..Default::default() }];
        split(&mut p, 4_000.0);
        p.timeline[1].from = 7_000;
        p
    }

    #[test]
    fn an_end_that_was_cut_out_can_still_be_taken() {
        let p = hidden_end();
        let s = shown(&p, &p.annots);
        assert_eq!((s.len(), s[0].from, s[0].to, s[0].starts, s[0].ends), (1, 2_000.0, 4_000.0, true, true));
        // The start, the other way round.
        let mut p = project();
        p.annots = vec![Annot { clip: 1, at: 2_000, len: 4_000, ..Default::default() }];
        p.timeline[0].from = 3_000;
        let s = shown(&p, &p.annots);
        assert_eq!((s[0].from, s[0].to, s[0].starts, s[0].ends), (0.0, 3_000.0, true, true));
        // One that goes on after a cut ends there, not at the cut.
        let mut p = project();
        p.annots = vec![Annot { clip: 1, at: 2_000, len: 6_000, ..Default::default() }];
        split(&mut p, 4_000.0);
        p.timeline[1].from = 5_000;
        let s = shown(&p, &p.annots);
        assert_eq!(s.iter().map(|s| (s.starts, s.ends)).collect::<Vec<_>>(), [(true, false), (false, true)]);
    }

    #[test]
    fn what_is_taken_over_a_cut_goes_with_the_pointer() {
        let mut p = hidden_end();
        // [0-4 | 7-10 at double speed | clip 2]
        p.timeline[1].speed = 2.0;
        assert_eq!(along(&p, 0, 3_500.0, true), 3_500.0);
        assert_eq!(along(&p, 0, 5_000.0, true), 9_000.0);
        assert_eq!(under(&p, 0, 5_000.0), 9_000.0);
        // On the cut: the end of the one before, the start of the one after.
        assert_eq!((along(&p, 0, 4_000.0, true), along(&p, 0, 4_000.0, false)), (4_000.0, 7_000.0));
        // Back over it.
        assert_eq!(along(&p, 1, 1_000.0, false), 1_000.0);
        // Another clip: it stops where its own ends.
        assert_eq!(along(&p, 0, 6_500.0, true), 10_000.0);
        assert_eq!(along(&p, 2, 0.0, false), 0.0);
        // The clip plays its beginning again after: that is not further on.
        p.timeline.push(Piece { clip: 1, from: 0, to: 2_000, ..Default::default() });
        assert_eq!(along(&p, 0, length(&p) - 500.0, true), 10_000.0);
    }

    #[test]
    fn an_annotation_lasts_all_the_clip_or_all_the_video_in_one_go() {
        let mut p = hidden_end();
        assert_eq!(lasts(&p, 0), Lasts::Some);
        set_lasts(&mut p, 0, Lasts::Clip, 1_000.0);
        assert_eq!((lasts(&p, 0), p.annots[0].at, p.annots[0].len), (Lasts::Clip, 0, 10_000));
        set_lasts(&mut p, 0, Lasts::Video, 1_000.0);
        let s = shown(&p, &p.annots);
        assert_eq!((lasts(&p, 0), s.len(), s[0].from, s[0].to), (Lasts::Video, 1, 0.0, length(&p)));
        // Back to a moment of what is being seen, which is the other clip.
        set_lasts(&mut p, 0, Lasts::Some, 9_000.0);
        assert_eq!((p.annots[0].all, p.annots[0].clip, p.annots[0].at, p.annots[0].len), (false, 2, 3_000, 2_000));
    }

    #[test]
    fn all_of_the_video_is_taken_back_without_leaving_a_hole() {
        let mut p = hidden_end();
        // Its first clip goes on after the second one.
        p.timeline.swap(1, 2);
        // [1: 0-4 | 2: 0-8 at double | 1: 7-10]
        p.annots[0].all = true;
        let seen = |p: &Project| {
            let s = shown(p, &p.annots);
            (0..110).map(|i| f64::from(i) * 100.0 + 50.0).filter(|t| s.iter().any(|s| *t >= s.from && *t < s.to)).collect::<Vec<_>>()
        };
        assert_eq!(seen(&p).len(), 110);
        for (end, t) in [(true, 9_000.0), (true, 6_000.0), (false, 5_000.0), (false, 8_500.0)] {
            let mut q = p.clone();
            unroll(&mut q, 0, end, t);
            let want: Vec<f64> = seen(&p).into_iter().filter(|x| if end { *x < t } else { *x >= t }).collect();
            assert_eq!(seen(&q), want, "{end} {t}");
            assert!(q.annots.iter().all(|a| !a.all));
        }
    }

    #[test]
    fn a_zoom_is_put_around_the_playhead() {
        let mut p = project();
        let got = |p: &Project, i: usize| (p.zooms[i].at, p.zooms[i].len);
        let i = zoom_at(&mut p, 3_000.0, 2_000.0, 2.0).unwrap();
        assert_eq!(got(&p, i), (2_000, 2_000));
        // After the one before and as long, and none where there is one.
        let i = zoom_at(&mut p, 4_200.0, 2_000.0, 2.0).unwrap();
        assert_eq!(got(&p, i), (4_000, 2_000));
        assert_eq!((zoom_at(&mut p, 3_000.0, 2_000.0, 2.0), p.zooms.len()), (None, 2));
        // The next one makes it shorter.
        let i = zoom_at(&mut p, 1_000.0, 3_000.0, 2.0).unwrap();
        assert_eq!(got(&p, i), (0, 2_000));
        let mut p = project();
        let i = zoom_at(&mut p, 0.0, 2_000.0, 2.0).unwrap();
        assert_eq!(got(&p, i), (0, 2_000));
    }

    #[test]
    fn zooms_keep_out_of_each_other() {
        let mut p = project();
        assert_eq!(add_zoom(&mut p, 2_000.0, 4_000.0, 2.0), Some(0));
        // Drawn backwards and into the first one.
        assert_eq!(add_zoom(&mut p, 6_000.0, 3_000.0, 2.0), Some(1));
        assert_eq!((p.zooms[1].at, p.zooms[1].len), (4_000, 2_000));
        assert_eq!(add_zoom(&mut p, 2_100.0, 3_000.0, 2.0), None);
        // On the fast clip, in its time.
        assert_eq!(add_zoom(&mut p, 11_000.0, 12_000.0, 1.5), Some(2));
        assert_eq!((p.zooms[2].clip, p.zooms[2].at, p.zooms[2].len), (2, 2_000, 2_000));
        // It stops at the end of its piece.
        let i = add_zoom(&mut p, 9_000.0, 13_000.0, 2.0).unwrap();
        assert_eq!((p.zooms[i].clip, p.zooms[i].at, p.zooms[i].len), (1, 9_000, 1_000));
        shift(&mut p.zooms, 0, Part::End, 9_000.0, 10_000, true);
        assert_eq!(p.zooms[0].len, 2_000);
        shift(&mut p.zooms, 0, Part::Start, 500.0, 10_000, true);
        assert_eq!((p.zooms[0].at, p.zooms[0].len), (500, 3_500));
        shift(&mut p.zooms, 1, Part::Whole, 100.0, 10_000, true);
        assert_eq!((p.zooms[1].at, p.zooms[1].len), (4_000, 2_000));
        shift(&mut p.zooms, 1, Part::Whole, 9_900.0, 10_000, true);
        assert_eq!((p.zooms[1].at, p.zooms[1].len), (7_000, 2_000));
        // Never less than the least.
        shift(&mut p.zooms, 1, Part::End, 0.0, 10_000, true);
        assert_eq!(p.zooms[1].len, LEAST as u64);
    }

    #[test]
    fn suggestions_leave_what_is_the_owners() {
        let mut p = project();
        add_zoom(&mut p, 2_000.0, 4_000.0, 2.0);
        let z = |at, len| Zoom { at, len, scale: 2.0, ..Default::default() };
        assert_eq!(suggest(&mut p, 1, vec![z(1_000, 1_500), z(5_000, 1_000)]), 1);
        assert!(p.zooms[1].auto && p.zooms[1].clip == 1);
        // Asked again: the ones before go away.
        assert_eq!(suggest(&mut p, 1, vec![z(7_000, 1_000)]), 1);
        assert_eq!(p.zooms.iter().map(|z| z.at).collect::<Vec<_>>(), [2_000, 7_000]);
        // One that is mostly free is cut where the user's begins or ends.
        suggest(&mut p, 1, vec![z(100, 2_900), z(3_500, 3_000)]);
        assert_eq!(p.zooms.iter().map(|z| (z.at, z.len, z.auto)).collect::<Vec<_>>(), [(2_000, 2_000, false), (100, 1_900, true), (4_000, 2_500, true)]);
    }

    #[test]
    fn where_a_new_zoom_would_go() {
        let mut p = project();
        let zoom_free = |p: &Project, t: f64| zoom_free(p, t, 2_000.0);
        assert_eq!(zoom_free(&p, 5_000.0), Some((4_000.0, 6_000.0)));
        add_zoom(&mut p, 2_000.0, 4_000.0, 2.0);
        assert_eq!((zoom_under(&p, 3_000.0), zoom_under(&p, 4_000.0)), (Some(0), None));
        assert_eq!((zoom_free(&p, 3_000.0), zoom_free(&p, 4_200.0), zoom_free(&p, 14_000.0)), (None, Some((4_000.0, 6_000.0)), None));
    }

    #[test]
    fn a_caption_goes_from_the_playhead_to_the_next_one() {
        let mut p = project();
        p.captions.lines = vec![Line { clip: 1, at: 5_000, len: 1_000, ..Line::default() }];
        assert_eq!(line_free(&p, 1_000.0, 2_000.0), Some((1_000.0, 3_000.0)));
        assert_eq!(line_free(&p, 4_000.0, 2_000.0), Some((4_000.0, 5_000.0)));
        // Over it, with no room before it, past the end.
        assert_eq!([5_200.0, 4_950.0, 14_000.0].map(|t| line_free(&p, t, 2_000.0)), [None; 3]);
        assert_eq!((line_under(&p, 5_200.0), line_under(&p, 6_000.0)), (Some(0), None));
        let n = add_line(&mut p, 9_000.0, 7_000.0, "Hola").unwrap();
        let l = &p.captions.lines[n];
        assert_eq!((l.clip, l.at, l.len, l.text.as_str(), l.own), (1, 7_000, 2_000, "Hola", true));
        assert_eq!(add_line(&mut p, 7_500.0, 8_000.0, ""), None);
        // It ends with its piece.
        assert_eq!(line_free(&p, 9_500.0, 2_000.0), Some((9_500.0, 10_000.0)));
    }

    #[test]
    fn the_words_of_a_caption_go_with_it_or_stay() {
        let words = vec![[0, 300], [400, 900]];
        let mut l = [Line { clip: 1, at: 1_000, len: 1_200, words: words.clone(), ..Line::default() }];
        shift(&mut l, 0, Part::Whole, 3_000.0, 10_000, true);
        assert_eq!((l[0].at, &l[0].words), (3_000, &words));
        shift(&mut l, 0, Part::End, 6_000.0, 10_000, true);
        assert_eq!((l[0].len, &l[0].words), (3_000, &words));
        shift(&mut l, 0, Part::Start, 2_500.0, 10_000, true);
        assert_eq!((l[0].at, l[0].len, &l[0].words[..]), (2_500, 3_500, &[[500, 800], [900, 1_400]][..]));
    }

    #[test]
    fn sounds_are_trimmed_against_their_file() {
        let mut s = Sound { at: 5_000, from: 1_000, to: 4_000, volume: 1.0, ..Default::default() };
        shift_sound(&mut s, Part::Start, 6_000.0, 20_000);
        assert_eq!((s.at, s.from, s.to), (6_000, 2_000, 4_000));
        shift_sound(&mut s, Part::Start, 0.0, 20_000);
        assert_eq!((s.at, s.from, s.to), (4_000, 0, 4_000));
        shift_sound(&mut s, Part::End, 90_000.0, 20_000);
        assert_eq!(s.to, 20_000);
        shift_sound(&mut s, Part::End, 0.0, 20_000);
        assert_eq!(s.to, 100);
        shift_sound(&mut s, Part::Whole, 700.0, 20_000);
        assert_eq!((s.at, s.from, s.to), (700, 0, 100));
    }

    #[test]
    fn overlapping_ones_go_in_rows() {
        let (r, n) = rows(&[(0.0, 500.0), (200.0, 400.0), (450.0, 600.0), (500.0, 900.0)], 3);
        assert_eq!((r, n), (vec![0, 1, 1, 0], 2));
        let (r, n) = rows(&[(0.0, 900.0), (100.0, 900.0), (200.0, 900.0)], 2);
        assert_eq!((r, n), (vec![0, 1, 1], 2));
        assert_eq!(rows(&[], 3).1, 0);
        assert_eq!(snap(103.0, &[0.0, 100.0, 110.0], 5.0), Some(100.0));
        assert_eq!(snap(103.0, &[0.0], 5.0), None);
    }
}
