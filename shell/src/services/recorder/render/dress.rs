//! The webcam without the room it was in: out of focus, or something else in
//! its place. By a matte (`recorder::matte`) that says where somebody is, on
//! the planes of its picture, before it goes into its bubble.

use tiny_skia::Pixmap;

use super::super::project::CameraLook;
use super::back;
use super::planes::{Frame, Place, Sampler, Scratch};
use super::probe::Color;

/// How far out of focus the room goes, in parts of the short side of the
/// webcam: the least and the most.
const SOFT: (f32, f32) = (0.008, 0.06);
/// The room is worked out at about this many rows.
const ROWS: usize = 180;

/// `x` in between its pixels, `w` wide, made `tw` by `th`: `each` gets every
/// row.
fn grow(x: &[f32], (w, h): (usize, usize), (tw, th): (usize, usize), mut each: impl FnMut(usize, &[f32])) {
    let along = |to: usize, from: usize| {
        (0..to).map(move |i| {
            let at = ((i as f32 + 0.5) * from as f32 / to as f32 - 0.5).clamp(0.0, (from - 1) as f32);
            (at as usize, (at as usize + 1).min(from - 1), at.fract())
        })
    };
    let cols: Vec<_> = along(tw, w).collect();
    let (mut tall, mut row) = (vec![0.0f32; w], vec![0.0f32; tw]);
    for (y, (a, b, k)) in along(th, h).enumerate() {
        for (o, (p, q)) in tall.iter_mut().zip(x[a * w..][..w].iter().zip(&x[b * w..][..w])) {
            *o = p + (q - p) * k;
        }
        for (o, (l, r, k)) in row.iter_mut().zip(&cols) {
            *o = tall[*l] + (tall[*r] - tall[*l]) * k;
        }
        each(y, &row);
    }
}

/// How much of somebody there is in each pixel of a `w` by `h` picture: 0 to
/// 256.
fn cover(matte: &Frame, w: usize, h: usize) -> Vec<u16> {
    let (y0, k) = if matte.color.full { (0.0, 1.0) } else { (16.0, 255.0 / 219.0) };
    // What the encoder left of nobody and of somebody.
    let level = |v: f32| ((((v - y0) * k - 5.0) * (256.0 / 245.0)).clamp(0.0, 256.0) + 0.5) as u16;
    let from: Vec<f32> = matte.plane(0).0.iter().map(|v| *v as f32).collect();
    let mut out = vec![0u16; w * h];
    grow(&from, (matte.w, matte.h), (w, h), |y, row| {
        out[y * w..][..w].iter_mut().zip(row).for_each(|(o, v)| *o = level(*v));
    });
    out
}

/// Three means one after another, that look like a bell of `sigma` pixels.
/// Past the edges there is nothing.
fn blur(x: &mut Vec<f32>, w: usize, h: usize, sigma: f32) {
    let r = (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0).round().max(1.0) as usize;
    let by = 1.0 / (2 * r + 1) as f32;
    let mut out = vec![0.0f32; w * h];
    for _ in 0..3 {
        for (o, row) in out.chunks_exact_mut(w).zip(x.chunks_exact(w)) {
            let mut sum: f32 = row[..r.min(w)].iter().sum();
            for i in 0..w {
                sum += if i + r < w { row[i + r] } else { 0.0 };
                sum -= if i > r { row[i - r - 1] } else { 0.0 };
                o[i] = sum * by;
            }
        }
        let mut sums = vec![0.0f32; w];
        for row in out.chunks_exact(w).take(r.min(h)) {
            sums.iter_mut().zip(row).for_each(|(s, v)| *s += v);
        }
        for y in 0..h {
            if y + r < h {
                sums.iter_mut().zip(&out[(y + r) * w..][..w]).for_each(|(s, v)| *s += v);
            }
            if y > r {
                sums.iter_mut().zip(&out[(y - r - 1) * w..][..w]).for_each(|(s, v)| *s -= v);
            }
            x[y * w..][..w].iter_mut().zip(&sums).for_each(|(o, s)| *o = s * by);
        }
    }
}

/// A picture made small, weighed by who is in it: the light and colors of
/// the room times how much room there is in each pixel, and that; and the
/// same of whoever is there.
struct Small {
    w: usize,
    h: usize,
    room: [Vec<f32>; 4],
    body: [Vec<f32>; 4],
}

