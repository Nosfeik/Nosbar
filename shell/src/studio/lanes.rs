//! The timeline: a lane for each kind of thing, what is drawn on them and
//! what the pointer does there. Only what is in view is made.

use std::sync::Arc;

use tiny_skia::Pixmap;

use super::app::{Msg, Sel, Studio};
use super::cut::{self, Part};
use super::keys::Action;
use super::media::{self, Strip};
use super::moments;
use super::view::{at_place, clock, tag};
use crate::editor::pixels;
use crate::editor::view::{glyph, hash_of, hue};
use crate::services::recorder::library;
use crate::services::recorder::project::{AnnotKind, MomentKind, Project, Sound};
use crate::services::recorder::render::{self, keys::Stroke};
use crate::settings::tr;
use crate::ui::{self, tween, Align, Color, Cursor, Effect, Element, Pointer, PointerPhase, Radius, ScrollDir, Style};
use crate::views::notch::kit::{self, g, ic};

/// Left of the lanes, for their icons, and what is left free at the right.
pub const GUTTER: f32 = 34.0;
/// Of the gutter, what still is the lanes': the head of the playhead is as
/// wide on both sides of the start, and can be grabbed by any of them.
const LEAD: f32 = 6.0;
pub const RIGHT: f32 = 12.0;
const GAP: f32 = 4.0;
const RULER: f32 = 24.0;
const VIDEO: f32 = 56.0;
const ITEM: f32 = 26.0;
const SOUND: f32 = 32.0;
const ROUND: f32 = 8.0;
/// How far the pointer catches an end, and another edge pulls it.
const REACH: f32 = 6.0;
const PULL: f64 = 7.0;
/// The most a millisecond takes, logical px: a frame can be told apart.
const CLOSEST: f64 = 0.6;
/// The block of a zoom this wide says how close it gets; and the least and
/// the most that one lasts, in ms, if nobody drew it.
const READS: f32 = 90.0;
const BRIEF: f64 = 3000.0;
const LONG: f64 = 8000.0;
/// The same for a caption: to be read, and not to be left there.
const READ: (f64, f64) = (2500.0, 5000.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lane {
    Ruler,
    Video,
    Zooms,
    Webcam,
    Annots,
    Captions,
    Keys,
    System,
    Mic,
    Sounds,
}

impl Lane {
    fn icon(self) -> &'static str {
        match self {
            Lane::Ruler => "",
            Lane::Video => ic::CLIP,
            // Its head is a button, with the icon of what it does.
            Lane::Zooms => ic::ZOOM,
            Lane::Webcam => ic::WEBCAM,
            Lane::Annots => ic::ANNOTATIONS,
            Lane::Captions => ic::CAPTIONS,
            Lane::Keys => ic::PRESSED,
            Lane::System => ic::SYSTEM_SOUND,
            Lane::Mic => ic::MIC,
            Lane::Sounds => ic::SOUND,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Lane::Ruler => "",
            Lane::Video => tr("Video", "Video"),
            Lane::Zooms => tr("Zooms", "Zooms"),
            Lane::Webcam => tr("Cámara", "Camera"),
            Lane::Annots => tr("Anotaciones", "Annotations"),
            Lane::Captions => tr("Subtítulos", "Captions"),
            Lane::Keys => tr("Teclas", "Keys"),
            Lane::System => tr("Sistema", "System"),
            Lane::Mic => tr("Micrófono", "Microphone"),
            Lane::Sounds => tr("Sonidos", "Sounds"),
        }
    }
    fn ink(self) -> Color {
        match self {
            Lane::Zooms => hue(|t| t.violet),
            Lane::Webcam => hue(|t| t.pink),
            Lane::Annots => hue(|t| t.sky),
            Lane::Captions => hue(|t| t.yellow),
            Lane::Keys => hue(|t| t.pink),
            Lane::System => kit::accent(),
            Lane::Mic => hue(|t| t.peach),
            Lane::Sounds => hue(|t| t.green),
            _ => kit::text2(),
        }
    }
}

/// What part of the time is in view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Eye {
    /// Logical pixels per ms.
    pub per: f64,
    /// Time at the left edge.
    pub left: f64,
}

impl Eye {
    pub fn x(self, t: f64) -> f32 {
        ((t - self.left) * self.per) as f32
    }
    pub fn t(self, x: f32) -> f64 {
        self.left + f64::from(x) / self.per
    }
}

/// How the user is looking at the line.
#[derive(Clone, Copy, Debug, Default)]
pub struct Line {
    /// None: all of it.
    pub per: Option<f64>,
    pub left: f64,
    /// Where it was, while it glides to where it is.
    pub was: Option<Eye>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    pub lane: Lane,
    pub y: f32,
    pub h: f32,
}

/// Something on a lane that can be picked and moved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Block {
    pub sel: Sel,
    pub lane: Lane,
    pub from: f64,
    pub to: f64,
    pub y: f32,
    pub h: f32,
    /// The piece it is on.
    pub piece: usize,
    pub starts: bool,
    pub ends: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub rows: Vec<Row>,
    pub blocks: Vec<Block>,
    pub high: f32,
}

/// Where a sound stops being heard: its end, or the video's.
fn heard(p: &Project, s: &Sound) -> f64 {
    let (at, end, long) = (s.at as f64, whole(s), cut::length(p));
    if at < long { end.min(long) } else { end }
}

/// Where it would end if the video went on.
fn whole(s: &Sound) -> f64 {
    (s.at + s.to.saturating_sub(s.from)) as f64
}

#[cfg(test)]
pub fn plan(p: &Project, room: f32) -> Plan {
    plan_with(p, &[], room)
}

/// Where everything goes, no higher than `room` if it can be helped. `keys`:
/// what was pressed, which is not in the project.
pub fn plan_with(p: &Project, keys: &[Stroke], room: f32) -> Plan {
    let mut out = Plan::default();
    let has = |f: fn(&crate::services::recorder::project::Clip) -> bool| p.clips.iter().any(|c| f(c) && p.timeline.iter().any(|x| x.clip == c.id));
    let (system, mic) = (has(|c| c.system.is_some()), has(|c| c.mic.is_some()));
    let annots = cut::shown_held(p, &p.annots);
    let sounds: Vec<(f64, f64)> = p.sounds.iter().map(|s| (s.at as f64, heard(p, s))).collect();
    let webcam = moments::any(p);
    let fixed = RULER + VIDEO + ITEM + 3.0 * GAP
        + if webcam { ITEM + GAP } else { 0.0 }
        + ITEM
        + GAP
        + if keys.is_empty() { 0.0 } else { ITEM + GAP }
        + [system, mic].iter().filter(|x| **x).count() as f32 * (SOUND + GAP);
    // What is left is for the ones that pile up.
    let most = (((room - fixed) / (ITEM + GAP)).floor() as usize).clamp(2, 8);
    let (annot_rows, an) = cut::rows(&annots.iter().map(|s| (s.from, s.to)).collect::<Vec<_>>(), most / 2);
    let (sound_rows, sn) = cut::rows(&sounds, (most / 2).max(1));
    let mut y = 0.0;
    let mut row = |out: &mut Plan, lane, h: f32| {
        let at = y;
        out.rows.push(Row { lane, y, h });
        y += h + GAP;
        at
    };
    row(&mut out, Lane::Ruler, RULER);
    let at = row(&mut out, Lane::Video, VIDEO);
    let spans = cut::spans(p);
    let piece = |lane, y, h| {
        spans.iter().enumerate().map(move |(i, s)| Block { sel: Sel::Piece(i), lane, from: s.0, to: s.1, y, h, piece: i, starts: true, ends: true }).collect::<Vec<_>>()
    };
    out.blocks.extend(piece(Lane::Video, at, VIDEO));
    let of = |s: &cut::Shown, sel, lane, y| Block { sel, lane, from: s.from, to: s.to, y, h: ITEM, piece: s.piece, starts: s.starts, ends: s.ends };
    let at = row(&mut out, Lane::Zooms, ITEM);
    out.blocks.extend(cut::shown(p, &p.zooms).iter().map(|s| of(s, Sel::Zoom(s.item), Lane::Zooms, at)));
    if webcam {
        let at = row(&mut out, Lane::Webcam, ITEM);
        out.blocks.extend(cut::shown_held(p, &p.moments).iter().map(|s| of(s, Sel::Moment(s.item), Lane::Webcam, at)));
    }
    if an > 0 {
        let at = row(&mut out, Lane::Annots, an as f32 * (ITEM + 2.0) - 2.0);
        out.blocks.extend(annots.iter().zip(&annot_rows).map(|(s, r)| of(s, Sel::Annot(s.item), Lane::Annots, at + *r as f32 * (ITEM + 2.0))));
    }
    let at = row(&mut out, Lane::Captions, ITEM);
    out.blocks.extend(cut::shown_held(p, &p.captions.lines).iter().map(|s| of(s, Sel::Line(s.item), Lane::Captions, at)));
    if !keys.is_empty() {
        let at = row(&mut out, Lane::Keys, ITEM);
        out.blocks.extend(cut::shown_held(p, keys).iter().map(|s| {
            let k = &keys[s.item];
            // When they were pressed cannot be changed.
            Block { starts: false, ends: false, ..of(s, Sel::Key { clip: k.clip, at: k.at }, Lane::Keys, at) }
        }));
    }
    for (on, lane) in [(system, Lane::System), (mic, Lane::Mic)] {
        if on {
            let at = row(&mut out, lane, SOUND);
            out.blocks.extend(piece(lane, at, SOUND));
        }
    }
    if sn > 0 {
        let at = row(&mut out, Lane::Sounds, sn as f32 * (SOUND + 2.0) - 2.0);
        out.blocks.extend(sounds.iter().zip(&sound_rows).enumerate().map(|(i, (s, r))| Block {
            sel: Sel::Sound(i),
            lane: Lane::Sounds,
            from: s.0,
            to: s.1,
            y: at + *r as f32 * (SOUND + 2.0),
            h: SOUND,
            piece: 0,
            starts: true,
            ends: true,
        }));
    }
    out.high = y - GAP;
    out
}

