//! A decoded picture (YUV 4:2:0 planes, as ffmpeg pipes it) and the way to
//! the finished one: drawn at any size and place with its colors turned to
//! RGBA, and back to planes for the encoder. All of it row by row, so
//! several threads can share a picture, with AVX2 where there is.

use std::sync::{Arc, Mutex};

use super::probe::Color;

/// Buffers of one size used again: a new one of 6 MB costs more than what
/// is drawn with it.
#[derive(Default)]
pub struct Pool(Mutex<Vec<Vec<u8>>>);

impl Pool {
    pub fn take(self: &Arc<Pool>, w: u32, h: u32, color: Color) -> Frame {
        let len = Frame::bytes(w, h);
        let kept = self.0.lock().unwrap_or_else(|e| e.into_inner()).pop();
        let mut data = kept.unwrap_or_default();
        data.resize(len, 0);
        Frame { w: w as usize, h: h as usize, data, color, pool: Some(self.clone()) }
    }
}

pub struct Frame {
    pub w: usize,
    pub h: usize,
    /// Y, then U, then V, without gaps.
    pub data: Vec<u8>,
    pub color: Color,
    pool: Option<Arc<Pool>>,
}

impl Drop for Frame {
    fn drop(&mut self) {
        if let Some(pool) = &self.pool {
            let mut kept = pool.0.lock().unwrap_or_else(|e| e.into_inner());
            if kept.len() < 8 {
                kept.push(std::mem::take(&mut self.data));
            }
        }
    }
}

impl Clone for Frame {
    fn clone(&self) -> Self {
        Frame { w: self.w, h: self.h, data: self.data.clone(), color: self.color, pool: None }
    }
}

impl Frame {
    pub fn bytes(w: u32, h: u32) -> usize {
        let (w, h) = (w as usize, h as usize);
        w * h + 2 * w.div_ceil(2) * h.div_ceil(2)
    }

    /// One flat color, for what could not be decoded.
    pub fn flat(w: u32, h: u32, y: u8) -> Frame {
        let mut data = vec![128; Self::bytes(w, h)];
        data[..w as usize * h as usize].fill(y);
        Frame { w: w as usize, h: h as usize, data, color: Color::default(), pool: None }
    }

    /// Bytes, width and height of plane 0 (Y), 1 (U) or 2 (V).
    pub fn plane(&self, i: usize) -> (&[u8], usize, usize) {
        let (cw, ch) = (self.w.div_ceil(2), self.h.div_ceil(2));
        let y = self.w * self.h;
        match i {
            0 => (&self.data[..y], self.w, self.h),
            1 => (&self.data[y..y + cw * ch], cw, ch),
            _ => (&self.data[y + cw * ch..], cw, ch),
        }
    }

    pub fn plane_mut(&mut self, i: usize) -> (&mut [u8], usize, usize) {
        let (cw, ch) = (self.w.div_ceil(2), self.h.div_ceil(2));
        let y = self.w * self.h;
        match i {
            0 => (&mut self.data[..y], self.w, self.h),
            1 => (&mut self.data[y..y + cw * ch], cw, ch),
            _ => (&mut self.data[y + cw * ch..], cw, ch),
        }
    }
}

fn catmull_rom(x: f64) -> f64 {
    let x = x.abs();
    if x < 1.0 {
        (1.5 * x - 2.5) * x * x + 1.0
    } else if x < 2.0 {
        ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0
    } else {
        0.0
    }
}

/// How much of `catmull_rom` there is from 0 to `x`.
fn catmull_rom_sum(x: f64) -> f64 {
    let a = x.abs().min(2.0);
    let sum = if a < 1.0 {
        ((0.375 * a - 2.5 / 3.0) * a * a + 1.0) * a
    } else {
        (((-0.125 * a + 2.5 / 3.0) * a - 2.0) * a + 2.0) * a - 1.0 / 6.0
    };
    sum.copysign(x)
}

/// Target pixels `lo..lo + n` of one axis: the source pixels each one reads
/// and how much of each.
pub struct Axis {
    lo: usize,
    n: usize,
    /// The source pixels that are read at all: `base..base + len`.
    base: usize,
    len: usize,
    taps: usize,
    /// From `base` on.
    first: Vec<u32>,
    weights: Vec<f32>,
}

/// Weights across a row are kept in groups of this many.
const LANES: usize = 8;

/// Where a stretch of a source axis is drawn.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    /// Target position of the start of the stretch, and target pixels per
    /// source pixel.
    pub at: f64,
    pub scale: f64,
    /// The stretch, in source pixels: nothing outside is read.
    pub from: usize,
    pub to: usize,
}