impl Small {
    fn new(cam: &Frame, who: &[u16]) -> Small {
        // Even, so that the colors end in the same pixels.
        let d = (cam.w.min(cam.h) / ROWS / 2 * 2).max(2);
        let (w, h) = (cam.w.div_ceil(d), cam.h.div_ceil(d));
        let none = || std::array::from_fn(|_| vec![0.0f32; w * h]);
        let mut s = Small { w, h, room: none(), body: none() };
        for plane in 0..3 {
            let (px, pw, ph) = cam.plane(plane);
            let (cell, step) = if plane == 0 { (d, 1) } else { (d / 2, 2) };
            for y in 0..h {
                let rows = y * cell..((y + 1) * cell).min(ph);
                let mut sums = vec![[0u32; 3]; w];
                for r in rows {
                    let line = &px[r * pw..][..pw];
                    let own = &who[(r * step).min(cam.h - 1) * cam.w..][..cam.w];
                    for (i, (sum, part)) in sums.iter_mut().zip(line.chunks(cell)).enumerate() {
                        for (k, v) in part.iter().enumerate() {
                            let a = own[((i * cell + k) * step).min(cam.w - 1)] as u32;
                            sum[0] += *v as u32 * (256 - a);
                            sum[1] += *v as u32 * a;
                            sum[2] += a + (1 << 16);
                        }
                    }
                }
                for (i, [room, body, n]) in sums.into_iter().enumerate() {
                    let many = ((n >> 16).max(1) * 256) as f32;
                    s.room[plane][y * w + i] = room as f32 / many;
                    s.body[plane][y * w + i] = body as f32 / many;
                    if plane == 0 {
                        let a = (n & 0xffff) as f32 / many;
                        (s.room[3][y * w + i], s.body[3][y * w + i]) = (1.0 - a, a);
                    }
                }
            }
        }
        s
    }

    /// One of the two out of focus, without anything of the other in it.
    fn soft(&self, of: &[Vec<f32>; 4], sigma: f32) -> [Vec<f32>; 3] {
        let mut all = of.clone();
        all.iter_mut().for_each(|p| blur(p, self.w, self.h, sigma));
        let [y, u, v, much] = all;
        [(y, 0), (u, 1), (v, 2)].map(|(mut p, i)| {
            for (k, (o, m)) in p.iter_mut().zip(&much).enumerate() {
                // Far inside the other there is nothing to say: what there is.
                *o = if *m > 1e-3 { *o / m } else { self.room[i][k] + self.body[i][k] };
            }
            p
        })
    }
}

/// `rgb` as it is written in a picture of this color.
fn written(c: Color, [r, g, b]: [f32; 3]) -> [f32; 3] {
    let (kr, kb) = if c.sd { (0.299, 0.114) } else { (0.2126, 0.0722) };
    let y = kr * r + (1.0 - kr - kb) * g + kb * b;
    let (y0, ky, kc) = if c.full { (0.0, 1.0, 1.0) } else { (16.0, 219.0 / 255.0, 224.0 / 255.0) };
    [y0 + y * ky, 128.0 + (b - y) / (2.0 * (1.0 - kb)) * kc, 128.0 + (r - y) / (2.0 * (1.0 - kr)) * kc]
}

fn byte(v: f32) -> u8 {
    (v + 0.5).clamp(0.0, 255.0) as u8
}

/// What goes where the room was.
pub enum Behind<'a> {
    /// The room itself, this much out of focus (0..1).
    Room(f32),
    Color([u8; 3]),
    /// A picture as big as the webcam's (`backdrop`).
    Picture(&'a Frame),
}

/// What a project puts there. None: the room, as it is. The background of
/// the video, which is what an empty color says, is for who has it.
pub fn behind(look: &CameraLook) -> Option<Behind<'static>> {
    match look.room.as_str() {
        "blur" => Some(Behind::Room(if look.room_blur.is_finite() { look.room_blur.clamp(0.0, 1.0) } else { 0.5 })),
        "none" => {
            let c = back::color(&look.room_color, [0, 0, 0, 0]);
            Some(Behind::Color([c[0], c[1], c[2]]))
        }
        _ => None,
    }
}