impl Plan {
    /// What is under a point, and which part of it. The one that is picked
    /// goes first: its ends can be caught over its neighbours.
    pub fn hit(&self, eye: Eye, sel: Sel, x: f32, y: f32) -> Option<(Block, Part)> {
        let here = |b: &&Block| y >= b.y && y < b.y + b.h;
        let part = |b: &Block| {
            let (a, z) = (eye.x(b.from), eye.x(b.to));
            // Short ones are caught from outside, to be able to move them.
            let inside = ((z - a) / 4.0).clamp(1.0, REACH);
            if b.starts && x >= a - REACH && x < a + inside {
                Some(Part::Start)
            } else if b.ends && x > z - inside && x <= z + REACH {
                Some(Part::End)
            } else {
                (x >= a && x < z).then_some(Part::Whole)
            }
        };
        // The sound of a piece has no ends of its own.
        let ends = |b: &Block, p: Part| if matches!(b.lane, Lane::System | Lane::Mic) { Part::Whole } else { p };
        let found = |b: &Block| part(b).map(|p| (*b, ends(b, p)));
        let all = || self.blocks.iter().filter(here);
        all()
            .filter(|b| b.sel == sel)
            .find_map(found)
            .or_else(|| all().filter_map(found).find(|(_, p)| *p == Part::Whole))
            .or_else(|| all().find_map(found))
    }

    pub fn lane(&self, y: f32) -> Option<Lane> {
        self.rows.iter().find(|r| y >= r.y && y < r.y + r.h + GAP).map(|r| r.lane)
    }
}

/// What the pointer has hold of on the timeline.
#[derive(Clone, Debug)]
pub enum Held {
    Scrub,
    /// The project it was, the block, its part, where the pointer was and
    /// how the line was seen.
    Block { base: Arc<Project>, b: Block, part: Part, x0: f32, eye: Eye, moved: bool },
    /// A new zoom from there on, or a new moment of the webcam.
    Zoom { base: Arc<Project>, lane: Lane, t0: f64, x0: f32, moved: bool },
    /// The same for a new caption.
    Write { base: Arc<Project>, t0: f64, x0: f32, moved: bool },
    Pan { x0: f32, left: f64 },
    /// Where what goes out starts, or its end.
    Mark { base: Arc<Project>, end: bool },
}

// ---------------------------------------------------------------- the pointer

impl Studio {
    /// What the line is as long as: the video. A song that is longer is cut
    /// there, as it is in the video; one that begins later still, which is
    /// not heard, shows where it begins to be taken from there.
    fn all(&self) -> f64 {
        let long = cut::length(&self.p);
        let late = self.p.sounds.iter().filter(|s| s.at as f64 >= long).map(|s| whole(s).min(s.at as f64 + 1000.0));
        late.fold(long, f64::max).max(1000.0)
    }

    fn fit(&self) -> f64 {
        f64::from((self.lane_w.get() - RIGHT).max(50.0)) / self.all()
    }

    /// Where it is going to be.
    fn eye_to(&self) -> Eye {
        match self.line.per {
            Some(per) => Eye { per, left: self.line.left },
            None => Eye { per: self.fit(), left: 0.0 },
        }
    }

    pub fn eye(&self) -> Eye {
        let to = self.eye_to();
        let Some(was) = self.line.was else { return to };
        let v = f64::from(tween::value("editor/line", 1.0, 200));
        // The scale goes by its proportion: it looks even.
        let per = was.per * (to.per / was.per).powf(v);
        Eye { per, left: was.left + (to.left - was.left) * v }
    }

    /// How long a zoom is that nobody drew: enough for its block to say how
    /// close it gets, at the scale the line is seen, but never a blink, nor
    /// half a minute of a long video seen whole.
    pub(super) fn new_zoom_len(&self) -> f64 {
        (f64::from(READS) / self.eye_to().per).clamp(BRIEF, LONG)
    }

    /// How long a caption is that nobody drew.
    pub(super) fn new_line_len(&self) -> f64 {
        (f64::from(READS) / self.eye_to().per).clamp(READ.0, READ.1)
    }

    /// Look at it another way, gliding there.
    fn see(&mut self, per: Option<f64>, left: f64, glide: bool) {
        let was = self.eye();
        self.line.per = per.filter(|p| *p > self.fit() * 1.001).map(|p| p.min(CLOSEST));
        let wide = f64::from(self.lane_w.get()) / self.line.per.unwrap_or(1.0);
        self.line.left = left.clamp(0.0, (self.all() - wide * 0.85).max(0.0));
        self.line.was = glide.then_some(was);
        if glide {
            tween::glide("editor/line", 0.0, 1.0, 200);
        }
    }

    /// Closer (or further), with the time at `x` staying there.
    pub(super) fn zoom_line(&mut self, by: f64, x: f32, glide: bool) {
        let eye = if glide { self.eye_to() } else { self.eye() };
        let per = (eye.per * by).clamp(self.fit(), CLOSEST.max(self.fit()));
        let t = eye.t(x);
        self.see(Some(per), t - f64::from(x) / per, glide);
    }

    pub(super) fn fit_line(&mut self) {
        self.see(None, 0.0, true);
    }

    /// Where the keys zoom: the playhead if it is in view.
    pub(super) fn middle(&self) -> f32 {
        let x = self.eye_to().x(self.at);
        if (0.0..self.lane_w.get()).contains(&x) { x } else { self.lane_w.get() / 2.0 }
    }

    pub(super) fn pan_line(&mut self, by: f32) {
        let eye = self.eye();
        self.see(self.line.per, eye.left + f64::from(by) / eye.per, false);
    }

    /// The playhead is kept in view while it plays.
    pub(super) fn keep_up(&mut self) {
        let (eye, w) = (self.eye_to(), self.lane_w.get());
        let x = eye.x(self.at);
        if self.line.per.is_some() && self.held.is_none() && (x > w - 40.0 || x < 0.0) {
            self.see(self.line.per, self.at - f64::from(w * 0.1) / eye.per, true);
        }
    }

    /// `t` where something else begins or ends, if it is close enough.
    fn pulled(&self, t: f64, eye: Eye, but: Option<Sel>) -> f64 {
        let mut marks = vec![0.0];
        if but.is_some() {
            marks.push(self.at);
        }
        for b in self.plan.borrow().blocks.iter().filter(|b| Some(b.sel) != but) {
            marks.extend([b.from, b.to]);
        }
        let found = cut::snap(t, &marks, PULL / eye.per);
        self.mark.set(found.filter(|_| but.is_some()));
        found.unwrap_or(t)
    }

    /// The mark under the pointer on the ruler: true, the one of the end. When
    /// the playhead is on it, it is held by the side that is out.
    fn mark_under(&self, eye: Eye, x: f32) -> Option<bool> {
        let (from, to) = self.marks()?;
        let head = eye.x(self.at);
        let far = |end: bool| {
            let m = eye.x(if end { to } else { from });
            let out = if end { x - m } else { m - x };
            (out.abs() <= REACH + 2.0 && ((head - m).abs() > REACH || out > 0.0)).then_some((out.abs(), end))
        };
        [far(false), far(true)].into_iter().flatten().min_by(|a, b| a.0.total_cmp(&b.0)).map(|m| m.1)
    }

