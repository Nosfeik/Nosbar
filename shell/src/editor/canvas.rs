//! The pointer on the canvas: drawing, picking and moving what is there,
//! cropping, zoom and pan; and the strip with the gradient's colors.

use std::time::{Duration, Instant};

use super::annot::{Annot, Handle, Shape, P};
use super::app::{now, Editor, Slot, TextEdit};
use super::frame::R;
use super::history::Scene;
use super::overlay;
use super::picker::Target;
use super::render::{self, Room, View};
use super::tools::Tool;
use crate::ui::transition::{self, lerp, Motion};
use crate::ui::{Cursor, Effect, Pointer, PointerPhase, ScrollDir};

/// How long a zoom with the wheel or the keys takes.
const GLIDE_MS: u32 = 150;

/// Zoom and pan. They glide to `zoom` and `pan`; what follows the fingers
/// is there at once.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// 1 shows the whole picture.
    pub zoom: f32,
    /// Canvas pixels.
    pub pan: P,
    from: Option<(Instant, f32, P)>,
}

impl Default for Camera {
    fn default() -> Self {
        Self { zoom: 1.0, pan: (0.0, 0.0), from: None }
    }
}

impl Camera {
    fn progress(&self) -> Option<f32> {
        let (start, _, _) = self.from?;
        let dur = Duration::from_millis(u64::from(transition::scaled_ms(GLIDE_MS)));
        Some(transition::progress(start, Duration::ZERO, dur, now()))
    }

    pub fn moving(&self) -> bool {
        self.progress().is_some_and(|p| p < 1.0)
    }

    /// Zoom and pan to show now. Both go together, so the point a zoom
    /// holds on to never moves.
    pub fn at(&self) -> (f32, P) {
        match (self.progress(), self.from) {
            (Some(p), Some((_, zoom, pan))) if p < 1.0 => {
                (lerp(zoom, self.zoom, p), (lerp(pan.0, self.pan.0, p), lerp(pan.1, self.pan.1, p)))
            }
            _ => (self.zoom, self.pan),
        }
    }

    /// Start going from what is shown to where it is told next.
    fn go(&mut self, smooth: bool) {
        let (zoom, pan) = self.at();
        self.from = (smooth && transition::motion() == Motion::Full).then(|| (now(), zoom, pan));
    }
}

