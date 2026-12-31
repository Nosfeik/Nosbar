//! The preview: the finished frame, and over it the handles of what is
//! picked. Where things are comes from `geo.rs`.

use std::path::Path;

use tiny_skia::Pixmap;

use super::app::{For, Msg, Sel, Studio, Tab};
use super::cut::Timed;
use super::keys::Action;
use super::view::at_place;
use super::{crop, cut, geo};
use crate::editor::view::{glyph, hash_of, named_button, Look};
use crate::services::recorder::library;
use crate::services::recorder::project::{Annot, AnnotKind, Clip, Project};
use crate::services::recorder::render;
use crate::settings::tr;
use crate::ui::{self, Align, Color, Cursor, Element, Pointer, PointerPhase, Radius};
use crate::views::notch::kit::{self, ic};

/// Round corners of the picture, logical px.
const ROUND: f32 = 8.0;
const DOT: f32 = 12.0;
/// How far a handle is caught from.
const REACH: f32 = 12.0;

/// What of the thing under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// All of it.
    Camera,
    /// Its size.
    CameraEdge,
    /// The caption that shows.
    Words,
    Focus,
    Annot(usize),
    /// A corner or a side of a box: -1, 0 or 1 across and down.
    Edge(i8, i8),
    /// The ends of an arrow.
    Tip(bool),
    CropBox,
    CropEdge(i8, i8),
}

/// What is held on the preview, as it was then.
#[derive(Clone, Debug)]
pub struct Grip {
    part: Part,
    base: std::sync::Arc<Project>,
    crop: [f32; 4],
    /// The pointer, as fractions of the frame.
    from: (f32, f32),
    placed: [f32; 4],
    words: Option<[f32; 4]>,
    moved: bool,
}

/// The frame inside of a `w`x`h` room: x, y, w, h in logical px.
pub fn frame(st: &Studio, w: f32, h: f32) -> [f32; 4] {
    let (fw, fh) = super::size(&st.seen());
    // What the crop is caught by is on its edges.
    let by = if st.crop.is_some() { 20.0 } else { 0.0 };
    let s = ((w - by).max(1.0) / fw as f32).min((h - by).max(1.0) / fh as f32);
    // On whole pixels, or it is blurred.
    let k = st.ui.get();
    let px = |v: f32| (v * k).round() / k;
    let (iw, ih) = (px(fw as f32 * s), px(fh as f32 * s));
    [px((w - iw) / 2.0), px((h - ih) / 2.0), iw, ih]
}

/// How round the corners of a camera that is no circle are.
const ROUNDED: f32 = 0.16;

/// Where the middle of the camera can be along a side, given half of it and
/// its margin.
fn room(half: f32, margin: f32) -> (f32, f32) {
    let at = half + margin;
    if at > 0.5 { (0.5, 0.5) } else { (at, 1.0 - at) }
}

/// The camera's bubble in the frame, which its margin keeps from the edges:
/// x, y, w, h as fractions of it. `shape`: how wide its video is for its
/// height. `clip`: the one that plays; it can be a piece of its frame.
fn bubble(p: &Project, shape: f32, clip: Option<u32>) -> Option<[f32; 4]> {
    let c = &p.camera;
    let there = !c.file.is_empty() || p.clips.iter().any(|x| x.camera);
    if !c.show || !there {
        return None;
    }
    let laid = geo::laid(p, clip);
    if let Some(piece) = laid.as_ref().and_then(|_| geo::piece(p, clip)) {
        return Some(piece);
    }
    let (w, h) = super::size(p);
    let (w, h) = (w as f32, h as f32);
    let short = w.min(h);
    let side = c.size * short;
    let shape = if c.shape == "circle" { 1.0 } else { shape * c.crop[2].max(0.02) / c.crop[3].max(0.02) };
    let (bw, bh) = (side / w, side / shape / h);
    let along = |v: f32, long: f32, side: f32| {
        let (lo, hi) = room(long / 2.0, c.margin * short / side);
        v.clamp(lo, hi) - long / 2.0
    };
    let mut y = along(c.y, bh, h);
    if let Some((l, _)) = laid {
        y = l.bubble(render::layout::Card { x: 0.0, y: f64::from(y * h), w: 0.0, h: f64::from(bh * h) }).y as f32 / h;
    }
    Some([along(c.x, bw, w), y, bw, bh])
}

/// Where in what it can take (`room`) a caption at `b` is, across and down:
/// `Captions::place`. Near an end or the middle it is there, if it `sticks`.
fn put(b: [f32; 4], room: [f32; 4], sticks: bool) -> [f32; 2] {
    let along = |i: usize| {
        let left = room[i + 2] - b[i + 2];
        if left <= 0.0 {
            return 0.5;
        }
        let at = ((b[i] - room[i]) / left).clamp(0.0, 1.0);
        let near = |to: f32| sticks && ((at - to) * left).abs() < 0.016;
        [0.5, 0.0, 1.0].into_iter().find(|to| near(*to)).unwrap_or(at)
    };
    [along(0), along(1)]
}