    pub(super) fn on_lanes(&mut self, p: Pointer) -> Vec<Effect> {
        let k = self.ui.get().max(0.1);
        let (x, y) = (p.x / k, p.y / k);
        let eye = self.eye();
        match p.phase {
            PointerPhase::Down => {
                self.menu = None;
                let hit = self.plan.borrow().hit(eye, self.sel, x, y);
                let lane = self.plan.borrow().lane(y);
                if p.button == 2 {
                    self.held = Some(Held::Pan { x0: x, left: eye.left });
                    return Vec::new();
                }
                if p.button == 3 {
                    self.select(hit.map_or(Sel::None, |h| h.0.sel));
                    if self.sel == Sel::None {
                        self.go_to(eye.t(x));
                    }
                    let (ox, oy) = self.lanes_at.get();
                    self.open_menu((ox + x, oy + y));
                    return Vec::new();
                }
                if p.button != 1 {
                    return Vec::new();
                }
                // What is moved does not change size under the pointer.
                if hit.is_some() || matches!(lane, Some(Lane::Zooms | Lane::Webcam | Lane::Captions)) {
                    self.freeze(eye);
                }
                if let Some(end) = (lane == Some(Lane::Ruler)).then(|| self.mark_under(eye, x)).flatten() {
                    self.hist.hold(true);
                    self.held = Some(Held::Mark { base: self.p.clone(), end });
                    return Vec::new();
                }
                match (hit, lane) {
                    (Some((b, part)), _) => {
                        self.select(b.sel);
                        self.hist.hold(true);
                        self.held = Some(Held::Block { base: self.p.clone(), b, part, x0: x, eye, moved: false });
                    }
                    (None, Some(lane @ (Lane::Zooms | Lane::Webcam))) if !self.p.timeline.is_empty() => {
                        self.select(Sel::None);
                        self.hist.hold(true);
                        self.held = Some(Held::Zoom { base: self.p.clone(), lane, t0: eye.t(x), x0: x, moved: false });
                    }
                    (None, Some(Lane::Captions)) if !self.p.timeline.is_empty() => {
                        self.select(Sel::None);
                        self.hist.hold(true);
                        self.held = Some(Held::Write { base: self.p.clone(), t0: eye.t(x), x0: x, moved: false });
                    }
                    _ => {
                        if lane != Some(Lane::Ruler) {
                            self.select(Sel::None);
                        }
                        self.held = Some(Held::Scrub);
                        let t = self.pulled(eye.t(x), eye, None);
                        self.go_to(t);
                    }
                }
            }
            PointerPhase::Move => return self.move_on_lanes(x, y, eye, p.shift()),
            PointerPhase::Up => return self.drop_on_lanes(x),
            PointerPhase::Leave => {
                (self.over, self.over_free, self.over_line, self.over_bare) = (None, None, None, None);
            }
            PointerPhase::Scroll(dir) => {
                let up = dir == ScrollDir::Up;
                if p.control() {
                    self.zoom_line(if up { 1.25 } else { 0.8 }, x, true);
                } else {
                    self.pan_line(if up { -90.0 } else { 90.0 });
                }
            }
            PointerPhase::Pan(dx, dy) => {
                let by = if dx.abs() > dy.abs() { dx } else { dy } / k;
                if p.control() {
                    self.zoom_line((f64::from(by) / 160.0).exp(), x, false);
                } else {
                    self.pan_line(-by);
                }
            }
            PointerPhase::Pinch(by) => self.zoom_line(f64::from(by), x, false),
        }
        Vec::new()
    }

    /// The line stays as it is seen while something is moved.
    fn freeze(&mut self, eye: Eye) {
        self.fitted = self.line.per.is_none();
        (self.line.per, self.line.left, self.line.was) = (Some(eye.per), eye.left, None);
    }

    fn thaw(&mut self) {
        if std::mem::take(&mut self.fitted) {
            self.see(None, 0.0, true);
        } else {
            let (per, left) = (self.line.per, self.line.left);
            self.see(per, left, left < 0.0);
        }
    }

    fn move_on_lanes(&mut self, x: f32, y: f32, eye: Eye, straight: bool) -> Vec<Effect> {
        match self.held.clone() {
            None => {
                self.over = self.plan.borrow().hit(eye, self.sel, x, y).map(|(b, p)| (b.sel, p, b.lane));
                let lane = self.plan.borrow().lane(y);
                self.over_ruler = lane == Some(Lane::Ruler);
                self.over_free = (self.over.is_none() && lane == Some(Lane::Zooms)).then(|| eye.t(x));
                self.over_line = (self.over.is_none() && lane == Some(Lane::Captions)).then(|| eye.t(x));
                self.over_bare = (self.over.is_none() && lane == Some(Lane::Webcam)).then(|| eye.t(x));
            }
            Some(Held::Scrub) => {
                let t = if straight { eye.t(x) } else { self.pulled(eye.t(x), eye, None) };
                self.go_to(t);
                self.hear();
            }
            Some(Held::Pan { x0, left }) => {
                let left = left - f64::from(x - x0) / eye.per;
                self.see(self.line.per, left, false);
            }
            Some(Held::Mark { base, end }) => {
                let t = if straight { eye.t(x) } else { self.pulled(eye.t(x), eye, Some(Sel::None)) };
                let mut p = (*base).clone();
                let (from, to) = render::range(&p, cut::length(&p));
                cut::mark(&mut p, end, if end { t.max(from + cut::LEAST) } else { t.min(to - cut::LEAST) });
                self.put("mark", p);
            }
            Some(Held::Zoom { base, lane, t0, x0, moved }) => {
                if !moved && (x - x0).abs() < 4.0 {
                    return Vec::new();
                }
                self.held = Some(Held::Zoom { base: base.clone(), lane, t0, x0, moved: true });
                let t = self.pulled(eye.t(x), eye, Some(Sel::None));
                let mut p = (*base).clone();
                let new = if lane == Lane::Webcam { moments::add(&mut p, t0, t).map(Sel::Moment) } else { cut::add_zoom(&mut p, t0, t, super::close()).map(Sel::Zoom) };
                match new {
                    Some(s) => {
                        self.put("new zoom", p);
                        self.sel = s;
                    }
                    None => {
                        self.put("new zoom", p);
                        self.sel = Sel::None;
                    }
                }
            }
            Some(Held::Write { base, t0, x0, moved }) => {
                if !moved && (x - x0).abs() < 4.0 {
                    return Vec::new();
                }
                self.held = Some(Held::Write { base: base.clone(), t0, x0, moved: true });
                let t = self.pulled(eye.t(x), eye, Some(Sel::None));
                let mut p = (*base).clone();
                let new = cut::add_line(&mut p, t0, t, super::app::unwritten());
                if new.is_some() {
                    super::app::dress(&mut p.captions);
                }
                self.put("new line", p);
                self.sel = new.map_or(Sel::None, Sel::Line);
            }
            Some(Held::Block { base, b, part, x0, eye: was, moved }) => {
                if !moved && (x - x0).abs() < 3.0 {
                    return Vec::new();
                }
                if !moved {
                    self.held = Some(Held::Block { base: base.clone(), b, part, x0, eye: was, moved: true });
                    if self.playing {
                        self.play(false);
                    }
                }
                self.lane_x = x;
                self.drag_block(&base, b, part, (x0, x), was, straight);
            }
        }
        Vec::new()
    }

