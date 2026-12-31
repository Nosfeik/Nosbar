//! The lines, the ghost and the cover of the dashboard, painted for
//! `ui::canvas` in device pixels.

use std::hash::{Hash, Hasher};

use tiny_skia::{FillRule, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

use crate::ui::Color;

/// `Canvas` generation of a picture: a hash of everything it depends on.
pub fn gen(of: impl Hash) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    of.hash(&mut h);
    h.finish()
}

fn paint(c: Color) -> Paint<'static> {
    let mut p = Paint { anti_alias: true, ..Default::default() };
    p.set_color_rgba8(c.r, c.g, c.b, c.a);
    p
}

/// How a line looks: the part up to the value, the rest and what marks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Ink {
    pub done: Color,
    pub rest: Color,
    pub mark: Color,
}

// ---------------------------------------------------------------- a slider of the menus

/// The ghost of a slider, as it is seen.
const RIDER: f32 = 30.0;
/// The same on the knob of glass.
const RIDER_ON_KNOB: f32 = 18.0;
/// The grid of the ghost for one that is seen `size` big: 216 of its 256 are
/// the ghost, which is 4 over the middle.
pub fn grid(size: f32) -> f32 {
    size * 256.0 / 216.0
}
/// The ghost by itself, as big as the picture.
pub fn alone(w: u32, h: u32, c: Color) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w, h)?;
    let size = grid(w.min(h) as f32);
    ghost(&mut pm, (w as f32 / 2.0, h as f32 / 2.0 + size * 4.0 / 256.0), size, (0.0, 0.0), c);
    Some(pm)
}
/// Its dots: how big, from the end of the track to the middle of the last one,
/// from one to the next, and the least from the box that is done to one.
const CRUMB: f32 = 5.0;
const CRUMB_LAST: f32 = 15.0;
const CRUMB_EVERY: f32 = 17.0;
const CRUMB_CLEAR: f32 = 10.0;
/// The thickness of its line.
const THREAD: f32 = 5.0;
/// From the number to the end of the slider, and to the dots or the ghost.
pub const READ_END: f32 = 13.0;
pub const READ_AIR: f32 = 10.0;
/// A number that changed sides stays there for this much more.
const READ_SLACK: f32 = 6.0;

/// The two looks of a slider: what is done is a box that goes on under the
/// ghost, or a line up to it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Face {
    #[default]
    Fill,
    Line,
}

impl Face {
    /// What the ghost stands on: it and the air at its sides.
    pub const fn stand(self) -> f32 {
        match self {
            Self::Fill => RIDER + 16.0,
            Self::Line => RIDER + 10.0,
        }
    }
}

/// A slider in its box, in logical px from its start: its left end, or the
/// bottom of one that stands (`up`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slide {
    pub up: bool,
    pub face: Face,
    /// Where the ghost goes from, and what it leaves free at the end.
    pub start: f32,
    pub tail: f32,
    /// The corners of the box, at its start and at its end.
    pub radius: (f32, f32),
    /// 0..=1; None: nobody knows, and there are only dots.
    pub value: Option<f32>,
    pub look: f32,
    /// It is silent: its eyes are closed.
    pub asleep: bool,
    /// The number goes beside the ghost although it fits at the end.
    pub inside: bool,
}

impl Slide {
    /// Where the ghost stands in a box `long`, its ends.
    pub fn stand(&self, long: f32) -> Option<(f32, f32)> {
        let g = self.face.stand();
        let run = (long - self.tail - self.start - g).max(0.0);
        self.value.map(|v| self.start + run * v.clamp(0.0, 1.0)).map(|x| (x, x + g))
    }

    /// Where the number, `wide` long, starts in a box `long`, and if that is
    /// beside the ghost: at the end while what is left there has room for it.
    /// `was`: where it was.
    pub fn read_at(&self, long: f32, wide: f32, was: bool) -> (f32, bool) {
        let end = long - READ_END - wide;
        let Some((from, to)) = self.stand(long).filter(|_| self.face == Face::Fill) else { return (end, false) };
        // One that stands has it at its foot, whatever its value.
        if self.up {
            return (self.start - wide - 2.0, false);
        }
        let before = from - wide;
        let slack = if was { READ_SLACK } else { 0.0 };
        let beside = before >= self.start && (self.inside || long - to < READ_AIR + wide + READ_END + slack);
        (if beside { before } else { end }, beside)
    }

