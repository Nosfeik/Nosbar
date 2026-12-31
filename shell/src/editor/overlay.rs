//! Editing aids drawn on the canvas only (never exported): the text cursor,
//! the selection with its handles and the crop frame.

use tiny_skia::{FillRule, LineCap, PathBuilder, Pixmap, Stroke, Transform};

use super::annot::P;
use super::frame::{self, Rgba, R};
use super::pixels;
use super::render::{Job, View};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Overlay {
    /// Text being typed: the cursor's top (image pixels) and height.
    pub caret: Option<(P, f32)>,
    /// Box around the text being typed (image pixels).
    pub text_box: Option<R>,
    /// The selected annotation's box and its handles (image pixels).
    pub selection: Option<(R, Vec<P>)>,
    /// The crop being edited (fractions of the frame).
    pub crop: Option<R>,
}

/// Size of a handle, logical pixels.
pub const HANDLE: f32 = 12.0;
/// How far around a box its outline and handles paint, logical pixels.
pub const REACH: f32 = 14.0;
/// Space between a selected thing and its outline, logical pixels.
const GAP: f32 = 4.0;

fn map_rect(t: Transform, r: R) -> R {
    R::new(r.x * t.sx + t.tx, r.y * t.sy + t.ty, r.w * t.sx, r.h * t.sy)
}

fn outline(pm: &mut Pixmap, r: R, color: Rgba, width: f32, radius: f32) {
    if let Some(path) = frame::rrect(r, radius) {
        let s = Stroke { width, line_cap: LineCap::Butt, ..Default::default() };
        pm.stroke_path(&path, &frame::paint(color), &s, Transform::identity(), None);
    }
}

fn handle(pm: &mut Pixmap, c: P, accent: Rgba, ui: f32) {
    let dot = |pm: &mut Pixmap, r: f32, color: Rgba| {
        if let Some(path) = PathBuilder::from_circle(c.0, c.1, r * ui) {
            pm.fill_path(&path, &frame::paint(color), FillRule::Winding, Transform::identity(), None);
        }
    };
    dot(pm, HANDLE / 2.0 + 1.0, [0, 0, 0, 50]);
    dot(pm, HANDLE / 2.0, [255, 255, 255, 255]);
    dot(pm, HANDLE / 2.0 - 2.5, accent);
}

/// The handles of a crop rectangle (canvas pixels): corners, then edges.
pub fn crop_handles(r: R) -> [P; 8] {
    let (x0, y0, x1, y1) = (r.x, r.y, r.x + r.w, r.y + r.h);
    [(x0, y0), (x1, y0), (x1, y1), (x0, y1), (r.cx(), y0), (x1, r.cy()), (r.cx(), y1), (x0, r.cy())]
}

/// The crop (fractions of the frame) in canvas pixels.
pub fn crop_on_canvas(view: View, c: R, gw: f32, gh: f32) -> R {
    view.rect(R::new(c.x * gw, c.y * gh, c.w * gw, c.h * gh))
}

/// The frame of the crop: thin sides, thick corners and side marks.
fn crop_frame(pm: &mut Pixmap, r: R, ui: f32) {
    let mut thirds = PathBuilder::new();
    for i in 1..3 {
        let f = i as f32 / 3.0;
        thirds.move_to(r.x + r.w * f, r.y);
        thirds.line_to(r.x + r.w * f, r.y + r.h);
        thirds.move_to(r.x, r.y + r.h * f);
        thirds.line_to(r.x + r.w, r.y + r.h * f);
    }
    if let Some(path) = thirds.finish() {
        let s = Stroke { width: ui, ..Default::default() };
        pm.stroke_path(&path, &frame::paint([255, 255, 255, 90]), &s, Transform::identity(), None);
    }
    outline(pm, r, [255, 255, 255, 200], 1.5 * ui, 0.0);
    // Marks sit just outside, so they never cover what is kept.
    let (w, o) = (3.5 * ui, 1.75 * ui);
    let len = (18.0 * ui).min(r.w / 3.0).min(r.h / 3.0);
    let mut marks = PathBuilder::new();
    for (x, y, sx, sy) in [(r.x, r.y, 1.0, 1.0), (r.x + r.w, r.y, -1.0, 1.0), (r.x + r.w, r.y + r.h, -1.0, -1.0), (r.x, r.y + r.h, 1.0, -1.0)] {
        let (x, y) = (x - o * sx, y - o * sy);
        marks.move_to(x + len * sx, y);
        marks.line_to(x, y);
        marks.line_to(x, y + len * sy);
    }
    for (x, y, dx, dy) in [
        (r.cx(), r.y - o, 1.0, 0.0),
        (r.cx(), r.y + r.h + o, 1.0, 0.0),
        (r.x - o, r.cy(), 0.0, 1.0),
        (r.x + r.w + o, r.cy(), 0.0, 1.0),
    ] {
        let half = len / 2.0;
        marks.move_to(x - half * dx, y - half * dy);
        marks.line_to(x + half * dx, y + half * dy);
    }
    if let Some(path) = marks.finish() {
        let s = Stroke { width: w, line_cap: LineCap::Round, line_join: tiny_skia::LineJoin::Round, ..Default::default() };
        pm.stroke_path(&path, &frame::paint([255, 255, 255, 255]), &s, Transform::identity(), None);
    }
}

pub fn draw(pm: &mut Pixmap, job: &Job, view: View) {
    let o = &job.overlay;
    let ui = job.ui_scale;
    let t = view.transform().pre_concat(job.doc_to_frame());
    if let Some(r) = o.text_box {
        outline(pm, map_rect(t, r).grown(6.0 * ui), job.accent, 1.5 * ui, 5.0 * ui);
    }
    if let Some((top, h)) = o.caret {
        let r = map_rect(t, R::new(top.0, top.1, 0.0, h));
        if let Some(rect) = tiny_skia::Rect::from_xywh(r.x - ui, r.y, 2.0 * ui, r.h.max(2.0)) {
            pm.fill_rect(rect, &frame::paint(job.accent), Transform::identity(), None);
        }
    }
    if let Some((r, handles)) = &o.selection {
        // Lines and boxes show their handles; the rest, an outline.
        if handles.len() != 2 {
            let gap = if handles.is_empty() { GAP * ui } else { 0.0 };
            outline(pm, map_rect(t, *r).grown(gap), job.accent, 1.5 * ui, gap);
        }
        for h in handles {
            handle(pm, (h.0 * t.sx + t.tx, h.1 * t.sy + t.ty), job.accent, ui);
        }
    }
    if let Some(c) = o.crop {
        let r = crop_on_canvas(view, c, job.geom.w, job.geom.h);
        pixels::dim(pm, r, 0.6);
        crop_frame(pm, r, ui);
    }
}
