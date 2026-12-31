//! Annotations drawn over the framed image, like Gradia's drawing actions.
//! Coordinates are full-resolution image pixels with the origin at the
//! image's center; sizes are Gradia's (preview pixels) times `unit`.

use tiny_skia::{BlendMode, FillRule, LineCap, LineJoin, PathBuilder, Pixmap, Stroke, Transform};

use super::censor;
use super::frame::{self, Rgba, R};
use super::history::Turn;
use super::text;
use super::tools::{Opts, Tool};

pub type P = (f32, f32);

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Pen(Vec<P>),
    Highlight(Vec<P>),
    Line(P, P),
    Arrow(P, P),
    Rect(P, P),
    Oval(P, P),
    Censor(P, P),
    Number(P),
    Text { at: P, text: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Annot {
    pub shape: Shape,
    pub opts: Opts,
}

/// Resize handles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    Start,
    End,
    N,
    S,
    E,
    W,
    NE,
    NW,
    SE,
    SW,
}

const ARROW_HEAD: f32 = 3.0;
const ARROW_ANGLE: f32 = std::f32::consts::PI / 6.0;
/// Pango points to pixels (96 dpi).
pub const PT: f32 = 96.0 / 72.0;

fn norm(a: P, b: P) -> R {
    let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
    let (y0, y1) = (a.1.min(b.1), a.1.max(b.1));
    R::new(x0, y0, x1 - x0, y1 - y0)
}

fn dist_to_segment(p: P, a: P, b: P) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0) };
    let (cx, cy) = (a.0 + t * dx, a.1 + t * dy);
    ((p.0 - cx).powi(2) + (p.1 - cy).powi(2)).sqrt()
}

impl Annot {
    pub fn tool(&self) -> Tool {
        match self.shape {
            Shape::Pen(_) => Tool::Pen,
            Shape::Highlight(_) => Tool::Highlighter,
            Shape::Line(..) => Tool::Line,
            Shape::Arrow(..) => Tool::Arrow,
            Shape::Rect(..) => Tool::Rect,
            Shape::Oval(..) => Tool::Oval,
            Shape::Censor(..) => Tool::Censor,
            Shape::Number(_) => Tool::Number,
            Shape::Text { .. } => Tool::Text,
        }
    }

    /// Stroke width in image pixels.
    pub fn width(&self, unit: f32) -> f32 {
        let s = self.opts.size * unit;
        match self.shape {
            Shape::Line(..) | Shape::Arrow(..) => s * 1.75,
            Shape::Highlight(_) => s * 2.0,
            _ => s,
        }
    }

    pub fn number_radius(&self, unit: f32) -> f32 {
        self.opts.size * 2.0 * unit
    }

    fn text_layout(&self, unit: f32) -> Option<std::sync::Arc<text::Layout>> {
        match &self.shape {
            Shape::Text { text, .. } => Some(text::layout(text, self.opts.font, false, self.opts.size * PT * unit)),
            _ => None,
        }
    }

    /// What it covers, in image pixels.
    pub fn bounds(&self, unit: f32) -> R {
        let w = self.width(unit);
        let pts = |v: &[P], pad: f32| {
            let x0 = v.iter().map(|p| p.0).fold(f32::MAX, f32::min);
            let x1 = v.iter().map(|p| p.0).fold(f32::MIN, f32::max);
            let y0 = v.iter().map(|p| p.1).fold(f32::MAX, f32::min);
            let y1 = v.iter().map(|p| p.1).fold(f32::MIN, f32::max);
            R::new(x0 - pad, y0 - pad, x1 - x0 + 2.0 * pad, y1 - y0 + 2.0 * pad)
        };
        match &self.shape {
            Shape::Pen(v) | Shape::Highlight(v) if !v.is_empty() => pts(v, w / 2.0),
            Shape::Pen(_) | Shape::Highlight(_) => R::default(),
            Shape::Line(a, b) => pts(&[*a, *b], w / 2.0),
            Shape::Arrow(a, b) => pts(&[*a, *b], w / 2.0 + self.opts.size * unit * ARROW_HEAD * 1.75 * 0.5),
            Shape::Rect(a, b) | Shape::Oval(a, b) | Shape::Censor(a, b) => norm(*a, *b),
            Shape::Number(c) => {
                let r = self.number_radius(unit) + unit;
                R::new(c.0 - r, c.1 - r, 2.0 * r, 2.0 * r)
            }
            Shape::Text { at, .. } => {
                let l = self.text_layout(unit).expect("text");
                let (px, py) = (4.0 * unit, 2.0 * unit);
                R::new(at.0 - l.w / 2.0 - px, at.1 - l.h - py, l.w + 2.0 * px, l.h + 2.0 * py)
            }
        }
    }