/// Where the camera is caught to change its size.
fn corner(p: &Project, b: [f32; 4]) -> (f32, f32) {
    // On the circle, not on the corner of its box.
    let f = if p.camera.shape == "circle" { 0.5 + std::f32::consts::FRAC_1_SQRT_2 / 2.0 } else { 0.97 };
    (b[0] + b[2] * f, b[1] + b[3] * f)
}

/// The box of an annotation in the frame, given where the recording is.
fn boxed(p: &Project, a: &Annot, r: [f32; 4]) -> [f32; 4] {
    if let Some(b) = render::held(p, a, r) {
        return b;
    }
    let h = if a.kind == AnnotKind::Text { tall(p, a) } else { a.h };
    [r[0] + a.x * r[2], r[1] + a.y * r[3], a.w * r[2], h * r[3]]
}

/// What is being moved goes from where it is seen, which in a frame of
/// another shape may not be what is written.
fn seen_at(p: &Project, a: &mut Annot, r: [f32; 4]) {
    if let Some(b) = render::held(p, a, r) {
        (a.x, a.y, a.w) = ((b[0] - r[0]) / r[2], (b[1] - r[1]) / r[3], b[2] / r[2]);
    }
}

/// What the lines of a text take of the height of its recording.
fn tall(p: &Project, a: &Annot) -> f32 {
    const EM: f32 = 40.0;
    let (w, h) = p.clips.iter().find(|c| c.id == a.clip).map_or((16.0, 9.0), |c| (c.width.max(1) as f32, c.height.max(1) as f32));
    let high = |text: String| ui::measure(ui::text_with::<Msg>(text, ui::Ellipsize::None, true, None).with(|s| (s.font_size, s.font_weight) = (Some(EM), Some(ui::FontWeight::Bold))), a.w * w / (a.size.max(0.005) * h) * EM).1;
    let lines = (high(a.text.clone()) / high("A".into()).max(1.0)).round().max(1.0);
    // As the renderer spaces them.
    lines * 1.25 * a.size
}

fn shows(st: &Studio, i: usize) -> bool {
    let a = &st.p.annots[i];
    cut::at(&st.p, st.at).is_some() && (a.all || cut::when(&st.p, st.at, a.clip).is_some_and(|c| c >= a.at as f64 && c <= a.end() as f64))
}

impl Studio {
    /// The clip at the playhead.
    fn clip_now(&self) -> Option<u32> {
        cut::at(&self.p, self.at).map(|(n, _)| self.p.timeline[n].clip)
    }

    /// What is under the pointer (`x`, `y` fractions of the frame, which is
    /// `w`x`h` px).
    fn stage_hit(&self, x: f32, y: f32, w: f32, h: f32) -> Option<Part> {
        let near = |px: f32, py: f32, r: f32| ((px - x) * w).hypot((py - y) * h) <= r;
        let inside = |b: [f32; 4], by: f32| {
            let (x0, x1) = (b[0].min(b[0] + b[2]), b[0].max(b[0] + b[2]));
            let (y0, y1) = (b[1].min(b[1] + b[3]), b[1].max(b[1] + b[3]));
            x >= x0 - by / w && x <= x1 + by / w && y >= y0 - by / h && y <= y1 + by / h
        };
        const EDGES: [(i8, i8); 8] = [(-1, -1), (1, -1), (-1, 1), (1, 1), (0, -1), (0, 1), (-1, 0), (1, 0)];
        let edge = |b: [f32; 4], all: bool| {
            let at = |i: i8, a: f32, l: f32| a + l * (f32::from(i) + 1.0) / 2.0;
            EDGES.iter().take(if all { 8 } else { 4 }).copied().find(|(i, j)| near(at(*i, b[0], b[2]), at(*j, b[1], b[3]), REACH))
        };
        if let Some(c) = self.crop {
            return edge(c, true).map(|(i, j)| Part::CropEdge(i, j)).or_else(|| inside(c, 0.0).then_some(Part::CropBox));
        }
        let r = self.laid();
        if self.aimed().is_some() {
            // Anywhere on the picture: it goes there.
            return inside(r, 0.0).then_some(Part::Focus);
        }
        if let Sel::Annot(i) = self.sel {
            if shows(self, i) {
                let a = &self.p.annots[i];
                let b = boxed(&self.p, a, r);
                if a.kind == AnnotKind::Arrow {
                    if near(b[0] + b[2], b[1] + b[3], REACH) {
                        return Some(Part::Tip(true));
                    }
                    if near(b[0], b[1], REACH) {
                        return Some(Part::Tip(false));
                    }
                } else if let Some((i, j)) = edge(b, true).filter(|e| a.kind != AnnotKind::Text || e.0 != 0) {
                    return Some(Part::Edge(i, j));
                }
                if inside(b, 4.0) {
                    return Some(Part::Annot(i));
                }
            }
        }
        // They are over everything.
        if self.words().is_some_and(|b| inside(b, 0.0)) {
            return Some(Part::Words);
        }
        if let Some(b) = self.webcam(&self.seen()) {
            let c = corner(&self.p, b);
            if self.tab == Tab::Camera && geo::piece(&self.p, self.clip_now()).is_none() && near(c.0, c.1, REACH + 4.0) {
                return Some(Part::CameraEdge);
            }
            if inside(b, 0.0) {
                return Some(Part::Camera);
            }
        }
        (0..self.p.annots.len()).rev().find(|i| shows(self, *i) && inside(boxed(&self.p, &self.p.annots[*i], r), 4.0)).map(Part::Annot)
    }