    /// The middle of the dots it has ahead in a box `long`, the last one first.
    /// `read`: where the number starts.
    pub fn crumbs(&self, long: f32, read: Option<f32>) -> Vec<f32> {
        let from = match self.stand(long) {
            None => self.start + CRUMB,
            // The stand of the line is only air.
            Some((_, to)) => to + if self.face == Face::Fill { CRUMB_CLEAR } else { CRUMB / 2.0 },
        };
        // The dash of nobody knows would be one dot more: the last one is left out.
        let apart = if self.value.is_none() { CRUMB_EVERY } else { 0.0 };
        let last = read.filter(|r| *r >= from).map_or(long - CRUMB_LAST, |r| r - READ_AIR - CRUMB / 2.0 - apart);
        std::iter::successors(Some(last), |d| Some(d - CRUMB_EVERY)).take_while(|d| *d >= from).collect()
    }
}

/// A slider, over the box it is in. `w`×`h` device pixels; done = the box or
/// the line, rest = the dots, mark = the ghost; `said`: its number, painted,
/// and where it starts (`Slide::read_at`).
#[cfg(test)]
pub fn slide(w: u32, h: u32, scale: f32, s: Slide, said: Option<(&Pixmap, f32)>, ink: Ink) -> Option<Pixmap> {
    slide_part(w, h, scale, s, said, ink, None, Shows::All)
}
/// What is painted of one: all of it, or what the engine moves apart (`ui::glass::lens`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shows {
    All,
    /// All but its knob.
    Track,
    /// Only the ghost of its knob.
    Rider,
}
/// Where the knob of a slider is on glass, logical px: the middle of it at each end from that
/// end, and its size.
pub fn knob_way(s: &Slide) -> ((f32, f32), (f32, f32)) {
    let g = s.face.stand();
    ((s.start + g / 2.0, s.tail + g / 2.0), KNOB)
}
/// On glass (`glass`: a light one) it is a thin track, what is done in the accent, and the ghost
/// on a white capsule.
#[expect(clippy::too_many_arguments)]
pub fn slide_part(w: u32, h: u32, scale: f32, s: Slide, said: Option<(&Pixmap, f32)>, ink: Ink, glass: Option<bool>, shows: Shows) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w, h)?;
    let (long, deep) = if s.up { (h as f32, w as f32) } else { (w as f32, h as f32) };
    let (whole, middle) = (long / scale, deep / 2.0);
    // A point `at` from the start (logical), in the middle of the box.
    let on = |at: f32| if s.up { (middle, long - at * scale) } else { (at * scale, middle) };
    let track = shows != Shows::Rider;
    // On glass the track says where it ends.
    let dots = if !track || glass.is_some() && s.value.is_some() { Vec::new() } else { s.crumbs(whole, said.map(|r| r.1)) };
    for d in dots {
        let (x, y) = on(d);
        if let Some(dot) = PathBuilder::from_circle(x, y, CRUMB / 2.0 * scale) {
            pm.fill_path(&dot, &paint(ink.rest), FillRule::Winding, Transform::identity(), None);
        }
    }
    if let Some((from, to)) = s.stand(whole) {
        if let Some(light) = glass.filter(|_| track) {
            track_of(&mut pm, (from * scale, to * scale), scale, &s, ink.done, light);
        }
        if let Some(light) = glass.filter(|_| shows == Shows::All) {
            knob_of(&mut pm, (from * scale, to * scale), scale, &s, light);
        }
        let done = match s.face {
            _ if glass.is_some() => None,
            Face::Fill => {
                let (far, r0, r1) = (to * scale, s.radius.0 * scale, s.radius.1 * scale);
                if s.up { cornered((0.0, long - far, deep, far), [r1, r1, r0, r0]) } else { cornered((0.0, 0.0, far, deep), [r0, r1, r1, r0]) }
            }
            Face::Line if from - s.start >= THREAD => {
                let ((x, y), thick, far) = (on(s.start), THREAD * scale, (from - s.start) * scale);
                if s.up { rounded(x - thick / 2.0, y - far, thick, far, thick / 2.0) } else { rounded(x, y - thick / 2.0, far, thick, thick / 2.0) }
            }
            Face::Line => None,
        };
        if let Some(p) = done {
            pm.fill_path(&p, &paint(ink.done), FillRule::Winding, Transform::identity(), None);
        }
        let look = if s.up { (0.0, -s.look) } else { (s.look, 0.0) };
        let (size, (x, y)) = (grid(if glass.is_some() { RIDER_ON_KNOB } else { RIDER }) * scale, on((from + to) / 2.0));
        if shows != Shows::Track {
            ghost_of(&mut pm, (x, y + size * 4.0 / 256.0), size, (!s.asleep).then_some(look), ink.mark);
        }
    }
    if let Some((text, at)) = said.filter(|_| track) {
        let own = if s.up { text.height() } else { text.width() } as f32 / scale;
        let (x, y) = on(at + own / 2.0);
        let (x, y) = ((x - text.width() as f32 / 2.0).round(), (y - text.height() as f32 / 2.0).round());
        pm.draw_pixmap(x as i32, y as i32, text.as_ref(), &tiny_skia::PixmapPaint::default(), Transform::identity(), None);
    }
    Some(pm)
}

