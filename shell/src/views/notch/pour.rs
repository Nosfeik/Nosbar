//! A list that comes out of its button on glass. The button is the mouth: a drop hangs from it
//! by a neck, swells into the box that the rows will have, lets go of it and is the rows; and
//! it flows back into it. It goes at the pace of a menu out of its island (`ui::morph`), and
//! where it ends is where `kit::fold` leaves it: what is below makes room, and keys and clicks
//! are of what is in the page. Only `t` says where it is: it turns back from any point.

use super::super::Msg;
use super::kit::{self as k};
use super::pieces::size;
use super::widgets::draw;
use crate::theme;
use crate::ui::{self, tween, Align, Color, Edges, Element};
use tiny_skia::{FillRule, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

/// Out of the button, and back.
const OPENS: tween::Spring = tween::Spring { period: 0.36, damping: 0.84, after: 0 };
const GOES: tween::Spring = tween::Spring { period: 0.27, damping: 1.0, after: 0 };

/// `kit::open` of what pours.
pub fn open(key: &str, on: bool) -> f32 {
    if !theme::is_glass() {
        return k::open(key, on);
    }
    tween::spring(key, f32::from(u8::from(on)), if on { OPENS } else { GOES }, 0.004)
}

/// With less motion nothing pours: `window` goes to it with a fade, all at once.
pub fn fades(window: &'static str) -> Vec<Msg> {
    let less = theme::is_glass() && ui::transition::motion() == ui::transition::Motion::Reduced;
    less.then(|| Msg::Motion(window, ui::Transition::fade())).into_iter().collect()
}

/// The button it comes out of: where its middle is and how wide it is, both of 1, the width of
/// the list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mouth {
    pub at: f32,
    pub wide: f32,
}
impl Mouth {
    /// It is as wide as the list.
    pub const WHOLE: Self = Self { at: 0.5, wide: 1.0 };
    /// `wide` px, and ends `from` px before the end of a list of `all`.
    pub fn before(from: f32, wide: f32, all: f32) -> Self {
        let all = all.max(1.0);
        Self { at: ((all - from - wide * 0.5) / all).clamp(0.0, 1.0), wide: (wide / all).clamp(0.0, 1.0) }
    }
}

fn soft(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    v * v * (3.0 - 2.0 * v)
}
/// How much of row `i` of `n` is there: once there is room for what it says.
fn shown(t: f32, i: usize, n: usize) -> f32 {
    soft((t - 0.58 - 0.14 * i as f32 / n.max(1) as f32) / 0.28)
}

/// `rows`, `tall` each, with `seam` of it over what is drawn of each: `t` of them.
pub fn pour(t: f32, tall: f32, seam: f32, mouth: Mouth, rows: Vec<Element<Msg>>) -> Element<Msg> {
    if !theme::is_glass() || t >= 1.0 {
        return k::fold(t, tall, rows);
    }
    let (n, tall) = (rows.len(), ui::whole(tall));
    let all = n as f32 * tall;
    let there = (0..n).map(|i| shown(t, i, n)).sum::<f32>() / n.max(1) as f32;
    let rows = rows.into_iter().enumerate().map(|(i, e)| {
        let shown = shown(t, i, n);
        e.valign(Align::Start).with(|s| {
            s.height = Some(tall);
            s.margin.top = i as f32 * tall - 6.0 * (1.0 - shown);
            s.margin.bottom = t * all - s.margin.top - tall;
            s.opacity *= shown;
        })
    });
    let (veil, light) = (k::common(), theme::is_light());
    let steps = (t * 4000.0) as u32;
    let gen = draw::gen(("pour", steps, (mouth.at * 4000.0) as u32, (mouth.wide * 4000.0) as u32, veil, light));
    let drop = ui::canvas(gen, move |w, h| {
        let scale = h as f32 / (t * all).max(1.0);
        picture(w, h, scale, t, seam * scale, mouth, ui::glass::ink::here(veil), light)
    });
    let drop = drop.valign(Align::Start).untouched().with(|s| {
        (s.height, s.margin) = (Some(t * all), Edges::ZERO);
        s.opacity = 1.0 - there;
    });
    ui::overlay(std::iter::once(drop).chain(rows).collect()).clipped().with(|s| s.height = Some(t * all))
}

/// The drop in a box of that size, `t` of the way.
#[allow(clippy::too_many_arguments)]
fn picture(w: u32, h: u32, scale: f32, t: f32, seam: f32, mouth: Mouth, veil: Color, light: bool) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w.max(1), h.max(1))?;
    let size = (w as f32, h as f32);
    let path = outline(size, scale, t, seam, mouth, true)?;
    let mut paint = Paint { anti_alias: true, ..Default::default() };
    paint.set_color_rgba8(veil.r, veil.g, veil.b, veil.a);
    pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    // The hair of light that a drop has, and what is still does not.
    let hair = (if light { 130.0 } else { 70.0 }) * (1.0 - t) * soft(t / 0.1);
    paint.set_color_rgba8(255, 255, 255, hair as u8);
    pm.stroke_path(&outline(size, scale, t, seam, mouth, false)?, &paint, &Stroke { width: scale, ..Default::default() }, Transform::identity(), None);
    Some(pm)
}

