//! Where things are in the finished frame, as fractions of it: the hole the
//! recording shows in and, with the zoom of the moment, where a point of the
//! recording lands. For the handles on the preview.

use super::cut;
use crate::services::recorder::project::{Clip, Project, Zoom};
use crate::services::recorder::render;
use crate::services::recorder::render::layout::{lay, Laid, Layout};

fn first(p: &Project) -> Option<&Clip> {
    let id = p.timeline.first().map(|x| x.clip);
    p.clips.iter().find(|c| Some(c.id) == id).or(p.clips.first())
}

fn crop(p: &Project) -> [f32; 4] {
    let [x, y, w, h] = p.frame.crop;
    if w > 0.01 && h > 0.01 { [x, y, w.min(1.0), h.min(1.0)] } else { [0.0, 0.0, 1.0, 1.0] }
}

/// Size of the finished video.
pub fn size(p: &Project) -> (u32, u32) {
    let (cw, ch) = first(p).map_or((1920, 1080), |c| (c.width.max(2), c.height.max(2)));
    let [_, _, w, h] = crop(p);
    let (cw, ch) = (cw as f32 * w, ch as f32 * h);
    let own = cw / ch;
    let aspect = if p.frame.aspect > 0.0 { p.frame.aspect } else { own };
    let even = |v: f32| ((v / 2.0).round() as u32 * 2).max(2);
    let (ew, eh) = (p.export.width as f32, p.export.height as f32);
    // As long as the recording on its longest side.
    let long = cw.max(ch);
    match (p.export.width, p.export.height) {
        (0, 0) if aspect >= 1.0 => (even(long), even(long / aspect)),
        (0, 0) => (even(long * aspect), even(long)),
        (0, _) => (even(eh * aspect), even(eh)),
        (_, 0) => (even(ew), even(ew / aspect)),
        _ => (even(ew), even(eh)),
    }
}

/// Where a clip (the first one, without it) and its webcam go, and the size
/// of the frame, when it has not the shape of the recording.
pub fn laid(p: &Project, clip: Option<u32>) -> Option<(Laid, (u32, u32))> {
    let id = clip.or(first(p).map(|c| c.id))?;
    let size = render::size(p);
    let l = lay(p, p.clips.iter().position(|c| c.id == id)?, size.0, size.1);
    (l.layout != Layout::Own).then_some((l, size))
}

/// Pixels as fractions of the frame.
fn part((w, h): (u32, u32), x: f64, y: f64, cw: f64, ch: f64) -> [f32; 4] {
    let (w, h) = (f64::from(w), f64::from(h));
    [x / w, y / h, cw / w, ch / h].map(|v| v as f32)
}

/// The webcam when it is a piece of the frame.
pub fn piece(p: &Project, clip: Option<u32>) -> Option<[f32; 4]> {
    let (l, size) = laid(p, clip)?;
    l.camera.map(|c| part(size, c.x, c.y, c.w, c.h))
}

/// Where the recording shows: x, y, w, h of the output.
pub fn content(p: &Project) -> [f32; 4] {
    if let Some((Some(c), size)) = laid(p, None).map(|(l, size)| (l.window, size)) {
        return part(size, c.x, c.y, c.w, c.h);
    }
    let (w, h) = size(p);
    let (w, h) = (w as f32, h as f32);
    let short = w.min(h);
    let [top, right, bottom, left] = p.frame.pad.map(|v| v.clamp(0.0, 0.45) * short);
    let (aw, ah) = ((w - left - right).max(2.0), (h - top - bottom).max(2.0));
    let (cw, ch) = first(p).map_or((w, h), |c| (c.width.max(2) as f32, c.height.max(2) as f32));
    let [_, _, fx, fy] = crop(p);
    let ratio = (cw * fx) / (ch * fy);
    let (rw, rh) = if aw / ah > ratio { (ah * ratio, ah) } else { (aw, aw / ratio) };
    [(left + (aw - rw) / 2.0) / w, (top + (ah - rh) / 2.0) / h, rw / w, rh / h]
}

/// How `z` moves: its own way, or the one of all of them.
pub fn motion(p: &Project, z: &Zoom) -> render::Motion {
    render::Motion::of(if z.motion.is_empty() { &p.motion } else { &z.motion })
}