impl Axis {
    /// `shift` moves the source (the chroma planes sit a bit off). `wide`:
    /// the weights come in whole groups of `LANES`.
    fn new(p: Place, lo: usize, n: usize, shift: f64, wide: bool) -> Axis {
        let src = (p.to - p.from).max(1);
        // Shrinking: the filter covers all the pixels that end up in one.
        let shrink = p.scale.min(1.0);
        let reach = 2.0 / shrink;
        let taps = ((2.0 * reach).ceil() as usize + 1).min(src);
        let slots = if wide { taps.next_multiple_of(LANES) } else { taps };
        let mut a = Axis { lo, n, base: 0, len: 0, taps: slots, first: Vec::with_capacity(n), weights: vec![0.0; n * slots] };
        for (i, w) in a.weights.chunks_exact_mut(slots).enumerate() {
            let c = ((lo + i) as f64 + 0.5 - p.at) / p.scale - 0.5 + shift;
            let from = (c - reach).ceil() as i64;
            let to = (c + reach).floor() as i64;
            let base = from.clamp(0, (src - taps) as i64);
            let mut sum = 0.0;
            for x in from..=to {
                let k = catmull_rom((x as f64 - c) * shrink) as f32;
                // Past the edge: the edge again.
                let at = (x.clamp(0, src as i64 - 1) - base).clamp(0, taps as i64 - 1) as usize;
                w[at] += k;
                sum += k;
            }
            if sum != 0.0 {
                w.iter_mut().for_each(|v| *v /= sum);
            }
            a.first.push((p.from as i64 + base) as u32);
        }
        a.settled(taps)
    }

    /// The same for something that goes from `p` to `q` (the same stretch in
    /// another place) while it is looked at: each target pixel gets all that
    /// goes by it. `part`: how much of the result this is.
    fn moving(p: Place, q: Place, lo: usize, n: usize, shift: f64, wide: bool, part: f32) -> Axis {
        let src = (p.to - p.from).max(1);
        let shrink = ((p.scale + q.scale) / 2.0).min(1.0);
        let reach = 2.0 / shrink;
        let at = |p: &Place, i: usize| ((lo + i) as f64 + 0.5 - p.at) / p.scale - 0.5 + shift;
        // It goes the farthest at one of the ends.
        let way = [0, n.saturating_sub(1)].iter().map(|i| (at(&p, *i) - at(&q, *i)).abs()).fold(0.0, f64::max);
        let taps = ((2.0 * reach + way).ceil() as usize + 1).min(src);
        let slots = if wide { taps.next_multiple_of(LANES) } else { taps };
        let mut a = Axis { lo, n, base: 0, len: 0, taps: slots, first: Vec::with_capacity(n), weights: vec![0.0; n * slots] };
        for (i, w) in a.weights.chunks_exact_mut(slots).enumerate() {
            let (c, d) = (at(&p, i), at(&q, i));
            let (c, d) = (c.min(d), c.max(d));
            let still = (d - c) * shrink < 1e-3;
            let from = (c - reach).ceil() as i64;
            let to = (d + reach).floor() as i64;
            let base = from.clamp(0, (src - taps) as i64);
            let mut sum = 0.0;
            for x in from..=to {
                let k = if still {
                    catmull_rom((x as f64 - (c + d) / 2.0) * shrink)
                } else {
                    catmull_rom_sum((x as f64 - c) * shrink) - catmull_rom_sum((x as f64 - d) * shrink)
                } as f32;
                let at = (x.clamp(0, src as i64 - 1) - base).clamp(0, taps as i64 - 1) as usize;
                w[at] += k;
                sum += k;
            }
            if sum != 0.0 {
                let by = part / sum;
                w.iter_mut().for_each(|v| *v *= by);
            }
            a.first.push((p.from as i64 + base) as u32);
        }
        a.settled(taps)
    }

    /// Counted from the first source pixel that is read.
    fn settled(mut self, taps: usize) -> Axis {
        let a = &mut self;
        a.base = a.first.iter().copied().min().unwrap_or(0) as usize;
        let end = a.first.iter().copied().max().unwrap_or(0) as usize + taps;
        a.len = end - a.base;
        for f in &mut a.first {
            *f -= a.base as u32;
        }
        self
    }

    fn at(&self, i: usize) -> (usize, &[f32]) {
        (self.base + self.first[i] as usize, &self.weights[i * self.taps..(i + 1) * self.taps])
    }
}

/// Rows of numbers a thread works with.
#[derive(Default)]
pub struct Scratch {
    tall: Vec<f32>,
    y: Vec<f32>,
    u: Vec<f32>,
    v: Vec<f32>,
    more: Vec<f32>,
}

/// Y'CbCr to RGB, out of 255.
#[derive(Clone, Copy, Debug)]
struct Matrix {
    y0: f32,
    y: f32,
    rv: f32,
    gu: f32,
    gv: f32,
    bu: f32,
}