/// The crop being edited (Ctrl+R), like Gradia's crop overlay.
#[derive(Clone, Debug, PartialEq)]
pub struct CropEdit {
    /// Fractions of the frame.
    pub rect: R,
    /// Width over height in pixels; 0 = free.
    pub aspect: f32,
    drag: Option<CropDrag>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct CropDrag {
    /// Index in `overlay::crop_handles`; `None` moves the whole crop.
    handle: Option<usize>,
    /// Where the drag began (frame pixels) and the crop then.
    start: P,
    rect: R,
}

/// Gradia's crop ratios: free, square, 4:3, 3:2, 5:4, 16:9.
pub const CROP_ASPECTS: [f32; 6] = [0.0, 1.0, 4.0 / 3.0, 3.0 / 2.0, 5.0 / 4.0, 16.0 / 9.0];

/// Smallest crop side, in frame pixels.
const CROP_MIN: f32 = 16.0;

/// Moving or resizing the selected annotation.
#[derive(Clone, Debug)]
pub struct SelDrag {
    handle: Option<Handle>,
    last: P,
    before: Scene,
}

/// Dragging a color of the gradient.
#[derive(Clone, Copy, Debug)]
pub struct StopDrag {
    at: usize,
    from: f32,
    moved: bool,
}

/// Room at the ends of the gradient strip for half a color handle, logical.
pub const STRIP_PAD: f32 = 12.0;

/// `r` (fractions) after dragging `handle` (or all of it) by (dx, dy)
/// fractions; `aspect` is width over height in pixels of a `gw`x`gh` frame.
pub fn crop_drag(r: R, handle: Option<usize>, dx: f32, dy: f32, aspect: f32, gw: f32, gh: f32) -> R {
    let Some(h) = handle else {
        let x = (r.x + dx).clamp(0.0, (1.0 - r.w).max(0.0));
        let y = (r.y + dy).clamp(0.0, (1.0 - r.h).max(0.0));
        return R::new(x, y, r.w, r.h);
    };
    let (min_w, min_h) = ((CROP_MIN / gw.max(1.0)).min(1.0), (CROP_MIN / gh.max(1.0)).min(1.0));
    let (mut x0, mut y0, mut x1, mut y1) = (r.x, r.y, r.x + r.w, r.y + r.h);
    // Handles: 0 NW, 1 NE, 2 SE, 3 SW, 4 N, 5 E, 6 S, 7 W.
    let (left, right, top, bottom) = (matches!(h, 0 | 3 | 7), matches!(h, 1 | 2 | 5), matches!(h, 0 | 1 | 4), matches!(h, 2 | 3 | 6));
    if left {
        x0 = (x0 + dx).clamp(0.0, (x1 - min_w).max(0.0));
    }
    if right {
        x1 = (x1 + dx).clamp((x0 + min_w).min(1.0), 1.0);
    }
    if top {
        y0 = (y0 + dy).clamp(0.0, (y1 - min_h).max(0.0));
    }
    if bottom {
        y1 = (y1 + dy).clamp((y0 + min_h).min(1.0), 1.0);
    }
    if aspect <= 0.0 {
        return R::new(x0, y0, x1 - x0, y1 - y0);
    }
    // Width over height in fractions.
    let ratio = aspect * gh / gw.max(1.0);
    // Where it grows from: the opposite side, or the middle (sx/sy 0).
    let (sx, ax) = if left { (-1.0, r.x + r.w) } else if right { (1.0, r.x) } else { (0.0, r.cx()) };
    let (sy, ay) = if top { (-1.0, r.y + r.h) } else if bottom { (1.0, r.y) } else { (0.0, r.cy()) };
    let (mut w, mut h) = (x1 - x0, y1 - y0);
    if sx == 0.0 {
        w = h * ratio;
    } else if sy == 0.0 {
        h = w / ratio;
    } else if w / h > ratio {
        w = h * ratio;
    } else {
        h = w / ratio;
    }
    let room = |s: f32, a: f32| if s > 0.0 { 1.0 - a } else if s < 0.0 { a } else { 2.0 * a.min(1.0 - a) };
    let (max_w, max_h) = (room(sx, ax), room(sy, ay));
    if w > max_w {
        w = max_w;
        h = w / ratio;
    }
    if h > max_h {
        h = max_h;
        w = h * ratio;
    }
    let place = |s: f32, a: f32, len: f32| if s > 0.0 { a } else if s < 0.0 { a - len } else { a - len / 2.0 };
    R::new(place(sx, ax, w), place(sy, ay, h), w, h)
}

/// The biggest crop of `aspect` inside `r`, centered on it.
pub fn crop_fit(r: R, aspect: f32, gw: f32, gh: f32) -> R {
    if aspect <= 0.0 {
        return r;
    }
    let ratio = aspect * gh / gw.max(1.0);
    let (mut w, mut h) = (r.w, r.w / ratio);
    if h > r.h {
        h = r.h;
        w = h * ratio;
    }
    R::new(r.cx() - w / 2.0, r.cy() - h / 2.0, w, h)
}

/// The handle of `pts` under (x, y), `grab` pixels around it.
fn grabbed(pts: impl IntoIterator<Item = P>, x: f32, y: f32, grab: f32) -> Option<usize> {
    let near = pts.into_iter().enumerate().map(|(i, p)| (i, (p.0 - x).hypot(p.1 - y)));
    near.filter(|(_, d)| *d <= grab).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
}

fn handle_cursor(h: Handle) -> Cursor {
    match h {
        Handle::N | Handle::S => Cursor::Ns,
        Handle::E | Handle::W => Cursor::Ew,
        Handle::NW | Handle::SE => Cursor::Nwse,
        Handle::NE | Handle::SW => Cursor::Nesw,
        Handle::Start | Handle::End => Cursor::Move,
    }
}

const CROP_CURSORS: [Cursor; 8] =
    [Cursor::Nwse, Cursor::Nesw, Cursor::Nwse, Cursor::Nesw, Cursor::Ns, Cursor::Ew, Cursor::Ns, Cursor::Ew];

impl Editor {
    /// The canvas as it was last painted.
    pub(super) fn room(&self) -> Room {
        let (w, h) = self.cache.lock().map(|c| c.size).unwrap_or((0, 0));
        Room::new(w as f32, h as f32, self.ui.get())
    }

