//! Pixel work big enough to share between threads: scaling, rounded copies
//! and shadows. Everything is premultiplied RGBA.

use std::sync::OnceLock;

use tiny_skia::Pixmap;

use super::frame::R;

/// Less than this many bytes is quicker on one thread.
const SHARE: usize = 1 << 20;

fn workers() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| std::thread::available_parallelism().map_or(1, |n| n.get()).min(8))
}

/// Split `data` in bands of whole rows and call `f(first row, band)` on
/// each, on several threads when there is enough to do.
pub fn bands(data: &mut [u8], stride: usize, f: impl Fn(usize, &mut [u8]) + Sync) {
    let rows = data.len() / stride.max(1);
    let n = if data.len() < SHARE { 1 } else { workers().min(rows) };
    if n <= 1 {
        return f(0, data);
    }
    let per = rows.div_ceil(n);
    let f = &f;
    std::thread::scope(|s| {
        let mut parts = data.chunks_mut(per * stride).enumerate();
        let first = parts.next();
        for (i, band) in parts {
            s.spawn(move || f(i * per, band));
        }
        if let Some((_, band)) = first {
            f(0, band);
        }
    });
}

fn catmull_rom(x: f32) -> f32 {
    let x = x.abs();
    if x < 1.0 {
        (1.5 * x - 2.5) * x * x + 1.0
    } else if x < 2.0 {
        ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0
    } else {
        0.0
    }
}

/// The filter along one axis: for each target pixel from `lo` on, the first
/// source pixel it reads, `taps` weights and how much of it is covered.
struct Axis {
    lo: usize,
    first: Vec<u32>,
    weights: Vec<f32>,
    cover: Vec<f32>,
    taps: usize,
}

impl Axis {
    fn new(src: usize, dst: usize, scale: f32, offset: f32) -> Option<Axis> {
        let end = offset + src as f32 * scale;
        let lo = offset.floor().max(0.0) as usize;
        let hi = (end.ceil().max(0.0) as usize).min(dst);
        if lo >= hi || src == 0 || scale <= 0.0 {
            return None;
        }
        // Shrinking: the filter covers all the pixels that end up in one.
        let shrink = scale.min(1.0);
        let reach = 2.0 / shrink;
        let taps = ((2.0 * reach).ceil() as usize + 1).min(src);
        let n = hi - lo;
        let mut a = Axis { lo, first: Vec::with_capacity(n), weights: vec![0.0; n * taps], cover: Vec::with_capacity(n), taps };
        for (i, w) in a.weights.chunks_exact_mut(taps).enumerate() {
            let d = (lo + i) as f32;
            let c = (d + 0.5 - offset) / scale - 0.5;
            let from = (c - reach).ceil() as i64;
            let to = (c + reach).floor() as i64;
            let base = from.clamp(0, (src - taps) as i64);
            let mut sum = 0.0;
            for x in from..=to {
                let k = catmull_rom((x as f32 - c) * shrink);
                // Past the edge: the edge again.
                let at = (x.clamp(0, src as i64 - 1) - base).clamp(0, taps as i64 - 1) as usize;
                w[at] += k;
                sum += k;
            }
            if sum != 0.0 {
                w.iter_mut().for_each(|v| *v /= sum);
            }
            a.first.push(base as u32);
            a.cover.push(((d + 1.0).min(end) - d.max(offset)).clamp(0.0, 1.0));
        }
        Some(a)
    }

    fn at(&self, i: usize) -> (usize, &[f32]) {
        (self.first[i] as usize, &self.weights[i * self.taps..(i + 1) * self.taps])
    }
}

