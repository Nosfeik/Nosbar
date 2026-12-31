//! Freeform mode of the capture bar: the lasso drawn on the overlay. The
//! capture is its bounding box with everything outside the closed trace
//! transparent (antialiased edge, nonzero fill so loops stay filled).

use tiny_skia::{FillRule, LineCap, Mask, PathBuilder, Stroke, Transform};

use super::edit::Rgb;
use super::geom::Rect;

/// Pixels the trace spans, clipped to `screen`.
pub fn bounds(points: &[(i32, i32)], screen: Rect) -> Rect {
    let Some(&(x, y)) = points.first() else {
        return Rect::default();
    };
    let (mut x0, mut y0, mut x1, mut y1) = (x, y, x, y);
    for &(x, y) in points {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    Rect::new(x0, y0, x1 - x0 + 1, y1 - y0 + 1).intersect(screen)
}

/// An area worth cutting, not a click or a short scribble.
pub fn is_capture(points: &[(i32, i32)], screen: Rect) -> bool {
    points.len() >= 3 && bounds(points, screen).is_capture()
}

/// Coverage (0..=255) of the closed trace over `area`, row by row. Points are
/// pixel positions; the outline goes through the pixel centers.
pub fn mask(points: &[(i32, i32)], area: Rect) -> Option<Vec<u8>> {
    if area.is_empty() || points.len() < 3 {
        return None;
    }
    let mut m = Mask::new(area.w as u32, area.h as u32)?;
    let p = |(x, y): (i32, i32)| ((x - area.x) as f32 + 0.5, (y - area.y) as f32 + 0.5);
    let mut pb = PathBuilder::new();
    let (x, y) = p(points[0]);
    pb.move_to(x, y);
    for &q in &points[1..] {
        let (x, y) = p(q);
        pb.line_to(x, y);
    }
    pb.close();
    m.fill_path(&pb.finish()?, FillRule::Winding, true, Transform::identity());
    Some(m.take())
}

/// RGBA, not premultiplied.
#[derive(Clone, Debug, PartialEq)]
pub struct Rgba {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

/// The capture (`shot`, the crop of `bounds`) with `alpha` as its alpha.
pub fn cut(shot: &Rgb, alpha: &[u8]) -> Rgba {
    let mut data = Vec::with_capacity(shot.data.len() / 3 * 4);
    for (px, a) in shot.data.chunks_exact(3).zip(alpha) {
        data.extend_from_slice(&[px[0], px[1], px[2], *a]);
    }
    Rgba {
        w: shot.w,
        h: shot.h,
        data,
    }
}

/// Paint one segment of the trace (round ends, `width` px) into `m`, which
/// covers the whole screen. Returns the pixels it touched.
pub fn stroke(m: &mut Mask, from: (i32, i32), to: (i32, i32), width: f32) -> Rect {
    let mut pb = PathBuilder::new();
    let c = |(x, y): (i32, i32)| (x as f32 + 0.5, y as f32 + 0.5);
    let (a, b) = (c(from), c(to));
    pb.move_to(a.0, a.1);
    // A zero-length segment with a round cap is a dot.
    pb.line_to(b.0 + if from == to { 0.01 } else { 0.0 }, b.1);
    let stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        ..Stroke::default()
    };
    if let Some(path) = pb.finish().and_then(|p| p.stroke(&stroke, 1.0)) {
        m.fill_path(&path, FillRule::Winding, true, Transform::identity());
    }
    let pad = width.ceil() as i32 + 1;
    let x0 = from.0.min(to.0) - pad;
    let y0 = from.1.min(to.1) - pad;
    let x1 = from.0.max(to.0) + pad + 1;
    let y1 = from.1.max(to.1) + pad + 1;
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect::new(0, 0, 200, 100);

    fn square() -> Vec<(i32, i32)> {
        vec![(10, 10), (50, 10), (50, 40), (10, 40)]
    }

    #[test]
    fn bounds_cover_the_trace_and_stay_on_screen() {
        assert_eq!(bounds(&square(), SCREEN), Rect::new(10, 10, 41, 31));
        assert_eq!(bounds(&[(-5, 90), (250, 120), (20, 50)], SCREEN), Rect::new(0, 50, 200, 50));
        assert_eq!(bounds(&[], SCREEN), Rect::default());
        assert!(is_capture(&square(), SCREEN));
        // A click, a straight line or two points are not an area.
        assert!(!is_capture(&[(5, 5), (5, 5), (5, 5)], SCREEN));
        assert!(!is_capture(&[(5, 5), (80, 6), (150, 7)], SCREEN));
        assert!(!is_capture(&[(5, 5), (80, 60)], SCREEN));
    }

    #[test]
    fn inside_is_opaque_outside_is_transparent() {
        let pts = square();
        let area = bounds(&pts, SCREEN);
        let m = mask(&pts, area).unwrap();
        assert_eq!(m.len(), (area.w * area.h) as usize);
        let at = |x: i32, y: i32| m[((y - area.y) * area.w + (x - area.x)) as usize];
        assert_eq!(at(30, 25), 255);
        assert_eq!(at(11, 11), 255);
        // The trace runs through the centers of the border pixels: half covered.
        assert!((100..=160).contains(&at(10, 25)), "{}", at(10, 25));
        assert!((100..=160).contains(&at(30, 40)), "{}", at(30, 40));
    }

    #[test]
    fn a_triangle_keeps_only_its_area() {
        // Right triangle with legs of 60 px: the corner outside is empty.
        let pts = vec![(0, 0), (60, 0), (0, 60)];
        let area = bounds(&pts, SCREEN);
        let m = mask(&pts, area).unwrap();
        let at = |x: i32, y: i32| m[(y * area.w + x) as usize];
        assert_eq!(at(5, 5), 255);
        assert_eq!(at(55, 55), 0);
        assert_eq!(at(60, 60), 0);
        let covered: f64 = m.iter().map(|&a| a as f64 / 255.0).sum();
        // 60 × 60 / 2 = 1800 (the outline through pixel centers).
        assert!((covered - 1800.0).abs() < 40.0, "{covered}");
    }

    #[test]
    fn loops_stay_filled() {
        // A bow tie drawn as one trace: both halves are inside.
        let pts = vec![(0, 0), (80, 40), (80, 0), (0, 40)];
        let area = bounds(&pts, SCREEN);
        let m = mask(&pts, area).unwrap();
        let at = |x: i32, y: i32| m[(y * area.w + x) as usize];
        assert_eq!(at(10, 20), 255);
        assert_eq!(at(70, 20), 255);
        assert_eq!(at(40, 5), 0);
        // Going around twice is still inside (even-odd would empty it).
        let mut twice = square();
        twice.extend(square());
        let area = bounds(&twice, SCREEN);
        let m = mask(&twice, area).unwrap();
        assert_eq!(m[((25 - area.y) * area.w + (30 - area.x)) as usize], 255);
    }

    #[test]
    fn cut_puts_the_mask_in_the_alpha() {
        let shot = Rgb {
            w: 2,
            h: 1,
            data: vec![1, 2, 3, 4, 5, 6],
        };
        let out = cut(&shot, &[255, 0]);
        assert_eq!(out.data, vec![1, 2, 3, 255, 4, 5, 6, 0]);
        assert_eq!((out.w, out.h), (2, 1));
    }

    #[test]
    fn stroke_damage_covers_the_painted_pixels() {
        let mut m = Mask::new(200, 100).unwrap();
        let dmg = stroke(&mut m, (20, 20), (60, 50), 3.0);
        let mut painted = 0;
        for y in 0..100 {
            for x in 0..200 {
                if m.data()[y * 200 + x] > 0 {
                    painted += 1;
                    assert!(dmg.contains(x as i32, y as i32), "{x},{y}");
                }
            }
        }
        assert!(painted > 100);
        // A dot (press without moving) still paints.
        let mut m = Mask::new(50, 50).unwrap();
        stroke(&mut m, (10, 10), (10, 10), 4.0);
        assert!(m.data()[10 * 50 + 10] > 0);
    }
}