    /// The camera as it is seen now: `bubble`, but for what a zoom does to
    /// it. None while it is somewhere else.
    fn webcam(&self, p: &Project) -> Option<[f32; 4]> {
        let b = bubble(p, self.camera_shape.1, self.clip_now())?;
        if p.camera.react.is_empty() && p.moments.is_empty() {
            return Some(b);
        }
        render::webcam::seen(p, self.at, f64::from(self.camera_shape.1))
    }

    pub(super) fn on_stage(&mut self, p: Pointer) {
        let k = self.ui.get().max(0.1);
        let [fx, fy, fw, fh] = frame(self, p.w / k, p.h / k);
        let (x, y) = ((p.x / k - fx) / fw, (p.y / k - fy) / fh);
        match p.phase {
            PointerPhase::Down => {
                self.menu = None;
                self.picker = None;
                self.looks.open = false;
                let hit = self.stage_hit(x, y, fw, fh);
                if p.button == 1 && self.crop.is_none() && self.second(p.x / k, p.y / k) && hit.is_none() {
                    let r = self.laid();
                    let on = [(x - r[0]) / r[2], (y - r[1]) / r[3]];
                    // On the recording, not on what is around it.
                    if on.iter().all(|v| (0.0..=1.0).contains(v)) {
                        self.play(false);
                        self.zoom_here(self.at, Some(on));
                        return;
                    }
                }
                match hit {
                    Some(Part::Annot(i)) => self.select(Sel::Annot(i)),
                    Some(Part::Camera) if self.tab != Tab::Camera || self.sel != Sel::None => {
                        self.select(Sel::None);
                        self.tab = Tab::Camera;
                    }
                    // What is picked may be the very line: it stays.
                    Some(Part::Words) if self.tab != Tab::Captions && !matches!(self.sel, Sel::Line(_)) => {
                        self.select(Sel::None);
                        self.tab = Tab::Captions;
                        self.want_models();
                    }
                    None if self.crop.is_none() && p.button == 1 => self.select(Sel::None),
                    _ => {}
                }
                if p.button == 3 {
                    if matches!(hit, Some(Part::Annot(_))) {
                        let at = self.stage_at.get();
                        self.open_menu((at.0 + p.x / k, at.1 + p.y / k));
                    }
                    return;
                }
                if p.button != 1 {
                    return;
                }
                if let Some(part) = hit {
                    self.hist.hold(true);
                    if self.playing {
                        self.play(false);
                    }
                    let placed = self.laid();
                    self.grip = Some(Grip { part, base: self.p.clone(), crop: self.crop.unwrap_or_default(), from: (x, y), placed, words: self.words(), moved: false });
                    if part == Part::Focus {
                        self.drag_stage(x, y, p.shift());
                    }
                }
            }
            PointerPhase::Move => {
                if self.grip.is_some() {
                    self.drag_stage(x, y, p.shift());
                } else {
                    self.over_grip = self.stage_hit(x, y, fw, fh);
                }
            }
            PointerPhase::Up => {
                if self.grip.take().is_some() {
                    self.hist.hold(false);
                }
            }
            PointerPhase::Leave => self.over_grip = None,
            _ => {}
        }
    }

    /// This press is the second of a double click.
    fn second(&mut self, x: f32, y: f32) -> bool {
        const TWICE: std::time::Duration = std::time::Duration::from_millis(400);
        let now = std::time::Instant::now();
        let two = self.pressed.is_some_and(|(t, at)| now.duration_since(t) < TWICE && (at.0 - x).hypot(at.1 - y) < 6.0);
        self.pressed = (!two).then_some((now, (x, y)));
        two
    }