    /// The view shown now on a `w`x`h` canvas.
    pub fn view_at(&self, w: f32, h: f32) -> View {
        let (zoom, pan) = self.cam.at();
        let v = View::fit(Room::new(w, h, self.ui.get()), self.shown(), zoom, pan);
        if self.cam.moving() { v } else { v.snapped(self.shown()) }
    }

    /// Image coordinates of canvas point (x, y).
    pub fn to_doc(&self, x: f32, y: f32, w: f32, h: f32) -> P {
        let (fx, fy) = self.view_at(w, h).to_frame(x, y);
        (fx - self.geom.content.cx(), fy - self.geom.content.cy())
    }

    /// Canvas point of image point `p`.
    fn on_canvas(&self, view: &View, p: P) -> P {
        view.to_canvas(p.0 + self.geom.content.cx(), p.1 + self.geom.content.cy())
    }

    // ------------------------------------------------------------ zoom

    /// Go to `zoom`, keeping canvas point (px, py) still.
    fn zoom_at(&mut self, zoom: f32, (px, py): P, room: Room, smooth: bool) {
        let shown = self.shown();
        let (z, pan) = self.cam.at();
        let (fx, fy) = View::fit(room, shown, z, pan).to_frame(px, py);
        self.cam.go(smooth);
        let zoom = zoom.clamp(render::ZOOM_MIN, room.zoom_max(shown));
        self.cam.zoom = if (zoom - 1.0).abs() < 0.02 { 1.0 } else { zoom };
        let (cx, cy) = View::fit(room, shown, self.cam.zoom, (0.0, 0.0)).to_canvas(fx, fy);
        self.cam.pan = (px - cx, py - cy);
        self.clamp_pan(room);
        self.redraw();
    }

    /// The middle of where the picture is shown.
    fn middle(room: Room) -> P {
        (room.w / 2.0, room.margin + (room.h - room.margin - room.dock) / 2.0)
    }

    pub(super) fn zoom_middle(&mut self, factor: f32) {
        let room = self.room();
        self.zoom_at(self.cam.zoom * factor, Self::middle(room), room, true);
    }

    pub(super) fn zoom_to(&mut self, zoom: f32, smooth: bool) {
        let room = self.room();
        self.zoom_at(zoom, Self::middle(room), room, smooth);
    }

    /// Keep part of the image on the canvas.
    fn clamp_pan(&mut self, room: Room) {
        if self.cam.zoom <= 1.0 {
            self.cam.pan = (0.0, 0.0);
            return;
        }
        let r = View::fit(room, self.shown(), self.cam.zoom, self.cam.pan).rect(self.shown());
        let m = room.margin * 3.0;
        let keep = |lo: f32, len: f32, max: f32| if lo + len < m { m - lo - len } else if lo > max - m { max - m - lo } else { 0.0 };
        self.cam.pan.0 += keep(r.x, r.w, room.w);
        self.cam.pan.1 += keep(r.y, r.h, room.h - room.dock);
    }