/// The zoom at clip time `c`, and how much of it there is (0..=1).
pub fn zoom_at(p: &Project, clip: u32, c: f64, speed: f64) -> Option<(&Zoom, f32)> {
    let z = p.zooms.iter().find(|z| z.clip == clip && c >= z.at as f64 && c < (z.at + z.len) as f64)?;
    let (a, b) = (c - z.at as f64, (z.at + z.len) as f64 - c);
    Some((z, motion(p, z).share(a, b, speed) as f32))
}

/// What shows of the recording, `scale` times bigger over the background that
/// stays: its point (`x`, `y`) is as near the middle as it gets without
/// showing more background. x, y, w, h of the output.
fn grown(p: &Project, scale: f32, x: f32, y: f32) -> [f32; 4] {
    let ([bx, by, bw, bh], [cx, cy, cw, ch]) = (content(p), crop(p));
    let s = scale.max(1.0);
    let along = |at: f32, long: f32, c: f32| (0.5 - c * long * s).clamp(at + long - long * s, at);
    [along(bx, bw, (x - cx) / cw), along(by, bh, (y - cy) / ch), bw * s, bh * s]
}

/// The part of the output without a zoom that one of `scale` on (`x`, `y`)
/// fills it with: x, y, w, h.
pub fn view(p: &Project, scale: f32, x: f32, y: f32) -> [f32; 4] {
    let (base, to, s) = (content(p), grown(p, scale, x, y), scale.max(1.0));
    [base[0] - to[0] / s, base[1] - to[1] / s, 1.0 / s, 1.0 / s]
}

/// The same with the recording at `r` of the frame.
pub fn aim(p: &Project, z: &Zoom, r: [f32; 4]) -> [f32; 4] {
    let Some((l, _)) = laid(p, Some(z.clip)) else { return view(p, z.scale, z.x, z.y) };
    let c = crop(p).map(f64::from);
    let to = l.zoomed(f64::from(z.scale).max(1.0), [(f64::from(z.x) - c[0]) / c[2], (f64::from(z.y) - c[1]) / c[3]]);
    let hole = l.view().1;
    // What is seen, in parts of the recording.
    let (u, v) = (c[0] + (hole.x - to.x) / to.w * c[2], c[1] + (hole.y - to.y) / to.h * c[3]);
    let (uw, vh) = (hole.w / to.w * c[2], hole.h / to.h * c[3]);
    let at = |o: f32, long: f32, v: f64| o + long * v as f32;
    [at(r[0], r[2], u), at(r[1], r[3], v), r[2] * uw as f32, r[3] * vh as f32]
}

/// Where the whole recording falls at timeline time `t`: a point (u, v) of
/// it is at (x + u*w, y + v*h) of the output.
pub fn placed(p: &Project, t: u64) -> [f32; 4] {
    let now = cut::at(p, t as f64).map(|(i, c)| (p.timeline[i].clip, c, f64::from(p.timeline[i].speed)));
    if let Some((l, size)) = laid(p, now.map(|n| n.0)) {
        let [cx, cy, cw, ch] = crop(p).map(f64::from);
        let of = |c: render::layout::Card| part(size, c.x, c.y, c.w, c.h);
        let mut card = of(l.card);
        if let Some((z, k)) = now.and_then(|(clip, c, speed)| zoom_at(p, clip, c, speed)) {
            let to = of(l.zoomed(f64::from(z.scale).max(1.0), [(f64::from(z.x) - cx) / cw, (f64::from(z.y) - cy) / ch]));
            card = std::array::from_fn(|i| card[i] + (to[i] - card[i]) * k);
        }
        let (w, h) = (card[2] / cw as f32, card[3] / ch as f32);
        return [card[0] - cx as f32 * w, card[1] - cy as f32 * h, w, h];
    }
    let base = content(p);
    let card = cut::at(p, t as f64)
        .and_then(|(i, c)| zoom_at(p, p.timeline[i].clip, c, f64::from(p.timeline[i].speed)))
        .map_or(base, |(z, k)| {
            let to = grown(p, z.scale, z.x, z.y);
            std::array::from_fn(|i| base[i] + (to[i] - base[i]) * k)
        });
    let [x, y, w, h] = crop(p);
    let (w, h) = (card[2] / w, card[3] / h);
    [card[0] - x * w, card[1] - y * h, w, h]
}