/// How long and how tall the knob of a slider is on glass, logical px.
const KNOB: (f32, f32) = (42.0, 28.0);
/// The track of a slider and what is done of it, up to where its knob stands (`from`..`to`), px.
fn track_of(pm: &mut Pixmap, (from, to): (f32, f32), scale: f32, s: &Slide, color: Color, light: bool) {
    use crate::ui::glass::piece::{self, Cast, Look, Piece};
    let long = if s.up { pm.height() } else { pm.width() } as f32;
    let end = long - (s.tail - READ_END).max(0.0) * scale - READ_END * scale;
    let thick = THREAD * 1.6 * scale;
    for (z, c) in [(end, crate::theme::notch_track(false).0), ((from + to) / 2.0, color)] {
        let r = along(pm, s, (s.start * scale, z), thick);
        if r.w > 1.0 && r.h > 1.0 {
            let turn = f32::from(u8::from(crate::ui::glass::ink::turned_here()));
            piece::on(pm, &Piece { turn, ..Piece::new(r, crate::ui::Radius::all(thick / 2.0), Look::of(Cast::Groove, c, light), scale) });
        }
    }
}
/// The knob of a slider: a white capsule, that the ghost is on.
fn knob_of(pm: &mut Pixmap, (from, to): (f32, f32), scale: f32, s: &Slide, light: bool) {
    use crate::ui::glass::piece::{self, Look, Piece};
    let (middle, half) = ((from + to) / 2.0, KNOB.0 / 2.0 * scale);
    let r = along(pm, s, (middle - half, middle + half), KNOB.1 * scale);
    piece::on(pm, &Piece::new(r, crate::ui::Radius::all(KNOB.1 / 2.0 * scale), Look::knob(light), scale));
}
/// From `a` to `b` of a slider, `thick` across, in its middle.
fn along(pm: &Pixmap, s: &Slide, (a, b): (f32, f32), thick: f32) -> crate::ui::RectF {
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    if s.up { crate::ui::RectF::new((w - thick) / 2.0, h - b, thick, b - a) } else { crate::ui::RectF::new(a, (h - thick) / 2.0, b - a, thick) }
}

/// A box with corners of its own: top left, top right, bottom right, bottom
/// left.
fn cornered((x, y, w, h): (f32, f32, f32, f32), r: [f32; 4]) -> Option<tiny_skia::Path> {
    let most = (w / 2.0).min(h / 2.0).max(0.0);
    let [a, b, c, d] = r.map(|r| r.min(most));
    let k = |r: f32| r * (1.0 - 0.5523);
    let (x1, y1) = (x + w, y + h);
    let mut p = PathBuilder::new();
    p.move_to(x + a, y);
    p.line_to(x1 - b, y);
    p.cubic_to(x1 - k(b), y, x1, y + k(b), x1, y + b);
    p.line_to(x1, y1 - c);
    p.cubic_to(x1, y1 - k(c), x1 - k(c), y1, x1 - c, y1);
    p.line_to(x + d, y1);
    p.cubic_to(x + k(d), y1, x, y1 - k(d), x, y1 - d);
    p.line_to(x, y + a);
    p.cubic_to(x, y + k(a), x + k(a), y, x + a, y);
    p.close();
    p.finish()
}

/// A round-capped line from the left along the middle.
fn line(pm: &mut Pixmap, long: f32, thick: f32, c: Color) {
    let y = (pm.height() as f32 - thick) / 2.0;
    if let Some(p) = rounded(0.0, y, long, thick, thick / 2.0) {
        pm.fill_path(&p, &paint(c), FillRule::Winding, Transform::identity(), None);
    }
}