    pub(super) fn pan_by(&mut self, dx: f32, dy: f32, smooth: bool) {
        self.cam.go(smooth);
        self.cam.pan.0 += dx;
        self.cam.pan.1 += dy;
        self.clamp_pan(self.room());
        self.redraw();
    }

    // ------------------------------------------------------------ crop

    pub(super) fn crop_start(&mut self) {
        self.commit_text();
        self.drawing = None;
        self.picker = None;
        self.menu = false;
        self.select(None);
        let rect = self.scene.crop.unwrap_or(R::new(0.1, 0.1, 0.8, 0.8));
        self.crop = Some(CropEdit { rect, aspect: 0.0, drag: None });
        self.cam = Camera::default();
        if self.crop_aspect > 0.0 {
            self.crop_set_aspect(self.crop_aspect);
        }
        self.redraw();
    }

    pub(super) fn crop_set_aspect(&mut self, a: f32) {
        let (gw, gh) = (self.geom.w, self.geom.h);
        if let Some(ce) = &mut self.crop {
            ce.aspect = a;
            ce.rect = crop_fit(ce.rect, a, gw, gh);
            self.crop_aspect = a;
            self.redraw();
        }
    }

    pub(super) fn crop_apply(&mut self) {
        let Some(ce) = self.crop.take() else { return };
        let r = ce.rect;
        let full = r.x <= 1e-3 && r.y <= 1e-3 && r.w >= 0.999 && r.h >= 0.999;
        let new = if full { None } else { Some(r) };
        if new != self.scene.crop {
            self.checkpoint();
            self.scene.crop = new;
        }
        self.cam = Camera::default();
        self.redraw();
    }

    pub(super) fn crop_back(&mut self) {
        if self.crop.take().is_some() {
            self.cam = Camera::default();
            self.redraw();
        }
    }

    fn crop_pointer(&mut self, p: &Pointer) {
        let view = self.view_at(p.w, p.h);
        let (gw, gh) = (self.geom.w, self.geom.h);
        let grab = overlay::HANDLE * 1.5 * self.ui.get();
        let Some(ce) = &mut self.crop else { return };
        match p.phase {
            PointerPhase::Down if p.button == 1 => {
                let on = overlay::crop_on_canvas(view, ce.rect, gw, gh);
                let handle = grabbed(overlay::crop_handles(on), p.x, p.y, grab);
                if handle.is_some() || on.contains(p.x, p.y) {
                    ce.drag = Some(CropDrag { handle, start: view.to_frame(p.x, p.y), rect: ce.rect });
                }
            }
            PointerPhase::Move => {
                if let Some(d) = ce.drag {
                    let (fx, fy) = view.to_frame(p.x, p.y);
                    let (dx, dy) = ((fx - d.start.0) / gw.max(1.0), (fy - d.start.1) / gh.max(1.0));
                    ce.rect = crop_drag(d.rect, d.handle, dx, dy, ce.aspect, gw, gh);
                    self.redraw();
                }
            }
            PointerPhase::Up if p.button == 1 => ce.drag = None,
            _ => {}
        }
    }

    // ------------------------------------------------------------ select

    /// Slack around things, in image pixels.
    fn slack(&self, view: &View) -> f32 {
        4.0 * self.ui.get() / view.s.max(1e-3)
    }

    fn selected_handle(&self, view: &View, x: f32, y: f32) -> Option<Handle> {
        let hs = self.scene.annots.get(self.selected?)?.handles();
        let i = grabbed(hs.iter().map(|h| self.on_canvas(view, h.1)), x, y, overlay::HANDLE * self.ui.get())?;
        Some(hs[i].0)
    }

    /// The annotation at `doc`; the selected one first.
    fn hit(&self, doc: P, tol: f32) -> Option<usize> {
        let unit = self.unit();
        let on = |a: &Annot| a.bounds(unit).grown(tol).contains(doc.0, doc.1);
        let top = self.selected.filter(|i| self.scene.annots.get(*i).is_some_and(on));
        top.or_else(|| self.scene.annots.iter().rposition(|a| a.hit(doc, unit, tol)))
    }