/// What it looks like: first a neck that hangs from the mouth, with an arc at each side as
/// between two drops, and then a box that is let go. Not `whole`: only its edge, that is not
/// where it is one with the button.
fn outline((w, h): (f32, f32), scale: f32, t: f32, seam: f32, mouth: Mouth, whole: bool) -> Option<Path> {
    let (cx, wide) = (mouth.at * w, soft((t - 0.03) / 0.68));
    // The button is pinched: it comes out of the middle of it.
    let half = (mouth.wide * w * 0.24).clamp(9.0 * scale, 60.0 * scale);
    let lerp = |a: f32, b: f32| a + (b - a) * wide;
    let (x0, x1) = (lerp((cx - half).max(0.0), 0.0), lerp((cx + half).min(w), w));
    // Past the ends of the button there is nothing to hang from: it has a top of its own there,
    // and the neck is what holds it.
    let (from, to) = (cx - mouth.wide * w * 0.5, cx + mouth.wide * w * 0.5);
    let past = (from - x0).max(x1 - to).max(0.0) / (20.0 * scale);
    let free = soft((t - 0.46) / 0.26).max(soft(past));
    let (y0, y1) = (seam * free, h);
    let deep = y1 - y0;
    if deep <= 0.5 || x1 - x0 <= 1.0 {
        return None;
    }
    // On its way it is rounder than a box.
    let r = (size::BOX_R * scale * (1.0 + 0.8 * (1.0 - soft(t / 0.8)))).min((x1 - x0) * 0.5).min(deep * if free > 0.0 { 0.5 } else { 0.9 });
    let j = (14.0 * scale).min(deep - r).max(0.0) * (1.0 - free);
    // As round at the top as it is let go.
    let top = r * free;
    const K: f32 = 0.5523;
    let mut p = PathBuilder::new();
    if j > 0.3 {
        p.move_to(x0 - j, y0);
        p.cubic_to(x0 - j + j * K, y0, x0, y0 + j - j * K, x0, y0 + j);
    } else {
        p.move_to(x0 + top, y0);
        p.cubic_to(x0 + top - top * K, y0, x0, y0 + top - top * K, x0, y0 + top);
    }
    p.line_to(x0, y1 - r);
    p.cubic_to(x0, y1 - r + r * K, x0 + r - r * K, y1, x0 + r, y1);
    p.line_to(x1 - r, y1);
    p.cubic_to(x1 - r + r * K, y1, x1, y1 - r + r * K, x1, y1 - r);
    if j > 0.3 {
        p.line_to(x1, y0 + j);
        p.cubic_to(x1, y0 + j - j * K, x1 + j - j * K, y0, x1 + j, y0);
    } else {
        p.line_to(x1, y0 + top);
        p.cubic_to(x1, y0 + top - top * K, x1 - top + top * K, y0, x1 - top, y0);
    }
    if !whole {
        return p.finish();
    }
    p.close();
    // What is left of the neck.
    let neck = half * 0.7 * (1.0 - soft((t - 0.46) / 0.34));
    if y0 > 0.3 && neck > 0.5 {
        let (a, b, mid) = (cx - neck, cx + neck, y0 * 0.5);
        p.move_to(a - y0, 0.0);
        p.quad_to(a, 0.0, a, mid);
        p.quad_to(a, y0, a - y0, y0);
        p.line_to(b + y0, y0);
        p.quad_to(b, y0, b, mid);
        p.quad_to(b, 0.0, b + y0, 0.0);
        p.close();
    }
    p.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// It starts in the middle of its button and ends as the whole list, and on its way it never
    /// gets narrower nor jumps.
    #[test]
    fn it_swells_out_of_its_button() {
        let (w, tall) = (400.0, 220.0);
        let mouth = Mouth::before(40.0, 90.0, w);
        let mut last: Option<tiny_skia::Rect> = None;
        for i in 1..=200 {
            let t = i as f32 / 200.0;
            let Some(path) = outline((w, tall * t), 1.0, t, 6.0, mouth, true) else { continue };
            let b = path.bounds();
            assert!(b.bottom() <= tall * t + 0.01, "{t}");
            if t < 0.03 {
                assert!(b.left() >= 270.0 && b.right() <= 360.0, "{t}: {b:?}");
            }
            if let Some(l) = last {
                assert!(b.bottom() >= l.bottom() - 0.01 && (b.left() - l.left()).abs() < 9.0 && (b.right() - l.right()).abs() < 9.0, "{t}: {l:?} {b:?}");
            }
            last = Some(b);
        }
        let b = last.unwrap();
        assert!(b.left().abs() < 0.01 && (b.right() - w).abs() < 0.01 && (b.top() - 6.0).abs() < 0.01, "{b:?}");
        assert!((0..5).all(|i| shown(0.55, i, 5) == 0.0 && shown(1.0, i, 5) == 1.0));
    }
}
