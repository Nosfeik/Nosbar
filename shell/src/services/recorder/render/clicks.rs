//! What shows around the pointer when it clicks.

use tiny_skia::{FillRule, GradientStop, LineCap, Paint, PathBuilder, Pixmap, Point, RadialGradient, SpreadMode, Stroke, Transform};

use super::back::Rgba;

/// The effects of `CursorLook::click`, besides "none".
pub const KINDS: [&str; 4] = ["ripple", "spotlight", "burst", "rings"];

/// Fast at first, then slower: things thrown by the click.
fn out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

fn paint(c: Rgba, alpha: f32) -> Paint<'static> {
    let mut p = Paint { anti_alias: true, ..Default::default() };
    p.set_color_rgba8(c[0], c[1], c[2], (alpha.clamp(0.0, 1.0) * 255.0).round() as u8);
    p
}

/// Something to tell it by on a background of its own color, and how much
/// of it.
const EDGE: f32 = 0.42;
fn edge(c: Rgba) -> Rgba {
    let light = (c[0] as u32 * 3 + c[1] as u32 * 6 + c[2] as u32) / 10 > 110;
    if light { [0, 0, 0, 255] } else { [255, 255, 255, 255] }
}

fn ring(pm: &mut Pixmap, at: (f32, f32), r: f32, width: f32, c: Rgba, alpha: f32) {
    if r <= 0.3 || width <= 0.05 || alpha <= 0.004 {
        return;
    }
    let Some(path) = PathBuilder::from_circle(at.0, at.1, r) else { return };
    let pen = |width: f32| Stroke { width, ..Default::default() };
    pm.stroke_path(&path, &paint(edge(c), alpha * EDGE), &pen(width * 1.25 + 1.6), Transform::identity(), None);
    pm.stroke_path(&path, &paint(c, alpha), &pen(width), Transform::identity(), None);
}

/// Pixels it can reach from the click, for a pointer of `size` pixels.
pub fn reach(size: f32) -> f32 {
    size * 1.7 + 4.0
}

/// The effect at `t` (0..1 of its time) with the click at `at` of the
/// result, `side` pixels wide and high. `alpha`: of the whole effect.
pub fn draw(kind: &str, t: f32, size: f32, c: Rgba, alpha: f32, at: (f32, f32), side: u32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(side, side)?;
    let a = alpha * c[3] as f32 / 255.0;
    // Colors are given with some transparency for a look that is seen.
    let a = a.sqrt().min(1.0) * a.sqrt().max(alpha.sqrt()).min(1.0);
    let fade = 1.0 - t * t;
    match kind {
        "ripple" => {
            let r = size * (0.25 + 0.95 * out(t));
            let path = PathBuilder::from_circle(at.0, at.1, r)?;
            let stops = vec![
                GradientStop::new(0.0, tiny_skia::Color::from_rgba8(c[0], c[1], c[2], (a * fade * 0.30 * 255.0) as u8)),
                GradientStop::new(1.0, tiny_skia::Color::from_rgba8(c[0], c[1], c[2], (a * fade * 0.62 * 255.0) as u8)),
            ];
            let center = Point::from_xy(at.0, at.1);
            let shader = RadialGradient::new(center, 0.0, center, r, stops, SpreadMode::Pad, Transform::identity())?;
            let p = Paint { shader, anti_alias: true, ..Default::default() };
            pm.fill_path(&path, &paint(edge(c), a * fade * 0.16), FillRule::Winding, Transform::identity(), None);
            pm.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
            ring(&mut pm, at, r, size * 0.07 * (1.0 - 0.5 * t), c, a * fade);
        }
        "rings" => {
            for i in 0..3 {
                let u = t * 1.5 - i as f32 * 0.25;
                if u > 0.0 && u < 1.0 {
                    ring(&mut pm, at, size * (0.2 + 1.3 * out(u)), size * 0.085 * (1.0 - 0.6 * u), c, a * (1.0 - u) * (1.0 - 0.2 * i as f32));
                }
            }
        }
        "burst" => {
            let (from, to) = (size * (0.45 + 0.75 * out(t)), size * (0.45 + 1.0 * out((t * 1.35).min(1.0))));
            let width = size * 0.10 * (1.0 - 0.55 * t);
            for (paint, width) in [(paint(edge(c), a * fade * EDGE), width * 1.25 + 1.6), (paint(c, a * fade), width)] {
                let mut pb = PathBuilder::new();
                for i in 0..8 {
                    let (s, k) = ((i as f32 + 0.5) * std::f32::consts::TAU / 8.0).sin_cos();
                    pb.move_to(at.0 + k * from, at.1 + s * from);
                    pb.line_to(at.0 + k * to.max(from + 0.1), at.1 + s * to.max(from + 0.1));
                }
                let pen = Stroke { width, line_cap: LineCap::Round, ..Default::default() };
                pm.stroke_path(&pb.finish()?, &paint, &pen, Transform::identity(), None);
            }
        }
        "spotlight" => {
            // A pool of light; the rest of the picture goes down with it
            // (`dim`).
            let k = swell(t);
            let r = size * 1.55;
            let at_alpha = |v: f32| tiny_skia::Color::from_rgba8(c[0], c[1], c[2], (a * k * v * 255.0) as u8);
            let center = Point::from_xy(at.0, at.1);
            let stops = vec![GradientStop::new(0.0, at_alpha(0.42)), GradientStop::new(0.55, at_alpha(0.26)), GradientStop::new(1.0, at_alpha(0.0))];
            let shader = RadialGradient::new(center, 0.0, center, r, stops, SpreadMode::Pad, Transform::identity())?;
            let p = Paint { shader, anti_alias: true, ..Default::default() };
            pm.fill_path(&PathBuilder::from_circle(at.0, at.1, r)?, &p, FillRule::Winding, Transform::identity(), None);
        }
        _ => return None,
    }
    Some(pm)
}

/// Up quickly, down slowly.
fn swell(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.2 { out(t / 0.2) } else { 1.0 - ((t - 0.2) / 0.8).powi(2) }
}

/// How much darker a spotlight leaves the rest, and how far from the click
/// that starts and is complete.
pub fn dim(t: f32, size: f32, alpha: f32) -> (f32, f32, f32) {
    (0.42 * swell(t) * alpha.clamp(0.0, 1.0).sqrt(), size * 1.5, size * 2.6)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_grow_fade_and_stay_in_their_square() {
        let size = 40.0;
        let side = (reach(size) * 2.0).ceil() as u32;
        let at = (side as f32 / 2.0, side as f32 / 2.0);
        for kind in KINDS {
            let sum = |t: f32| {
                let pm = draw(kind, t, size, [255, 200, 40, 153], 0.6, at, side).unwrap();
                let (w, px) = (side as usize, pm.pixels());
                assert!((0..w).all(|i| px[i].alpha() == 0 && px[i * w].alpha() == 0 && px[i * w + w - 1].alpha() == 0), "{kind} is cut at {t}");
                px.iter().map(|p| p.alpha() as u64).sum::<u64>()
            };
            assert!(sum(0.35) > 2000, "{kind} cannot be seen");
            assert!(sum(0.99) < sum(0.35) / 3, "{kind} does not go away");
        }
        assert!(draw("none", 0.5, size, [255; 4], 1.0, at, side).is_none());
        assert_eq!(dim(1.0, size, 0.6).0, 0.0);
    }
}