    /// Select tool: pick, move and resize annotations; a double click on a
    /// text edits it.
    fn select_down(&mut self, doc: P, p: &Pointer) {
        let view = self.view_at(p.w, p.h);
        let ui = self.ui.get();
        let time = Instant::now();
        let double = self
            .last_click
            .is_some_and(|(t, q)| time.duration_since(t).as_millis() < 400 && (q.0 - p.x).abs() < 6.0 * ui && (q.1 - p.y).abs() < 6.0 * ui);
        self.last_click = Some((time, (p.x, p.y)));
        let handle = self.selected_handle(&view, p.x, p.y);
        if handle.is_none() {
            let hit = self.hit(doc, self.slack(&view));
            self.select(hit);
            let text = hit.filter(|_| double).filter(|i| matches!(self.scene.annots[*i].shape, Shape::Text { .. }));
            if let Some(i) = text {
                return self.edit_text(i, Some(doc));
            }
        }
        if self.selected.is_some() {
            self.sel_drag = Some(SelDrag { handle, last: doc, before: self.scene.clone() });
        }
    }

    fn select_move(&mut self, doc: P) {
        let unit = self.unit();
        let Some(i) = self.selected.filter(|i| *i < self.scene.annots.len()) else { return };
        let Some(d) = &mut self.sel_drag else { return };
        let a = &mut self.scene.annots[i];
        let before = a.painted(unit);
        match d.handle {
            Some(h) => a.drag_handle(h, doc),
            None => a.translate(doc.0 - d.last.0, doc.1 - d.last.1),
        }
        d.last = doc;
        let r = a.painted(unit).union(&before);
        self.touch(r);
    }

    fn select_up(&mut self) {
        if let Some(d) = self.sel_drag.take() {
            if d.before != self.scene {
                self.hist.push(d.before);
                self.step = None;
                self.dirty = true;
            }
        }
    }

    // ------------------------------------------------------------ text

    /// Type in text `i` again, from `at` (image pixels) or its end.
    fn edit_text(&mut self, i: usize, at: Option<P>) {
        let Some(Annot { shape: Shape::Text { at: from, text }, opts }) = self.scene.annots.get(i).cloned() else { return };
        let caret = text.len();
        let mut te = TextEdit { at: from, text, caret, index: Some(i), opts };
        if let Some(p) = at {
            te.caret = self.caret_at(&te, p);
        }
        self.selected = None;
        self.text = Some(te);
        self.redraw();
    }

    fn start_text(&mut self, p: P) {
        let unit = self.unit();
        let hit = self.scene.annots.iter().rposition(|a| matches!(a.shape, Shape::Text { .. }) && a.hit(p, unit, 2.0 * unit));
        match hit {
            Some(i) => self.edit_text(i, Some(p)),
            None => {
                self.text = Some(TextEdit { at: p, text: String::new(), caret: 0, index: None, opts: self.tools.get(Tool::Text) });
                self.redraw();
            }
        }
    }

    /// A press on the text being typed moves its caret.
    fn press_text(&mut self, doc: P) -> bool {
        let Some(te) = &self.text else { return false };
        let a = Annot { shape: Shape::Text { at: te.at, text: te.text.clone() }, opts: te.opts };
        let unit = self.unit();
        if te.text.is_empty() || !a.hit(doc, unit, 4.0 * unit) {
            return false;
        }
        let caret = self.caret_at(te, doc);
        if let Some(te) = &mut self.text {
            te.caret = caret;
        }
        self.redraw();
        true
    }

    // ------------------------------------------------------------ draw