/// `cam` with something else behind who is in it.
pub fn dress(cam: &Frame, matte: &Frame, with: &Behind) -> Frame {
    let mut out = Frame::flat(cam.w as u32, cam.h as u32, 0);
    out.color = cam.color;
    if cam.w * cam.h == 0 || matte.w * matte.h == 0 {
        return cam.clone();
    }
    let who = cover(matte, cam.w, cam.h);
    let small = Small::new(cam, &who);
    let size = (small.w, small.h);
    let short = small.w.min(small.h) as f32;
    let (room, body) = match with {
        Behind::Room(much) => (small.soft(&small.room, (SOFT.0 + (SOFT.1 - SOFT.0) * much) * short), None),
        // Something of the room is left in the edge of whoever was in front
        // of it: that much of its color is taken away.
        _ => (small.soft(&small.room, 1.5), Some(small.soft(&small.body, 1.5))),
    };
    let color = match with {
        Behind::Color(c) => written(cam.color, c.map(f32::from)),
        _ => [0.0; 3],
    };
    for plane in 0..3 {
        let (from, w, h) = cam.plane(plane);
        let step = if plane == 0 { 1 } else { 2 };
        // Of each pixel of this plane: the light has one, the colors four.
        let much = |x: usize, y: usize| {
            let at = |x: usize, y: usize| who[y.min(cam.h - 1) * cam.w + x.min(cam.w - 1)];
            if step == 1 { at(x, y) } else { (at(2 * x, 2 * y) + at(2 * x + 1, 2 * y) + at(2 * x, 2 * y + 1) + at(2 * x + 1, 2 * y + 1) + 2) / 4 }
        };
        let own = body.as_ref().map(|b| {
            let mut big = vec![0.0f32; w * h];
            grow(&b[plane], size, (w, h), |y, row| big[y * w..][..w].copy_from_slice(row));
            big
        });
        let other = match with {
            Behind::Picture(p) if (p.w, p.h) == (cam.w, cam.h) => Some(p.plane(plane).0),
            _ => None,
        };
        let to = out.plane_mut(plane).0;
        grow(&room[plane], size, (w, h), |y, row| {
            let to = &mut to[y * w..][..w];
            let from = &from[y * w..][..w];
            for (x, (o, (v, room))) in to.iter_mut().zip(from.iter().zip(row)).enumerate() {
                let a = much(x, y);
                if a >= 256 {
                    *o = *v;
                    continue;
                }
                let k = a as f32 / 256.0;
                let new = match (with, other) {
                    // With a grain, or there would be steps in it.
                    (Behind::Room(_), _) => *room + back::grain(x, y) - 0.5,
                    (_, Some(p)) => p[y * w + x] as f32,
                    _ => color[plane],
                };
                let mine = match &own {
                    Some(own) if a > 0 => {
                        let own = own[y * w + x];
                        (own + k * (*v as f32 - k * own - (1.0 - k) * room)).clamp(0.0, 255.0)
                    }
                    _ => *v as f32,
                };
                *o = byte(new + (mine - new) * k);
            }
        });
    }
    out
}