impl Matrix {
    fn new(c: Color) -> Matrix {
        let (kr, kb) = if c.sd { (0.299, 0.114) } else { (0.2126, 0.0722) };
        let kg = 1.0 - kr - kb;
        let (y0, y, k) = if c.full { (0.0, 1.0, 1.0) } else { (16.0, 255.0 / 219.0, 255.0 / 224.0) };
        Matrix {
            y0,
            y,
            rv: 2.0 * (1.0 - kr) * k,
            gu: -2.0 * (1.0 - kb) * kb / kg * k,
            gv: -2.0 * (1.0 - kr) * kr / kg * k,
            bu: 2.0 * (1.0 - kb) * k,
        }
    }
}

/// `frame` drawn somewhere, ready to give any row of it.
pub struct Sampler<'a> {
    frame: &'a Frame,
    /// Across and down, of the Y and of the other two planes. Many, one for
    /// each part of its way, when it moves.
    luma: Vec<(Axis, Axis)>,
    chroma: Vec<(Axis, Axis)>,
    matrix: Matrix,
    /// Left and right swapped.
    pub mirror: bool,
}

/// The chroma stretch and place that go with a luma one.
fn halved(p: Place, side: usize) -> Place {
    let from = p.from / 2;
    let to = p.to.div_ceil(2).min(side.div_ceil(2)).max(from + 1);
    Place { at: p.at - (p.from - from * 2) as f64 * p.scale, scale: p.scale * 2.0, from, to }
}