    fn drag_stage(&mut self, x: f32, y: f32, square: bool) {
        let Some(g) = self.grip.clone() else { return };
        let (dx, dy) = (x - g.from.0, y - g.from.1);
        if !g.moved && g.part != Part::Focus {
            let (w, h) = (self.lane_w.get(), self.lane_w.get() * 0.56);
            if (dx * w).hypot(dy * h) < 2.0 {
                return;
            }
        }
        if let Some(h) = &mut self.grip {
            h.moved = true;
        }
        let r = g.placed;
        let mut p = (*g.base).clone();
        match g.part {
            Part::Focus => {
                let Sel::Zoom(i) = self.sel else { return };
                let (u, v) = ((x - r[0]) / r[2], (y - r[1]) / r[3]);
                (p.zooms[i].x, p.zooms[i].y, p.zooms[i].auto) = (u.clamp(0.0, 1.0), v.clamp(0.0, 1.0), false);
            }
            Part::Camera => {
                if geo::piece(&g.base, self.clip_now()).is_some() {
                    // On one side of the screen or on the other.
                    p.frame.above = y < 0.5;
                    self.put("stage", p);
                    return;
                }
                // From where it is seen, which may not be what is written.
                let Some(b) = bubble(&g.base, self.camera_shape.1, self.clip_now()) else { return };
                let (w, h) = super::size(&g.base);
                let m = p.camera.margin * w.min(h) as f32;
                // While it is of another size, it stays under the pointer too.
                let [kx, ky] = self.webcam(&g.base).map_or([1.0; 2], |now| render::webcam::pace(&g.base, self.clip_now(), now, f64::from(self.camera_shape.1)));
                let (dx, dy) = (dx * kx, dy * ky);
                let along = |v: f32, half: f32, m: f32| {
                    let (lo, hi) = room(half, m);
                    let v = v.clamp(lo, hi);
                    if (v - 0.5).abs() < 0.014 && !square { 0.5 } else { v }
                };
                p.camera.x = along(b[0] + b[2] / 2.0 + dx, b[2] / 2.0, m / w as f32);
                p.camera.y = along(b[1] + b[3] / 2.0 + dy, b[3] / 2.0, m / h as f32);
            }
            Part::Words => {
                let (Some(b), Some(clip)) = (g.words, self.clip_now()) else { return };
                p.captions.place = Some(put([b[0] + dx, b[1] + dy, b[2], b[3]], render::safe(&g.base, clip), !square));
            }
            Part::CameraEdge => {
                let Some(b) = self.webcam(&g.base) else { return };
                // As much bigger as the pointer is farther from its middle.
                let (cx, cy) = (b[0] + b[2] / 2.0, b[1] + b[3] / 2.0);
                let (w, h) = super::size(&g.base);
                let far = |x: f32, y: f32| ((x - cx) * w as f32).hypot((y - cy) * h as f32);
                p.camera.size = (g.base.camera.size * far(x, y) / far(g.from.0, g.from.1).max(1.0)).clamp(0.08, 0.8);
            }
            Part::Annot(i) => {
                let a = &mut p.annots[i];
                seen_at(&g.base, a, r);
                (a.x, a.y) = (a.x + dx / r[2], a.y + dy / r[3]);
                // Something of it stays where it can be caught.
                let keep = |v: f32, l: f32| v.clamp(0.02 - l.max(0.0), 0.98 - l.min(0.0));
                (a.x, a.y) = (keep(a.x, a.w), keep(a.y, a.h));
            }
            Part::Edge(i, j) => {
                let Sel::Annot(n) = self.sel else { return };
                let a = &mut p.annots[n];
                seen_at(&g.base, a, r);
                let old = (a.w, a.h);
                if a.kind == AnnotKind::Text && j != 0 {
                    // From the opposite corner, letters and all.
                    let high = tall(&g.base, &g.base.annots[n]);
                    let s = ((old.0 + dx / r[2] * f32::from(i)) / old.0).max((high + dy / r[3] * f32::from(j)) / high);
                    let s = s.clamp(0.012 / a.size, 0.6 / a.size);
                    (a.w, a.h, a.size) = (old.0 * s, old.1 * s, a.size * s);
                    if i < 0 {
                        a.x += old.0 - a.w;
                    }
                    if j < 0 {
                        a.y += high * (1.0 - s);
                    }
                    self.put("stage", p);
                    return;
                }
                let (du, dv) = (dx / r[2], dy / r[3]);
                let least = 0.01;
                if i < 0 {
                    let d = du.min(a.w - least);
                    (a.x, a.w) = (a.x + d, a.w - d);
                } else if i > 0 {
                    a.w = (a.w + du).max(least);
                }
                if j < 0 {
                    let d = dv.min(a.h - least);
                    (a.y, a.h) = (a.y + d, a.h - d);
                } else if j > 0 {
                    a.h = (a.h + dv).max(least);
                }
                // Corners of a picture keep its shape.
                if i != 0 && j != 0 && (a.kind == AnnotKind::Image) != square {
                    let s = (a.w / old.0).max(a.h / old.1);
                    let (w, h) = (old.0 * s, old.1 * s);
                    if i < 0 {
                        a.x += a.w - w;
                    }
                    if j < 0 {
                        a.y += a.h - h;
                    }
                    (a.w, a.h) = (w, h);
                }
            }
            Part::Tip(end) => {
                let Sel::Annot(n) = self.sel else { return };
                let a = &mut p.annots[n];
                let (du, dv) = (dx / r[2], dy / r[3]);
                if end {
                    (a.w, a.h) = (a.w + du, a.h + dv);
                } else {
                    (a.x, a.y, a.w, a.h) = (a.x + du, a.y + dv, a.w - du, a.h - dv);
                }
            }
            Part::CropBox | Part::CropEdge(..) => {
                let c = match (g.part, self.crop_ratio()) {
                    (Part::CropEdge(i, j), Some(r)) => crop::pulled(g.crop, (i, j), dx, dy, r),
                    _ => cropped(g.crop, g.part, dx, dy),
                };
                self.crop_to(c);
                return;
            }
        }
        self.put("stage", p);
    }