    /// `b` of `base` taken from `x0` to `x`.
    fn drag_block(&mut self, base: &Arc<Project>, b: Block, part: Part, (x0, x): (f32, f32), was: Eye, straight: bool) {
        let edge = if part == Part::End { b.to } else { b.from };
        let dt = f64::from(x - x0) / was.per;
        // Whichever end is closer to something is the one that goes there.
        let mut to = edge + dt;
        self.mark.set(None);
        if !straight && !(part == Part::Whole && matches!(b.sel, Sel::Piece(_))) {
            let near = self.pulled(to, was, Some(b.sel));
            if near == to && part == Part::Whole {
                let long = b.to - b.from;
                let end = self.pulled(to + long, was, Some(b.sel));
                to = end - long;
            } else {
                to = near;
            }
        }
        let mut p = (**base).clone();
        match b.sel {
            Sel::Piece(_) if part == Part::Whole => return,
            Sel::Key { .. } => return,
            Sel::Piece(i) => {
                let c = cut::in_clip(base, i, to);
                cut::trim(&mut p, i, part == Part::Start, c);
                let piece = &p.timeline[i];
                let edge = if part == Part::Start {
                    // Its end stays where it is on the screen.
                    self.line.left = was.left - (cut::dur(&base.timeline[i]) - cut::dur(piece));
                    b.from
                } else {
                    b.from + cut::dur(piece) - 1.0
                };
                self.put("trim", p);
                self.show(edge.max(0.0));
                return;
            }
            Sel::Sound(i) => {
                let len = self.sound_len(&base.sounds[i].file);
                cut::shift_sound(&mut p.sounds[i], part, to, len);
            }
            Sel::Annot(n) if base.annots[n].all => {
                // It is everywhere: only its ends can go somewhere.
                if part == Part::Whole {
                    return;
                }
                cut::unroll(&mut p, n, part == Part::End, to);
            }
            _ => {
                let clip = match b.sel {
                    Sel::Annot(n) => base.annots[n].clip,
                    Sel::Line(n) => base.captions.lines[n].clip,
                    _ => base.timeline[b.piece].clip,
                };
                let len = base.clips.iter().find(|c| c.id == clip).map_or(0, |c| c.len);
                let c = if part == Part::Whole {
                    // What it is held by goes with the pointer, over the cuts too.
                    let held = was.t(x0).clamp(b.from, b.to);
                    cut::under(base, b.piece, held + to - edge) - cut::in_clip(base, b.piece, held)
                } else {
                    cut::along(base, b.piece, to, part == Part::End)
                };
                let from = |at: u64| if part == Part::Whole { at as f64 + c } else { c };
                match b.sel {
                    Sel::Zoom(n) => {
                        cut::shift(&mut p.zooms, n, part, from(base.zooms[n].at), len, true);
                        p.zooms[n].auto = false;
                    }
                    Sel::Moment(n) => cut::shift(&mut p.moments, n, part, from(base.moments[n].at), len, true),
                    Sel::Annot(n) => cut::shift(&mut p.annots, n, part, from(base.annots[n].at), len, false),
                    Sel::Line(n) => cut::shift(&mut p.captions.lines, n, part, from(base.captions.lines[n].at), len, true),
                    _ => {}
                }
            }
        }
        self.put("move", p);
    }

    fn drop_on_lanes(&mut self, x: f32) -> Vec<Effect> {
        let held = self.held.take();
        self.mark.set(None);
        match held {
            Some(Held::Block { base, b, moved, eye, part, .. }) => {
                if !moved {
                    // A click on a piece also goes there, and one on the rest
                    // when it is not being seen.
                    if matches!(b.sel, Sel::Piece(_)) || !(b.from..b.to).contains(&self.at) {
                        self.go_to(eye.t(x));
                    }
                } else if let (Sel::Piece(i), Part::Whole, Lane::Video) = (b.sel, part, b.lane) {
                    let to = cut::slot(&base, eye.t(x));
                    let mut p = (*base).clone();
                    let at = cut::reorder(&mut p, i, to);
                    if at != i {
                        self.put("order", p);
                        self.sel = Sel::Piece(at);
                    }
                }
                self.hist.hold(false);
                self.thaw();
            }
            Some(Held::Zoom { moved, t0, lane, .. }) => {
                self.hist.hold(false);
                match self.sel {
                    // Drawn as long as it was dragged.
                    Sel::Zoom(i) if moved => self.new_zoom(i),
                    Sel::Moment(i) if moved => self.new_moment(i),
                    _ if !moved && lane == Lane::Webcam && moments::free(&self.p, t0, self.new_zoom_len()).is_some() => self.moment_here(t0),
                    _ if !moved && lane == Lane::Webcam => self.go_to(t0),
                    // Where one fits. Past the end there is no video.
                    _ if !moved && cut::zoom_free(&self.p, t0, self.new_zoom_len()).is_some() => self.zoom_here(t0, None),
                    _ if !moved => self.go_to(t0),
                    _ => {}
                }
                (self.over_free, self.over_bare) = (None, None);
                self.thaw();
            }
            Some(Held::Write { moved, t0, .. }) => {
                self.hist.hold(false);
                match self.sel {
                    Sel::Line(i) if moved => self.new_line(i),
                    _ if !moved && cut::line_free(&self.p, t0, self.new_line_len()).is_some() => self.write_here(t0),
                    _ if !moved => self.go_to(t0),
                    _ => {}
                }
                self.over_line = None;
                self.thaw();
            }
            Some(Held::Mark { .. }) => self.hist.hold(false),
            _ => {}
        }
        self.settle();
        Vec::new()
    }

    pub(super) fn lanes_cursor(&self) -> Cursor {
        match (&self.held, &self.over) {
            (Some(Held::Block { part: Part::Whole, moved: true, .. }) | Some(Held::Pan { .. }), _) => Cursor::Grabbing,
            (Some(Held::Block { part: Part::Start | Part::End, .. }) | Some(Held::Zoom { .. } | Held::Write { .. } | Held::Mark { .. }), _) => Cursor::Ew,
            (None, Some((_, Part::Start | Part::End, _))) => Cursor::Ew,
            (None, Some(_)) => Cursor::Pointer,
            (None, None) if self.over_ruler => Cursor::Ew,
            (None, None) if self.over_free.is_some_and(|t| cut::zoom_free(&self.p, t, self.new_zoom_len()).is_some()) => Cursor::Pointer,
            (None, None) if self.over_line.is_some_and(|t| cut::line_free(&self.p, t, self.new_line_len()).is_some()) => Cursor::Pointer,
            (None, None) if self.over_bare.is_some_and(|t| moments::free(&self.p, t, self.new_zoom_len()).is_some()) => Cursor::Pointer,
            _ => Cursor::Default,
        }
    }
}

// ---------------------------------------------------------------- drawing

/// The time between two numbers of the ruler, for them to have `room` px.
fn ruler_step(per: f64, room: f64) -> f64 {
    const STEPS: [f64; 17] =
        [100.0, 200.0, 500.0, 1e3, 2e3, 5e3, 1e4, 1.5e4, 3e4, 6e4, 1.2e5, 3e5, 6e5, 9e5, 1.8e6, 3.6e6, 7.2e6];
    STEPS.into_iter().find(|s| s * per >= room).unwrap_or(1.44e7)
}

fn px(c: Color) -> [u8; 4] {
    let a = u32::from(c.a);
    let m = |v: u8| (u32::from(v) * a / 255) as u8;
    [m(c.r), m(c.g), m(c.b), c.a]
}

pub(super) fn fill(pm: &mut Pixmap, [x0, y0, x1, y1]: [i32; 4], c: Color) {
    let (w, h) = (pm.width() as i32, pm.height() as i32);
    let (x0, x1, y0, y1) = (x0.clamp(0, w) as usize, x1.clamp(0, w) as usize, y0.clamp(0, h), y1.clamp(0, h));
    if x0 >= x1 {
        return;
    }
    let c = px(c);
    for y in y0..y1 {
        let row = y as usize * w as usize * 4;
        for p in pm.data_mut()[row + x0 * 4..row + x1 * 4].as_chunks_mut::<4>().0 {
            *p = c;
        }
    }
}

/// A piece as it is painted, in device px of the lane.
#[derive(Clone)]
struct Shot {
    x0: f64,
    x1: f64,
    /// Clip time at `x0`, and per px.
    from: f64,
    step: f64,
    strip: Option<Arc<Strip>>,
    wave: Option<Arc<Vec<u8>>>,
    volume: f32,
    /// The only moment of it, if it is held.
    still: Option<f64>,
}

/// The part of a piece in view, with room for its round ends.
fn cropped(s: &Shot, w: f64, round: f64) -> Option<(i32, u32)> {
    let (a, b) = (s.x0.max(-round - 1.0).round(), s.x1.min(w + round + 1.0).round());
    (b - a >= 1.0).then(|| (a as i32, (b - a) as u32))
}

fn paint_strip(out: &mut Pixmap, s: &Shot, base: Color, round: f32) {
    let h = out.height();
    let Some((x, w)) = cropped(s, f64::from(out.width()), f64::from(round)) else { return };
    let Some(mut one) = Pixmap::new(w, h) else { return };
    fill(&mut one, [0, 0, w as i32, h as i32], base);
    if let Some(st) = &s.strip {
        let (tw, n) = (st.w as i32, (st.pm.width() / st.w.max(1)).max(1));
        // Tiles hold on to the time of the clip: trimming does not move them.
        let zero = s.x0 - s.from / s.step - f64::from(x);
        let mut i = ((-zero) / f64::from(tw)).floor() as i64;
        let row = (st.pm.width() * 4) as usize;
        loop {
            let at = (zero + i as f64 * f64::from(tw)).round() as i32;
            if at >= w as i32 {
                break;
            }
            let t = s.still.unwrap_or((i as f64 + 0.5) * f64::from(tw) * s.step);
            let frame = ((t / st.step) as i64).clamp(0, i64::from(n) - 1) as usize;
            let (a, b) = (at.max(0), (at + tw).min(w as i32));
            if a < b {
                let len = ((b - a) * 4) as usize;
                let src = frame * tw as usize * 4 + ((a - at) * 4) as usize;
                for y in 0..h.min(st.pm.height()) as usize {
                    let to = y * w as usize * 4 + a as usize * 4;
                    one.data_mut()[to..to + len].copy_from_slice(&st.pm.data()[y * row + src..][..len]);
                }
            }
            i += 1;
        }
    }
    pixels::copy_rounded(out, &one, x, 0, round);
}