impl<'a> Sampler<'a> {
    /// The target pixels `x..x + w`, `y..y + h` of `frame` placed at `px`, `py`.
    pub fn new(frame: &'a Frame, px: Place, py: Place, (x, w): (usize, usize), (y, h): (usize, usize)) -> Sampler<'a> {
        let (cpx, cpy) = (halved(px, frame.w), halved(py, frame.h));
        Sampler {
            frame,
            luma: vec![(Axis::new(px, x, w, 0.0, true), Axis::new(py, y, h, 0.0, false))],
            // Chroma sits on the left of its two luma pixels and between its
            // two rows, as H.264 has it unless it says otherwise.
            chroma: vec![(Axis::new(cpx, x, w, 0.25, true), Axis::new(cpy, y, h, 0.0, false))],
            matrix: Matrix::new(frame.color),
            mirror: false,
        }
    }

    /// The same for one that goes by all of `path` (x and y of each place, two
    /// at least and as far in time one from the next) while it is looked at.
    /// Between two of them it is a box across the way: they have to be close
    /// enough.
    pub fn moving(frame: &'a Frame, path: &[[Place; 2]], (x, w): (usize, usize), (y, h): (usize, usize)) -> Sampler<'a> {
        let luma = legs(path, 1).map(|([px, py], [qx, qy], part)| (Axis::moving(px, qx, x, w, 0.0, true, 1.0), Axis::moving(py, qy, y, h, 0.0, false, part)));
        // The color has half the pixels: half the boxes are as thin for it.
        let (cx, cy) = (|p| halved(p, frame.w), |p| halved(p, frame.h));
        let chroma = legs(path, 2).map(|([px, py], [qx, qy], part)| (Axis::moving(cx(px), cx(qx), x, w, 0.25, true, 1.0), Axis::moving(cy(py), cy(qy), y, h, 0.0, false, part)));
        Sampler { frame, luma: luma.collect(), chroma: chroma.collect(), matrix: Matrix::new(frame.color), mirror: false }
    }

    pub fn left(&self) -> usize {
        self.luma[0].0.lo
    }

    pub fn width(&self) -> usize {
        self.luma[0].0.n
    }

    /// Target row `y` as opaque RGBA, `width()` pixels of it.
    pub fn row(&self, y: usize, s: &mut Scratch, out: &mut [u8]) {
        let n = self.width();
        for plane in 0..3 {
            let (data, stride, _) = self.frame.plane(plane);
            let (parts, line) = match plane {
                0 => (&self.luma, &mut s.y),
                1 => (&self.chroma, &mut s.u),
                _ => (&self.chroma, &mut s.v),
            };
            for (k, (ax, ay)) in parts.iter().enumerate() {
                let (first, weights) = ay.at(y - ay.lo);
                s.tall.resize(ax.len + LANES * 4, 0.0);
                tall(&data[first * stride + ax.base..], stride, weights, &mut s.tall[..ax.len]);
                s.tall[ax.len..].fill(0.0);
                let to = if k == 0 { &mut *line } else { &mut s.more };
                to.resize(n + LANES, 0.0);
                across(&s.tall, ax, to);
                if k > 0 {
                    line.iter_mut().zip(&s.more).for_each(|(o, v)| *o += v);
                }
            }
        }
        to_rgba(&self.matrix, &s.y, &s.u, &s.v, &mut out[..n * 4]);
        if self.mirror {
            out[..n * 4].as_chunks_mut::<4>().0.reverse();
        }
    }
}

/// From where to where it goes in each `every` steps of a path, and how much
/// of the time that is.
fn legs(path: &[[Place; 2]], every: usize) -> impl Iterator<Item = ([Place; 2], [Place; 2], f32)> + '_ {
    let last = path.len() - 1;
    (0..last).step_by(every).map(move |i| {
        let to = (i + every).min(last);
        (path[i], path[to], (to - i) as f32 / last as f32)
    })
}

/// A premultiplied picture that goes by all of `path` while it is looked at,
/// as `Sampler::moving`, on nothing: the target pixels `x..x + w`,
/// `y..y + h`.
pub fn smear(pix: &tiny_skia::Pixmap, path: &[[Place; 2]], (x, w): (usize, usize), (y, h): (usize, usize)) -> Option<tiny_skia::Pixmap> {
    let mut out = tiny_skia::Pixmap::new(w as u32, h as u32)?;
    let (sw, sh) = (pix.width() as usize, pix.height() as usize);
    // Around it there is nothing, not its edge again.
    let mut padded = vec![0u8; (sw + 2) * (sh + 2) * 4];
    for (row, from) in padded.chunks_exact_mut((sw + 2) * 4).skip(1).zip(pix.data().chunks_exact(sw * 4)) {
        row[4..4 + sw * 4].copy_from_slice(from);
    }
    let wider = |p: Place| Place { at: p.at - p.scale, scale: p.scale, from: 0, to: p.to + 2 };
    let mut sum = vec![[0f32; 4]; w * h];
    let mut line = vec![0f32; (sw + 2) * 4];
    for (p, q, part) in legs(path, 1) {
        let ax = Axis::moving(wider(p[0]), wider(q[0]), x, w, 0.0, false, 1.0);
        let ay = Axis::moving(wider(p[1]), wider(q[1]), y, h, 0.0, false, part);
        for (i, row) in sum.chunks_exact_mut(w).enumerate() {
            let (first, weights) = ay.at(i);
            tall(&padded[first * (sw + 2) * 4..], (sw + 2) * 4, weights, &mut line);
            let px = line.as_chunks::<4>().0;
            for (j, o) in row.iter_mut().enumerate() {
                let (first, weights) = ax.at(j);
                for (p, k) in px[first..].iter().zip(weights) {
                    for c in 0..4 {
                        o[c] += p[c] * k;
                    }
                }
            }
        }
    }
    for (o, s) in out.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(&sum) {
        let a = (s[3] + 0.5).clamp(0.0, 255.0) as u8;
        *o = [0, 1, 2, 3].map(|c| if c == 3 { a } else { ((s[c] + 0.5).clamp(0.0, 255.0) as u8).min(a) });
    }
    Some(out)
}

#[cfg(target_arch = "x86_64")]
fn fast() -> bool {
    std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma")
}

/// Several rows into one: `out[x] = sum(rows[k][x] * weights[k])`.
fn tall(rows: &[u8], stride: usize, weights: &[f32], out: &mut [f32]) {
    assert!(rows.len() >= (weights.len() - 1) * stride + out.len());
    #[cfg(target_arch = "x86_64")]
    if fast() {
        // SAFETY: AVX2 and FMA are there; the assert keeps the reads inside.
        return unsafe { avx::tall(rows, stride, weights, out) };
    }
    out.fill(0.0);
    for (row, w) in rows.chunks(stride).zip(weights) {
        for (o, v) in out.iter_mut().zip(row) {
            *o += *v as f32 * w;
        }
    }
}

/// `line` scaled by the weights of `ax`. `line` has room for whole groups.
fn across(line: &[f32], ax: &Axis, out: &mut [f32]) {
    assert!(line.len() >= ax.len + LANES && out.len() >= ax.n);
    #[cfg(target_arch = "x86_64")]
    if fast() && ax.taps.is_multiple_of(LANES) {
        // SAFETY: AVX2 and FMA are there. Every first + taps is at most
        // len + LANES - 1 (the weights are padded to whole groups).
        return unsafe { avx::across(line, &ax.first, &ax.weights, ax.taps, out) };
    }
    for ((o, first), w) in out.iter_mut().zip(&ax.first).zip(ax.weights.chunks_exact(ax.taps)) {
        *o = line[*first as usize..].iter().zip(w).map(|(a, b)| a * b).sum();
    }
}

fn to_rgba(m: &Matrix, y: &[f32], u: &[f32], v: &[f32], out: &mut [u8]) {
    let n = out.len() / 4;
    assert!(y.len() >= n && u.len() >= n && v.len() >= n);
    let mut from = 0;
    #[cfg(target_arch = "x86_64")]
    if fast() {
        // SAFETY: AVX2 and FMA are there; whole groups inside every slice.
        from = unsafe { avx::to_rgba(m, y, u, v, out) };
    }
    for (i, px) in out.as_chunks_mut::<4>().0.iter_mut().enumerate().skip(from) {
        let (y, u, v) = ((y[i] - m.y0) * m.y, u[i] - 128.0, v[i] - 128.0);
        let c = |v: f32| (v + 0.5).clamp(0.0, 255.0) as u8;
        *px = [c(y + m.rv * v), c(y + m.gu * u + m.gv * v), c(y + m.bu * u), 255];
    }
}

#[cfg(target_arch = "x86_64")]
mod avx {
    use super::Matrix;
    use std::arch::x86_64::*;

    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn tall(rows: &[u8], stride: usize, weights: &[f32], out: &mut [f32]) {
        let n = out.len();
        let (src, dst) = (rows.as_ptr(), out.as_mut_ptr());
        let mut x = 0;
        while x + 16 <= n {
            let (mut a, mut b) = (_mm256_setzero_ps(), _mm256_setzero_ps());
            let mut p = src.add(x);
            for w in weights {
                let v = _mm_loadu_si128(p as *const __m128i);
                let w = _mm256_set1_ps(*w);
                a = _mm256_fmadd_ps(_mm256_cvtepi32_ps(_mm256_cvtepu8_epi32(v)), w, a);
                b = _mm256_fmadd_ps(_mm256_cvtepi32_ps(_mm256_cvtepu8_epi32(_mm_srli_si128::<8>(v))), w, b);
                p = p.wrapping_add(stride);
            }
            _mm256_storeu_ps(dst.add(x), a);
            _mm256_storeu_ps(dst.add(x + 8), b);
            x += 16;
        }
        while x < n {
            let mut sum = 0.0;
            for (k, w) in weights.iter().enumerate() {
                sum += *src.add(x + k * stride) as f32 * w;
            }
            *dst.add(x) = sum;
            x += 1;
        }
    }