    /// Where the recording is in the frame being looked at: what drew it knows
    /// best, with the pointer a zoom goes after.
    pub(super) fn laid(&self) -> [f32; 4] {
        let drawn = self.shot.as_ref().filter(|s| (s.at - self.at).abs() < 1.0).and_then(|s| s.placed);
        drawn.unwrap_or_else(|| geo::placed(&self.seen(), self.at as u64))
    }

    /// The caption in the frame being looked at. While it is dragged, where it
    /// is going to be drawn.
    fn words(&self) -> Option<[f32; 4]> {
        if self.crop.is_some() || !self.p.captions.on {
            return None;
        }
        let b = self.shot.as_ref().filter(|s| (s.at - self.at).abs() < 1.0)?.worded?;
        let (Some(at), Some(_), Some(clip)) = (self.p.captions.place, self.grip.as_ref().filter(|g| g.part == Part::Words), self.clip_now()) else { return Some(b) };
        let r = render::safe(&self.p, clip);
        let along = |i: usize| r[i] + (r[i + 2] - b[i + 2]) * if r[i + 2] > b[i + 2] { at[i] } else { 0.5 };
        Some([along(0), along(1), b[2], b[3]])
    }

    fn stage_cursor(&self) -> Cursor {
        let part = self.grip.as_ref().map(|g| g.part).or(self.over_grip);
        match part {
            Some(Part::Camera | Part::Words | Part::Annot(_) | Part::CropBox) => if self.grip.is_some() { Cursor::Grabbing } else { Cursor::Grab },
            Some(Part::Focus) => Cursor::Crosshair,
            Some(Part::Tip(_)) => Cursor::Crosshair,
            Some(Part::CameraEdge) => Cursor::Nwse,
            Some(Part::Edge(i, j) | Part::CropEdge(i, j)) => match (i, j) {
                (0, _) => Cursor::Ns,
                (_, 0) => Cursor::Ew,
                (a, b) if a == b => Cursor::Nwse,
                _ => Cursor::Nesw,
            },
            None => Cursor::Default,
        }
    }
}

/// The crop with one of its sides (or all of it) moved.
fn cropped([x, y, w, h]: [f32; 4], part: Part, dx: f32, dy: f32) -> [f32; 4] {
    const LEAST: f32 = 0.05;
    let side = |a: f32, l: f32, i: i8, d: f32| match i {
        -1 => {
            let to = (a + d).clamp(0.0, a + l - LEAST);
            (to, a + l - to)
        }
        1 => (a, (l + d).clamp(LEAST, 1.0 - a)),
        _ => (a, l),
    };
    match part {
        Part::CropEdge(i, j) => {
            let ((x, w), (y, h)) = (side(x, w, i, dx), side(y, h, j, dy));
            [x, y, w, h]
        }
        _ => [(x + dx).clamp(0.0, 1.0 - w), (y + dy).clamp(0.0, 1.0 - h), w, h],
    }
}

// ---------------------------------------------------------------- drawing

fn dot(x: f32, y: f32) -> Element<Msg> {
    let e = ui::row(vec![]).with(|s| {
        s.width = Some(DOT);
        s.height = Some(DOT);
        s.radius = Radius::all(DOT / 2.0);
        s.background = Some(kit::accent());
        s.border_width = 2.0;
        s.border_color = Some(Color::rgb(255, 255, 255));
    });
    at_place(e, x - DOT / 2.0, y - DOT / 2.0)
}

fn outline(b: [f32; 4], round: f32, c: Color) -> Element<Msg> {
    let e = ui::row(vec![]).with(|s| {
        s.width = Some(b[2].max(1.0));
        s.height = Some(b[3].max(1.0));
        s.radius = Radius::all(round);
        s.border_width = 2.0;
        s.border_color = Some(c);
    });
    at_place(e, b[0], b[1])
}

/// The picture is darker outside of `b`.
/// On whole pixels, `k` for each logical one: two halves of the same pixel do
/// not add up to the shade of the others.
fn around(b: [f32; 4], [x, y, w, h]: [f32; 4], k: f32) -> Vec<Element<Msg>> {
    let snap = |v: f32| (v * k).round() / k;
    let [x0, y0, x1, y1] = [b[0], b[1], b[0] + b[2], b[1] + b[3]].map(snap);
    let b = [x0, y0, x1 - x0, y1 - y0];
    let (x, y, w, h) = (snap(x), snap(y), snap(x + w) - snap(x), snap(y + h) - snap(y));
    let shade = |x: f32, y: f32, w: f32, h: f32| {
        let e = ui::row(vec![]).with(|s| {
            s.width = Some(w.max(0.0));
            s.height = Some(h.max(0.0));
            s.background = Some(Color::rgba(0, 0, 0, 130));
        });
        at_place(e, x, y).visible(w > 0.5 && h > 0.5)
    };
    vec![
        shade(x, y, w, b[1] - y),
        shade(x, b[1] + b[3], w, y + h - b[1] - b[3]),
        shade(x, b[1], b[0] - x, b[3]),
        shade(b[0] + b[2], b[1], x + w - b[0] - b[2], b[3]),
    ]
}