    /// Everything it paints, in image pixels (`bounds` and its outlines).
    pub fn painted(&self, unit: f32) -> R {
        let extra = match self.shape {
            Shape::Text { .. } => self.opts.size / 7.0 * unit + 1.0,
            _ => 1.0,
        };
        self.bounds(unit).grown(extra)
    }

    /// Is image point `p` on it? `tol` is extra slack in image pixels.
    pub fn hit(&self, p: P, unit: f32, tol: f32) -> bool {
        let w = self.width(unit);
        match &self.shape {
            Shape::Pen(v) | Shape::Highlight(v) => {
                let reach = w / 2.0 + tol;
                match v.len() {
                    0 => false,
                    1 => dist_to_segment(p, v[0], v[0]) <= reach,
                    _ => v.windows(2).any(|s| dist_to_segment(p, s[0], s[1]) <= reach),
                }
            }
            Shape::Line(a, b) | Shape::Arrow(a, b) => dist_to_segment(p, *a, *b) <= w / 2.0 + tol + 5.0 * unit,
            Shape::Number(c) => ((p.0 - c.0).powi(2) + (p.1 - c.1).powi(2)).sqrt() <= self.number_radius(unit) + tol,
            _ => {
                self.bounds(unit).grown(tol).contains(p.0, p.1)
            }
        }
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        let mv = |p: &mut P| {
            p.0 += dx;
            p.1 += dy;
        };
        match &mut self.shape {
            Shape::Pen(v) | Shape::Highlight(v) => v.iter_mut().for_each(mv),
            Shape::Line(a, b) | Shape::Arrow(a, b) | Shape::Rect(a, b) | Shape::Oval(a, b) | Shape::Censor(a, b) => {
                mv(a);
                mv(b);
            }
            Shape::Number(c) => mv(c),
            Shape::Text { at, .. } => mv(at),
        }
    }

    /// Follow the picture as it turns or mirrors around its center. Text
    /// and numbers stay upright.
    pub fn turn(&mut self, t: Turn, unit: f32) {
        let half = self.text_layout(unit).map_or(0.0, |l| l.h / 2.0);
        let mv = |p: &mut P| *p = t.point(*p);
        match &mut self.shape {
            Shape::Pen(v) | Shape::Highlight(v) => v.iter_mut().for_each(mv),
            Shape::Line(a, b) | Shape::Arrow(a, b) | Shape::Rect(a, b) | Shape::Oval(a, b) | Shape::Censor(a, b) => {
                mv(a);
                mv(b);
            }
            Shape::Number(c) => mv(c),
            Shape::Text { at, .. } => {
                // It hangs from its bottom: turn its middle.
                let (x, y) = t.point((at.0, at.1 - half));
                *at = (x, y + half);
            }
        }
    }

    /// Where its resize handles are (image pixels).
    pub fn handles(&self) -> Vec<(Handle, P)> {
        match &self.shape {
            Shape::Line(a, b) | Shape::Arrow(a, b) => vec![(Handle::Start, *a), (Handle::End, *b)],
            Shape::Rect(a, b) | Shape::Oval(a, b) | Shape::Censor(a, b) => {
                let r = norm(*a, *b);
                let (x0, y0, x1, y1, cx, cy) = (r.x, r.y, r.x + r.w, r.y + r.h, r.cx(), r.cy());
                vec![
                    (Handle::NW, (x0, y0)),
                    (Handle::N, (cx, y0)),
                    (Handle::NE, (x1, y0)),
                    (Handle::E, (x1, cy)),
                    (Handle::SE, (x1, y1)),
                    (Handle::S, (cx, y1)),
                    (Handle::SW, (x0, y1)),
                    (Handle::W, (x0, cy)),
                ]
            }
            _ => Vec::new(),
        }
    }