    #[target_feature(enable = "avx2,fma")]
    unsafe fn dot(line: *const f32, w: *const f32, taps: usize) -> __m256 {
        let mut sum = _mm256_mul_ps(_mm256_loadu_ps(line), _mm256_loadu_ps(w));
        let mut k = 8;
        while k < taps {
            sum = _mm256_fmadd_ps(_mm256_loadu_ps(line.add(k)), _mm256_loadu_ps(w.add(k)), sum);
            k += 8;
        }
        sum
    }

    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn across(line: &[f32], first: &[u32], weights: &[f32], taps: usize, out: &mut [f32]) {
        let n = first.len();
        let (src, w, dst) = (line.as_ptr(), weights.as_ptr(), out.as_mut_ptr());
        let mut i = 0;
        while i + 4 <= n {
            let a = dot(src.add(first[i] as usize), w.add(i * taps), taps);
            let b = dot(src.add(first[i + 1] as usize), w.add((i + 1) * taps), taps);
            let c = dot(src.add(first[i + 2] as usize), w.add((i + 2) * taps), taps);
            let d = dot(src.add(first[i + 3] as usize), w.add((i + 3) * taps), taps);
            let all = _mm256_hadd_ps(_mm256_hadd_ps(a, b), _mm256_hadd_ps(c, d));
            let sum = _mm_add_ps(_mm256_castps256_ps128(all), _mm256_extractf128_ps::<1>(all));
            _mm_storeu_ps(dst.add(i), sum);
            i += 4;
        }
        while i < n {
            let v = dot(src.add(first[i] as usize), w.add(i * taps), taps);
            let mut parts = [0f32; 8];
            _mm256_storeu_ps(parts.as_mut_ptr(), v);
            *dst.add(i) = parts.iter().sum();
            i += 1;
        }
    }

    /// Rounded and kept in 0..=255.
    #[target_feature(enable = "avx2,fma")]
    unsafe fn byte(v: __m256) -> __m256i {
        let v = _mm256_cvtps_epi32(v);
        _mm256_min_epi32(_mm256_max_epi32(v, _mm256_setzero_si256()), _mm256_set1_epi32(255))
    }

    /// Whole groups of 8; how many pixels that was.
    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn to_rgba(m: &Matrix, y: &[f32], u: &[f32], v: &[f32], out: &mut [u8]) -> usize {
        let n = out.len() / 4 / 8 * 8;
        let half = _mm256_set1_ps(128.0);
        let mut i = 0;
        while i < n {
            let l = _mm256_mul_ps(_mm256_sub_ps(_mm256_loadu_ps(y.as_ptr().add(i)), _mm256_set1_ps(m.y0)), _mm256_set1_ps(m.y));
            let cb = _mm256_sub_ps(_mm256_loadu_ps(u.as_ptr().add(i)), half);
            let cr = _mm256_sub_ps(_mm256_loadu_ps(v.as_ptr().add(i)), half);
            let r = byte(_mm256_fmadd_ps(cr, _mm256_set1_ps(m.rv), l));
            let g = byte(_mm256_fmadd_ps(cb, _mm256_set1_ps(m.gu), _mm256_fmadd_ps(cr, _mm256_set1_ps(m.gv), l)));
            let b = byte(_mm256_fmadd_ps(cb, _mm256_set1_ps(m.bu), l));
            let px = _mm256_or_si256(
                _mm256_or_si256(r, _mm256_slli_epi32::<8>(g)),
                _mm256_or_si256(_mm256_slli_epi32::<16>(b), _mm256_set1_epi32(0xff00_0000u32 as i32)),
            );
            _mm256_storeu_si256(out.as_mut_ptr().add(i * 4) as *mut __m256i, px);
            i += 8;
        }
        n
    }