/// `[x, y, w, h]` of the frame `pm` shown at `size`, its corners rounded over
/// `under`. Nothing is kept: it is only as much work as what is drawn again.
fn part_of(pm: &Pixmap, size: (u32, u32), [x, y, w, h]: [u32; 4], round: f32, under: Color) -> Option<Pixmap> {
    let mut out = Pixmap::new(w, h)?;
    let (pw, ph) = (pm.width(), pm.height());
    let (src, wide) = (pm.data(), pw as usize * 4);
    // Another size (the window is being resized) is for a moment.
    let same = pw.abs_diff(size.0) <= 2 && ph.abs_diff(size.1) <= 2;
    let from = |v: u32, long: u32, of: u32| if same { v.min(of - 1) } else { (u64::from(v) * u64::from(of) / u64::from(long.max(1))) as u32 };
    for (j, row) in out.data_mut().chunks_exact_mut(w as usize * 4).enumerate() {
        let line = &src[from(y + j as u32, size.1, ph) as usize * wide..][..wide];
        if same {
            let there = (pw.saturating_sub(x).min(w)) as usize * 4;
            row[..there].copy_from_slice(&line[x as usize * 4..][..there]);
            for px in row[there..].as_chunks_mut::<4>().0 {
                px.copy_from_slice(&line[wide - 4..]);
            }
        } else {
            for (i, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                px.copy_from_slice(&line[from(x + i as u32, size.0, pw) as usize * 4..][..4]);
            }
        }
        // The corners.
        let v = (y + j as u32) as f32 + 0.5;
        let dy = (round - v).max(v - (size.1 as f32 - round));
        if dy <= 0.0 {
            continue;
        }
        let edge = round.ceil() as u32;
        for i in (0..w).filter(|i| x + i < edge || x + i >= size.0.saturating_sub(edge)) {
            let u = (x + i) as f32 + 0.5;
            let dx = (round - u).max(u - (size.0 as f32 - round));
            let out = if dx <= 0.0 { 0.0 } else { (dx.hypot(dy) - round + 0.5).clamp(0.0, 1.0) };
            if out > 0.0 {
                let px = &mut row[i as usize * 4..][..4];
                for (c, u) in px.iter_mut().zip([under.r, under.g, under.b, 255]) {
                    *c = (f32::from(*c) + (f32::from(u) - f32::from(*c)) * out).round() as u8;
                }
            }
        }
    }
    Some(out)
}

/// The size in a frame of `w`x`h` of a picture `wide` for its height: the one
/// of before is not stretched until there is one with the new shape.
fn kept(wide: f32, [w, h]: [f32; 2]) -> [f32; 2] {
    if (wide * h - w).abs() <= 3.0 {
        return [w, h];
    }
    if wide * h < w { [(wide * h).round(), h] } else { [w, (w / wide).round()] }
}