/// `src` over `dst`, scaled by `scale` with its corner at `at` (`dst`
/// pixels; edges between pixels are soft).
pub fn place(dst: &mut Pixmap, src: &Pixmap, scale: (f32, f32), at: (f32, f32)) {
    let whole = |v: f32| (v - v.round()).abs() < 1e-3;
    if scale == (1.0, 1.0) && whole(at.0) && whole(at.1) {
        return copy_rounded(dst, src, at.0.round() as i32, at.1.round() as i32, 0.0);
    }
    let (sw, sh) = (src.width() as usize, src.height() as usize);
    let (dw, dh) = (dst.width() as usize, dst.height() as usize);
    let (Some(ax), Some(ay)) = (Axis::new(sw, dw, scale.0, at.0), Axis::new(sh, dh, scale.1, at.1)) else { return };
    let cols = ax.first.len();
    let from = src.data();
    let stride = dw * 4;
    let (top, bottom) = (ay.lo, ay.lo + ay.first.len());
    bands(&mut dst.data_mut()[top * stride..bottom * stride], stride, |y0, band| {
        let n = band.len() / stride;
        let r0 = ay.at(y0).0;
        let r1 = ay.at(y0 + n - 1).0 + ay.taps;
        // Across first, only the source rows of this band.
        let mut wide = vec![0f32; (r1 - r0) * cols * 4];
        for (r, out) in (r0..r1).zip(wide.chunks_exact_mut(cols * 4)) {
            let row = &from[r * sw * 4..(r + 1) * sw * 4];
            for (i, o) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let (first, w) = ax.at(i);
                let mut acc = [0f32; 4];
                for (px, w) in row[first * 4..].as_chunks::<4>().0.iter().zip(w) {
                    for c in 0..4 {
                        acc[c] += px[c] as f32 * w;
                    }
                }
                *o = acc;
            }
        }
        let mut acc = vec![0f32; cols * 4];
        for (i, row) in band.chunks_exact_mut(stride).enumerate() {
            let (first, w) = ay.at(y0 + i);
            acc.fill(0.0);
            for (k, w) in w.iter().enumerate() {
                let r = &wide[(first + k - r0) * cols * 4..][..cols * 4];
                for (a, v) in acc.iter_mut().zip(r) {
                    *a += v * w;
                }
            }
            let cy = ay.cover[y0 + i];
            let out = &mut row[ax.lo * 4..(ax.lo + cols) * 4];
            for ((o, s), cx) in out.as_chunks_mut::<4>().0.iter_mut().zip(acc.as_chunks::<4>().0).zip(&ax.cover) {
                let cov = cx * cy;
                let a = s[3].clamp(0.0, 255.0);
                if cov >= 1.0 && a >= 254.5 {
                    for c in 0..3 {
                        o[c] = (s[c] + 0.5).clamp(0.0, 255.0) as u8;
                    }
                    o[3] = 255;
                } else {
                    let keep = 1.0 - a * cov / 255.0;
                    for c in 0..3 {
                        o[c] = (s[c].clamp(0.0, a) * cov + o[c] as f32 * keep + 0.5) as u8;
                    }
                    o[3] = (a * cov + o[3] as f32 * keep + 0.5) as u8;
                    for c in 0..3 {
                        o[c] = o[c].min(o[3]);
                    }
                }
            }
        }
    });
}

/// `src` at exactly `w`x`h` pixels.
pub fn resize(src: &Pixmap, w: u32, h: u32) -> Pixmap {
    let (w, h) = (w.max(1), h.max(1));
    if (w, h) == (src.width(), src.height()) {
        return src.clone();
    }
    let mut out = Pixmap::new(w, h).expect("size");
    place(&mut out, src, (w as f32 / src.width() as f32, h as f32 / src.height() as f32), (0.0, 0.0));
    out
}

fn over(o: &mut [u8; 4], s: &[u8; 4], cov: u32) {
    let keep = 255 - (s[3] as u32 * cov + 127) / 255;
    for c in 0..4 {
        o[c] = ((s[c] as u32 * cov + o[c] as u32 * keep + 127) / 255).min(255) as u8;
    }
}