    /// A row of RGBA to its Y. Whole groups of 8; how many that was.
    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn luma(rgba: &[u8], out: &mut [u8]) -> usize {
        let n = out.len() / 8 * 8;
        let even = _mm256_set1_epi32(0x00ff_00ff);
        let rb = _mm256_set1_epi32(super::KY[0] | super::KY[2] << 16);
        let ga = _mm256_set1_epi32(super::KY[1]);
        let add = _mm256_set1_epi32((16 << super::BITS) + (1 << (super::BITS - 1)));
        let mut i = 0;
        while i < n {
            let v = _mm256_loadu_si256(rgba.as_ptr().add(i * 4) as *const __m256i);
            let a = _mm256_madd_epi16(_mm256_and_si256(v, even), rb);
            let b = _mm256_madd_epi16(_mm256_and_si256(_mm256_srli_epi32::<8>(v), even), ga);
            let y = _mm256_srli_epi32::<{ super::BITS as i32 }>(_mm256_add_epi32(_mm256_add_epi32(a, b), add));
            let y = _mm256_packus_epi32(y, y);
            let y = _mm_packus_epi16(_mm256_castsi256_si128(y), _mm256_extracti128_si256::<1>(y));
            // Bytes 0..4 and 8..12 are the two halves.
            let y = _mm_shuffle_epi32::<0b00_00_10_00>(y);
            _mm_storel_epi64(out.as_mut_ptr().add(i) as *mut __m128i, y);
            i += 8;
        }
        n
    }
}

/// Fraction bits of the RGB to YUV weights.
const BITS: u32 = 14;

const fn fix(v: f64) -> i32 {
    (v * (1 << BITS) as f64 + if v < 0.0 { -0.5 } else { 0.5 }) as i32
}

const KY: [i32; 3] = [fix(0.2126 * 219.0 / 255.0), fix(0.7152 * 219.0 / 255.0), fix(0.0722 * 219.0 / 255.0)];
const KU: [i32; 3] = [fix(-0.2126 / 1.8556 * 224.0 / 255.0), fix(-0.7152 / 1.8556 * 224.0 / 255.0), fix(0.5 * 224.0 / 255.0)];
const KV: [i32; 3] = [fix(0.5 * 224.0 / 255.0), fix(-0.7152 / 1.5748 * 224.0 / 255.0), fix(-0.0722 / 1.5748 * 224.0 / 255.0)];

/// An opaque RGBA picture (even sides) as planes for the encoder: BT.709,
/// limited range, which is what players expect of an HD video.
pub fn to_planes(rgba: &[u8], w: usize, h: usize, out: &mut Vec<u8>) {
    let (cw, ch) = (w / 2, h / 2);
    out.resize(w * h + 2 * cw * ch, 0);
    let (luma, chroma) = out.split_at_mut(w * h);
    for (row, y) in rgba.chunks_exact(w * 4).zip(luma.chunks_exact_mut(w)) {
        let mut from = 0;
        #[cfg(target_arch = "x86_64")]
        if fast() {
            // SAFETY: AVX2 is there; whole groups inside both slices.
            from = unsafe { avx::luma(row, y) };
        }
        for (px, y) in row.as_chunks::<4>().0.iter().zip(y).skip(from) {
            let v = px[0] as i32 * KY[0] + px[1] as i32 * KY[1] + px[2] as i32 * KY[2];
            *y = ((v + (16 << BITS) + (1 << (BITS - 1))) >> BITS) as u8;
        }
    }
    let (us, vs) = chroma.split_at_mut(cw * ch);
    let mut sums = vec![[0i32; 3]; w];
    for ((two, us), vs) in rgba.chunks_exact(w * 8).zip(us.chunks_exact_mut(cw)).zip(vs.chunks_exact_mut(cw)) {
        let (a, b) = two.split_at(w * 4);
        for ((s, a), b) in sums.iter_mut().zip(a.as_chunks::<4>().0).zip(b.as_chunks::<4>().0) {
            *s = [a[0] as i32 + b[0] as i32, a[1] as i32 + b[1] as i32, a[2] as i32 + b[2] as i32];
        }
        for (i, (u, v)) in us.iter_mut().zip(vs).enumerate() {
            // Chroma sits on the left pixel of its pair.
            let (l, c, r) = (sums[(2 * i).saturating_sub(1)], sums[2 * i], sums[2 * i + 1]);
            let m = [l[0] + 2 * c[0] + r[0], l[1] + 2 * c[1] + r[1], l[2] + 2 * c[2] + r[2]];
            let mix = |k: &[i32; 3]| {
                let v = m[0] * k[0] + m[1] * k[1] + m[2] * k[2];
                ((v + (128 << (BITS + 3)) + (1 << (BITS + 2))) >> (BITS + 3)).clamp(0, 255) as u8
            };
            (*u, *v) = (mix(&KU), mix(&KV));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(w: usize, h: usize, f: impl Fn(usize, usize) -> [u8; 3]) -> Vec<u8> {
        (0..w * h)
            .flat_map(|i| {
                let [r, g, b] = f(i % w, i / w);
                [r, g, b, 255]
            })
            .collect()
    }

    fn frame(rgba: &[u8], w: usize, h: usize) -> Frame {
        let mut data = vec![];
        to_planes(rgba, w, h, &mut data);
        Frame { w, h, data, color: Color::default(), pool: None }
    }

    fn whole(side: usize) -> Place {
        Place { at: 0.0, scale: 1.0, from: 0, to: side }
    }

    fn drawn(s: &Sampler, rows: std::ops::Range<usize>) -> Vec<[u8; 4]> {
        let mut scratch = Scratch::default();
        let mut out = vec![0; s.width() * 4];
        let mut all = vec![];
        for y in rows {
            s.row(y, &mut scratch, &mut out);
            all.extend(out.as_chunks::<4>().0);
        }
        all
    }

    #[test]
    fn colors_survive_the_trip_through_planes() {
        for c in [[0, 0, 0], [255, 255, 255], [200, 30, 40], [20, 180, 90], [10, 40, 230], [128, 128, 128], [255, 210, 0]] {
            let f = frame(&picture(32, 16, |_, _| c), 32, 16);
            let s = Sampler::new(&f, whole(32), whole(16), (0, 32), (0, 16));
            for px in drawn(&s, 0..16) {
                assert!(px.iter().zip(c).all(|(a, b)| a.abs_diff(b) <= 2), "{c:?} came back {px:?}");
                assert_eq!(px[3], 255);
            }
        }
    }

    #[test]
    fn at_its_own_size_it_is_the_same_picture() {
        // Greys: the chroma planes have nothing to say.
        let rgba = picture(64, 40, |x, y| [((x * 37 + y * 91) % 256) as u8; 3]);
        let f = frame(&rgba, 64, 40);
        let s = Sampler::new(&f, whole(64), whole(40), (0, 64), (0, 40));
        for (a, b) in drawn(&s, 0..40).iter().zip(rgba.as_chunks::<4>().0) {
            assert!(a[0].abs_diff(b[0]) <= 1, "{a:?} {b:?}");
        }
    }

    #[test]
    fn smaller_averages_and_flat_stays_flat() {
        let checks = frame(&picture(400, 400, |x, y| if (x + y) % 2 == 0 { [0; 3] } else { [200; 3] }), 400, 400);
        let small = Place { at: 0.0, scale: 0.15, from: 0, to: 400 };
        let s = Sampler::new(&checks, small, small, (0, 60), (0, 60));
        assert!(drawn(&s, 30..31)[30][0].abs_diff(100) <= 3);
        let flat = frame(&picture(194, 54, |_, _| [90, 120, 60]), 194, 54);
        for scale in [0.11, 0.37, 1.0, 2.6] {
            let (px, py) = (Place { at: 3.3, scale, from: 0, to: 194 }, Place { at: 0.4, scale, from: 0, to: 54 });
            let s = Sampler::new(&flat, px, py, (4, (180.0 * scale) as usize), (1, 5));
            assert!(drawn(&s, 1..6).iter().all(|p| p[0].abs_diff(90) <= 2 && p[1].abs_diff(120) <= 2 && p[2].abs_diff(60) <= 2), "{scale}");
        }
    }

    #[test]
    fn a_crop_never_shows_what_is_outside() {
        let inside = |v: usize| (20..60).contains(&v);
        let f = frame(&picture(80, 80, |x, y| if inside(x) && inside(y) { [255; 3] } else { [0; 3] }), 80, 80);
        let p = Place { at: 0.0, scale: 0.4, from: 20, to: 60 };
        let s = Sampler::new(&f, p, p, (0, 16), (0, 16));
        assert!(drawn(&s, 0..16).iter().all(|p| p[0] >= 253), "the edge leaks in");
    }

    #[test]
    fn going_by_is_the_mean_of_all_the_moments() {
        // Text, more or less: black on white, in both directions.
        let f = frame(&picture(160, 100, |x, y| if (x / 3 + y / 5) % 3 == 0 || (x / 11) % 4 == 0 { [20; 3] } else { [235; 3] }), 160, 100);
        for scale in [0.6, 1.0, 2.0] {
            // A zoom around a point off the middle.
            let at = |t: f64| {
                let k = scale * (1.0 + 0.08 * t);
                [Place { at: 70.0 - 90.0 * k, scale: k, from: 0, to: 160 }, Place { at: 45.0 - 30.0 * k, scale: k, from: 0, to: 100 }]
            };
            let (w, h) = (96, 60);
            let n = 5;
            let path: Vec<_> = (0..=n).map(|i| at(i as f64 / n as f64)).collect();
            let went = drawn(&Sampler::moving(&f, &path, (0, w), (0, h)), 0..h);
            let mut mean = vec![0f64; w * h];
            for i in 0..64 {
                let [px, py] = at((i as f64 + 0.5) / 64.0);
                for (m, p) in mean.iter_mut().zip(drawn(&Sampler::new(&f, px, py, (0, w), (0, h)), 0..h)) {
                    *m += p[0] as f64 / 64.0;
                }
            }
            let far: Vec<f64> = mean.iter().zip(&went).map(|(a, b)| (a - b[0] as f64).abs()).collect();
            let (worst, all) = (far.iter().copied().fold(0.0, f64::max), far.iter().sum::<f64>() / far.len() as f64);
            assert!(all < 2.0 && worst < 24.0, "{scale}: {all} {worst}");
        }
        // Standing still it is the picture.
        let p = [whole(160), whole(100)];
        let still = drawn(&Sampler::new(&f, p[0], p[1], (0, 160), (0, 100)), 0..100);
        let same = drawn(&Sampler::moving(&f, &[p, p, p], (0, 160), (0, 100)), 0..100);
        assert!(still.iter().zip(&same).all(|(a, b)| a[0].abs_diff(b[0]) <= 1));
    }

    #[test]
    fn a_smeared_sprite_keeps_what_it_has() {
        let mut pix = tiny_skia::Pixmap::new(20, 10).unwrap();
        pix.fill(tiny_skia::Color::from_rgba8(200, 100, 0, 255));
        let at = |x: f64| [Place { at: x, scale: 1.0, from: 0, to: 20 }, Place { at: 5.0, scale: 1.0, from: 0, to: 10 }];
        let out = smear(&pix, &[at(10.0), at(20.0)], (0, 60), (0, 20)).unwrap();
        let a = |x: u32| out.pixel(x, 10).unwrap();
        // On the way it is there half of the time, and in the middle always.
        assert!(a(15).alpha().abs_diff(140) < 10 && a(25).alpha() == 255 && a(8).alpha() == 0 && a(42).alpha() == 0);
        let all = |pm: &tiny_skia::Pixmap| pm.pixels().iter().map(|p| p.alpha() as f64).sum::<f64>();
        assert!((all(&out) / all(&pix) - 1.0).abs() < 0.02);
        assert!(out.pixels().iter().all(|p| p.red() <= p.alpha() && p.green().abs_diff(p.red() / 2) <= 2));
    }

    #[test]
    fn mirrored() {
        let f = frame(&picture(32, 8, |x, _| [(x * 8) as u8; 3]), 32, 8);
        let mut s = Sampler::new(&f, whole(32), whole(8), (0, 32), (0, 8));
        let plain = drawn(&s, 3..4);
        s.mirror = true;
        let mut back = drawn(&s, 3..4);
        back.reverse();
        assert_eq!(plain, back);
    }

    #[test]
    fn the_fast_way_and_the_plain_one_agree() {
        let rows: Vec<u8> = (0..50 * 9).map(|i| (i * 31 % 251) as u8).collect();
        let w = [0.1f32, -0.05, 0.6, 0.3, 0.05];
        let mut out = vec![0.0; 41];
        tall(&rows, 50, &w, &mut out);
        for (x, v) in out.iter().enumerate() {
            let plain: f32 = w.iter().enumerate().map(|(k, w)| rows[k * 50 + x] as f32 * w).sum();
            assert!((v - plain).abs() < 1e-2);
        }
        let ax = Axis::new(Place { at: 0.7, scale: 0.61, from: 0, to: 50 }, 1, 29, 0.0, true);
        let mut line: Vec<f32> = (0..50).map(|i| (i * i % 97) as f32).collect();
        line.resize(50 + LANES * 4, 0.0);
        let mut fast = vec![0.0; 29];
        across(&line, &ax, &mut fast);
        for (i, v) in fast.iter().enumerate() {
            let (first, w) = ax.at(i);
            let plain: f32 = w.iter().enumerate().map(|(k, w)| line[first - ax.base + k] * w).sum();
            assert!((v - plain).abs() < 1e-2);
        }
    }
}