/// Nothing from `x` on.
fn clear(out: &mut Pixmap, x: i32, y: i32, high: i32) {
    let (w, h) = (out.width() as i32, out.height() as i32);
    for row in y.max(0)..(y + high).min(h) {
        let at = |x: i32| (row * w + x.clamp(0, w)) as usize * 4;
        let (a, b) = (at(x), at(w));
        out.data_mut()[a..b].fill(0);
    }
}

/// Bars as high as it sounds, over a soft box.
fn paint_wave(out: &mut Pixmap, y: i32, h: u32, s: &Shot, box_: Color, ink: Color, k: f32) {
    let round = (ROUND * k).min(h as f32 / 2.0);
    let Some((x, w)) = cropped(s, f64::from(out.width()), f64::from(round)) else { return };
    let Some(mut one) = Pixmap::new(w, h) else { return };
    fill(&mut one, [0, 0, w as i32, h as i32], box_);
    if let Some(v) = &s.wave {
        let (bar, gap) = ((2.0 * k).round().max(1.0) as i32, (1.0 * k).round().max(1.0) as i32);
        let pitch = f64::from(bar + gap);
        let per = s.step * f64::from(media::PEAKS) / 1000.0;
        let mut i = ((f64::from(x) - s.x0) / pitch).floor().max(0.0);
        loop {
            let at = s.x0 + i * pitch;
            let left = (at - f64::from(x)).round() as i32;
            if left >= w as i32 {
                break;
            }
            let c = (s.from * f64::from(media::PEAKS) / 1000.0) + i * pitch * per;
            let (a, b) = (c.max(0.0) as usize, ((c + pitch * per).ceil() as usize).max(c.max(0.0) as usize + 1));
            let top = v.get(a.min(v.len())..b.min(v.len())).and_then(|r| r.iter().max()).copied().unwrap_or(0);
            // As loud as it is going to be.
            let high = f32::from(top) / 255.0 * s.volume.clamp(0.0, 2.0).sqrt();
            let half = (high.min(1.15) * h as f32 * 0.40).round().max(1.0) as i32;
            let mid = h as i32 / 2;
            fill(&mut one, [left, mid - half, left + bar, mid + half], ink);
            i += 1.0;
        }
    }
    pixels::copy_rounded(out, &one, x, y, round);
}

/// A canvas as wide as the lanes.
pub(super) fn lane_canvas(gen: u64, row: Row, draw: impl Fn(u32, u32) -> Option<Pixmap> + Send + Sync + 'static) -> Element<Msg> {
    ui::canvas(gen, draw).expand(false).halign(Align::Fill).valign(Align::Start).with(|s| {
        s.height = Some(row.h);
        s.margin.top = row.y;
    })
}

fn shots(st: &Studio, eye: Eye, lane: Lane, k: f32, high: u32) -> Vec<Shot> {
    let dir = st.dir.clone().unwrap_or_default();
    let w = st.lane_w.get();
    let (per, k64) = (eye.per, f64::from(k));
    let spans = cut::spans(&st.p);
    let mut out = Vec::new();
    for (piece, (a, b)) in st.p.timeline.iter().zip(spans) {
        if eye.x(b) < -20.0 || eye.x(a) > w + 20.0 {
            continue;
        }
        let Some(c) = st.p.clips.iter().find(|c| c.id == piece.clip) else { continue };
        let file = library::video(c);
        let track = match lane {
            Lane::System => c.system,
            Lane::Mic => c.mic,
            _ => None,
        };
        if lane != Lane::Video && track.is_none() {
            continue;
        }
        let speed = (piece.to - piece.from) as f64 / (b - a).max(1.0);
        out.push(Shot {
            x0: (a - eye.left) * per * k64,
            x1: (b - eye.left) * per * k64,
            from: piece.from as f64,
            step: speed / (per * k64),
            strip: (lane == Lane::Video).then(|| media::strip(&dir, &file, c.still.map_or(c.len, |s| s.len), (c.width, c.height), high)).flatten(),
            wave: track.and_then(|t| media::wave(&dir, &file, t)),
            volume: if lane == Lane::System { piece.system_volume } else { piece.mic_volume },
            still: c.still.map(|s| s.at as f64),
        });
    }
    out
}

fn gen_of(shots: &[Shot], more: impl std::hash::Hash) -> u64 {
    let v: Vec<_> = shots
        .iter()
        .map(|s| ([s.x0, s.x1, s.from, s.step, s.still.unwrap_or(-1.0)].map(f64::to_bits), s.strip.is_some(), s.wave.is_some(), s.volume.to_bits()))
        .collect();
    hash_of((v, more))
}

fn video(st: &Studio, eye: Eye, row: Row, k: f32) -> Element<Msg> {
    let v = shots(st, eye, Lane::Video, k, (row.h * k).round() as u32);
    let base = kit::common();
    let gen = gen_of(&v, (px(base), k.to_bits()));
    lane_canvas(gen, row, move |w, h| {
        let mut pm = Pixmap::new(w, h)?;
        for s in &v {
            // A thin line between one piece and the next.
            let s = Shot { x1: s.x1 - f64::from(k.round().max(1.0)), ..s.clone() };
            paint_strip(&mut pm, &s, base, ROUND * k);
        }
        Some(pm)
    })
}

fn waves(st: &Studio, eye: Eye, row: Row, k: f32) -> Element<Msg> {
    let v = shots(st, eye, row.lane, k, 0);
    let (base, ink, off) = (kit::common(), row.lane.ink(), kit::text3());
    let gen = gen_of(&v, ([base, ink].map(px), k.to_bits()));
    lane_canvas(gen, row, move |w, h| {
        let mut pm = Pixmap::new(w, h)?;
        for s in &v {
            let s = Shot { x1: s.x1 - f64::from(k.round().max(1.0)), ..s.clone() };
            paint_wave(&mut pm, 0, h, &s, base, if s.volume > 0.0 { ink } else { off }, k);
        }
        Some(pm)
    })
}

fn sounds(st: &Studio, eye: Eye, row: Row, blocks: &[Block], k: f32) -> Element<Msg> {
    let dir = st.dir.clone().unwrap_or_default();
    let mut v = Vec::new();
    // Where the video ends, for the ones that go on.
    let mut cuts = Vec::new();
    for b in blocks.iter().filter(|b| b.lane == Lane::Sounds) {
        let Sel::Sound(i) = b.sel else { continue };
        let s = &st.p.sounds[i];
        let end = whole(s);
        cuts.push((end > b.to).then(|| (eye.x(b.to) * k).round() as i32));
        let step = 1.0 / (eye.per * f64::from(k));
        v.push((
            Shot {
                x0: (b.from - eye.left) / step,
                x1: (end - eye.left) / step,
                from: s.from as f64,
                step,
                strip: None,
                wave: media::wave(&dir, std::path::Path::new(&s.file), 0),
                volume: s.volume,
                still: None,
            },
            ((b.y - row.y) * k).round() as i32,
        ));
    }
    let (base, ink, off) = (kit::common(), row.lane.ink(), kit::text3());
    let tops: Vec<i32> = v.iter().map(|x| x.1).collect();
    let gen = gen_of(&v.iter().map(|x| x.0.clone()).collect::<Vec<_>>(), (tops, cuts.clone(), [base, ink].map(px), k.to_bits()));
    let high = (SOUND * k).round() as u32;
    lane_canvas(gen, row, move |w, h| {
        let mut pm = Pixmap::new(w, h)?;
        let line = (2.0 * k).round().max(1.0) as i32;
        for ((s, y), cut) in v.iter().zip(&cuts) {
            let ink = if s.volume > 0.0 { ink } else { off };
            paint_wave(&mut pm, *y, high.min(h), s, base, ink, k);
            if let Some(x) = *cut {
                clear(&mut pm, x, *y, high as i32);
                fill(&mut pm, [x - line, *y, x, *y + high as i32], ink);
            }
        }
        Some(pm)
    })
}