#[cfg(test)]
mod tests {
    use super::super::cut::tests::project;
    use super::*;

    #[test]
    fn the_hole_keeps_the_shape_of_the_recording() {
        let mut p = project();
        assert_eq!(size(&p), (1920, 1080));
        let ratio = |p: &Project| {
            let ((w, h), c) = (size(p), content(p));
            (c[2] * w as f32) / (c[3] * h as f32)
        };
        assert!((ratio(&p) - 16.0 / 9.0).abs() < 0.01);
        p.frame.aspect = 9.0 / 16.0;
        assert_eq!(size(&p), (1080, 1920));
        assert!((ratio(&p) - 16.0 / 9.0).abs() < 0.01);
        p.frame.crop = [0.25, 0.0, 0.5, 1.0];
        assert!((ratio(&p) - 8.0 / 9.0).abs() < 0.01);
        p.frame.aspect = 0.0;
        p.export.height = 720;
        assert_eq!(size(&p), (640, 720));
        p.frame.pad = [0.0; 4];
        let c = content(&p);
        assert!(c[0].abs() < 1e-3 && (c[2] - 1.0).abs() < 1e-3);
    }

    #[test]
    fn in_a_tall_frame_the_zoom_is_inside_of_the_piece() {
        use crate::services::recorder::formats;
        let mut p = project();
        p.clips[0].camera = true;
        p.zooms = vec![Zoom { clip: 1, at: 1_000, len: 4_000, scale: 2.0, x: 0.6, y: 0.4, ..Default::default() }];
        formats::choose(&mut p, "reels");
        assert_eq!(p.frame.layout, "stack");
        let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3);
        for layout in ["stack", "fit", "fill"] {
            p.frame.layout = layout.into();
            let (hole, rest, zoomed) = (content(&p), placed(&p, 0), placed(&p, 3_000));
            if layout != "fill" {
                assert!(near(hole, rest) && hole[3] < 0.5, "{layout}");
            }
            // It still covers its piece.
            assert!(zoomed[0] <= hole[0] + 1e-4 && zoomed[0] + zoomed[2] >= hole[0] + hole[2] - 1e-4 && zoomed[2] > rest[2] * 1.3, "{layout}");
            // What it was aimed at is what shows then.
            let b = aim(&p, &p.zooms[0], rest);
            let back = |v: f32, r: usize, to: &[f32; 4]| to[r] + (v - rest[r]) / rest[r + 2] * to[r + 2];
            assert!(near([back(b[0], 0, &zoomed), back(b[1], 1, &zoomed), b[2] / rest[2] * zoomed[2], b[3] / rest[3] * zoomed[3]], hole), "{layout}: {b:?} {hole:?}");
            assert_eq!(piece(&p, None).is_some(), layout == "stack");
        }
    }

    #[test]
    fn a_zoom_puts_its_point_in_the_middle() {
        let mut p = project();
        let at = |p: &Project, t, (u, v): (f32, f32)| {
            let r = placed(p, t);
            (r[0] + u * r[2], r[1] + v * r[3])
        };
        let hole = content(&p);
        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
        assert!(near(at(&p, 0, (0.0, 0.0)), (hole[0], hole[1])));
        p.zooms = vec![Zoom { clip: 1, at: 1_000, len: 4_000, scale: 2.0, x: 0.6, y: 0.4, ..Default::default() }];
        let mid = (hole[0] + hole[2] / 2.0, hole[1] + hole[3] / 2.0);
        assert!(near(at(&p, 3_000, (0.6, 0.4)), mid));
        // And that is the middle of the part it fills the frame with.
        let v = view(&p, 2.0, 0.6, 0.4);
        assert!(near((v[0] + v[2] / 2.0, v[1] + v[3] / 2.0), at(&p, 0, (0.6, 0.4))) && v[2] == 0.5);
        assert!(near(at(&p, 900, (0.5, 0.5)), mid));
        // In a corner it stays inside of the recording.
        p.zooms[0].x = 0.0;
        p.zooms[0].y = 0.0;
        assert!(near(at(&p, 3_000, (0.0, 0.0)), (hole[0], hole[1])));
    }
}