/// What the video has behind, as a picture for the webcam: all of it, in the
/// size of `cam`, and turned if the webcam will be.
pub enum View<'a> {
    Still(&'a Pixmap),
    Video(&'a Frame),
}

pub fn backdrop(from: View, cam: &Frame, mirror: bool) -> Option<Frame> {
    let (w, h) = (cam.w, cam.h);
    let mut px = match from {
        View::Still(p) => back::cover(p, w as u32, h as u32)?.take(),
        View::Video(f) => {
            let s = (w as f64 / f.w as f64).max(h as f64 / f.h as f64);
            let over = |side: usize, long: usize| Place { at: (side as f64 - long as f64 * s) / 2.0, scale: s, from: 0, to: long };
            let all = Sampler::new(f, over(w, f.w), over(h, f.h), (0, w), (0, h));
            let (mut out, mut s) = (vec![0u8; w * h * 4], Scratch::default());
            out.chunks_exact_mut(w * 4).enumerate().for_each(|(y, row)| all.row(y, &mut s, row));
            out
        }
    };
    if mirror {
        px.chunks_exact_mut(w * 4).for_each(|row| row.as_chunks_mut::<4>().0.reverse());
    }
    let mut out = Frame::flat(w as u32, h as u32, 0);
    out.color = cam.color;
    let px = px.as_chunks::<4>().0;
    let at = |x: usize, y: usize| px[y.min(h - 1) * w + x.min(w - 1)];
    let rgb = |p: [u8; 4]| [p[0] as f32, p[1] as f32, p[2] as f32];
    for (o, p) in out.plane_mut(0).0.iter_mut().zip(px) {
        *o = byte(written(cam.color, rgb(*p))[0]);
    }
    for plane in 1..3 {
        let (to, cw, _) = out.plane_mut(plane);
        for (i, o) in to.iter_mut().enumerate() {
            let (x, y) = (i % cw * 2, i / cw * 2);
            let four = [at(x, y), at(x + 1, y), at(x, y + 1), at(x + 1, y + 1)].map(rgb);
            *o = byte(written(cam.color, std::array::from_fn(|c| four.iter().map(|p| p[c]).sum::<f32>() / 4.0))[plane]);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Somebody bright on the left of a dark room with a white lamp in it.
    fn scene() -> (Frame, Frame) {
        let (w, h) = (320, 180);
        let mut cam = Frame::flat(w, h, 40);
        let mut matte = Frame::flat(w / 2, h / 2, 0);
        matte.color.full = true;
        for (i, v) in cam.plane_mut(0).0.iter_mut().enumerate() {
            let (x, y) = (i % 320, i / 320);
            *v = if x < 100 { 200 } else if (200..210).contains(&x) && (80..90).contains(&y) { 235 } else { 40 };
        }
        for (i, v) in matte.plane_mut(0).0.iter_mut().enumerate() {
            *v = if i % 160 < 50 { 255 } else { 0 };
        }
        (cam, matte)
    }

    fn at(f: &Frame, x: usize, y: usize) -> i32 {
        f.plane(0).0[y * f.w + x] as i32
    }

    #[test]
    fn the_room_is_out_of_focus_and_nobody_shines_on_it() {
        let (cam, matte) = scene();
        let out = dress(&cam, &matte, &Behind::Room(0.5));
        assert_eq!((out.w, out.h, out.color), (cam.w, cam.h, cam.color));
        // Whoever is there stays as they were.
        assert!((0..95).all(|x| at(&out, x, 90) == 200));
        // The lamp is a glow, and next to somebody bright it is as dark as it was.
        assert!((60..200).contains(&at(&out, 205, 85)) && at(&out, 215, 85) > 45, "{} {}", at(&out, 205, 85), at(&out, 215, 85));
        assert!((104..130).all(|x| (at(&out, x, 20) - 40).abs() < 4), "{:?}", (100..110).map(|x| at(&out, x, 20)).collect::<Vec<_>>());
        // The more, the less is left of it.
        let more = dress(&cam, &matte, &Behind::Room(1.0));
        assert!(at(&more, 205, 85) < at(&out, 205, 85));
    }

    #[test]
    fn something_else_goes_where_the_room_was() {
        let (cam, matte) = scene();
        let out = dress(&cam, &matte, &Behind::Color([255, 0, 0]));
        let red = written(cam.color, [255.0, 0.0, 0.0]).map(|v| v.round() as i32);
        assert_eq!((at(&out, 50, 90), at(&out, 205, 85), at(&out, 300, 20)), (200, red[0], red[0]));
        assert_eq!(out.plane(2).0[45 * 160 + 140] as i32, red[2]);
        assert_eq!(out.plane(2).0[45 * 160 + 20], 128);
        // In the edge there is nothing darker than both.
        assert!((90..110).all(|x| at(&out, x, 90) >= red[0] - 3));
        // A picture, turned over if the webcam is.
        let mut pm = Pixmap::new(320, 180).unwrap();
        pm.fill(tiny_skia::Color::BLACK);
        pm.pixels_mut().iter_mut().enumerate().filter(|(i, _)| i % 320 < 160).for_each(|(_, p)| *p = tiny_skia::PremultipliedColorU8::from_rgba(255, 255, 255, 255).unwrap());
        for (mirror, light) in [(false, 16), (true, 235)] {
            let p = backdrop(View::Still(&pm), &cam, mirror).unwrap();
            let out = dress(&cam, &matte, &Behind::Picture(&p));
            assert_eq!((at(&out, 50, 90), at(&out, 300, 90)), (200, light));
        }
    }

    #[test]
    fn a_project_says_what_goes_there() {
        let look = |room: &str, color: &str| CameraLook { room: room.into(), room_color: color.into(), ..CameraLook::default() };
        assert!(behind(&CameraLook::default()).is_none() && behind(&look("other", "")).is_none());
        assert!(matches!(behind(&look("blur", "")), Some(Behind::Room(v)) if v > 0.0));
        assert!(matches!(behind(&look("none", "#102030")), Some(Behind::Color([16, 32, 48]))));
    }
}