    /// Shift: lines snap to horizontal/vertical, boxes become squares.
    fn shaped(&self, tool: Tool, a: P, mut b: P, shift: bool) -> Shape {
        if shift {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            match tool {
                Tool::Line | Tool::Arrow => {
                    if dx.abs() > dy.abs() {
                        b.1 = a.1;
                    } else {
                        b.0 = a.0;
                    }
                }
                _ => {
                    let s = dx.abs().max(dy.abs());
                    b = (a.0 + s * dx.signum(), a.1 + s * dy.signum());
                }
            }
        }
        match tool {
            Tool::Line => Shape::Line(a, b),
            Tool::Arrow => Shape::Arrow(a, b),
            Tool::Rect => Shape::Rect(a, b),
            Tool::Oval => Shape::Oval(a, b),
            _ => Shape::Censor(a, b),
        }
    }

    fn draw_down(&mut self, p: P, shift: bool) {
        let tool = self.tools.tool;
        let opts = self.tools.get(tool);
        self.drag_start = p;
        self.stroke = vec![p];
        let shape = match tool {
            Tool::Pen => Shape::Pen(vec![p]),
            Tool::Highlighter => Shape::Highlight(vec![p]),
            Tool::Line | Tool::Arrow | Tool::Rect | Tool::Oval | Tool::Censor => self.shaped(tool, p, p, shift),
            Tool::Number => {
                self.checkpoint();
                let a = Annot { shape: Shape::Number(p), opts };
                self.touch(a.painted(self.unit()));
                self.scene.annots.push(a);
                return;
            }
            Tool::Select | Tool::Text => return,
        };
        let a = Annot { shape, opts };
        self.touch(a.painted(self.unit()));
        self.drawing = Some(a);
    }

    fn draw_move(&mut self, p: P, shift: bool, min_step: f32) {
        let unit = self.unit();
        let tool = self.tools.tool;
        let Some(mut d) = self.drawing.take() else { return };
        let mut changed = None;
        match &mut d.shape {
            Shape::Pen(v) | Shape::Highlight(v) => {
                let last = *self.stroke.last().unwrap_or(&p);
                if (p.0 - last.0).hypot(p.1 - last.1) < min_step {
                    self.drawing = Some(d);
                    return;
                }
                self.stroke.push(p);
                let first = self.stroke[0];
                // Gradia: Shift makes the highlighter a straight horizontal
                // stroke.
                let straight = tool == Tool::Highlighter && shift;
                if !straight && v.len() + 1 == self.stroke.len() {
                    // One more point: only the end of the stroke moves.
                    v.push(p);
                    let tail = Annot { shape: Shape::Pen(v[v.len().saturating_sub(4)..].to_vec()), opts: d.opts };
                    changed = Some(tail.painted(unit).grown(d.width(unit)));
                } else {
                    changed = Some(d.painted(unit));
                    let v = if straight { vec![first, (p.0, first.1)] } else { self.stroke.clone() };
                    d.shape = if tool == Tool::Highlighter { Shape::Highlight(v) } else { Shape::Pen(v) };
                    changed = changed.map(|r| r.union(&d.painted(unit)));
                }
            }
            _ => {
                let before = d.painted(unit);
                d.shape = self.shaped(tool, self.drag_start, p, shift);
                changed = changed.or(Some(before.union(&d.painted(unit))));
            }
        }
        self.drawing = Some(d);
        if let Some(r) = changed {
            self.touch(r);
        }
    }

    fn draw_up(&mut self) {
        let Some(d) = self.drawing.take() else { return };
        let unit = self.unit();
        self.touch(d.painted(unit));
        let keep = match &d.shape {
            Shape::Line(a, b) | Shape::Arrow(a, b) | Shape::Rect(a, b) | Shape::Oval(a, b) | Shape::Censor(a, b) => {
                (b.0 - a.0).hypot(b.1 - a.1) > 2.0 * unit
            }
            _ => true,
        };
        if keep {
            self.checkpoint();
            self.scene.annots.push(d);
        }
    }

    // ------------------------------------------------------------ pointer