    /// Move handle `h` to `p`.
    pub fn drag_handle(&mut self, h: Handle, p: P) {
        match &mut self.shape {
            Shape::Line(a, b) | Shape::Arrow(a, b) => match h {
                Handle::Start => *a = p,
                Handle::End => *b = p,
                _ => {}
            },
            Shape::Rect(a, b) | Shape::Oval(a, b) | Shape::Censor(a, b) => {
                let r = norm(*a, *b);
                let (mut x0, mut y0, mut x1, mut y1) = (r.x, r.y, r.x + r.w, r.y + r.h);
                match h {
                    Handle::N => y0 = p.1,
                    Handle::S => y1 = p.1,
                    Handle::E => x1 = p.0,
                    Handle::W => x0 = p.0,
                    Handle::NE => (x1, y0) = p,
                    Handle::NW => (x0, y0) = p,
                    Handle::SE => (x1, y1) = p,
                    Handle::SW => (x0, y1) = p,
                    _ => {}
                }
                *a = (x0, y0);
                *b = (x1, y1);
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------- drawing

fn stroke(width: f32, cap: LineCap) -> Stroke {
    Stroke { width: width.max(0.01), line_cap: cap, line_join: LineJoin::Round, ..Default::default() }
}

/// The smooth stroke through `v`, only what comes near `clip`: a long one
/// repainted as it grows costs what its last bit does.
fn pen_path(v: &[P], clip: Option<R>) -> Option<tiny_skia::Path> {
    let near = |pts: &[P]| {
        let Some(c) = clip else { return true };
        let out = |f: fn(&P) -> f32, lo: f32, hi: f32| pts.iter().all(|p| f(p) < lo) || pts.iter().all(|p| f(p) > hi);
        !(out(|p| p.0, c.x, c.x + c.w) || out(|p| p.1, c.y, c.y + c.h))
    };
    let mut pb = PathBuilder::new();
    let mut at = v[0];
    let mut open = false;
    let mut bit = |from: P, by: Option<P>, to: P| {
        let seen = match by {
            Some(c) => near(&[from, c, to]),
            None => near(&[from, to]),
        };
        if seen {
            if !open {
                pb.move_to(from.0, from.1);
            }
            match by {
                Some(c) => pb.quad_to(c.0, c.1, to.0, to.1),
                None => pb.line_to(to.0, to.1),
            }
        }
        open = seen;
    };
    let last = v[v.len() - 1];
    if v.len() > 2 {
        for w in v[1..].windows(2) {
            let mid = ((w[0].0 + w[1].0) * 0.5, (w[0].1 + w[1].1) * 0.5);
            bit(at, Some(w[0]), mid);
            at = mid;
        }
        bit(at, None, last);
    } else {
        // A click: a dot (round caps on a tiny segment).
        bit(at, None, (last.0 + 0.01, last.1));
    }
    pb.finish()
}

/// Straight pieces through `v`, only what comes near `clip`.
fn poly_path(v: &[P], clip: Option<R>) -> Option<tiny_skia::Path> {
    if v.len() == 1 {
        return segment(v[0], v[0]);
    }
    let mut pb = PathBuilder::new();
    let mut open = false;
    for w in v.windows(2) {
        let (a, b) = (w[0], w[1]);
        let seen = clip.is_none_or(|c| {
            a.0.max(b.0) >= c.x && a.0.min(b.0) <= c.x + c.w && a.1.max(b.1) >= c.y && a.1.min(b.1) <= c.y + c.h
        });
        if seen {
            if !open {
                pb.move_to(a.0, a.1);
            }
            pb.line_to(b.0, b.1);
        }
        open = seen;
    }
    pb.finish()
}

fn segment(a: P, b: P) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    pb.move_to(a.0, a.1);
    pb.line_to(b.0 + if a == b { 0.01 } else { 0.0 }, b.1);
    pb.finish()
}

fn visible(c: Rgba) -> bool {
    c[3] > 0
}

fn draw_text(pm: &mut Pixmap, a: &Annot, at: P, t: Transform, unit: f32) {
    let Some(l) = a.text_layout(unit) else { return };
    if l.w <= 0.0 {
        return;
    }
    let o = &a.opts;
    if visible(o.fill) {
        let (px, py) = (4.0 * unit, 2.0 * unit);
        let mut pb = PathBuilder::new();
        for (x, y, w, h) in text::line_boxes(&l, at.0, at.1) {
            if w <= 0.0 {
                continue;
            }
            let (bw, bh) = (w + 2.0 * px, h + 2.0 * py);
            let radius = (6.0 * unit).min(bw.min(bh) / 4.0);
            if let Some(p) = frame::rrect(R::new(x - px, y - py, bw, bh), radius) {
                pb.push_path(&p);
            }
        }
        if let Some(path) = pb.finish() {
            pm.fill_path(&path, &frame::paint(o.fill), FillRule::Winding, t, None);
        }
    }
    let Some(path) = text::placed_path(&l, at.0, at.1) else { return };
    if visible(o.outline) {
        let w = 2.0 * (o.size / 14.0) * unit * 2.0;
        pm.stroke_path(&path, &frame::paint(o.outline), &stroke(w, LineCap::Round), t, None);
    }
    pm.fill_path(&path, &frame::paint(o.color), FillRule::Winding, t, None);
}

fn draw_number(pm: &mut Pixmap, a: &Annot, c: P, n: usize, t: Transform, unit: f32) {
    let o = &a.opts;
    let r = a.number_radius(unit);
    if let Some(circle) = PathBuilder::from_circle(c.0, c.1, r) {
        pm.fill_path(&circle, &frame::paint(o.fill), FillRule::Winding, t, None);
        if visible(o.outline) {
            pm.stroke_path(&circle, &frame::paint(o.outline), &stroke(2.0 * unit, LineCap::Round), t, None);
        }
    }
    let l = text::layout(&n.to_string(), o.font, true, r * 1.2);
    let Some(path) = l.lines.first().and_then(|ln| ln.path.clone()) else { return };
    let b = path.bounds();
    let shift = Transform::from_translate(c.0 - (b.left() + b.width() / 2.0), c.1 - (b.top() + b.height() / 2.0));
    pm.fill_path(&path, &frame::paint(o.color), FillRule::Winding, t.pre_concat(shift), None);
}

/// Draw one annotation; `n` is its number (number tool).
fn draw(pm: &mut Pixmap, a: &Annot, n: usize, t: Transform, unit: f32, under: Option<&censor::Under>, clip: Option<R>) {
    let o = &a.opts;
    let w = a.width(unit);
    let clip = clip.map(|c| c.grown(w));
    match &a.shape {
        Shape::Pen(v) if !v.is_empty() => {
            if let Some(path) = pen_path(v, clip) {
                pm.stroke_path(&path, &frame::paint(o.color), &stroke(w, LineCap::Round), t, None);
            }
        }
        Shape::Highlight(v) if !v.is_empty() => {
            if let Some(path) = poly_path(v, clip) {
                let mut paint = frame::paint(o.color);
                // Ink on paper; where it starts on something dark, light.
                let dark = under.is_some_and(|u| u.dark(v[0], w));
                paint.blend_mode = if dark { BlendMode::Screen } else { BlendMode::Multiply };
                pm.stroke_path(&path, &paint, &stroke(w, LineCap::Butt), t, None);
            }
        }
        Shape::Line(a0, b0) => {
            let len = ((b0.0 - a0.0).powi(2) + (b0.1 - a0.1).powi(2)).sqrt();
            let (a1, b1) = if len > w {
                let (ux, uy) = ((b0.0 - a0.0) / len, (b0.1 - a0.1) / len);
                ((a0.0 + ux * w / 2.0, a0.1 + uy * w / 2.0), (b0.0 - ux * w / 2.0, b0.1 - uy * w / 2.0))
            } else {
                let m = ((a0.0 + b0.0) / 2.0, (a0.1 + b0.1) / 2.0);
                (m, m)
            };
            if let Some(path) = segment(a1, b1) {
                pm.stroke_path(&path, &frame::paint(o.color), &stroke(w, LineCap::Round), t, None);
            }
        }
        Shape::Arrow(a0, b0) => {
            let (dx, dy) = (b0.0 - a0.0, b0.1 - a0.1);
            let dist = (dx * dx + dy * dy).sqrt();
            if dist < 2.0 * unit {
                return;
            }
            let head = o.size * unit * ARROW_HEAD * 1.75 * (dist / (120.0 * unit)).clamp(0.3, 1.0);
            let angle = dy.atan2(dx);
            let mut pb = PathBuilder::new();
            pb.move_to(a0.0, a0.1);
            pb.line_to(b0.0, b0.1);
            for side in [1.0f32, -1.0] {
                let ang = angle + std::f32::consts::PI + side * ARROW_ANGLE;
                pb.move_to(b0.0, b0.1);
                pb.line_to(b0.0 + head * ang.cos(), b0.1 + head * ang.sin());
            }
            if let Some(path) = pb.finish() {
                pm.stroke_path(&path, &frame::paint(o.color), &stroke(w, LineCap::Round), t, None);
            }
        }
        Shape::Rect(a0, b0) | Shape::Oval(a0, b0) => {
            let r = norm(*a0, *b0);
            let inner = R::new(r.x + w / 2.0, r.y + w / 2.0, r.w - w, r.h - w);
            if inner.w <= 0.0 || inner.h <= 0.0 {
                return;
            }
            let Some(rect) = inner.sk() else { return };
            let path = if matches!(a.shape, Shape::Oval(..)) { PathBuilder::from_oval(rect) } else { Some(PathBuilder::from_rect(rect)) };
            if let Some(path) = path {
                if visible(o.fill) {
                    pm.fill_path(&path, &frame::paint(o.fill), FillRule::Winding, t, None);
                }
                pm.stroke_path(&path, &frame::paint(o.color), &stroke(w, LineCap::Butt), t, None);
            }
        }
        Shape::Censor(a0, b0) => {
            if let Some(under) = under {
                censor::draw(pm, norm(*a0, *b0), t, o.size * unit, o.soft, under);
            }
        }
        Shape::Number(c) => draw_number(pm, a, *c, n, t, unit),
        Shape::Text { at, .. } => draw_text(pm, a, *at, t, unit),
        _ => {}
    }
}

/// Draw `annots` in order with `t` (image coordinates to pixels). Numbers
/// count up in creation order. `under` is the picture they are on (censor);
/// `clip` the part of the image `pm` shows, None for all of it.
pub fn draw_all(pm: &mut Pixmap, annots: &[Annot], t: Transform, unit: f32, under: Option<&censor::Under>, clip: Option<R>) {
    let mut n = 0;
    for a in annots {
        if matches!(a.shape, Shape::Number(_)) {
            n += 1;
        }
        if clip.is_none_or(|c| a.painted(unit).touches(&c)) {
            draw(pm, a, n, t, unit, under, clip);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::tools::{ToolOpts, RED};

    fn annot(shape: Shape, tool: Tool) -> Annot {
        Annot { shape, opts: ToolOpts::default().get(tool) }
    }

    fn at(pm: &Pixmap, x: u32, y: u32) -> [u8; 4] {
        let p = pm.pixels()[(y * pm.width() + x) as usize];
        [p.red(), p.green(), p.blue(), p.alpha()]
    }

    #[test]
    fn hit_tests_follow_the_shapes() {
        let line = annot(Shape::Arrow((0.0, 0.0), (100.0, 0.0)), Tool::Arrow);
        assert!(line.hit((50.0, 3.0), 1.0, 0.0));
        assert!(!line.hit((50.0, 40.0), 1.0, 0.0));
        let rect = annot(Shape::Rect((10.0, 10.0), (-10.0, -10.0)), Tool::Rect);
        assert!(rect.hit((0.0, 0.0), 1.0, 0.0));
        assert!(!rect.hit((30.0, 0.0), 1.0, 0.0));
        let pen = annot(Shape::Pen(vec![(0.0, 0.0), (10.0, 10.0), (20.0, 0.0)]), Tool::Pen);
        assert!(pen.hit((10.0, 10.0), 1.0, 0.0));
        assert!(!pen.hit((10.0, -20.0), 1.0, 0.0));
        let num = annot(Shape::Number((5.0, 5.0)), Tool::Number);
        assert!(num.hit((5.0 + num.number_radius(1.0) - 1.0, 5.0), 1.0, 0.0));
    }

    #[test]
    fn move_rotate_and_resize() {
        let mut r = annot(Shape::Rect((0.0, 0.0), (10.0, 20.0)), Tool::Rect);
        r.translate(5.0, -5.0);
        assert_eq!(r.shape, Shape::Rect((5.0, -5.0), (15.0, 15.0)));
        r.drag_handle(Handle::SE, (30.0, 40.0));
        assert_eq!(r.shape, Shape::Rect((5.0, -5.0), (30.0, 40.0)));
        r.drag_handle(Handle::W, (0.0, 0.0));
        assert_eq!(r.shape, Shape::Rect((0.0, -5.0), (30.0, 40.0)));
        let mut l = annot(Shape::Line((1.0, 0.0), (0.0, 2.0)), Tool::Line);
        l.turn(Turn::Right, 1.0);
        assert_eq!(l.shape, Shape::Line((0.0, 1.0), (-2.0, 0.0)));
        l.turn(Turn::Left, 1.0);
        assert_eq!(l.shape, Shape::Line((1.0, 0.0), (0.0, 2.0)));
        l.turn(Turn::FlipH, 1.0);
        assert_eq!(l.shape, Shape::Line((-1.0, 0.0), (0.0, 2.0)));
        // A text's box turns around the picture's center.
        let mut t = annot(Shape::Text { at: (40.0, 100.0), text: "Hola".into() }, Tool::Text);
        let b = t.bounds(1.0);
        t.turn(Turn::FlipV, 1.0);
        assert!((t.bounds(1.0).cy() + b.cy()).abs() < 1e-3 && t.bounds(1.0).cx() == b.cx());
        assert_eq!(l.handles().len(), 2);
        assert_eq!(r.handles().len(), 8);
    }

    #[test]
    fn shapes_paint_where_they_are() {
        let mut pm = Pixmap::new(200, 100).unwrap();
        let t = Transform::from_translate(100.0, 50.0);
        let mut rect = annot(Shape::Rect((-50.0, -30.0), (50.0, 30.0)), Tool::Rect);
        rect.opts.size = 4.0;
        draw(&mut pm, &rect, 0, t, 1.0, None, None);
        // The stroke is inside the drag; the middle stays empty.
        assert_eq!(at(&pm, 51, 50)[0], RED[0]);
        assert_eq!(at(&pm, 100, 50)[3], 0);
        assert_eq!(at(&pm, 48, 50)[3], 0);
        let mut pm = Pixmap::new(200, 100).unwrap();
        let arrow = annot(Shape::Arrow((-80.0, 0.0), (80.0, 0.0)), Tool::Arrow);
        draw(&mut pm, &arrow, 0, t, 1.0, None, None);
        assert!(at(&pm, 100, 50)[3] > 200);
        // The head reaches above the shaft near the tip.
        assert!(at(&pm, 172, 44)[3] > 0);
        assert_eq!(at(&pm, 30, 30)[3], 0);
    }

    /// Repainting a piece draws the same pixels as painting it all.
    #[test]
    fn a_part_matches_the_whole() {
        let wave: Vec<P> = (0..400).map(|i| (i as f32 * 0.9 - 180.0, (i as f32 * 0.13).sin() * 60.0)).collect();
        let list = vec![
            annot(Shape::Highlight(wave.iter().map(|p| (p.0, -p.1)).collect()), Tool::Highlighter),
            annot(Shape::Pen(wave), Tool::Pen),
            annot(Shape::Arrow((-150.0, 70.0), (150.0, -70.0)), Tool::Arrow),
            annot(Shape::Number((20.0, 10.0)), Tool::Number),
        ];
        let t = Transform::from_translate(200.0, 100.0);
        let mut all = Pixmap::new(400, 200).unwrap();
        all.fill(tiny_skia::Color::WHITE);
        draw_all(&mut all, &list, t, 1.0, None, None);
        let (x, y) = (170u32, 60u32);
        let mut part = Pixmap::new(80, 70).unwrap();
        part.fill(tiny_skia::Color::WHITE);
        let clip = R::new(x as f32 - 200.0, y as f32 - 100.0, 80.0, 70.0);
        draw_all(&mut part, &list, t.post_translate(-(x as f32), -(y as f32)), 1.0, None, Some(clip));
        // A curve cut elsewhere may land one step of the edge's smoothing
        // (1/16) away, here and there.
        let mut off = 0;
        for py in 0..70 {
            for px in 0..80 {
                let (a, b) = (at(&all, x + px, y + py), at(&part, px, py));
                let d = a.iter().zip(b).map(|(a, b)| a.abs_diff(b)).max().unwrap_or(0);
                assert!(d <= 17, "{px},{py}: {a:?} {b:?}");
                off += (d > 2) as u32;
            }
        }
        assert!(off < 20, "{off} pixels");
    }

    #[test]
    fn numbers_count_in_order() {
        let mut pm = Pixmap::new(120, 60).unwrap();
        let a = vec![
            annot(Shape::Number((-30.0, 0.0)), Tool::Number),
            annot(Shape::Line((0.0, 0.0), (1.0, 1.0)), Tool::Line),
            annot(Shape::Number((30.0, 0.0)), Tool::Number),
        ];
        draw_all(&mut pm, &a, Transform::from_translate(60.0, 30.0), 1.0, None, None);
        // Both circles are filled with the number tool's fill.
        assert_eq!(at(&pm, 30, 30 - 20)[0], RED[0]);
        assert_eq!(at(&pm, 90, 30 - 20)[0], RED[0]);
    }
}