/// In a room of `w`x`h`.
pub fn view(st: &Studio, w: f32, h: f32) -> Element<Msg> {
    let k = st.ui.get();
    let [fx, fy, fw, fh] = frame(st, w, h);
    st.fit_preview(((fw * k).round() as u32, (fh * k).round() as u32));
    let mut layers = Vec::new();
    if let Some(shot) = st.shot.clone() {
        let wide = shot.pm.width() as f32 / shot.pm.height().max(1) as f32;
        let under = crate::theme::laid(kit::pane(), crate::editor::view::ground());
        let gen = hash_of((shot.id, k.to_bits(), [under.r, under.g, under.b]));
        let part: ui::PartFn = std::sync::Arc::new(move |size, part| part_of(&shot.pm, size, part, ROUND * k, under));
        let whole = part.clone();
        let [pw, ph] = kept(wide, [fw, fh]);
        let picture = ui::canvas(gen, move |w, h| whole((w, h), [0, 0, w, h])).live(ui::Live { from: 0, changed: None, draw: part })
        .expand(false)
        .key("st_picture")
        .with(|s| {
            s.width = Some(pw);
            s.height = Some(ph);
        });
        layers.push(at_place(picture, fx + (fw - pw) / 2.0, fy + (fh - ph) / 2.0));
    }
    let of = |b: [f32; 4]| [fx + b[0] * fw, fy + b[1] * fh, b[2] * fw, b[3] * fh];
    let white = Color::rgb(255, 255, 255);
    if let Some(c) = st.crop {
        let b = of(c);
        layers.extend(around(b, [fx, fy, fw, fh], k));
        layers.push(outline(b, 0.0, white));
        for (i, j) in [(0.0, 0.0), (0.5, 0.0), (1.0, 0.0), (0.0, 0.5), (1.0, 0.5), (0.0, 1.0), (0.5, 1.0), (1.0, 1.0)] {
            layers.push(dot(b[0] + b[2] * i, b[1] + b[3] * j));
        }
    } else if !st.playing {
        let r = st.laid();
        if let (Some(i), Sel::Zoom(_)) = (st.aimed(), st.sel) {
            let z = &st.p.zooms[i];
            let b = of(geo::aim(&st.p, z, r));
            layers.extend(around(b, [fx, fy, fw, fh], k));
            layers.push(outline(b, 4.0, white));
            let at = of([r[0] + z.x * r[2], r[1] + z.y * r[3], 0.0, 0.0]);
            let aim = ui::row(vec![glyph(ic::ZOOM_AIM, 18.0).expand(true).with(|s| s.color = Some(kit::on_accent()))]).with(|s| {
                s.width = Some(30.0);
                s.height = Some(30.0);
                s.radius = Radius::all(15.0);
                s.background = Some(kit::accent());
                s.border_width = 2.0;
                s.border_color = Some(white);
            });
            layers.push(at_place(aim, at[0] - 15.0, at[1] - 15.0));
        }
        if let Sel::Annot(i) = st.sel {
            if shows(st, i) {
                let a = &st.p.annots[i];
                let b = of(boxed(&st.p, a, r));
                if a.kind == AnnotKind::Arrow {
                    layers.push(dot(b[0], b[1]));
                    layers.push(dot(b[0] + b[2], b[1] + b[3]));
                } else {
                    layers.push(outline(b, 2.0, kit::accent()));
                    for (i, j) in [(0.0, 0.0), (0.5, 0.0), (1.0, 0.0), (0.0, 0.5), (1.0, 0.5), (0.0, 1.0), (0.5, 1.0), (1.0, 1.0)] {
                        layers.push(dot(b[0] + b[2] * i, b[1] + b[3] * j));
                    }
                }
            }
        }
        let written = st.sel == Sel::None && st.tab == Tab::Captions && st.panel || matches!(st.sel, Sel::Line(_));
        if let Some(b) = st.words().filter(|_| written) {
            let held = st.grip.as_ref().is_some_and(|g| g.part == Part::Words && g.moved);
            if let (true, Some(at), Some(clip)) = (held, st.p.captions.place, st.clip_now()) {
                // What it sticks to, across all of what it can take.
                let r = of(render::safe(&st.p, clip));
                let stuck = |v: f32| [0.0, 0.5, 1.0].contains(&v);
                let line = |x, y, w: f32, h: f32| {
                    at_place(ui::row(vec![]).with(|s| (s.width, s.height, s.background) = (Some(w), Some(h), Some(kit::accent()))), x, y)
                };
                if stuck(at[0]) {
                    layers.push(line(r[0] + r[2] * at[0] - at[0], r[1], 1.0, r[3]));
                }
                if stuck(at[1]) {
                    layers.push(line(r[0], r[1] + r[3] * at[1] - at[1], r[2], 1.0));
                }
            }
            // Around what is behind the letters, which is dark: a dark accent
            // is not seen on it.
            const OFF: f32 = 4.0;
            let (all, size) = (of([0.0, 0.0, 1.0, 1.0]), if st.p.captions.size > 0.0 { st.p.captions.size } else { 0.045 });
            let b = of(b);
            layers.push(outline([b[0] - OFF, b[1] - OFF, b[2] + 2.0 * OFF, b[3] + 2.0 * OFF], 0.34 * size * all[2].min(all[3]) + OFF, kit::accent()));
        }
        if st.sel == Sel::None && st.tab == Tab::Camera && st.panel {
            if let Some(b) = st.webcam(&st.seen()) {
                let c = corner(&st.p, b);
                let c = of([c.0, c.1, 0.0, 0.0]);
                let b = of(b);
                if geo::piece(&st.p, st.clip_now()).is_some() {
                    layers.push(outline(b, st.p.frame.radius * fw.min(fh), kit::accent()));
                } else {
                    let round = if st.p.camera.shape == "circle" { b[2] / 2.0 } else { b[2].min(b[3]) * ROUNDED };
                    layers.push(outline(b, round, kit::accent()));
                    layers.push(dot(c[0], c[1]));
                }
            }
        }
    }
    if let Some(c) = st.hole() {
        layers.push(at_place(hole(st, c, [fw, fh]), fx, fy));
    }
    // Not a layer of its own: a drag is followed by its place in the tree, and
    // the layers come and go.
    let e = ui::overlay(layers).clipped().key("st_stage").with(|s| {
        s.width = Some(w);
        s.height = Some(h);
    });
    // What takes the pointer takes all of it: what is over a hole is pressed.
    if st.hole().is_some() { e } else { e.on_pointer(Msg::Stage).cursor(st.stage_cursor()) }
}

