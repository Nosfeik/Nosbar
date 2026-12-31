//! What is put on top of a recording: texts, arrows, pictures, blurred
//! areas and captions.

use std::path::Path;
use std::sync::Arc;

use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

use super::super::project::{Annot, AnnotKind, Captions};
use super::back::{self, Rgba};
use super::camera::Card;
use super::layout::{Laid, Layout, Spot};
use super::planes::Frame;
use super::scene::Sprite;
use super::words::{self, Hand, Words};
use crate::editor::{frame, pixels};

/// To show up and to go (ms of the video).
const FADE: f64 = 160.0;
pub const GROW: f64 = 260.0;

/// 0..1 in and out of something that is `age` ms old with `left` to go.
pub fn fade(age: f64, left: f64) -> f32 {
    let k = (age / FADE).min(left / FADE).clamp(0.0, 1.0);
    (k * k * (3.0 - 2.0 * k)) as f32
}

/// The whole recording on the output, in pixels, even what a crop hides.
#[derive(Clone, Copy, Debug)]
pub struct Whole {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

fn or(v: f32, other: f32) -> f32 {
    if v.is_finite() && v > 0.0 { v } else { other }
}

/// A canvas for something at `x`, `y` (`w` by `h`), its place on the output
/// and where its corner is inside. None when it is out of the picture.
pub fn sheet(x: f64, y: f64, w: f64, h: f64, pad: f64, out: (u32, u32)) -> Option<(Pixmap, i32, i32, (f32, f32))> {
    if ![x, y, w, h, pad].iter().all(|v| v.is_finite()) || x - pad > out.0 as f64 || y - pad > out.1 as f64 || x + w + pad < 0.0 || y + h + pad < 0.0 {
        return None;
    }
    let (px, py) = ((x - pad).floor(), (y - pad).floor());
    let (sw, sh) = ((x + w + pad - px).ceil() + 1.0, (y + h + pad - py).ceil() + 1.0);
    if sw > 12_000.0 || sh > 12_000.0 || sw * sh > 4e7 {
        return None;
    }
    Some((Pixmap::new(sw as u32, sh as u32)?, px as i32, py as i32, ((x - px) as f32, (y - py) as f32)))
}

fn text(a: &Annot, r: Whole, out: (u32, u32)) -> Option<Sprite> {
    if a.text.trim().is_empty() {
        return None;
    }
    let px = or(a.size, 0.05) as f64 * r.h;
    let wrap = (a.w > 0.0).then(|| (a.w as f64 * r.w / px) as f32);
    let w = words::words(&a.text, Hand { font: &a.font, bold: true, center: false, wrap });
    let k = px / 100.0;
    let (mut pm, x, y, at) = sheet(r.x + a.x as f64 * r.w, r.y + a.y as f64 * r.h, w.w as f64 * k, w.h as f64 * k, px * 0.4, out)?;
    w.draw(&mut pm, at, px as f32, back::color(&a.color, [255; 4]));
    let pix = words::shade(&pm, (px * 0.085) as f32, (px * 0.025) as f32, 1.0)?;
    Some(Sprite { pix: Arc::new(pix), x, y, alpha: 1.0 })
}

/// `grown`: how much of it is drawn already, from its tail.
fn arrow(a: &Annot, r: Whole, out: (u32, u32), grown: f64) -> Option<Sprite> {
    let (x0, y0) = (r.x + a.x as f64 * r.w, r.y + a.y as f64 * r.h);
    let (dx, dy) = (a.w as f64 * r.w * grown, a.h as f64 * r.h * grown);
    let long = dx.hypot(dy);
    if !(long > 1.0) {
        return None;
    }
    let line = (or(a.size, 0.05) as f64 * r.h * 0.17).max(1.5);
    let (mut pm, x, y, at) = sheet(x0 + dx.min(0.0), y0 + dy.min(0.0), dx.abs(), dy.abs(), line * 5.0, out)?;
    let tail = (at.0 as f64 - dx.min(0.0), at.1 as f64 - dy.min(0.0));
    let (ux, uy) = (dx / long, dy / long);
    // A short one has a head it can carry.
    let line = line.min(long / 4.0);
    let head = line * 3.6;
    let to = |along: f64, side: f64| ((tail.0 + ux * along - uy * side) as f32, (tail.1 + uy * along + ux * side) as f32);
    let c = back::color(&a.color, [0xff, 0x4d, 0x4d, 255]);
    let mut paint = Paint { anti_alias: true, ..Default::default() };
    paint.set_color_rgba8(c[0], c[1], c[2], 255);
    let pen = |width: f64| Stroke { width: width as f32, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
    let mut pb = PathBuilder::new();
    let (p, q) = (to(line / 2.0, 0.0), to(long - head * 0.8, 0.0));
    pb.move_to(p.0, p.1);
    pb.line_to(q.0, q.1);
    pm.stroke_path(&pb.finish()?, &paint, &pen(line), Transform::identity(), None);
    // Its corners are rounded with a line of its color: the tip ends where
    // the arrow points all the same.
    let soft = line * 0.7;
    let mut pb = PathBuilder::new();
    let tip = to(long - soft / 2.0, 0.0);
    pb.move_to(tip.0, tip.1);
    for (along, side) in [(long - head, head * 0.56), (long - head * 0.80, 0.0), (long - head, -head * 0.56)] {
        let p = to(along, side);
        pb.line_to(p.0, p.1);
    }
    pb.close();
    let path = pb.finish()?;
    pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    pm.stroke_path(&path, &paint, &pen(soft), Transform::identity(), None);
    let pix = words::shade(&pm, (line * 0.55) as f32, (line * 0.2) as f32, 0.45)?;
    Some(Sprite { pix: Arc::new(pix), x, y, alpha: c[3] as f32 / 255.0 })
}

fn image(a: &Annot, r: Whole, out: (u32, u32)) -> Option<Sprite> {
    let img = back::picture(Path::new(&a.file))?;
    let (iw, ih) = (img.width() as f64, img.height() as f64);
    let (w, h) = (or(a.w, 0.2) as f64 * r.w, if a.h > 0.0 { a.h as f64 * r.h } else { f64::MAX });
    let k = (w / iw).min(h / ih);
    let h = if h == f64::MAX { ih * k } else { h };
    // Whole, in the middle of its box.
    let (x, y) = (r.x + a.x as f64 * r.w + (w - iw * k) / 2.0, r.y + a.y as f64 * r.h + (h - ih * k) / 2.0);
    let (mut pm, x, y, at) = sheet(x, y, iw * k, ih * k, 1.0, out)?;
    pixels::place(&mut pm, &img, (k as f32, k as f32), at);
    Some(Sprite { pix: Arc::new(pm), x, y, alpha: 1.0 })
}

/// The smallest letters of a frame that was laid out, in short sides: it is
/// seen on a phone.
const LEAST: f64 = 0.032;

/// In a frame the recording was laid out in, a text or a picture is always
/// whole and where it can be read, whatever part of the recording is seen:
/// what to draw, where the recording would have to be for it, and its box.
/// None where it only goes with the recording.
pub fn held(a: &Annot, r: Whole, laid: &Laid) -> Option<(Annot, Whole, Card)> {
    if laid.layout == Layout::Own || !matches!(a.kind, AnnotKind::Text | AnnotKind::Image) {
        return None;
    }
    let room = laid.words();
    let mut a = a.clone();
    let (w, h) = if a.kind == AnnotKind::Text {
        let least = LEAST * laid.short();
        let mut px = (or(a.size, 0.05) as f64 * r.h).max(least);
        let wide = if a.w > 0.0 { (a.w as f64 * r.w).min(room.w) } else { room.w };
        let lay = |px: f64| words::words(&a.text, Hand { font: &a.font, bold: true, center: false, wrap: Some((wide / px) as f32) });
        let mut t = lay(px);
        // A word that has no room, or more rows than fit: smaller.
        for _ in 0..6 {
            let over = (t.w as f64 * px / 100.0 / wide).max(t.h as f64 * px / 100.0 / room.h);
            if over <= 1.001 {
                break;
            }
            px /= over.clamp(1.02, 1.5);
            t = lay(px);
        }
        a.size = (px / r.h) as f32;
        a.w = (wide / r.w) as f32;
        (wide, t.h as f64 * px / 100.0)
    } else {
        let (w, h) = (or(a.w, 0.2) as f64 * r.w, or(a.h, 0.2) as f64 * r.h);
        let k = (room.w / w).min(room.h / h).min(1.0);
        (a.w, a.h) = ((w * k / r.w) as f32, (h * k / r.h) as f32);
        (w * k, h * k)
    };
    let keep = |at: f64, long: f64, from: f64, side: f64| at.min(from + side - long).max(from);
    let (x, y) = (r.x + a.x as f64 * r.w, r.y + a.y as f64 * r.h);
    let b = Card { x: keep(x, w, room.x, room.w), y: keep(y, h, room.y, room.h), w, h };
    Some((a, Whole { x: r.x + b.x - x, y: r.y + b.y - y, ..r }, b))
}

/// How far an annotation is in being drawn at `age` (only arrows are).
pub fn grown(a: &Annot, age: f64) -> f64 {
    let t = (age / GROW).clamp(0.0, 1.0);
    if a.kind == AnnotKind::Arrow { 1.0 - (1.0 - t).powi(3) } else { 1.0 }
}

pub fn draw(a: &Annot, r: Whole, out: (u32, u32), grown: f64) -> Option<Sprite> {
    match a.kind {
        AnnotKind::Text => text(a, r, out),
        AnnotKind::Arrow => arrow(a, r, out, grown),
        AnnotKind::Image => image(a, r, out),
        AnnotKind::Blur => None,
    }
}

/// Behind the captions, so they can be read on anything.
pub const PLATE: Rgba = [16, 16, 20, 204];

/// Where a caption ends, and the most of the width it takes.
pub const FLOOR: f64 = 0.945;
pub const WIDEST: f64 = 0.78;

/// A caption laid out in `most` ems, and how much smaller it has to be. The
/// rows it comes with stay as they are while they fit, or nearly; past that
/// it is broken again, in rows of about the same length.
fn rows(line: &str, font: &str, most: f64) -> (Arc<Words>, f64) {
    let hand = Hand { font, bold: true, center: true, wrap: None };
    let own = words::words(line, hand);
    let need = own.w as f64 / 100.0;
    if need <= most {
        return (own, 1.0);
    }
    if line.contains('\n') && need * 0.85 <= most {
        return (own, most / need);
    }
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    let at = |em: f64| words::words(&line, Hand { wrap: Some(em as f32), ..hand });
    let mut best = at(most);
    let (mut lo, mut hi) = (most / 2.0, most);
    for _ in 0..5 {
        let mid = (lo + hi) / 2.0;
        let w = at(mid);
        if w.h > best.h + 1.0 {
            lo = mid;
        } else {
            (hi, best) = (mid, w);
        }
    }
    (best, 1.0)
}

/// A bit past its size and back.
pub fn over(t: f64) -> f64 {
    1.0 + 2.2 * (t - 1.0).powi(3) + 1.2 * (t - 1.0).powi(2)
}

/// Where a caption is at a moment: its plate, on the output, and its letters.
pub struct Seat {
    pub text: Arc<Words>,
    /// The letters are this big, and this far inside of the plate.
    pub px: f64,
    pub inside: (f64, f64),
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub alpha: f32,
}

/// A caption at `age` ms, `left` ms before it goes, at `spot` and at most
/// `wide` px wide. `entrance`: how it comes in.
pub fn seat(look: &Captions, entrance: &str, line: &str, (w, h): (u32, u32), (spot, wide): (Spot, f64), age: f64, left: f64) -> Option<Seat> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    // Upright, the width is what there is little of.
    let full = or(look.size, 0.045).min(0.3) as f64 * w.min(h) as f64;
    let (t, less) = rows(line, &look.font, (wide / full - 1.0).max(4.0));
    let full = full * less;
    let mut px = full;
    let grown = (age / GROW).clamp(0.0, 1.0);
    let settle = 1.0 - (1.0 - grown).powi(3);
    let (mut rise, mut alpha) = (0.0, fade(age, left));
    match entrance {
        "rise" => rise = (1.0 - settle) * px * 0.7,
        "pop" => {
            px *= 0.8 + 0.2 * over(grown);
            alpha = alpha.max((grown * 3.0).min(1.0) as f32).min(fade(FADE, left));
        }
        _ => {}
    }
    let k = px / 100.0;
    let (tw, th) = (t.w as f64 * k, t.h as f64 * k);
    let (px_x, px_y) = (px * 0.5, px * 0.22);
    let (bw, bh) = (tw + 2.0 * px_x, th + 2.0 * px_y);
    // It grows from its middle, wherever it is.
    let whole = (t.w as f64 * full / 100.0 + full, t.h as f64 * full / 100.0 + 0.44 * full);
    let (across, middle) = spot.middle(whole, (w as f64, h as f64));
    Some(Seat { text: t, px, inside: (px_x, px_y), x: across - bw / 2.0, y: middle - bh / 2.0 + rise, w: bw, h: bh, alpha })
}

/// How round the plate is, for its letters.
pub const ROUND: f64 = 0.34;

/// That caption, drawn.
pub fn caption(look: &Captions, line: &str, out: (u32, u32), place: (Spot, f64), age: f64, left: f64) -> Option<Sprite> {
    let s = seat(look, &look.entrance, line, out, place, age, left)?;
    let (mut pm, x, y, at) = sheet(s.x, s.y, s.w, s.h, 1.0, out)?;
    let plate = frame::rrect(frame::R::new(at.0, at.1, s.w as f32, s.h as f32), (s.px * ROUND) as f32)?;
    pm.fill_path(&plate, &frame::paint(PLATE), FillRule::Winding, Transform::identity(), None);
    s.text.draw(&mut pm, (at.0 + s.inside.0 as f32, at.1 + s.inside.1 as f32), s.px as f32, back::color(&look.color, [255; 4]));
    Some(Sprite { pix: Arc::new(pm), x, y, alpha: s.alpha })
}

/// Blur part of a picture for good: it is averaged down to a few numbers,
/// from inside the area only, before anything else is done with it.
/// `area`: x, y, w, h in 0..1.
pub fn haze(f: &mut Frame, area: [f32; 4], strength: f32) {
    let strength = if strength.is_finite() { strength.clamp(0.0, 1.0) as f64 } else { 1.0 };
    let sigma = (0.005 + 0.030 * strength) * f.w.min(f.h) as f64;
    for i in 0..3 {
        let (plane, w, h) = f.plane_mut(i);
        let span = |at: f32, len: f32, side: usize| {
            let (a, b) = (at.min(at + len), at.max(at + len));
            let px = |v: f32| ((v.clamp(0.0, 1.0) as f64) * side as f64).round() as usize;
            (px(a), px(b))
        };
        let ((x0, x1), (y0, y1)) = (span(area[0], area[2], w), span(area[1], area[3], h));
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let sigma = if i == 0 { sigma } else { sigma / 2.0 };
        // Blocks this big, their means blurred again and joined smoothly.
        let d = (sigma * 0.9).max(1.0);
        let (bw, bh) = (x1 - x0, y1 - y0);
        let (nx, ny) = (((bw as f64 / d).ceil() as usize).max(1), ((bh as f64 / d).ceil() as usize).max(1));
        let (dx, dy) = (bw as f64 / nx as f64, bh as f64 / ny as f64);
        let mut means = vec![0f32; nx * ny];
        for j in 0..ny {
            let (a, b) = ((j as f64 * dy) as usize, (((j + 1) as f64 * dy).ceil() as usize).min(bh));
            for (k, m) in means[j * nx..(j + 1) * nx].iter_mut().enumerate() {
                let (l, r) = ((k as f64 * dx) as usize, (((k + 1) as f64 * dx).ceil() as usize).min(bw));
                let sum: u32 = (a..b).map(|y| plane[(y0 + y) * w + x0 + l..(y0 + y) * w + x0 + r].iter().map(|v| *v as u32).sum::<u32>()).sum();
                *m = sum as f32 / ((b - a) * (r - l)).max(1) as f32;
            }
        }
        for _ in 0..2 {
            let src = means.clone();
            let at = |x: i64, y: i64| src[y.clamp(0, ny as i64 - 1) as usize * nx + x.clamp(0, nx as i64 - 1) as usize];
            for (k, m) in means.iter_mut().enumerate() {
                let (x, y) = ((k % nx) as i64, (k / nx) as i64);
                let row = |y: i64| at(x - 1, y) + 2.0 * at(x, y) + at(x + 1, y);
                *m = (row(y - 1) + 2.0 * row(y) + row(y + 1)) / 16.0;
            }
        }
        let near = |v: usize, d: f64, n: usize| {
            let u = ((v as f64 + 0.5) / d - 0.5).clamp(0.0, n as f64 - 1.0);
            (u as usize, (u as usize + 1).min(n - 1), u.fract() as f32)
        };
        let xs: Vec<_> = (0..bw).map(|x| near(x, dx, nx)).collect();
        let mut line = vec![0f32; nx];
        for y in 0..bh {
            let (a, b, k) = near(y, dy, ny);
            for (x, l) in line.iter_mut().enumerate() {
                *l = means[a * nx + x] * (1.0 - k) + means[b * nx + x] * k;
            }
            let row = &mut plane[(y0 + y) * w + x0..(y0 + y) * w + x1];
            for (o, (a, b, k)) in row.iter_mut().zip(&xs) {
                *o = (line[*a] * (1.0 - k) + line[*b] * k + 0.5) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: Whole = Whole { x: 10.0, y: 20.0, w: 600.0, h: 400.0 };
    const OUT: (u32, u32) = (640, 440);

    /// The box of what is drawn solid, on the output.
    fn seen(s: &Sprite) -> (i32, i32, i32, i32) {
        let w = s.pix.width() as i32;
        let on: Vec<(i32, i32)> = s.pix.pixels().iter().enumerate().filter(|(_, p)| p.alpha() > 230).map(|(i, _)| (s.x + i as i32 % w, s.y + i as i32 / w)).collect();
        let m = |f: &dyn Fn(&(i32, i32)) -> i32| (on.iter().map(f).min().unwrap(), on.iter().map(f).max().unwrap());
        let ((x0, x1), (y0, y1)) = (m(&|p| p.0), m(&|p| p.1));
        (x0, y0, x1, y1)
    }

    #[test]
    fn an_arrow_ends_where_it_points() {
        let a = Annot { kind: AnnotKind::Arrow, x: 0.5, y: 0.5, w: 0.25, h: 0.0, size: 0.05, ..Default::default() };
        let (x0, y0, x1, y1) = seen(&draw(&a, R, OUT, 1.0).unwrap());
        assert!((x0 - 310).abs() <= 1 && (x1 - 459).abs() <= 1, "{x0} {x1}");
        assert!(y0 < 220 && y1 > 220 && y1 - y0 < 30);
        // Backwards, and half drawn.
        let back = Annot { w: -0.25, ..a.clone() };
        assert!((seen(&draw(&back, R, OUT, 1.0).unwrap()).0 - 160).abs() <= 1);
        assert!((seen(&draw(&a, R, OUT, 0.5).unwrap()).2 - 384).abs() <= 1);
        assert!(draw(&Annot { w: 0.0, ..a }, R, OUT, 1.0).is_none());
    }

    #[test]
    fn what_is_written_stays_in_sight_in_a_laid_out_frame() {
        use super::super::super::project::{Clip, Project};
        let mut p = Project { clips: vec![Clip { id: 1, width: 2560, height: 1600, ..Default::default() }], ..Default::default() };
        p.frame.aspect = 0.5625;
        let whole = |c: Card| Whole { x: c.x, y: c.y, w: c.w, h: c.h };
        for layout in ["fit", "fill"] {
            p.frame.layout = layout.into();
            let laid = super::super::layout::lay(&p, 0, 1080, 1920);
            let room = laid.words();
            // The view is on the left of the recording and in its middle.
            for r in [whole(laid.card), Whole { x: 0.0, ..whole(laid.card) }] {
                for (x, y, size, text) in [(0.02, 0.01, 0.07, "Hola"), (0.9, 0.95, 0.07, "Abre la lista"), (0.4, 0.5, 0.01, "chico"), (0.6, 0.1, 0.3, "Electroencefalografista")] {
                    let a = Annot { text: text.into(), x, y, w: 0.4, h: 0.14, size, ..Default::default() };
                    let (b, to, at) = held(&a, r, &laid).unwrap();
                    assert!(at.x >= room.x - 0.01 && at.y >= room.y - 0.01 && at.x + at.w <= room.x + room.w + 0.01 && at.y + at.h <= room.y + room.h + 0.01, "{layout} {text}: {at:?} {room:?}");
                    let px = f64::from(b.size) * to.h;
                    assert!(px >= 24.0, "{layout} {text}: {px}");
                    let (x0, y0, x1, y1) = seen(&draw(&b, to, (1080, 1920), 1.0).unwrap());
                    assert!(f64::from(x0) >= room.x - 6.0 && f64::from(x1) <= room.x + room.w + 6.0 && f64::from(y0) >= room.y - 6.0 && f64::from(y1) <= room.y + room.h + 6.0, "{layout} {text}: {x0} {y0} {x1} {y1}");
                }
            }
            // One that is in sight already is where it was put.
            let a = Annot { text: "Hola".into(), x: 0.45, y: 0.4, w: 0.1, h: 0.14, size: 0.07, ..Default::default() };
            let r = whole(laid.card);
            let (_, to, _) = held(&a, r, &laid).unwrap();
            assert!((to.x - r.x).abs() < 1e-6 && (to.y - r.y).abs() < 1e-6, "{layout}");
            // An arrow points at something: it goes with it.
            assert!(held(&Annot { kind: AnnotKind::Arrow, ..a }, r, &laid).is_none());
        }
        p.frame.layout.clear();
        assert!(held(&Annot::default(), R, &super::super::layout::lay(&p, 0, 1080, 1920)).is_none());
    }

    #[test]
    fn text_starts_at_its_corner_and_grows_with_the_zoom() {
        let a = Annot { text: "HHHH".into(), x: 0.2, y: 0.3, size: 0.1, ..Default::default() };
        let one = seen(&draw(&a, R, OUT, 1.0).unwrap());
        assert!((130..138).contains(&one.0) && one.1 >= 140, "{one:?}");
        let zoomed = Whole { w: 1200.0, h: 800.0, ..R };
        let two = seen(&draw(&a, zoomed, (4000, 4000), 1.0).unwrap());
        assert!(((two.2 - two.0) - 2 * (one.2 - one.0)).abs() <= 4, "{one:?} {two:?}");
        // Off the picture, or with nothing to say.
        assert!(draw(&Annot { x: 3.0, ..a.clone() }, R, OUT, 1.0).is_none());
        assert!(draw(&Annot { text: "  ".into(), ..a }, R, OUT, 1.0).is_none());
    }

    #[test]
    fn captions_on_a_seam_take_only_an_edge_of_the_webcam() {
        let two = "y aquí nos acercamos\npara ver mejor";
        let at = |text: &str, spot| {
            let s = caption(&Captions::default(), text, (1080, 1080), (spot, 900.0), 1000.0, 1000.0).unwrap();
            (s.y as f64, s.y as f64 + s.pix.height() as f64)
        };
        let below = at(two, Spot::Seam { y: 700.0, from: 0.0, to: 745.0 });
        assert!((743.0..=747.0).contains(&below.1), "{below:?}");
        let above = at(two, Spot::Seam { y: 380.0, from: 335.0, to: f64::MAX });
        assert!((333.0..=337.0).contains(&above.0), "{above:?}");
        // With room for them they are right on it.
        let one = at("Una frase", Spot::Seam { y: 700.0, from: 0.0, to: 1000.0 });
        assert!(((one.0 + one.1) / 2.0 - 700.0).abs() < 2.0, "{one:?}");
    }

    #[test]
    fn captions_come_in_stay_centered_and_go() {
        for entrance in ["", "fade", "rise", "pop"] {
            let look = Captions { entrance: entrance.into(), ..Default::default() };
            let at = |age: f64, left: f64| caption(&look, "Una frase cualquiera", (1280, 720), (Spot::Floor(FLOOR), 1000.0), age, left).unwrap();
            let s = at(1000.0, 1000.0);
            assert_eq!(s.alpha, 1.0, "{entrance}");
            let middle = s.x as f64 + s.pix.width() as f64 / 2.0;
            assert!((middle - 640.0).abs() <= 1.5);
            assert!(s.y > 560 && s.y + (s.pix.height() as i32) < 720);
            assert!(at(0.0, 1000.0).alpha < 0.05 && at(1000.0, 5.0).alpha < 0.05, "{entrance}");
        }
        let long = "palabra ".repeat(40);
        let s = caption(&Captions::default(), &long, (1280, 720), (Spot::Floor(FLOOR), 1000.0), 1000.0, 1000.0).unwrap();
        assert!(s.pix.width() < 1010 && s.pix.height() > 100);
    }

    #[test]
    fn the_rows_of_a_caption_stay_while_they_fit() {
        let two = "Primero abrimos la lista de los proyectos\ny aquí está el botón para crear uno";
        let tall = |t: &Arc<Words>| (t.h / 125.0).round() as i32;
        let (t, less) = rows(two, "", 30.0);
        assert_eq!((tall(&t), less), (2, 1.0));
        let need = t.w as f64 / 100.0;
        // A bit too wide: a bit smaller, the same two rows.
        let (t, less) = rows(two, "", need * 0.92);
        assert!(tall(&t) == 2 && (less - 0.92).abs() < 1e-3);
        // Far too wide: broken again without a row left with one word.
        let (t, less) = rows(two, "", need * 0.6);
        assert!(less == 1.0 && tall(&t) > 2 && t.w as f64 / 100.0 <= need * 0.6 + 0.02);
        let (t, _) = rows("Una sola frase que por poco no cabe entera", "", 20.0);
        assert!(tall(&t) == 2 && t.w < 1400.0, "{}", t.w);
        // The same on a tall output and next to the webcam.
        for (w, h) in [(1080, 1920), (1920, 1080)] {
            let s = caption(&Captions::default(), two, (w, h), (Spot::Floor(FLOOR), w as f64 * 0.6), 1000.0, 1000.0).unwrap();
            assert!(s.pix.width() as f64 <= w as f64 * 0.6 + 4.0 && s.y + (s.pix.height() as i32) < h as i32);
        }
    }

    #[test]
    fn a_blurred_area_keeps_its_secret_and_its_place() {
        let mut f = Frame::flat(400, 300, 0);
        for (i, v) in f.plane_mut(0).0.iter_mut().enumerate() {
            *v = if (i % 400 / 3 + i / 400 / 3) % 2 == 0 { 20 } else { 230 };
        }
        let before = f.clone();
        haze(&mut f, [0.25, 0.25, 0.5, 0.5], 0.5);
        let (y, w, _) = f.plane(0);
        let inside = |x: usize, y: usize| (100..300).contains(&x) && (75..225).contains(&y);
        for (i, v) in y.iter().enumerate() {
            let (x, y) = (i % w, i / w);
            if inside(x, y) {
                assert!(v.abs_diff(125) < 22, "{x},{y}: {v}");
            } else {
                assert_eq!(*v, before.data[i]);
            }
        }
        // Drawn from its other corner: the same area.
        let mut g = before.clone();
        haze(&mut g, [0.75, 0.75, -0.5, -0.5], 0.5);
        assert_eq!(f.data, g.data);
        haze(&mut g, [2.0, 2.0, 1.0, 1.0], f32::NAN);
    }
}