/// How full something is: `value` of `rest` in `done`. `w`×`h` device pixels.
pub fn meter(w: u32, h: u32, value: f32, done: Color, rest: Color) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w, h)?;
    let (long, thick) = (w as f32, h as f32);
    line(&mut pm, long, thick, rest);
    if value > 0.0 {
        line(&mut pm, (long * value.min(1.0)).max(thick), thick, done);
    }
    Some(pm)
}

fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    cornered((x, y, w, h), [r; 4])
}

/// The ghost of the bar (Phosphor's, on its grid of 256), with eyes that
/// move: `look` -1..=1 on each axis.
pub fn ghost(pm: &mut Pixmap, at: (f32, f32), size: f32, look: (f32, f32), c: Color) {
    ghost_of(pm, at, size, Some(look), c);
}

/// `ghost`, with its eyes closed if they look nowhere.
fn ghost_of(pm: &mut Pixmap, (cx, cy): (f32, f32), size: f32, look: Option<(f32, f32)>, c: Color) {
    let u = size / 256.0;
    let grid = Transform::from_row(u, 0.0, 0.0, u, cx - size / 2.0, cy - size / 2.0);
    let mut p = PathBuilder::new();
    p.move_to(40.0, 216.0);
    p.line_to(40.0, 120.0);
    p.cubic_to(40.0, 71.4, 79.4, 32.0, 128.0, 32.0);
    p.cubic_to(176.6, 32.0, 216.0, 71.4, 216.0, 120.0);
    p.line_to(216.0, 216.0);
    for (i, x) in [186.7, 157.3, 128.0, 98.7, 69.3].into_iter().enumerate() {
        p.line_to(x, if i % 2 == 0 { 192.0 } else { 216.0 });
    }
    p.close();
    // Its bold one, as the one of the dots.
    let s = Stroke { width: 24.0, line_join: LineJoin::Round, ..Default::default() };
    if let Some(p) = p.finish() {
        pm.stroke_path(&p, &paint(c), &s, grid, None);
    }
    let Some(look) = look else {
        let lid = Stroke { width: 16.0, line_cap: tiny_skia::LineCap::Round, ..Default::default() };
        for x in [88.0, 144.0] {
            let mut p = PathBuilder::new();
            p.move_to(x, 120.0);
            p.line_to(x + 24.0, 120.0);
            if let Some(p) = p.finish() {
                pm.stroke_path(&p, &paint(c), &lid, grid, None);
            }
        }
        return;
    };
    for x in [100.0, 156.0] {
        if let Some(eye) = PathBuilder::from_circle(x + 16.0 * look.0, 116.0 + 18.0 * look.1, 16.0) {
            pm.fill_path(&eye, &paint(c), FillRule::Winding, grid, None);
        }
    }
}

/// How much of a pixel falls inside an edge `d` pixels away (negative:
/// inside).
fn cover(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}