fn ruler(st: &Studio, eye: Eye, row: Row, k: f32) -> Vec<Element<Msg>> {
    let w = st.lane_w.get();
    let step = ruler_step(eye.per, 72.0);
    let (ink, soft) = (kit::text3(), kit::line());
    let minor = step / 5.0;
    let gen = hash_of((eye.per.to_bits(), eye.left.to_bits(), k.to_bits(), px(ink), px(soft), w.to_bits()));
    let ticks = lane_canvas(gen, row, move |w, h| {
        let mut pm = Pixmap::new(w, h)?;
        let one = k.round().max(1.0) as i32;
        let mut i = (eye.left / minor).ceil().max(0.0) as i64;
        loop {
            let x = (f64::from(eye.x(i as f64 * minor)) * f64::from(k)).round() as i32;
            if x > w as i32 {
                break;
            }
            let long = if i % 5 == 0 { 7.0 } else { 4.0 };
            fill(&mut pm, [x, h as i32 - (long * k).round() as i32, x + one, h as i32], if i % 5 == 0 { ink } else { soft });
            i += 1;
        }
        Some(pm)
    });
    let mut out = vec![ticks];
    let mut i = (eye.left / step).floor().max(0.0) as i64;
    loop {
        let t = i as f64 * step;
        let (x, said) = (eye.x(t), clock(t, step < 1000.0));
        // Whole or not at all: cut short it says another time.
        if x + 7.0 + said.len() as f32 * 5.8 > w {
            break;
        }
        let e = ui::text(said).halign(Align::Start).with(|s| {
            s.font_size = Some(11.0);
            s.color = Some(kit::text2());
        });
        // Clear of the head of the playhead when it is on the mark.
        out.push(at_place(e, x + 7.0, row.y + 1.0));
        i += 1;
    }
    out
}

/// A moment that does nothing: stacked, the webcam cannot be all of the frame.
fn idle(p: &Project, i: usize) -> bool {
    p.moments[i].how == MomentKind::Full && moments::stacked(p, p.moments[i].clip)
}