    /// The pointer's shape over the canvas.
    pub fn cursor(&self) -> Cursor {
        if self.pan_from.is_some() {
            return Cursor::Grabbing;
        }
        if self.space {
            return Cursor::Grab;
        }
        let Some((x, y)) = self.hover else { return Cursor::Default };
        let room = self.room();
        let view = self.view_at(room.w, room.h);
        if let Some(ce) = &self.crop {
            let on = overlay::crop_on_canvas(view, ce.rect, self.geom.w, self.geom.h);
            let handle = match ce.drag {
                Some(d) => d.handle,
                None => grabbed(overlay::crop_handles(on), x, y, overlay::HANDLE * 1.5 * self.ui.get()),
            };
            return match handle {
                Some(h) => CROP_CURSORS[h],
                None if ce.drag.is_some() || on.contains(x, y) => Cursor::Move,
                None => Cursor::Default,
            };
        }
        match self.tools.tool {
            Tool::Select => {
                let drag = self.sel_drag.as_ref();
                let handle = drag.map_or_else(|| self.selected_handle(&view, x, y), |d| d.handle);
                if let Some(h) = handle {
                    return handle_cursor(h);
                }
                let (fx, fy) = view.to_frame(x, y);
                let doc = (fx - self.geom.content.cx(), fy - self.geom.content.cy());
                if drag.is_some() || self.hit(doc, self.slack(&view)).is_some() { Cursor::Move } else { Cursor::Default }
            }
            t => {
                let (fx, fy) = view.to_frame(x, y);
                match self.shown().contains(fx, fy) {
                    true if t == Tool::Text => Cursor::Text,
                    true => Cursor::Crosshair,
                    false => Cursor::Default,
                }
            }
        }
    }

    pub(super) fn pointer(&mut self, p: Pointer) -> Vec<Effect> {
        if self.confirm.is_some() || self.empty {
            return Vec::new();
        }
        self.hover = (p.phase != PointerPhase::Leave).then_some((p.x, p.y));
        let room = Room::new(p.w, p.h, self.ui.get());
        // Moving the picture: the middle button, or the space bar.
        match p.phase {
            PointerPhase::Down if p.button == 2 || self.space => {
                self.pan_from = Some((p.x, p.y));
                return Vec::new();
            }
            PointerPhase::Move if self.pan_from.is_some() => {
                let (lx, ly) = self.pan_from.replace((p.x, p.y)).unwrap_or((p.x, p.y));
                self.pan_by(p.x - lx, p.y - ly, false);
                return Vec::new();
            }
            PointerPhase::Up if self.pan_from.take().is_some() => return Vec::new(),
            PointerPhase::Down => {
                // A press on the canvas puts away what floats over it.
                self.picker = None;
                self.menu = false;
                self.sheet = false;
            }
            PointerPhase::Pinch(k) => {
                self.zoom_at(self.cam.zoom * k, (p.x, p.y), room, false);
                return Vec::new();
            }
            PointerPhase::Pan(dx, dy) => {
                if p.control() {
                    let k = (dy / (200.0 * self.ui.get())).exp();
                    self.zoom_at(self.cam.zoom * k, (p.x, p.y), room, false);
                } else {
                    self.pan_by(dx, dy, false);
                }
                return Vec::new();
            }
            PointerPhase::Scroll(dir) => {
                self.wheel(dir == ScrollDir::Up, &p, room);
                return Vec::new();
            }
            _ => {}
        }
        if self.crop.is_some() {
            self.crop_pointer(&p);
            return Vec::new();
        }
        let doc = self.to_doc(p.x, p.y, p.w, p.h);
        match p.phase {
            PointerPhase::Down if p.button == 1 => {
                if self.press_text(doc) {
                    return Vec::new();
                }
                self.commit_text();
                if self.tools.tool == Tool::Select {
                    self.select_down(doc, &p);
                    return Vec::new();
                }
                // Only on the picture.
                let (fx, fy) = self.view_at(p.w, p.h).to_frame(p.x, p.y);
                if !self.shown().contains(fx, fy) {
                    return Vec::new();
                }
                if self.tools.tool == Tool::Text {
                    self.start_text(doc);
                } else {
                    self.draw_down(doc, p.shift());
                }
            }
            PointerPhase::Move if self.sel_drag.is_some() => self.select_move(doc),
            PointerPhase::Move if self.drawing.is_some() => {
                let step = 1.5 / self.view_at(p.w, p.h).s;
                self.draw_move(doc, p.shift(), step);
            }
            PointerPhase::Up if p.button == 1 && self.sel_drag.is_some() => self.select_up(),
            PointerPhase::Up if p.button == 1 => self.draw_up(),
            _ => {}
        }
        Vec::new()
    }