/// In place of the video that is not there: which, and the ways out.
fn hole(st: &Studio, c: &Clip, [w, h]: [f32; 2]) -> Element<Msg> {
    let dir = Path::new(&c.dir);
    // The recording itself, or the one it was brought from.
    let own = st.dir.as_deref() == Some(dir) || dir.extension().is_none_or(|e| e != crate::services::recorder::project::EXT);
    let name = if own { library::video(c).file_name().unwrap_or_default().to_string_lossy().into_owned() } else { library::name(dir) };
    let said = ui::text_with(tr("Falta “{}”", "“{}” is missing").replace("{}", &name), ui::Ellipsize::Middle, false, None).halign(Align::Center);
    let b = |icon, name, msg, key: &str| named_button(icon, name, 36.0, Look::Raised, Some(msg), key, "");
    let mut ways = vec![b(ic::FOLDER, tr("Buscar", "Find"), Msg::Choose(For::Clip(c.id)), "st_hole_find")];
    if st.p.timeline.iter().any(|x| x.clip != c.id) {
        ways.push(b(Action::Delete.icon(), tr("Quitar", "Remove"), Msg::Without(c.id), "st_hole_without"));
    }
    let inside = ui::column(vec![
        glyph(ic::VIDEO_FILE, 34.0).halign(Align::Center).with(|s| s.color = Some(kit::text3())),
        said.with(|s| s.max_width = Some((w - 40.0).max(60.0))),
        ui::row(ways).spacing(8.0).halign(Align::Center),
    ]);
    ui::column(vec![inside.spacing(12.0).halign(Align::Center).valign(Align::Center).expand(true)]).key("st_hole").with(|s| {
        s.width = Some(w);
        s.height = Some(h);
        s.radius = Radius::all(ROUND);
        s.background = Some(kit::bg());
        s.color = Some(kit::text());
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_piece_of_the_frame_is_the_same_as_the_whole() {
        let mut pm = Pixmap::new(60, 40).unwrap();
        for (i, px) in pm.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *px = [(i % 60 * 4) as u8, (i / 60 * 6) as u8, 90, 255];
        }
        let under = Color::rgb(20, 30, 40);
        for size in [(60, 40), (61, 39), (90, 60)] {
            let all = part_of(&pm, size, [0, 0, size.0, size.1], 8.0, under).unwrap();
            assert_eq!((&all.data()[..4], all.data()[3]), (&[20, 30, 40, 255][..], 255));
            assert_eq!(all.pixel(size.0 / 2, 0).map(|p| p.blue()), Some(90));
            for [x, y, w, h] in [[0, 0, 9, 9], [size.0 - 7, size.1 - 5, 7, 5], [12, 3, 20, 30]] {
                let some = part_of(&pm, size, [x, y, w, h], 8.0, under).unwrap();
                for j in 0..h {
                    for i in 0..w {
                        assert_eq!(some.pixel(i, j), all.pixel(x + i, y + j), "{size:?} {x} {y} {i} {j}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_picture_of_before_keeps_its_shape() {
        assert_eq!(kept(1.6, [800.0, 499.0]), [800.0, 499.0]);
        assert_eq!(kept(1.6, [450.0, 800.0]), [450.0, 281.0]);
        assert_eq!(kept(0.5, [800.0, 450.0]), [225.0, 450.0]);
    }

    #[test]
    fn a_caption_sticks_to_the_ends_and_the_middle() {
        let room = [0.02, 0.1, 0.96, 0.7];
        let at = |x: f32, y: f32, sticks| put([x, y, 0.36, 0.1], room, sticks);
        assert_eq!(at(0.32, 0.4, true), [0.5, 0.5]);
        assert_eq!(at(0.33, 0.41, true), [0.5, 0.5]);
        let low = at(0.6, 0.69, true);
        assert!((low[0] - 0.58 / 0.6).abs() < 1e-5 && low[1] == 1.0, "{low:?}");
        let free = at(0.33, 0.41, false);
        assert!(free[0] > 0.51 && free[1] > 0.51, "{free:?}");
        // Out of what it can take: at its edge. Wider than it: in its middle.
        assert_eq!(at(-3.0, 0.95, false), [0.0, 1.0]);
        assert_eq!(put([0.0, 0.3, 0.98, 0.1], room, true)[0], 0.5);
    }

    #[test]
    fn a_crop_stays_in_the_picture() {
        let c = [0.2, 0.2, 0.5, 0.5];
        let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5);
        assert!(near(cropped(c, Part::CropBox, 0.9, -0.9), [0.5, 0.0, 0.5, 0.5]));
        assert!(near(cropped(c, Part::CropEdge(-1, 1), -0.5, 0.1), [0.0, 0.2, 0.7, 0.6]));
        assert!(near(cropped(c, Part::CropEdge(1, 0), 9.0, 9.0), [0.2, 0.2, 0.8, 0.5]));
        // Never less than something to see.
        assert!(near(cropped(c, Part::CropEdge(-1, 0), 9.0, 0.0), [0.65, 0.2, 0.05, 0.5]));
    }
}