/// What a block says.
fn says(st: &Studio, b: &Block) -> (&'static str, String) {
    let p = &st.p;
    match b.sel {
        Sel::Zoom(i) => {
            let z = &p.zooms[i];
            (if z.auto { ic::ZOOM_SUGGESTED } else if z.follow { ic::ZOOM_FOLLOW } else { "" }, format!("{:.1}×", z.scale))
        }
        Sel::Moment(i) if idle(p, i) => (ic::WEBCAM, tr("A la vista", "Shown").into()),
        Sel::Moment(i) => match p.moments[i].how {
            MomentKind::Full => (ic::CAMERA_FULL, tr("Completa", "Full").into()),
            MomentKind::Hidden => (ic::WEBCAM_OFF, tr("Oculta", "Hidden").into()),
        },
        Sel::Annot(i) => {
            let a = &p.annots[i];
            match a.kind {
                AnnotKind::Text => (Action::Text.icon(), a.text.replace('\n', " ")),
                AnnotKind::Arrow => (Action::Arrow.icon(), String::new()),
                AnnotKind::Image => (Action::Image.icon(), String::new()),
                AnnotKind::Blur => (Action::Blur.icon(), String::new()),
            }
        }
        Sel::Line(i) => ("", p.captions.lines[i].text.replace('\n', " ")),
        Sel::Key { .. } => st.stroke(b.sel).map_or(("", String::new()), |s| (if s.hidden { super::EYE_OFF } else { "" }, s.whole().says())),
        Sel::Sound(i) => ("", std::path::Path::new(&p.sounds[i].file).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
        _ => ("", String::new()),
    }
}

/// At each side of what a block says.
const PAD: f32 = 7.0;

fn item(st: &Studio, eye: Eye, b: &Block) -> Option<Element<Msg>> {
    let w = st.lane_w.get();
    let (a, z) = (eye.x(b.from), eye.x(b.to));
    if z < -4.0 || a > w + 4.0 {
        return None;
    }
    let on = st.sel == b.sel;
    let over = st.held.is_none() && st.over.is_some_and(|o| o.0 == b.sel);
    let ink = b.lane.ink();
    // Not quite there: suggested, idle, or hidden.
    let auto = matches!(b.sel, Sel::Zoom(i) if st.p.zooms[i].auto) || matches!(b.sel, Sel::Moment(i) if idle(&st.p, i)) || st.stroke(b.sel).is_some_and(|s| s.hidden);
    // What it says starts where it starts being seen.
    let (x0, x1) = (a.max(-ROUND - 2.0), z.min(w + ROUND + 2.0));
    let wide = (x1 - x0 - 1.0).max(4.0);
    let (icon, text) = says(st, b);
    let mut inside = Vec::new();
    if !icon.is_empty() && wide > 22.0 {
        inside.push(glyph(icon, 13.0));
    }
    // Half of a word is still something; half of a number or of a name is not.
    let whole_or_none = matches!(b.sel, Sel::Zoom(_) | Sel::Moment(_) | Sel::Key { .. });
    let room = wide - 2.0 * PAD - if icon.is_empty() { 0.0 } else { 18.0 };
    let fits = || ui::measure(ui::text::<Msg>(text.as_str()).with(|s| s.font_size = Some(12.0)), 1000.0).0 <= room;
    if !text.is_empty() && room > if icon.is_empty() { 12.0 } else { 14.0 } && (!whole_or_none || fits()) {
        inside.push(ui::text_with(text, ui::Ellipsize::End, false, None).halign(Align::Start).valign(Align::Center).expand(true).with(|s| s.font_size = Some(12.0)));
    }
    let sound = b.lane == Lane::Sounds;
    let cut = matches!(b.sel, Sel::Sound(i) if whole(&st.p.sounds[i]) > b.to);
    let e = ui::row(inside).spacing(5.0).with(|s| {
        s.width = Some(wide);
        s.height = Some(b.h);
        s.radius = Radius::all(ROUND);
        s.padding = ui::Edges::vh(0.0, PAD.min(wide / 3.0));
        s.padding.left += (-x0).max(0.0);
        if cut {
            (s.radius.tr, s.radius.br) = (0.0, 0.0);
        }
        if !sound {
            s.background = Some(match (auto, on) {
                (true, false) => ink.alpha(if over { 0.16 } else { 0.08 }),
                (_, true) => kit::bg().mix(ink, 0.6),
                _ => kit::bg().mix(ink, if over { 0.68 } else { 0.76 }),
            });
        }
        s.border_width = if on { 2.0 } else if auto { 1.0 } else { 0.0 };
        s.border_color = Some(if on { ink } else { ink.alpha(0.5) });
        s.color = Some(if auto && !on { ink } else { kit::text() });
    });
    Some(at_place(e, x0, b.y))
}

/// Where a click would put a zoom, a moment of the webcam or a caption.
fn ghost(st: &Studio, eye: Eye, row: Row) -> Option<Element<Msg>> {
    let free = |t: Option<f64>| t.filter(|_| st.held.is_none());
    let (from, to) = match row.lane {
        Lane::Captions => cut::line_free(&st.p, free(st.over_line)?, st.new_line_len())?,
        Lane::Webcam => moments::free(&st.p, free(st.over_bare)?, st.new_zoom_len())?,
        _ => cut::zoom_free(&st.p, free(st.over_free)?, st.new_zoom_len())?,
    };
    let (a, z) = (eye.x(from).max(-ROUND), eye.x(to).min(st.lane_w.get() + ROUND));
    let ink = row.lane.ink();
    let plus = (z - a > 16.0).then(|| glyph(g::PLUS, 13.0).expand(true));
    let e = ui::row(plus.into_iter().collect()).with(|s| {
        s.width = Some((z - a - 1.0).max(4.0));
        s.height = Some(row.h);
        s.radius = Radius::all(ROUND);
        s.background = Some(ink.alpha(0.14));
        s.color = Some(ink);
    });
    Some(at_place(e, a, row.y))
}

/// The head of a lane: what it has. Those of the zooms, the webcam and the
/// captions also put one.
fn head(st: &Studio, r: &Row) -> Element<Msg> {
    let on = st.over.is_some_and(|o| o.2 == r.lane);
    let (wide, high) = (GUTTER - 6.0, r.h.min(VIDEO));
    let puts = match r.lane {
        Lane::Zooms => Some((Action::Zoom, "st_lane_add")),
        Lane::Webcam => Some((Action::Webcam, "st_lane_cam")),
        Lane::Captions => Some((Action::Write, "st_lane_write")),
        _ => None,
    };
    if let Some((a, key)) = puts {
        let ink = r.lane.ink();
        return ui::row(vec![glyph(a.icon(), 16.0).expand(true)])
            .with(|s| {
                s.width = Some(wide);
                s.height = Some(high);
                s.radius = Radius::all(ROUND);
                s.background = Some(ink.alpha(0.16));
                s.color = Some(ink);
            })
            .hover(Style { background: Some(ink.alpha(0.3)), ..Style::new() })
            .on_click(Msg::Do(a))
            .key(key)
            .tooltip(&st.keys.tip(a));
    }
    ui::row(vec![glyph(r.lane.icon(), 15.0).expand(true).with(|s| s.color = Some(if on { kit::text() } else { kit::text2() }))])
        .key(format!("st_lane_{:?}", r.lane))
        .tooltip(r.lane.name())
        .with(|s| {
            s.width = Some(wide);
            s.height = Some(high);
        })
}

/// Over a piece: that it is picked, and its speed.
fn piece(st: &Studio, eye: Eye, b: &Block) -> Vec<Element<Msg>> {
    let Sel::Piece(i) = b.sel else { return Vec::new() };
    let w = st.lane_w.get();
    let (a, z) = (eye.x(b.from), eye.x(b.to));
    if z < 0.0 || a > w {
        return Vec::new();
    }
    let on = st.sel == b.sel;
    let over = st.held.is_none() && st.over.is_some_and(|o| o.0 == b.sel && o.2 == b.lane);
    let mut out = Vec::new();
    let moving = matches!(&st.held, Some(Held::Block { b: h, part: Part::Whole, moved: true, .. }) if h.sel == b.sel);
    if on || over || moving {
        let (x0, x1) = (a.max(-ROUND - 2.0), z.min(w + ROUND + 2.0));
        let e = ui::row(vec![]).with(|s| {
            s.width = Some((x1 - x0 - 1.0).max(2.0));
            s.height = Some(b.h);
            s.radius = Radius::all(ROUND);
            s.border_width = 2.0;
            s.border_color = Some(if on { kit::accent() } else { kit::text().alpha(0.35) });
            if moving {
                s.background = Some(kit::bg().alpha(0.6));
            }
        });
        out.push(at_place(e, x0, b.y));
    }
    let speed = st.p.timeline[i].speed;
    if b.lane == Lane::Video && (speed - 1.0).abs() > 1e-3 && z - a.max(0.0) > 44.0 {
        out.push(at_place(tag(&times(speed)), a.max(0.0) + 6.0, b.y + 6.0));
    }
    out
}

/// `1.5×`.
pub fn times(v: f32) -> String {
    let s = format!("{v:.2}");
    format!("{}×", s.trim_end_matches('0').trim_end_matches('.'))
}

/// Where the piece in hand is and where it would go.
fn carried(st: &Studio, eye: Eye) -> Vec<Element<Msg>> {
    let Some(Held::Block { base, b, part: Part::Whole, moved: true, x0, .. }) = &st.held else { return Vec::new() };
    if !matches!(b.sel, Sel::Piece(_)) || b.lane != Lane::Video {
        return Vec::new();
    }
    let slot = cut::slot(base, eye.t(st.lane_x));
    let spans = cut::spans(base);
    let t = spans.get(slot).map_or_else(|| cut::length(base), |s| s.0);
    let wide = (eye.x(b.to) - eye.x(b.from)).min(st.lane_w.get());
    let ghost = ui::row(vec![]).with(|s| {
        s.width = Some(wide.max(4.0));
        s.height = Some(b.h);
        s.radius = Radius::all(ROUND);
        s.background = Some(kit::accent().alpha(0.22));
        s.border_width = 1.0;
        s.border_color = Some(kit::accent());
    });
    let line = ui::row(vec![]).with(|s| {
        s.width = Some(4.0);
        s.height = Some(b.h + 8.0);
        s.radius = Radius::all(2.0);
        s.background = Some(kit::accent());
    });
    let line_x = (tween::value("editor/slot", eye.x(t), 90) - 2.5).max(-1.0);
    vec![at_place(ghost, eye.x(b.from) + st.lane_x - x0, b.y), at_place(line, line_x, b.y - 4.0)]
}

/// What does not go out, under a veil, and the part that does on the ruler.
fn part(st: &Studio, eye: Eye, high: f32) -> Vec<Element<Msg>> {
    let Some((from, to)) = st.marks() else { return Vec::new() };
    let w = st.lane_w.get();
    let (a, b) = (eye.x(from).clamp(0.0, w), eye.x(to).clamp(0.0, w));
    let slab = |x: f32, y: f32, w: f32, h: f32, c: Color| {
        at_place(
            ui::row(vec![]).with(|s| {
                s.width = Some(w.max(0.0));
                s.height = Some(h);
                s.background = Some(c);
            }),
            x,
            y,
        )
    };
    let (veil, ink) = (kit::bg().alpha(0.62), kit::accent());
    let mut out = vec![slab(0.0, RULER, a, high - RULER, veil), slab(b, RULER, w - b, high - RULER, veil), slab(a, 0.0, b - a, RULER - 2.0, ink.alpha(0.2))];
    for (t, x) in [(from, a - 3.0), (to, b)] {
        if (-1.0..=w + 1.0).contains(&eye.x(t)) {
            out.push(slab(x.clamp(0.0, w - 3.0), 0.0, 3.0, RULER - 2.0, ink));
        }
    }
    out
}

fn playhead(st: &Studio, eye: Eye, high: f32) -> Vec<Element<Msg>> {
    let x = eye.x(st.at);
    if !(-1.0..=st.lane_w.get() + 1.0).contains(&x) {
        return Vec::new();
    }
    let ink = kit::text();
    let line = ui::row(vec![]).with(|s| {
        s.width = Some(2.0);
        s.height = Some(high - 14.0);
        s.background = Some(ink);
        s.radius = Radius::all(1.0);
    });
    let head = ui::row(vec![]).with(|s| {
        s.width = Some(10.0);
        s.height = Some(12.0);
        s.background = Some(ink);
        s.radius = Radius { tl: 3.0, tr: 3.0, br: 5.0, bl: 5.0 };
    });
    vec![at_place(line, LEAD + x - 1.0, 14.0), at_place(head, LEAD + x - 5.0, 6.0)]
}

pub fn view(st: &Studio, width: f32, plan: &Plan) -> Element<Msg> {
    let k = st.ui.get();
    st.lane_w.set((width - GUTTER).max(60.0));
    let eye = st.eye();
    let mut layers = Vec::new();
    for row in &plan.rows {
        match row.lane {
            Lane::Ruler => layers.extend(ruler(st, eye, *row, k)),
            Lane::Video => layers.push(video(st, eye, *row, k)),
            Lane::System | Lane::Mic => layers.push(waves(st, eye, *row, k)),
            Lane::Sounds => layers.push(sounds(st, eye, *row, &plan.blocks, k)),
            Lane::Zooms | Lane::Webcam | Lane::Annots | Lane::Captions | Lane::Keys => {
                // As long as the video: past its end there is nowhere to put anything.
                let long = eye.x(cut::length(&st.p)).clamp(0.0, st.lane_w.get());
                let track = ui::row(vec![]).halign(Align::Start).valign(Align::Start).with(|s| {
                    s.width = Some(long);
                    s.height = Some(row.h);
                    s.margin.top = row.y;
                    s.radius = Radius::all(ROUND);
                    // (A veil already lets through what is under it.)
                    s.background = Some(if crate::theme::is_glass() { kit::half(kit::common()) } else { kit::common().alpha(0.6) });
                });
                layers.push(track);
                if row.lane != Lane::Annots {
                    layers.extend(ghost(st, eye, *row));
                }
            }
        }
    }
    layers.extend(super::silences::marks(st, eye, plan, k));
    for b in &plan.blocks {
        match b.lane {
            Lane::Video | Lane::System | Lane::Mic => layers.extend(piece(st, eye, b)),
            _ => layers.extend(item(st, eye, b)),
        }
    }
    layers.extend(part(st, eye, plan.high));
    layers.extend(carried(st, eye));
    if let Some(t) = st.mark.get() {
        let e = ui::row(vec![]).with(|s| {
            s.width = Some(1.0);
            s.height = Some(plan.high - RULER);
            s.background = Some(kit::accent());
        });
        layers.push(at_place(e, eye.x(t), RULER));
    }
    let mut over = vec![ui::overlay(layers).clipped().halign(Align::Fill).with(|s| {
        s.height = Some(plan.high);
        s.margin.left = LEAD;
    })];
    over.extend(playhead(st, eye, plan.high));
    // Not a layer of its own: a drag is followed by its place in the tree, and
    // the layers come and go.
    let lanes = ui::overlay(over)
        .on_pointer(move |p| Msg::Lanes(Pointer { x: p.x - LEAD * k, ..p }))
        .cursor(st.lanes_cursor())
        .key("st_lanes")
        .expand(true)
        .halign(Align::Fill)
        .with(|s| s.height = Some(plan.high));
    let icons = plan
        .rows
        .iter()
        .filter(|r| r.lane != Lane::Ruler)
        .map(|r| at_place(head(st, r), 0.0, r.y))
        .collect();
    let gutter = ui::overlay(icons).with(|s| {
        s.width = Some(GUTTER - LEAD);
        s.height = Some(plan.high);
    });
    ui::row(vec![gutter, lanes]).halign(Align::Fill).with(|s| s.height = Some(plan.high))
}

#[cfg(test)]
mod tests {
    use super::super::cut::tests::project;
    use super::*;
    use crate::services::recorder::project::{Annot, Zoom};

    fn full() -> Project {
        let mut p = project();
        p.zooms = vec![Zoom { clip: 1, at: 2_000, len: 2_000, scale: 2.0, ..Default::default() }];
        p.annots = vec![Annot { clip: 1, at: 1_000, len: 3_000, ..Default::default() }, Annot { clip: 1, at: 2_000, len: 3_000, ..Default::default() }];
        p.sounds = vec![Sound { at: 500, to: 3_000, volume: 1.0, ..Default::default() }];
        p
    }

    #[test]
    fn lanes_show_up_with_what_goes_in_them() {
        let lanes = |p: &Project| plan(p, 400.0).rows.iter().map(|r| r.lane).collect::<Vec<_>>();
        assert_eq!(lanes(&project()), [Lane::Ruler, Lane::Video, Lane::Zooms, Lane::Captions]);
        let mut p = full();
        p.clips[1].mic = Some(1);
        assert_eq!(lanes(&p), [Lane::Ruler, Lane::Video, Lane::Zooms, Lane::Annots, Lane::Captions, Lane::Mic, Lane::Sounds]);
        // The clip with a microphone is not on the timeline.
        p.timeline.remove(1);
        assert!(!lanes(&p).contains(&Lane::Mic));
        // Two annotations at once: two rows, one under the other.
        let pl = plan(&p, 400.0);
        let ys: Vec<f32> = pl.blocks.iter().filter(|b| b.lane == Lane::Annots).map(|b| b.y).collect();
        assert_eq!(ys[1] - ys[0], ITEM + 2.0);
        let r = pl.rows.windows(2).all(|w| w[0].y + w[0].h < w[1].y);
        assert!(r && pl.high == pl.rows.last().map(|r| r.y + r.h).unwrap());
    }

    #[test]
    fn the_pointer_finds_what_is_under_it() {
        let p = full();
        let pl = plan(&p, 400.0);
        let eye = Eye { per: 0.05, left: 0.0 };
        let row = |l: Lane| pl.rows.iter().find(|r| r.lane == l).unwrap().y + 5.0;
        let hit = |sel, x, l| pl.hit(eye, sel, x, row(l)).map(|(b, p)| (b.sel, p));
        assert_eq!(hit(Sel::None, 150.0, Lane::Zooms), Some((Sel::Zoom(0), Part::Whole)));
        assert_eq!(hit(Sel::None, 98.0, Lane::Zooms), Some((Sel::Zoom(0), Part::Start)));
        assert_eq!(hit(Sel::None, 203.0, Lane::Zooms), Some((Sel::Zoom(0), Part::End)));
        assert_eq!(hit(Sel::None, 30.0, Lane::Zooms), None);
        // On the line between two pieces: the one that is picked.
        assert_eq!(hit(Sel::Piece(0), 501.0, Lane::Video), Some((Sel::Piece(0), Part::End)));
        assert_eq!(hit(Sel::Piece(1), 498.0, Lane::Video), Some((Sel::Piece(1), Part::Start)));
        assert_eq!(hit(Sel::None, 300.0, Lane::Video), Some((Sel::Piece(0), Part::Whole)));
        assert_eq!((pl.lane(3.0), pl.lane(9_000.0)), (Some(Lane::Ruler), None));
    }

    #[test]
    fn a_song_does_not_make_the_line_longer_than_the_video() {
        let mut st = Studio::new(false);
        st.lane_w.set(1_400.0 + RIGHT);
        let mut p = project();
        st.open(std::path::PathBuf::from("/tmp/none.nosrec"), p.clone()).unwrap();
        let fit = st.fit();
        // A minute of song on fourteen seconds of video.
        p.sounds = vec![Sound { at: 2_000, from: 1_000, to: 61_000, volume: 1.0, ..Default::default() }];
        st.put("sound", p.clone());
        assert_eq!((st.fit(), st.all()), (fit, 14_000.0));
        *st.plan.borrow_mut() = plan(&st.p, 400.0);
        let b = *st.plan.borrow().blocks.iter().find(|b| b.lane == Lane::Sounds).unwrap();
        assert_eq!((b.from, b.to, b.ends), (2_000.0, 14_000.0, true));
        // Its end is taken from where it is seen.
        let (base, eye) = (st.p.clone(), st.eye());
        let x = eye.x(b.to);
        st.drag_block(&base, b, Part::End, (x, x - 200.0), eye, true);
        assert_eq!((st.p.sounds[0].at, st.p.sounds[0].to), (2_000, 11_000));
        // One that begins after the end can still be seen, and brought back.
        p.sounds[0].at = 20_000;
        st.put("late", p.clone());
        assert_eq!(st.all(), 21_000.0);
        assert_eq!(plan(&st.p, 400.0).blocks.last().map(|b| (b.from, b.to)), Some((20_000.0, 80_000.0)));
    }

    #[test]
    fn what_is_cut_ends_there() {
        let mut out = Pixmap::new(50, 10).unwrap();
        fill(&mut out, [0, 0, 50, 10], Color::rgb(9, 9, 9));
        clear(&mut out, 30, 2, 5);
        let on = |x, y| out.pixel(x, y).is_some_and(|p| p.alpha() > 0);
        assert!(on(29, 4) && !on(30, 4) && !on(49, 6) && on(30, 1) && on(30, 7));
        clear(&mut out, -5, 0, 99);
        clear(&mut out, 80, 0, 99);
        assert!(!out.pixel(0, 0).is_some_and(|p| p.alpha() > 0));
    }

    #[test]
    fn the_numbers_of_the_ruler_have_room() {
        for per in [0.0002, 0.003, 0.05, 0.6] {
            let s = ruler_step(per, 72.0);
            assert!(s * per >= 72.0 && s * per < 72.0 * 3.0, "{per}: {s}");
        }
        assert_eq!((times(1.5), times(2.0), times(0.25)), ("1.5×".into(), "2×".into(), "0.25×".into()));
    }

    #[test]
    fn waves_and_strips_stay_in_their_box() {
        let mut out = Pixmap::new(100, 30).unwrap();
        let s = Shot { x0: -500.0, x1: 60.0, from: 0.0, step: 2.0, strip: None, wave: Some(Arc::new(vec![255; 4_000])), volume: 1.0, still: None };
        let (a, b) = (Color::rgb(10, 10, 10), Color::rgb(200, 0, 0));
        paint_wave(&mut out, 0, 30, &s, a, b, 1.0);
        let at = |pm: &Pixmap, x, y| pm.pixel(x, y).map(|p| (p.red(), p.alpha())).unwrap();
        assert_eq!(at(&out, 0, 0), (10, 255));
        assert_eq!(at(&out, 70, 15), (0, 0));
        assert!((0..60).any(|x| at(&out, x, 8).0 == 200));
        let mut strip = Pixmap::new(40, 30).unwrap();
        for x in 0..40 {
            fill(&mut strip, [x, 0, x + 1, 30], if x < 20 { Color::rgb(1, 0, 0) } else { Color::rgb(2, 0, 0) });
        }
        let strip = Some(Arc::new(Strip { pm: strip, w: 20, step: 1_000.0 }));
        let mut out = Pixmap::new(100, 30).unwrap();
        // A second takes 20 px: one frame each, the last one goes on.
        paint_strip(&mut out, &Shot { x0: 10.0, x1: 90.0, from: 0.0, step: 50.0, strip: strip.clone(), wave: None, volume: 1.0, still: None }, a, 2.0);
        assert_eq!([at(&out, 5, 15).1, at(&out, 20, 15).0.into(), at(&out, 40, 15).0.into(), at(&out, 80, 15).0.into()], [0, 1, 2, 2]);
        // Held: the same one all along.
        paint_strip(&mut out, &Shot { x0: 10.0, x1: 90.0, from: 600_000.0, step: 50.0, strip, wave: None, volume: 1.0, still: Some(1_500.0) }, a, 2.0);
        assert_eq!([at(&out, 20, 15).0, at(&out, 40, 15).0, at(&out, 80, 15).0], [2, 2, 2]);
    }
}