    fn wheel(&mut self, up: bool, p: &Pointer, room: Room) {
        let sign = if up { 1.0 } else { -1.0 };
        if p.control() {
            let k = if up { 1.2 } else { 1.0 / 1.2 };
            self.zoom_at(self.cam.zoom * k, (p.x, p.y), room, true);
        } else if self.cam.zoom > 1.0 || self.crop.is_some() {
            let step = 60.0 * self.ui.get() * sign;
            if p.shift() {
                self.pan_by(step, 0.0, true);
            } else {
                self.pan_by(0.0, step, true);
            }
        } else if !p.shift() {
            // Gradia: the wheel changes the tool's size.
            let (tool, o) = self.option_target();
            if let Some((_, _, step)) = tool.sizes() {
                let v = tool.snap(o.size + sign * step);
                self.set_option(|o| o.size = v);
            }
        }
    }

    // ------------------------------------------------------------ gradient

    /// The gradient strip: a press on a color picks it up, elsewhere it adds
    /// one; letting go without moving opens its color.
    pub(super) fn strip(&mut self, p: Pointer) {
        let pad = STRIP_PAD * self.ui.get();
        let len = (p.w - 2.0 * pad).max(1.0);
        let t = ((p.x - pad) / len).clamp(0.0, 1.0);
        match p.phase {
            PointerPhase::Down if p.button == 1 => {
                let at = |s: &(f32, [u8; 4])| (pad + s.0 * len, p.y);
                let stops = &mut self.frame.gradient;
                let hit = grabbed(stops.stops.iter().map(at), p.x, p.y, pad);
                let new = hit.is_none();
                if let Some(at) = hit.or_else(|| stops.add_stop(t)) {
                    self.stop_drag = Some(StopDrag { at, from: p.x, moved: new });
                    self.picker = None;
                    if new {
                        self.frame_changed();
                        self.open_stop(at);
                    }
                }
            }
            PointerPhase::Move => {
                let Some(mut d) = self.stop_drag else { return };
                if !d.moved && (p.x - d.from).abs() < 3.0 * self.ui.get() {
                    return;
                }
                d.moved = true;
                d.at = self.frame.gradient.move_stop(d.at, t);
                self.stop_drag = Some(d);
                self.picker = None;
                self.frame_changed();
            }
            PointerPhase::Up => {
                if let Some(d) = self.stop_drag.take().filter(|d| !d.moved) {
                    self.open_stop(d.at);
                }
            }
            _ => {}
        }
    }

    /// The color of the gradient being moved.
    pub fn stop_held(&self) -> Option<usize> {
        self.stop_drag.map(|d| d.at)
    }

    fn open_stop(&mut self, i: usize) {
        self.picker = None;
        self.open_picker(Target::Stop(i));
    }

    /// The color of the current tool the options bar opens first.
    pub fn slots(tool: Tool) -> &'static [Slot] {
        match tool {
            Tool::Select | Tool::Censor => &[],
            Tool::Pen | Tool::Line | Tool::Arrow | Tool::Highlighter => &[Slot::Color],
            Tool::Rect | Tool::Oval => &[Slot::Color, Slot::Fill],
            Tool::Text | Tool::Number => &[Slot::Color, Slot::Fill, Slot::Outline],
        }
    }
}