/// Distance from `(x, y)` to a rounded box of `w`×`h` at the origin.
fn box_distance(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let (qx, qy) = ((x - w / 2.0).abs() - w / 2.0 + r, (y - h / 2.0).abs() - h / 2.0 + r);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

/// `src` (straight RGBA, square) as a tile of `size` with corners of `r`, and
/// a faint rim so a dark cover keeps its edge.
///
/// The last ones are kept: a theme changes nothing in it, and to make it again took as long as
/// some frames of that change.
pub fn tile(src: &image::RgbaImage, size: u32, r: f32) -> Option<Pixmap> {
    thread_local! {
        static LAST: std::cell::RefCell<Vec<((u64, u32, u32), Pixmap)>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let sum = src.as_raw().chunks(8).fold(u64::from(src.width()), |h, c| {
        let v = c.iter().fold(0u64, |v, b| v << 8 | u64::from(*b));
        (h ^ v).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(23)
    });
    let key = (sum, size, r.to_bits());
    if let Some(had) = LAST.with_borrow(|l| l.iter().find(|(k, _)| *k == key).map(|l| l.1.clone())) {
        return Some(had);
    }
    let new = cast_tile(src, size, r)?;
    LAST.with_borrow_mut(|l| {
        if l.len() >= 4 {
            l.remove(0);
        }
        l.push((key, new.clone()));
    });
    Some(new)
}
fn cast_tile(src: &image::RgbaImage, size: u32, r: f32) -> Option<Pixmap> {
    let img = image::imageops::resize(src, size, size, image::imageops::FilterType::CatmullRom);
    let side = size as f32;
    let mut pm = Pixmap::new(size, size)?;
    for (px, (x, y, s)) in pm.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(img.enumerate_pixels()) {
        let d = box_distance(x as f32 + 0.5, y as f32 + 0.5, side, side, r);
        let a = cover(d) * f32::from(s[3]) / 255.0;
        let rim = (1.0 - (d + 0.75).abs()).clamp(0.0, 1.0) * 0.16;
        for k in 0..3 {
            let v = f32::from(s[k]) / 255.0;
            px[k] = ((v + (1.0 - v) * rim) * a * 255.0).round() as u8;
        }
        px[3] = (a * 255.0).round() as u8;
    }
    Some(pm)
}

/// A filled heart that fills the picture's width.
pub fn heart(size: u32, c: Color) -> Option<Pixmap> {
    let mut pm = Pixmap::new(size, size)?;
    let s = size as f32 / 20.0;
    let mut p = PathBuilder::new();
    let mut side = |x: fn(f32) -> f32| {
        p.move_to(10.0 * s, 17.6 * s);
        p.cubic_to(x(8.6) * s, 16.6 * s, x(1.4) * s, 12.6 * s, x(1.4) * s, 7.4 * s);
        p.cubic_to(x(1.4) * s, 4.8 * s, x(3.4) * s, 2.8 * s, x(5.9) * s, 2.8 * s);
        p.cubic_to(x(7.7) * s, 2.8 * s, x(9.2) * s, 3.7 * s, 10.0 * s, 5.2 * s);
        p.close();
    };
    side(|x| x);
    side(|x| 20.0 - x);
    pm.fill_path(&p.finish()?, &paint(c), FillRule::Winding, Transform::identity(), None);
    Some(pm)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_knows_its_inside() {
        assert!(box_distance(50.0, 50.0, 100.0, 100.0, 20.0) < 0.0);
        assert!((box_distance(0.0, 50.0, 100.0, 100.0, 20.0)).abs() < 1e-4);
        // The corner is outside a rounded box.
        assert!(box_distance(1.0, 1.0, 100.0, 100.0, 20.0) > 5.0);
    }

    const INK: Ink = Ink { done: Color::hex(0xff0000), rest: Color::hex(0x00ff00), mark: Color::hex(0x0000ff) };

    #[test]
    fn the_ghost_looks_where_it_goes() {
        let at = |look| Slide { up: false, face: Face::Fill, start: 0.0, tail: 0.0, radius: (13.0, 13.0), value: Some(0.5), look, asleep: false, inside: false };
        let eyes = |look| slide(352, 48, 1.0, at(look), None, INK).unwrap();
        assert!(eyes(0.0).data() == eyes(0.0).data());
        assert!(eyes(0.0).data() != eyes(1.0).data() && eyes(1.0).data() != eyes(-1.0).data());
    }

    /// Side by side they are the same icon: the one of the dots is a letter of
    /// the font, this one is drawn.
    #[test]
    fn the_ghost_is_as_bold_as_the_one_of_the_font() {
        const GHOST: f32 = 26.0;
        use super::super::super::{frame, kit};
        use crate::ui::{self, scale::Scale};
        let white = Color::hex(0xffffff);
        let ink = |pm: &Pixmap| pm.data().chunks_exact(4).map(|p| f32::from(p[3]) / 255.0).sum::<f32>();
        for scale in [1.0, 1.25, 2.0] {
            let side = (40.0 * scale) as u32;
            let glyph = kit::glyph(frame::GHOST, GHOST)
                .with(|s| (s.color, s.raw_color) = (Some(white), true));
            let font = ui::render_pixmap_scaled(ui::overlay(vec![glyph]), 40, 40, Scale::new(scale)).unwrap();
            let mut drawn = Pixmap::new(side, side).unwrap();
            ghost(&mut drawn, (side as f32 / 2.0, side as f32 / 2.0), GHOST * scale, (0.0, 0.0), white);
            let (a, b) = (ink(&font), ink(&drawn));
            assert!((a / b - 1.0).abs() < 0.03, "{scale}: {a} of the font, {b} drawn");
        }
    }
}