/// `src` over `dst` with its corner at (`x`, `y`), pixel by pixel, its
/// corners rounded to `radius`.
pub fn copy_rounded(dst: &mut Pixmap, src: &Pixmap, x: i32, y: i32, radius: f32) {
    let (sw, sh) = (src.width() as i32, src.height() as i32);
    let (dw, dh) = (dst.width() as i32, dst.height() as i32);
    let (x0, x1) = (x.max(0), (x + sw).min(dw));
    let (y0, y1) = (y.max(0), (y + sh).min(dh));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let r = radius.clamp(0.0, sw.min(sh) as f32 / 2.0);
    let from = src.data();
    let stride = dw as usize * 4;
    // How much of the pixel is inside the rounded corner.
    let cover = |sx: i32, sy: i32| {
        let near = |v: i32, len: i32| {
            let c = v as f32 + 0.5;
            if c < r { r - c } else if c > len as f32 - r { c - (len as f32 - r) } else { 0.0 }
        };
        let (dx, dy) = (near(sx, sw), near(sy, sh));
        if dx <= 0.0 || dy <= 0.0 { 255 } else { ((r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0) * 255.0) as u32 }
    };
    bands(&mut dst.data_mut()[y0 as usize * stride..y1 as usize * stride], stride, |first, band| {
        for (i, row) in band.chunks_exact_mut(stride).enumerate() {
            let sy = y0 + (first + i) as i32 - y;
            let s = &from[((sy * sw + (x0 - x)) * 4) as usize..][..((x1 - x0) * 4) as usize];
            let o = &mut row[x0 as usize * 4..x1 as usize * 4];
            let corner = (sy as f32) < r || sy as f32 + 1.0 > sh as f32 - r;
            for (k, (o, s)) in o.as_chunks_mut::<4>().0.iter_mut().zip(s.as_chunks::<4>().0).enumerate() {
                let cov = if corner { cover(x0 - x + k as i32, sy) } else { 255 };
                if cov == 255 && s[3] == 255 {
                    *o = *s;
                } else {
                    over(o, s, cov);
                }
            }
        }
    });
}

/// Darken `dst` by the alpha map `a` (`w`x`h`, 0..1) drawn `d` times bigger
/// with its corner at `at`.
pub fn darken(dst: &mut Pixmap, a: &[f32], w: usize, h: usize, d: f32, at: (f32, f32)) {
    let (dw, dh) = (dst.width() as usize, dst.height() as usize);
    let span = |at: f32, len: usize, max: usize| (at.max(0.0) as usize, ((at + len as f32 * d).ceil().max(0.0) as usize).min(max));
    let ((x0, x1), (y0, y1)) = (span(at.0, w, dw), span(at.1, h, dh));
    if x0 >= x1 || y0 >= y1 || w < 2 || h < 2 {
        return;
    }
    let mix = |v: usize, at: f32, len: usize| {
        let u = ((v as f32 + 0.5 - at) / d - 0.5).clamp(0.0, len as f32 - 1.0);
        let i = (u as usize).min(len - 2);
        (i, u - i as f32)
    };
    let xs: Vec<(usize, f32)> = (x0..x1).map(|x| mix(x, at.0, w)).collect();
    let stride = dw * 4;
    bands(&mut dst.data_mut()[y0 * stride..y1 * stride], stride, |first, band| {
        for (i, row) in band.chunks_exact_mut(stride).enumerate() {
            let (j, fy) = mix(y0 + first + i, at.1, h);
            let (up, down) = (&a[j * w..(j + 1) * w], &a[(j + 1) * w..(j + 2) * w]);
            for (o, (k, fx)) in row[x0 * 4..x1 * 4].as_chunks_mut::<4>().0.iter_mut().zip(&xs) {
                let top = up[*k] + (up[k + 1] - up[*k]) * fx;
                let low = down[*k] + (down[k + 1] - down[*k]) * fx;
                let v = (top + (low - top) * fy).clamp(0.0, 1.0);
                if v <= 0.0 {
                    continue;
                }
                let keep = 1.0 - v;
                for c in &mut o[..3] {
                    *c = (*c as f32 * keep + 0.5) as u8;
                }
                o[3] = (v * 255.0 + o[3] as f32 * keep + 0.5) as u8;
            }
        }
    });
}

/// Take `by` of the light out of everything but `keep`.
pub fn dim(dst: &mut Pixmap, keep: R, by: f32) {
    let (w, h) = (dst.width() as usize, dst.height() as usize);
    let span = |a: f32, len: f32, max: usize| {
        let at = |v: f32| (v.round().max(0.0) as usize).min(max);
        (at(a), at(a + len))
    };
    let ((x0, x1), (y0, y1)) = (span(keep.x, keep.w, w), span(keep.y, keep.h, h));
    let k = ((1.0 - by) * 256.0) as u32;
    bands(dst.data_mut(), w * 4, |first, band| {
        for (i, row) in band.chunks_exact_mut(w * 4).enumerate() {
            let y = first + i;
            let dark = |part: &mut [u8]| {
                for px in part.as_chunks_mut::<4>().0 {
                    for c in &mut px[..3] {
                        *c = ((*c as u32 * k) >> 8) as u8;
                    }
                }
            };
            if y >= y0 && y < y1 {
                dark(&mut row[..x0 * 4]);
                dark(&mut row[x1 * 4..]);
            } else {
                dark(row);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::PremultipliedColorU8;

    fn grey(w: u32, h: u32, f: impl Fn(u32, u32) -> u8) -> Pixmap {
        let mut pm = Pixmap::new(w, h).unwrap();
        for y in 0..h {
            for x in 0..w {
                let v = f(x, y);
                pm.pixels_mut()[(y * w + x) as usize] = PremultipliedColorU8::from_rgba(v, v, v, 255).unwrap();
            }
        }
        pm
    }

    #[test]
    fn scaling_keeps_flat_colors_and_averages() {
        let flat = grey(97, 53, |_, _| 77);
        for (w, h) in [(31, 17), (97, 53), (200, 140), (1, 1)] {
            let out = resize(&flat, w, h);
            assert!(out.pixels().iter().all(|p| p.red() == 77 && p.alpha() == 255), "{w}x{h}");
        }
        // A fine pattern becomes its average, not one of its colors.
        let checks = grey(400, 400, |x, y| if (x + y) % 2 == 0 { 0 } else { 200 });
        let out = resize(&checks, 60, 60);
        assert!(out.pixels()[30 * 60 + 30].red().abs_diff(100) <= 3);
    }

    #[test]
    fn many_threads_draw_what_one_does() {
        let src = grey(900, 700, |x, y| (x * 7 + y * 13) as u8);
        let out = resize(&src, 1200, 933);
        // The same rows alone, in a target too small to share.
        let mut strip = Pixmap::new(1200, 10).unwrap();
        place(&mut strip, &src, (1200.0 / 900.0, 933.0 / 700.0), (0.0, -500.0));
        assert_eq!(&out.data()[500 * 1200 * 4..510 * 1200 * 4], strip.data());
    }

    #[test]
    fn edges_between_pixels_are_soft() {
        let src = grey(10, 10, |_, _| 255);
        let mut out = grey(20, 20, |_, _| 0);
        place(&mut out, &src, (1.0, 1.0), (3.5, 4.0));
        let at = |x: u32, y: u32| out.pixels()[(y * 20 + x) as usize].red();
        assert_eq!((at(2, 8), at(8, 8), at(14, 8)), (0, 255, 0));
        assert!(at(3, 8).abs_diff(128) <= 1 && at(13, 8).abs_diff(128) <= 1);
    }

    #[test]
    fn copies_round_their_corners() {
        let src = grey(40, 40, |_, _| 255);
        let mut out = grey(60, 60, |_, _| 0);
        copy_rounded(&mut out, &src, 10, 10, 12.0);
        let at = |x: u32, y: u32| out.pixels()[(y * 60 + x) as usize].red();
        assert_eq!((at(10, 10), at(49, 49), at(30, 10), at(10, 30), at(30, 30)), (0, 0, 255, 255, 255));
        // Off the target: cut, not out of bounds.
        copy_rounded(&mut out, &src, -30, 50, 4.0);
        copy_rounded(&mut out, &src, 100, 100, 4.0);
    }
}
