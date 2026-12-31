//! Painting a laid-out tree with tiny-skia.

use std::collections::HashMap;

use tiny_skia::{
    BlendMode, FillRule, FilterQuality, GradientStop, LineCap, LinearGradient, Mask, Paint, Path,
    PathBuilder, Pattern, Pixmap, PixmapPaint, Point, SpreadMode, Stroke, Transform,
};

use super::element::{Align, Color, Direction, Element, Font, Kind, Made, Radius, Shadow, Shows, Style};
use super::glass::piece::Piece;
use super::layout::{child_at, display_text, is_vertical, knob_len, Ctx, LNode, RectF};
use super::shape::{Drawn, Look, Outline, Px, Through, Under};
use super::state::{Path as ElPath, ViewState};
use super::style::{seen, Inherit};
use super::text::TextSpec;
use super::textarea::AreaColors;

fn sk(c: Color) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba8(c.r, c.g, c.b, c.a)
}

/// `Style::meter`: `c` up to the fraction `v` of `r`'s width, then nothing.
/// The step is a one-pixel ramp centered on the edge, so it is antialiased
/// like the rounded corners.
fn meter_paint(r: RectF, v: f32, c: Color) -> Option<Paint<'static>> {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.0 || c.a == 0 || r.w <= 0.0 {
        return None;
    }
    if v >= 1.0 {
        return Some(solid(c));
    }
    let edge = r.w * v;
    let (a, b) = ((edge - 0.5) / r.w, (edge + 0.5) / r.w);
    let clear = Color { a: 0, ..c };
    let stops = vec![
        GradientStop::new(0.0, sk(c)),
        GradientStop::new(a, sk(c)),
        GradientStop::new(b, sk(clear)),
        GradientStop::new(1.0, sk(clear)),
    ];
    let shader = LinearGradient::new(
        Point::from_xy(r.x, 0.0),
        Point::from_xy(r.right(), 0.0),
        stops,
        SpreadMode::Pad,
        Transform::identity(),
    )?;
    let mut p = Paint::default();
    p.shader = shader;
    p.anti_alias = true;
    Some(p)
}

fn solid(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(sk(c));
    p.anti_alias = true;
    p
}

/// Paint that fills with `src` placed at (x, y) in target pixels.
fn pattern(src: &Pixmap, x: f32, y: f32) -> Paint<'_> {
    Paint {
        shader: Pattern::new(
            src.as_ref(),
            SpreadMode::Pad,
            FilterQuality::Nearest,
            1.0,
            Transform::from_translate(x, y),
        ),
        anti_alias: true,
        ..Default::default()
    }
}

fn clamp_radius(r: Radius, w: f32, h: f32) -> Radius {
    let m = (w.min(h) / 2.0).max(0.0);
    Radius {
        tl: r.tl.clamp(0.0, m),
        tr: r.tr.clamp(0.0, m),
        br: r.br.clamp(0.0, m),
        bl: r.bl.clamp(0.0, m),
    }
}

/// Fill a box of a pixmap in its own coordinates.
pub(super) fn fill_box(pm: &mut Pixmap, r: RectF, rad: Radius, c: Color) {
    if let Some(p) = rrect(r, rad).filter(|_| c.a > 0) {
        pm.fill_path(&p, &solid(c), FillRule::Winding, Transform::identity(), None);
    }
}

/// Rounded rectangle path with per-corner radii.
pub fn rrect(r: RectF, rad: Radius) -> Option<Path> {
    let rad = clamp_radius(rad, r.w, r.h);
    rrect_xy(r, rad, rad)
}

// Unequal border widths need elliptical inner corners.
fn rrect_xy(r: RectF, mut rx: Radius, mut ry: Radius) -> Option<Path> {
    // (Also NaN.)
    if !(r.w > 0.0 && r.h > 0.0) {
        return None;
    }
    for (x, y) in [
        (&mut rx.tl, &mut ry.tl),
        (&mut rx.tr, &mut ry.tr),
        (&mut rx.br, &mut ry.br),
        (&mut rx.bl, &mut ry.bl),
    ] {
        *x = x.clamp(0.0, r.w / 2.0);
        *y = y.clamp(0.0, r.h / 2.0);
        if *x == 0.0 || *y == 0.0 {
            *x = 0.0;
            *y = 0.0;
        }
    }
    const K: f32 = 0.447_715; // 1 - 0.552285 (cubic circle approximation)
    let (x0, y0, x1, y1) = (r.x, r.y, r.right(), r.bottom());
    let mut pb = PathBuilder::new();
    pb.move_to(x0 + rx.tl, y0);
    pb.line_to(x1 - rx.tr, y0);
    if rx.tr > 0.0 && ry.tr > 0.0 {
        pb.cubic_to(x1 - rx.tr * K, y0, x1, y0 + ry.tr * K, x1, y0 + ry.tr);
    }
    pb.line_to(x1, y1 - ry.br);
    if rx.br > 0.0 && ry.br > 0.0 {
        pb.cubic_to(x1, y1 - ry.br * K, x1 - rx.br * K, y1, x1 - rx.br, y1);
    }
    pb.line_to(x0 + rx.bl, y1);
    if rx.bl > 0.0 && ry.bl > 0.0 {
        pb.cubic_to(x0 + rx.bl * K, y1, x0, y1 - ry.bl * K, x0, y1 - ry.bl);
    }
    pb.line_to(x0, y0 + ry.tl);
    if rx.tl > 0.0 && ry.tl > 0.0 {
        pb.cubic_to(x0, y0 + ry.tl * K, x0 + rx.tl * K, y0, x0 + rx.tl, y0);
    }
    pb.close();
    pb.finish()
}

fn push_rrect(pb: &mut PathBuilder, r: RectF, rad: Radius) {
    if let Some(p) = rrect(r, rad) {
        pb.push_path(&p);
    }
}

fn shrink_radius(r: Radius, by: f32) -> Radius {
    Radius {
        tl: (r.tl - by).max(0.0),
        tr: (r.tr - by).max(0.0),
        br: (r.br - by).max(0.0),
        bl: (r.bl - by).max(0.0),
    }
}

/// Approximate gaussian blur (CSS blur radius) with three box blurs on a
/// premultiplied RGBA pixmap.
pub fn blur(pm: &mut Pixmap, radius: f32) {
    let r = (radius / 2.0).round() as usize;
    if r == 0 {
        return;
    }
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let data = pm.data_mut();
    let mut tmp = vec![0u8; data.len()];
    for _ in 0..3 {
        box_pass(data, &mut tmp, w, h, r, true);
        box_pass(&tmp, data, w, h, r, false);
    }
}

fn box_pass(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize, horizontal: bool) {
    let (len, lines) = if horizontal { (w, h) } else { (h, w) };
    let idx = |line: usize, i: usize| {
        if horizontal {
            (line * w + i) * 4
        } else {
            (i * w + line) * 4
        }
    };
    let div = (2 * r + 1) as u32;
    for line in 0..lines {
        let mut acc = [0u32; 4];
        // window [i - r, i + r], out-of-range pixels are transparent
        for i in 0..r.min(len) {
            let s = idx(line, i);
            for c in 0..4 {
                acc[c] += src[s + c] as u32;
            }
        }
        for i in 0..len {
            if i + r < len {
                let s = idx(line, i + r);
                for c in 0..4 {
                    acc[c] += src[s + c] as u32;
                }
            }
            let d = idx(line, i);
            for c in 0..4 {
                dst[d + c] = (acc[c] / div) as u8;
            }
            if i >= r {
                let s = idx(line, i - r);
                for c in 0..4 {
                    acc[c] -= src[s + c] as u32;
                }
            }
        }
    }
}

/// A shadow whatever its color: blurring is what is dear, and a change of theme
/// or a color that is being chosen only tints it again.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Shape {
    radius: [u32; 4],
    blur: u32,
    spread: u32,
}

/// How much of a shadow there is in each pixel.
struct Cover {
    w: usize,
    h: usize,
    of: Vec<u8>,
}

impl Shape {
    fn of(rad: Radius, s: &Shadow) -> Self {
        Self {
            radius: [rad.tl, rad.tr, rad.br, rad.bl].map(f32::to_bits),
            blur: s.blur.max(0.0).round() as u32,
            spread: s.spread.round().max(0.0) as u32,
        }
    }

    /// Up to where a corner of it goes (the full three-box support beyond the
    /// slice boundary too), the smallest box with four of them, and how far it
    /// goes out of the box.
    fn sizes(&self) -> (u32, u32, u32) {
        let radius = self.radius.map(f32::from_bits).into_iter().fold(0.0, f32::max).ceil() as u32;
        let support = 3 * (self.blur as f32 / 2.0).round() as u32;
        let cut = self.blur + self.spread + radius + self.spread + support + 2;
        let ext = self.blur + self.spread;
        (cut, 2 * cut + 1 - 2 * ext, ext)
    }

    /// The one of a `w`x`h` box.
    fn cover(&self, w: u32, h: u32) -> Option<Cover> {
        let ext = self.blur + self.spread;
        let mut mask = Mask::new((w + 2 * ext).max(1), (h + 2 * ext).max(1))?;
        let grow = self.spread as f32;
        let [tl, tr, br, bl] = self.radius.map(f32::from_bits).map(|r| r + grow);
        let at = self.blur as f32;
        let sr = RectF::new(at, at, (w + 2 * self.spread) as f32, (h + 2 * self.spread) as f32);
        if let Some(path) = rrect(sr, Radius { tl, tr, br, bl }) {
            mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
        }
        let (w, h) = (mask.width() as usize, mask.height() as usize);
        let mut of = mask.data().to_vec();
        let mut tmp = vec![0; of.len()];
        let r = (self.blur as f32 / 2.0).round() as usize;
        for _ in 0..if r > 0 { 3 } else { 0 } {
            alpha_pass(&of, &mut tmp, w, h, r);
            // Transposing each pass makes both passes contiguous.
            alpha_pass(&tmp, &mut of, h, w, r);
        }
        Some(Cover { w, h, of })
    }
}

impl Cover {
    /// In a color, `w`x`h` big: the corners as they are (`cut` px of them), and
    /// what is between them repeated.
    fn tinted(&self, w: u32, h: u32, cut: u32, color: Color) -> Option<Pixmap> {
        // Premultiplied, by how much there is.
        let inks: [[u8; 4]; 256] = std::array::from_fn(|k| {
            let part = |v: u8, of: u32| (u32::from(v) * of + 127) / 255;
            let a = part(color.a, k as u32);
            [part(color.r, a) as u8, part(color.g, a) as u8, part(color.b, a) as u8, a as u8]
        });
        let mut pm = Pixmap::new(w, h)?;
        let (w, h, cut) = (w as usize, h as usize, cut as usize);
        let out = pm.data_mut().as_chunks_mut::<4>().0;
        for y in 0..h {
            let from = if h == self.h || y <= cut { y } else { (y + self.h).saturating_sub(h).max(cut) };
            if h != self.h && y > cut && from == cut {
                out.copy_within((y - 1) * w..y * w, y * w);
                continue;
            }
            let (line, to) = (&self.of[from * self.w..][..self.w], &mut out[y * w..][..w]);
            let ink = |(o, k): (&mut [u8; 4], &u8)| *o = inks[usize::from(*k)];
            if w == self.w {
                to.iter_mut().zip(line).for_each(ink);
                continue;
            }
            let end = w - cut;
            to[..cut].iter_mut().zip(line).for_each(ink);
            to[cut..end].fill(inks[usize::from(line[cut])]);
            to[end..].iter_mut().zip(&line[cut + 1..]).for_each(ink);
        }
        Some(pm)
    }
}

/// Horizontal box pass with transposed output; integer division matches blur().
fn alpha_pass(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let div = (2 * r + 1) as u32;
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        let mut acc: u32 = row[..r.min(w)].iter().map(|v| *v as u32).sum();
        for x in 0..w {
            if x + r < w {
                acc += row[x + r] as u32;
            }
            dst[x * h + y] = (acc / div) as u8;
            if x >= r {
                acc -= row[x - r] as u32;
            }
        }
    }
}

/// Small nine-slice sources by radii and blur, independent of the size of the
/// window and of the color. Tinted ones retain a byte-bounded LRU too:
/// alternating panel/button sizes must not reconstruct and allocate the same
/// rasters every frame.
#[derive(Default)]
pub struct ShadowCache {
    /// By the size of the box too, up to where it stops mattering.
    shapes: HashMap<(Shape, u32, u32), (Option<Cover>, u64)>,
    expanded: Vec<(Shape, Color, (u32, u32), Pixmap, u64)>,
    /// Without the part under the box (`outside`).
    cuts: Vec<(Shape, Color, [u32; 4], Pixmap, u64)>,
    clock: u64,
    /// Shapes blurred so far.
    #[cfg(test)]
    blurred: usize,
}

impl ShadowCache {
    fn get(&mut self, w: f32, h: f32, rad: Radius, s: &Shadow) -> Option<&Pixmap> {
        self.clock += 1;
        let (w, h) = (w.round() as u32, h.round() as u32);
        let shape = Shape::of(rad, s);
        let known = |e: &(Shape, Color, (u32, u32), Pixmap, u64)| (&e.0, e.1, e.2) == (&shape, s.color, (w, h));
        if let Some(i) = self.expanded.iter().position(known) {
            self.expanded[i].4 = self.clock;
            return Some(&self.expanded[i].3);
        }
        // Corners closer than that touch each other. Past it, on each side by
        // itself, it is its corners with straight edges between them.
        let (cut, size, ext) = shape.sizes();
        #[cfg(test)]
        let blurred = &mut self.blurred;
        let entry = self.shapes.entry((shape.clone(), w.min(size), h.min(size))).or_insert_with_key(|(shape, w, h)| {
            #[cfg(test)]
            {
                *blurred += 1;
            }
            (shape.cover(*w, *h), 0)
        });
        entry.1 = self.clock;
        let pm = entry.0.as_ref()?.tinted(w + 2 * ext, h + 2 * ext, cut, s.color)?;
        self.expanded.push((shape, s.color, (w, h), pm, self.clock));
        self.expanded.last().map(|e| &e.3)
    }

    /// The shadow of a box at `r` of its picture, without what is under the
    /// box (CSS clips it there). Drawing it is a copy instead of a path. None
    /// for those bigger than a bar, few and not worth keeping twice.
    fn outside(&mut self, r: RectF, rad: Radius, s: &Shadow) -> Option<&Pixmap> {
        let at = [r.x, r.y, r.w, r.h].map(f32::to_bits);
        let shape = Shape::of(rad, s);
        if let Some(i) = self.cuts.iter().position(|(k, c, a, ..)| *a == at && *c == s.color && *k == shape) {
            self.cuts[i].4 = self.clock;
            return Some(&self.cuts[i].3);
        }
        if r.w * r.h > 160.0 * 1024.0 {
            return None;
        }
        let img = self.get(r.w, r.h, rad, s)?;
        let mut pm = Pixmap::new(img.width(), img.height())?;
        let mut pb = PathBuilder::new();
        push_rrect(&mut pb, RectF::new(0.0, 0.0, img.width() as f32, img.height() as f32), Radius::default());
        push_rrect(&mut pb, r, rad);
        pm.fill_path(&pb.finish()?, &pattern(img, 0.0, 0.0), FillRule::EvenOdd, Transform::identity(), None);
        self.cuts.push((shape, s.color, at, pm, self.clock));
        self.cuts.last().map(|c| &c.3)
    }

    /// The same of any box bigger than its corners: the shadow of the smallest
    /// one that has them, whose middle lines are all the others (`Target::frame`),
    /// and the size of the whole. The picture of a panel would not even fit in
    /// `trim`'s budget, and was made again every time any of it was painted.
    fn corners(&mut self, r: RectF, rad: Radius, s: &Shadow) -> Option<(&Pixmap, (i32, i32))> {
        let (cut, size, ext) = Shape::of(rad, s).sizes();
        // The box is not in the middle of it: its own corners, up to there too.
        let radius = [rad.tl, rad.tr, rad.br, rad.bl].into_iter().fold(0.0, f32::max);
        if s.x.abs().max(s.y.abs()) + ext as f32 + radius + 1.0 > cut as f32 {
            return None;
        }
        let more = |v: f32| v.round() - size as f32;
        let (w, h) = (more(r.w), more(r.h));
        if w < 0.0 || h < 0.0 {
            return None;
        }
        let small = RectF::new(r.x, r.y, r.w - w, r.h - h);
        let whole = |v: f32| v.round() as i32 + 2 * ext as i32;
        Some((self.outside(small, rad, s)?, (whole(r.w), whole(r.h))))
    }

    /// Drop the stretched ones: their tiles make them again.
    pub fn rest(&mut self) {
        self.expanded.clear();
        self.cuts.clear();
    }

    pub fn trim(&mut self) -> bool {
        const BUDGET: usize = 8 * 1024 * 1024;
        while self.cuts.len() > 32 || self.cuts.iter().map(|c| c.3.data().len()).sum::<usize>() > BUDGET / 4 {
            let oldest = (0..self.cuts.len()).min_by_key(|&i| self.cuts[i].4).unwrap_or(0);
            self.cuts.swap_remove(oldest);
        }
        // Small, and the only ones that are dear to make.
        while self.shapes.len() > 64 {
            let Some(oldest) = self.shapes.iter().min_by_key(|(_, e)| e.1).map(|(k, _)| k.clone()) else { break };
            self.shapes.remove(&oldest);
        }
        let mut bytes: usize = self.expanded.iter().map(|e| e.3.data().len()).sum();
        let mut evicted = false;
        while bytes > BUDGET || self.expanded.len() > 32 {
            let oldest = (0..self.expanded.len()).min_by_key(|&i| self.expanded[i].4).unwrap_or(0);
            bytes -= self.expanded.swap_remove(oldest).3.data().len();
            evicted = true;
        }
        evicted
    }

    pub fn end_frame(&mut self) -> bool {
        self.trim()
    }
}

/// Every channel of `v` by `k`/255, rounded to the nearest.
#[inline(always)]
fn scaled(v: u32, k: u8) -> u32 {
    const ODD: u32 = 0x00ff_00ff;
    let by = |v: u32| {
        let v = (v & ODD) * u32::from(k) + 0x0080_0080;
        (v + ((v >> 8) & ODD)) >> 8 & ODD
    };
    by(v) | by(v >> 8) << 8
}

/// `s` over `d`, premultiplied. No branches: the compiler does several
/// pixels at once.
#[inline(always)]
fn over(s: u32, d: u32) -> u32 {
    s.wrapping_add(scaled(d, 255 - (s >> 24) as u8))
}

/// Identity SourceOver with integer placement, avoiding pattern gather stages.
#[cfg(test)]
fn blit_integer(dst: &mut Pixmap, src: &Pixmap, x: i32, y: i32) {
    blit_integer_clipped(dst, src, x, y, None);
}

fn blit_integer_clipped(dst: &mut Pixmap, src: &Pixmap, x: i32, y: i32, clip: Option<RectF>) {
    blit_faded(dst, src, x, y, clip, 255);
}

/// The same at `k`/255.
fn blit_faded(dst: &mut Pixmap, src: &Pixmap, x: i32, y: i32, clip: Option<RectF>, k: u8) {
    let clip = clip.unwrap_or(RectF::new(
        0.0,
        0.0,
        dst.width() as f32,
        dst.height() as f32,
    ));
    let x0 = x.max(0).max(clip.x as i32) as usize;
    let y0 = y.max(0).max(clip.y as i32) as usize;
    // Clamp last: a clip entirely above/left of the canvas (scrolled out)
    // has a negative right/bottom, which must not wrap around as usize.
    let x1 = (x as i64 + src.width() as i64)
        .min(clip.right() as i64)
        .clamp(0, dst.width() as i64) as usize;
    let y1 = (y as i64 + src.height() as i64)
        .min(clip.bottom() as i64)
        .clamp(0, dst.height() as i64) as usize;
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let dw = dst.width() as usize;
    let sw = src.width() as usize;
    for dy in y0..y1 {
        let sy = (dy as i64 - y as i64) as usize;
        let sx = (x0 as i64 - x as i64) as usize;
        let source = &src.data()[(sy * sw + sx) * 4..(sy * sw + sx + x1 - x0) * 4];
        let target = &mut dst.data_mut()[(dy * dw + x0) * 4..(dy * dw + x1) * 4];
        over_row(target, source, k);
    }
}

/// A row of a picture over another, at `k`/255. By pieces: where it is all
/// opaque (a photo, a frame of a video, a card) it is copied, and where there is
/// nothing of it nothing is done.
fn over_row(target: &mut [u8], source: &[u8], k: u8) {
    const PIECE: usize = 64 * 4;
    for (source, target) in source.chunks(PIECE).zip(target.chunks_mut(PIECE)) {
        let (from, to) = (source.as_chunks::<4>().0, target.as_chunks_mut::<4>().0);
        let (all, any) = from.iter().fold((u32::MAX, 0), |(all, any), p| (all & u32::from_le_bytes(*p), any | u32::from_le_bytes(*p)));
        if any == 0 {
            continue;
        }
        if k == 255 {
            if all >> 24 == 255 {
                target.copy_from_slice(source);
                continue;
            }
            wide_rows::lay(to, from);
        } else {
            for (s, d) in from.iter().zip(to) {
                *d = over(scaled(u32::from_le_bytes(*s), k), u32::from_le_bytes(*d)).to_le_bytes();
            }
        }
    }
}

/// Rows of `over`, as many pixels at once as this processor can: a list on glass is
/// a veil on every pixel, over and over.
mod wide_rows {
    use super::over;

    #[inline(always)]
    fn lay_with(to: &mut [[u8; 4]], from: &[[u8; 4]]) {
        for (d, s) in to.iter_mut().zip(from) {
            *d = over(u32::from_le_bytes(*s), u32::from_le_bytes(*d)).to_le_bytes();
        }
    }
    #[inline(always)]
    fn veil_with(to: &mut [[u8; 4]], c: u32) {
        for d in to {
            *d = over(c, u32::from_le_bytes(*d)).to_le_bytes();
        }
    }

    /// `from` over `to`.
    pub fn lay(to: &mut [[u8; 4]], from: &[[u8; 4]]) {
        #[cfg(target_arch = "x86_64")]
        {
            #[target_feature(enable = "avx2")]
            fn wide(to: &mut [[u8; 4]], from: &[[u8; 4]]) {
                lay_with(to, from);
            }
            if std::is_x86_feature_detected!("avx2") {
                // SAFETY: it has it.
                return unsafe { wide(to, from) };
            }
        }
        lay_with(to, from);
    }
    /// One color, premultiplied, over all of `to`.
    pub fn veil(to: &mut [[u8; 4]], c: u32) {
        #[cfg(target_arch = "x86_64")]
        {
            #[target_feature(enable = "avx2")]
            fn wide(to: &mut [[u8; 4]], c: u32) {
                veil_with(to, c);
            }
            if std::is_x86_feature_detected!("avx2") {
                // SAFETY: it has it.
                return unsafe { wide(to, c) };
            }
        }
        veil_with(to, c);
    }
}

/// Paint target: a pixmap whose (0,0) is at window coordinates `origin`.
struct Target<'p> {
    pm: &'p mut Pixmap,
    ox: f32,
    oy: f32,
    mask: Option<&'p Mask>,
    clip: Option<RectF>,
}

impl Target<'_> {
    fn mask_for(&self, r: RectF) -> Option<&Mask> {
        if self.clip.is_none_or(|c| {
            c.contains(r.x, r.y) && c.right() >= r.right() && c.bottom() >= r.bottom()
        }) {
            None
        } else {
            self.mask
        }
    }
    /// The clip, when it is all inside a box and clear of its edges, borders
    /// and round corners: a masked fill costs as much as the whole box.
    fn inside(&self, r: RectF, rad: Radius, bw: super::Edges) -> Option<tiny_skia::Rect> {
        let c = self.clip?;
        let edge = [bw.top, bw.right, bw.bottom, bw.left].into_iter().fold(1.0, f32::max);
        let (left, right) = (c.x - (r.x - self.ox), (r.right() - self.ox) - c.right());
        let (top, bottom) = (c.y - (r.y - self.oy), (r.bottom() - self.oy) - c.bottom());
        let clear = |x: f32, y: f32, rad: f32| {
            let (dx, dy) = ((rad - x).max(0.0), (rad - y).max(0.0));
            x >= edge && y >= edge && (dx == 0.0 || dy == 0.0 || dx.hypot(dy) <= rad - edge)
        };
        let all = clear(left, top, rad.tl) && clear(right, top, rad.tr) && clear(right, bottom, rad.br) && clear(left, bottom, rad.bl);
        all.then(|| tiny_skia::Rect::from_xywh(c.x, c.y, c.w, c.h)).flatten()
    }
    fn tf(&self) -> Transform {
        Transform::from_translate(-self.ox, -self.oy)
    }
    fn fill(&mut self, path: &Path, c: Color, rule: FillRule) {
        if c.a == 0 {
            return;
        }
        self.fill_with(path, &solid(c), rule);
    }
    fn fill_with(&mut self, path: &Path, paint: &Paint, rule: FillRule) {
        let tf = self.tf();
        let b = path.bounds();
        // A masked fill walks the whole shape, also where none of it shows.
        let (x, y) = (b.x() - self.ox, b.y() - self.oy);
        if self.clip.is_some_and(|r| x >= r.right() + 1.0 || y >= r.bottom() + 1.0 || x + b.width() <= r.x - 1.0 || y + b.height() <= r.y - 1.0) {
            return;
        }
        let contained = self.clip.is_none_or(|r| {
            r.contains(b.x() - self.ox, b.y() - self.oy)
                && r.right() >= b.right() - self.ox
                && r.bottom() >= b.bottom() - self.oy
        });
        self.pm.fill_path(
            path,
            paint,
            rule,
            tf,
            if contained { None } else { self.mask },
        );
    }
    fn draw(&mut self, src: &Pixmap, x: f32, y: f32, opacity: f32) {
        // (tiny-skia lays any picture that fades through its float pipeline.)
        let k = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
        blit_faded(self.pm, src, (x - self.ox).round() as i32, (y - self.oy).round() as i32, self.clip, k);
    }
    /// Fill the box `r`, on whole pixels, whose corners are `s`.
    fn stamp(&mut self, s: &Stamp, r: RectF, c: Color) {
        let whole = RectF::new(0.0, 0.0, self.pm.width() as f32, self.pm.height() as f32);
        let Some(clip) = self.clip.map_or(Some(whole), |c| c.intersect(&whole)) else { return };
        let (x, y, w) = ((r.x - self.ox) as i32, (r.y - self.oy) as i32, self.pm.width() as usize);
        let (cx0, cx1) = (clip.x as i32, clip.right() as i32);
        let color = scaled(u32::from_le_bytes([c.r, c.g, c.b, 255]), c.a);
        let px = self.pm.data_mut().as_chunks_mut::<4>().0;
        let (wider, taller) = (r.w as i32 - s.w as i32, r.h as i32 - s.rows.len() as i32);
        let half = s.rows.len() as i32 / 2;
        for i in (clip.y as i32 - y).max(0)..(clip.bottom() as i32 - y).min(r.h as i32) {
            // The middle row is every row between the corners.
            let (at, soft) = &s.rows[if i <= half { i } else { (i - taller).max(half) } as usize];
            let row = &mut px[(y + i) as usize * w..][..w];
            let [start, a, b, end] = at.map(|v| x + v as i32);
            let (b, end) = if a < b { (b + wider, end + wider) } else { (b, end) };
            let mut cov = s.soft[*soft as usize..].iter();
            for (from, to) in [(start, a), (b, end)] {
                for (x, k) in (from..to).zip(&mut cov) {
                    if x >= cx0 && x < cx1 {
                        let d = &mut row[x as usize];
                        *d = over(scaled(color, *k), u32::from_le_bytes(*d)).to_le_bytes();
                    }
                }
            }
            let (a, b) = (a.max(cx0), b.min(cx1));
            if a >= b {
                continue;
            }
            let solid = &mut row[a as usize..b as usize];
            if c.a == 255 {
                solid.fill(color.to_le_bytes());
            } else {
                solid.iter_mut().for_each(|d| *d = over(color, u32::from_le_bytes(*d)).to_le_bytes());
            }
        }
    }
    /// The border `ring` of the box `r`, on whole pixels: only what shows of
    /// it, and to the bit what `fill` leaves (tiny-skia rounds up).
    fn ring(&mut self, ring: &Ring, r: RectF, c: Color) {
        let whole = RectF::new(0.0, 0.0, self.pm.width() as f32, self.pm.height() as f32);
        let Some(clip) = self.clip.map_or(Some(whole), |c| c.intersect(&whole)) else { return };
        let (x, y, w) = ((r.x - self.ox) as i32, (r.y - self.oy) as i32, self.pm.width() as usize);
        let (n, tall) = (ring.w as i32, ring.rows.len() as i32);
        let (cut, low) = (n / 2, tall / 2);
        let (wider, taller) = (r.w as i32 - n, r.h as i32 - tall);
        let (from, to) = ((clip.x as i32 - x).max(0), (clip.right() as i32 - x).min(r.w as i32));
        let color = sk(c).premultiply().to_color_u8();
        let color = [color.red(), color.green(), color.blue(), color.alpha()].map(u32::from);
        let put = |to: &mut [[u8; 4]], k: u8| {
            let (whole, k) = (color[3] == 255, u32::from(k));
            let s = if k == 255 || whole { color } else { color.map(|v| (v * k + 255) >> 8) };
            // An opaque color is mixed in; one that is not goes over.
            let rest = if whole { 255 - k } else { 255 - s[3] };
            for d in to {
                for (d, v) in d.iter_mut().zip(s) {
                    let d32 = u32::from(*d) * rest;
                    *d = if whole { (d32 + v * k + 255) >> 8 } else { v + ((d32 + 255) >> 8) } as u8;
                }
            }
        };
        let px = self.pm.data_mut().as_chunks_mut::<4>().0;
        for i in (clip.y as i32 - y).max(0)..(clip.bottom() as i32 - y).min(r.h as i32) {
            // The middle row and column are all those between the corners.
            let at = if i <= low { i } else { (i - taller).max(low) } as usize;
            let line = &ring.cover[at * n as usize..][..n as usize];
            let row = &mut px[(y + i) as usize * w..][..w];
            let [a, b, c, d] = ring.rows[at];
            for j in a.max(from)..b.min(to) {
                put(&mut row[(x + j) as usize..][..1], line[j as usize]);
            }
            let (l, r) = (from.max(cut), to.min(cut + wider + 1));
            if line[cut as usize] > 0 && l < r {
                put(&mut row[(x + l) as usize..(x + r) as usize], line[cut as usize]);
            }
            for j in (c + wider).max(from)..(d + wider).min(to) {
                put(&mut row[(x + j) as usize..][..1], line[(j - wider) as usize]);
            }
        }
    }
    /// The picture of a frame `size` big at `at`, over what is there: `tile` has
    /// its corners, and its middle row and column are all the others.
    fn frame(&mut self, tile: &Pixmap, at: (f32, f32), size: (i32, i32)) {
        let whole = RectF::new(0.0, 0.0, self.pm.width() as f32, self.pm.height() as f32);
        let Some(clip) = self.clip.map_or(Some(whole), |c| c.intersect(&whole)) else { return };
        let (x, y, w) = ((at.0 - self.ox) as i32, (at.1 - self.oy) as i32, self.pm.width() as usize);
        let (n, tall) = (tile.width() as i32, tile.height() as i32);
        let (cut, low) = (n / 2, tall / 2);
        let (wider, taller) = (size.0 - n, size.1 - tall);
        let (from, to) = ((clip.x as i32 - x).max(0), (clip.right() as i32 - x).min(size.0));
        let src = tile.data().as_chunks::<4>().0;
        let px = self.pm.data_mut().as_chunks_mut::<4>().0;
        for i in (clip.y as i32 - y).max(0)..(clip.bottom() as i32 - y).min(size.1) {
            let line = &src[(if i <= low { i } else { (i - taller).max(low) } * n) as usize..][..n as usize];
            let row = &mut px[(y + i) as usize * w..][..w];
            let mut put = |j: i32, s: [u8; 4]| {
                if s[3] > 0 {
                    let d = &mut row[(x + j) as usize];
                    *d = over(u32::from_le_bytes(s), u32::from_le_bytes(*d)).to_le_bytes();
                }
            };
            (from..to.min(cut)).for_each(|j| put(j, line[j as usize]));
            // Under the box there is nothing.
            let middle = line[cut as usize];
            if middle[3] > 0 {
                (from.max(cut)..to.min(cut + wider + 1)).for_each(|j| put(j, middle));
            }
            (from.max(cut + wider + 1)..to).for_each(|j| put(j, line[(j - wider) as usize]));
        }
    }
    /// A panel in one piece (`ui::shape`), over what is there.
    fn panel(&mut self, d: &Drawn, on: &Under, (from, to): (Option<f32>, Option<f32>), kept: &mut Panes) {
        let whole = RectF::new(0.0, 0.0, self.pm.width() as f32, self.pm.height() as f32);
        let Some(c) = self.clip.map_or(Some(whole), |c| c.intersect(&whole)) else {
            return;
        };
        let (ox, oy, w) = (self.ox as i32, self.oy as i32, self.pm.width() as usize);
        let mut clip = Px { x0: c.x as i32 + ox, y0: c.y as i32 + oy, x1: c.right() as i32 + ox, y1: c.bottom() as i32 + oy };
        let (start, end) = if super::shape::sideways(d.outline.edge) { (&mut clip.y0, &mut clip.y1) } else { (&mut clip.x0, &mut clip.x1) };
        *start = from.map_or(*start, |v| (v.round() as i32).max(*start));
        *end = to.map_or(*end, |v| (v.round() as i32).min(*end));
        if clip.is_empty() {
            return;
        }
        let px = self.pm.data_mut().as_chunks_mut::<4>().0;
        let lay = |px: &mut [[u8; 4]], y: i32, x: i32, row: &[u32]| {
            let at = (y - oy) as usize * w + (x - ox) as usize;
            for (d, s) in px[at..at + row.len()].chunks_mut(16).zip(row.chunks(16)) {
                // Most of it is all there, or nothing is.
                if s.iter().all(|s| s >> 24 == 255) {
                    d.iter_mut().zip(s).for_each(|(d, s)| *d = s.to_le_bytes());
                    continue;
                }
                for (d, s) in d.iter_mut().zip(s) {
                    let s = s.to_le_bytes();
                    match s[3] {
                        0 => {}
                        255 => *d = s,
                        a => {
                            for c in 0..4 {
                                d[c] = (s[c] as u32 + (d[c] as u32 * (255 - a as u32) + 127) / 255) as u8;
                            }
                        }
                    }
                }
            }
        };
        // What hangs from it has its own surface, with its arcs, its rim and its shadow in it.
        // Of the two as one body this one has what is within its own edge; past it, only its
        // shadow, as if nothing hung from it.
        let o = &d.outline;
        let own: Vec<Outline> = on.mates.iter().filter(|m| m.edge != o.edge || root(m) == root(o)).copied().collect();
        if own.len() == on.mates.len() {
            // Most of a big one is only the picture that is behind it: a copy, and not a pane.
            let mut whole = kept.of(d, on);
            let mut rest = |px: &mut [[u8; 4]], part: Px| match &mut whole {
                Some(whole) => whole.rows(part, d, on, |y, x, row| lay(px, y, x, row)),
                None => d.paint_over(part, on, |y, x, row| lay(px, y, x, row)),
            };
            let Some((core, b)) = ground(d, on, clip) else { return rest(px, clip) };
            let (dx, dy, n) = (on.at.0 - b.at.0, on.at.1 - b.at.1, (core.x1 - core.x0) as usize);
            for y in core.y0..core.y1 {
                let from = (y + dy) as usize * b.w + (core.x0 + dx) as usize;
                let to = (y - oy) as usize * w + (core.x0 - ox) as usize;
                px[to..to + n].iter_mut().zip(&b.deep[from..from + n]).for_each(|(d, s)| *d = s.to_le_bytes());
            }
            return around(clip, core).into_iter().for_each(|part| rest(px, part));
        }
        let (inside, past) = match o.edge {
            super::Side::Top => (Px { y1: clip.y1.min(o.y1.round() as i32), ..clip }, Px { y0: clip.y0.max(o.y1.round() as i32), ..clip }),
            super::Side::Bottom => (Px { y0: clip.y0.max(o.y0.round() as i32), ..clip }, Px { y1: clip.y1.min(o.y0.round() as i32), ..clip }),
            super::Side::Left => (Px { x1: clip.x1.min(o.x1.round() as i32), ..clip }, Px { x0: clip.x0.max(o.x1.round() as i32), ..clip }),
            super::Side::Right => (Px { x0: clip.x0.max(o.x0.round() as i32), ..clip }, Px { x1: clip.x1.min(o.x0.round() as i32), ..clip }),
        };
        d.paint_over(inside, on, |y, x, row| lay(px, y, x, row));
        d.paint_over(past, &Under { mates: &own, ..*on }, |y, x, row| lay(px, y, x, row));
    }
    /// A piece of glass on the pane it is on.
    fn piece(&mut self, p: &Piece) {
        self.glass_px(|s| p.paint(s));
    }
    fn glass_px(&mut self, f: impl FnOnce(&mut super::glass::piece::Sheet)) {
        let whole = RectF::new(0.0, 0.0, self.pm.width() as f32, self.pm.height() as f32);
        let Some(clip) = self.clip.map_or(Some(whole), |c| c.intersect(&whole)) else { return };
        let (ox, oy, w) = (self.ox as i32, self.oy as i32, self.pm.width() as usize);
        let clip = [clip.x as i32 + ox, clip.y as i32 + oy, clip.right() as i32 + ox, clip.bottom() as i32 + oy];
        super::glass::piece::on_bytes(self.pm.data_mut(), w, (ox, oy), clip, f);
    }
    /// What a shade is laid on (`glass::Halo`): what it has now, over the glass that is behind.
    fn sheet<'a>(&'a mut self, on: Option<&'a super::glass::On>) -> super::glass::halo::Sheet<'a> {
        let (w, h) = (self.pm.width() as i32, self.pm.height() as i32);
        let c = self.clip.unwrap_or(RectF::new(0.0, 0.0, w as f32, h as f32));
        super::glass::halo::Sheet {
            clip: [(c.x as i32).max(0), (c.y as i32).max(0), (c.right() as i32).min(w), (c.bottom() as i32).min(h)],
            stride: w as usize,
            under: on.map(|on| (&*on.behind, (self.ox as i32 + on.at.0, self.oy as i32 + on.at.1))),
            clear: on.is_some_and(|on| on.clear),
            ground: on.and_then(|on| on.ground.as_ref()),
            px: self.pm.data_mut().as_chunks_mut::<4>().0,
        }
    }
    /// Something cut into the glass it is on: a card, or the chosen one.
    #[allow(dead_code)]
    fn cut(&mut self, r: RectF, radius: f32, made: Made, c: Color) {
        let whole = RectF::new(0.0, 0.0, self.pm.width() as f32, self.pm.height() as f32);
        let Some(clip) = self.clip.map_or(Some(whole), |c| c.intersect(&whole)) else { return };
        let (ox, oy, w) = (self.ox as i32, self.oy as i32, self.pm.width() as usize);
        let clip = Px { x0: clip.x as i32 + ox, y0: clip.y as i32 + oy, x1: clip.right() as i32 + ox, y1: clip.bottom() as i32 + oy };
        let px = self.pm.data_mut().as_chunks_mut::<4>().0;
        // Past its edges a hollow is one veil: a big one is hardly anything else.
        let deep = radius.max(6.0) + 3.0;
        let flat = Px { x0: (r.x + 7.0).ceil() as i32, y0: (r.y + deep).ceil() as i32, x1: (r.right() - 7.0).floor() as i32, y1: (r.bottom() - deep).floor() as i32 }.and(&clip);
        if made != Made::Well || flat.is_empty() {
            return super::glass::cut_box(px, w, (ox, oy), clip, r, radius, made, c);
        }
        let color = {
            let part = |v: u8| (f32::from(v) * f32::from(c.a) / 255.0 + 0.5) as u8;
            u32::from_le_bytes([part(c.r), part(c.g), part(c.b), c.a])
        };
        for y in flat.y0..flat.y1 {
            let to = (y - oy) as usize * w + (flat.x0 - ox) as usize;
            wide_rows::veil(&mut px[to..to + (flat.x1 - flat.x0) as usize], color);
        }
        for part in around(clip, flat) {
            super::glass::cut_box(px, w, (ox, oy), part, r, radius, made, c);
        }
    }
    /// Draw `src` placed at (x, y), clipped to `clip` (rounded by `rad`).
    fn blit_clipped(&mut self, src: &Pixmap, x: f32, y: f32, clip: RectF, rad: Radius) {
        let (x, y) = (x.round(), y.round());
        let bounds = RectF::new(x, y, src.width() as f32, src.height() as f32);
        if clip.intersect(&bounds).is_none() {
            return;
        }
        // Input viewports are rectangular on integer device coordinates. A
        // bounded blit avoids cloning the text raster and allocating a mask.
        if rad == Radius::default()
            && [clip.x, clip.y, clip.w, clip.h]
                .iter()
                .all(|v| v.fract() == 0.0)
        {
            let local = RectF::new(clip.x - self.ox, clip.y - self.oy, clip.w, clip.h);
            let clip = match self.clip {
                Some(c) => c.intersect(&local),
                None => Some(local),
            };
            if let Some(clip) = clip {
                blit_integer_clipped(
                    self.pm,
                    src,
                    (x - self.ox) as i32,
                    (y - self.oy) as i32,
                    Some(clip),
                );
            }
            return;
        }
        let Some(path) = rrect(clip, rad) else { return };
        if rad == Radius::default()
            && clip.contains(x, y)
            && clip.right() >= bounds.right()
            && clip.bottom() >= bounds.bottom()
        {
            self.draw(src, x, y, 1.0);
            return;
        }
        let Some(mut mask) = Mask::new(src.width(), src.height()) else {
            return;
        };
        mask.fill_path(
            &path,
            FillRule::Winding,
            true,
            Transform::from_translate(-x, -y),
        );
        let mut clipped = src.clone();
        clipped.apply_mask(&mask);
        self.draw(&clipped, x, y, 1.0);
    }
}

pub struct Painter<'a> {
    pub cx: &'a mut Ctx,
    pub vs: &'a ViewState,
    path: ElPath,
    damage_clip: Option<RectF>,
    /// Painting a transition layer rooted at this depth: named elements
    /// deeper than it are left out (they have their own layer).
    layer_depth: Option<usize>,
    /// `panes` of what is painted, and the ones that hang from it.
    mates: Vec<Outline>,
    /// The texts of what is being painted have their shade already (`shades`).
    shaded: bool,
    ink: Ink,
    /// What the pane that is painted goes for its ink to read, and whether what is painted on
    /// has it: a layer of its own does not.
    ground: Option<super::glass::ground::Under>,
    grounded: bool,
    /// What is painted is a picture of a transition (`Inks::pane`).
    still: bool,
    /// `way_to_list`.
    way: bool,
    /// What is painted is in a big list, that has one light for all its shades (`Inks::level`); and
    /// how light its pane is in all of it (`Inks::span`).
    level: Option<(u8, [u8; 2])>,
    /// What there is under the layer that is painted, where some pane on it shows the page.
    below: Vec<Page>,
    /// How light the pane is where it is worst for its ink (`ink::pane_here`).
    worst: Option<u8>,
    /// The same on any glass, for the line around what is chosen (`piece::told`).
    seen: Option<u8>,
    /// Inside of that line, where what is painted is in what is chosen: the shade of a word that
    /// got to it was asked for by the line, and not by what the word is on.
    lined: Option<RectF>,
    /// The inks of the texts that have their shade already, where that is not what they say
    /// (`ink::nearer`).
    nearer: Vec<(u64, Color)>,
}

/// A part of a page as it is painted by now, opaque, its first pixel at `at` of the layout.
struct Page {
    at: (i32, i32),
    size: (i32, i32),
    px: Vec<u32>,
}
/// What floats over a page has so much of the frost of a pane: what is written under it is no
/// text any more.
const PAGE_FROST: f32 = 3.0;
/// And is this much less clear: a menu may be over white and black in the same row.
const PAGE_BODY: f32 = 0.12;

impl Drop for Painter<'_> {
    fn drop(&mut self) {
        self.cx.paint_path = std::mem::take(&mut self.path);
    }
}

/// Cached immutable vector geometry for warmed paint paths (no per-frame
/// PathBuilder allocation for panel backgrounds, shadows or inset borders).
#[derive(Default)]
pub struct PathCache {
    paths: super::hash::FastMap<([u32; 16], bool), (Option<Path>, u64)>,
    /// By size (up to where it stops mattering) and radii.
    stamps: super::hash::FastMap<[u32; 6], (Option<Stamp>, u64)>,
    /// The same, and how wide each side is.
    rings: super::hash::FastMap<[u32; 10], (Option<Ring>, u64)>,
    clock: u64,
}

/// The border of a round box: how much of each pixel it covers, in the least
/// box that has its corners. It serves any box from its own size up.
struct Ring {
    w: u32,
    cover: Vec<u8>,
    /// Where there is something of it in a row, before its middle and after.
    rows: Vec<[i32; 4]>,
}

impl Ring {
    fn new(w: u32, h: u32, rad: Radius, bw: super::Edges) -> Option<Self> {
        let mut mask = Mask::new(w, h)?;
        let path = ring_path(RectF::new(0.0, 0.0, w as f32, h as f32), rad, bw)?;
        mask.fill_path(&path, FillRule::EvenOdd, true, Transform::identity());
        let cut = w as usize / 2;
        let rows = mask.data().chunks_exact(w as usize).map(|row| {
            let some = |part: &[u8], at: usize| match part.iter().position(|c| *c > 0) {
                Some(a) => [at + a, at + part.iter().rposition(|c| *c > 0).unwrap_or(a) + 1],
                None => [at, at],
            };
            let ([a, b], [c, d]) = (some(&row[..cut], 0), some(&row[cut + 1..], cut + 1));
            [a, b, c, d].map(|v| v as i32)
        });
        Some(Self { w, rows: rows.collect(), cover: mask.data().to_vec() })
    }
}

/// Between a round box and what its borders leave of it (to be filled by
/// `EvenOdd`).
fn ring_path(r: RectF, rad: Radius, bw: super::Edges) -> Option<Path> {
    let mut pb = PathBuilder::new();
    push_rrect(&mut pb, r, rad);
    let rx = Radius {
        tl: (rad.tl - bw.left).max(0.0),
        tr: (rad.tr - bw.right).max(0.0),
        br: (rad.br - bw.right).max(0.0),
        bl: (rad.bl - bw.left).max(0.0),
    };
    let ry = Radius {
        tl: (rad.tl - bw.top).max(0.0),
        tr: (rad.tr - bw.top).max(0.0),
        br: (rad.br - bw.bottom).max(0.0),
        bl: (rad.bl - bw.bottom).max(0.0),
    };
    if let Some(inner) = rrect_xy(r.inset(bw.top, bw.right, bw.bottom, bw.left), rx, ry) {
        pb.push_path(&inner);
    }
    pb.finish()
}

/// The corners of a filled round box, as spans: filling one is a copy
/// instead of a path. It serves any box from its own size up.
struct Stamp {
    w: u32,
    /// Soft from the first to the second, solid to the third, soft to the
    /// last; and where the coverage of the soft ones starts in `soft`.
    rows: Vec<([u32; 4], u32)>,
    soft: Vec<u8>,
}

impl Stamp {
    fn new(w: u32, h: u32, rad: Radius) -> Option<Self> {
        let mut mask = Mask::new(w, h)?;
        let path = rrect(RectF::new(0.0, 0.0, w as f32, h as f32), rad)?;
        mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
        let mut s = Self { w, rows: Vec::with_capacity(h as usize), soft: Vec::new() };
        for row in mask.data().chunks_exact(w as usize) {
            let end = row.iter().rposition(|c| *c > 0).map_or(0, |i| i + 1);
            let start = row[..end].iter().position(|c| *c > 0).unwrap_or(end);
            let a = row[start..end].iter().position(|c| *c == 255).map_or(end, |i| start + i);
            let b = row[a..end].iter().position(|c| *c < 255).map_or(end, |i| a + i);
            s.rows.push(([start, a, b, end].map(|v| v as u32), s.soft.len() as u32));
            s.soft.extend_from_slice(&row[start..a]);
            s.soft.extend_from_slice(&row[b..end]);
        }
        Some(s)
    }
}
impl PathCache {
    fn key(r: RectF, rad: Radius) -> [u32; 8] {
        [
            r.x.to_bits(),
            r.y.to_bits(),
            r.w.to_bits(),
            r.h.to_bits(),
            rad.tl.to_bits(),
            rad.tr.to_bits(),
            rad.br.to_bits(),
            rad.bl.to_bits(),
        ]
    }
    fn get(&mut self, a: RectF, ar: Radius, b: Option<(RectF, Radius)>) -> Option<&Path> {
        let mut key = [0; 16];
        key[..8].copy_from_slice(&Self::key(a, ar));
        if let Some((r, rad)) = b {
            key[8..].copy_from_slice(&Self::key(r, rad));
        }
        self.clock += 1;
        let entry = self.paths.entry((key, b.is_some())).or_insert_with(|| {
            let p = if let Some((r, rad)) = b {
                let mut pb = PathBuilder::new();
                push_rrect(&mut pb, a, ar);
                push_rrect(&mut pb, r, rad);
                pb.finish()
            } else {
                rrect(a, ar)
            };
            (p, self.clock)
        });
        entry.1 = self.clock;
        entry.0.as_ref()
    }
    /// A box on whole pixels, whatever its place.
    fn stamp(&mut self, r: RectF, rad: Radius) -> Option<&Stamp> {
        if [r.x, r.y, r.w, r.h].iter().any(|v| v.fract() != 0.0) || r.w < 1.0 || r.h < 1.0 {
            return None;
        }
        self.clock += 1;
        // Past its corners, a bigger box only has more of the same.
        let least = 2.0 * [rad.tl, rad.tr, rad.br, rad.bl].into_iter().fold(0.0, f32::max).ceil() + 3.0;
        let (w, h) = (r.w.min(least), r.h.min(least));
        let key = [w, h, rad.tl, rad.tr, rad.br, rad.bl].map(f32::to_bits);
        let entry = self.stamps.entry(key).or_insert_with(|| (Stamp::new(w as u32, h as u32, rad), 0));
        entry.1 = self.clock;
        entry.0.as_ref()
    }
    /// The border of a box on whole pixels, whatever its place.
    fn ring(&mut self, r: RectF, rad: Radius, bw: super::Edges) -> Option<&Ring> {
        if [r.x, r.y, r.w, r.h].iter().any(|v| v.fract() != 0.0) || r.w < 1.0 || r.h < 1.0 {
            return None;
        }
        // (One that grows out of the box is not all in it.)
        if [bw.top, bw.right, bw.bottom, bw.left].iter().any(|v| *v < 0.0) {
            return None;
        }
        self.clock += 1;
        let (rad, bw) = ([rad.tl, rad.tr, rad.br, rad.bl], [bw.top, bw.right, bw.bottom, bw.left]);
        // Past its corners, a bigger box only has more of the same.
        let least = 2.0 * rad.into_iter().chain(bw).fold(0.0, f32::max).ceil() + 3.0;
        let (w, h) = (r.w.min(least), r.h.min(least));
        let key = [w, h, rad[0], rad[1], rad[2], rad[3], bw[0], bw[1], bw[2], bw[3]].map(f32::to_bits);
        let entry = self.rings.entry(key).or_insert_with(|| {
            let ([tl, tr, br, bl], [top, right, bottom, left]) = (rad, bw);
            (Ring::new(w as u32, h as u32, Radius { tl, tr, br, bl }, super::Edges { top, right, bottom, left }), 0)
        });
        entry.1 = self.clock;
        entry.0.as_ref()
    }
    pub fn trim(&mut self) {
        if self.rings.len() > 512 {
            let old = self.clock.saturating_sub(4096);
            self.rings.retain(|_, s| s.1 > old);
            if self.rings.len() > 512 {
                self.rings.clear();
            }
        }
        if self.stamps.len() > 512 {
            let old = self.clock.saturating_sub(4096);
            self.stamps.retain(|_, s| s.1 > old);
            if self.stamps.len() > 512 {
                self.stamps.clear();
            }
        }
        while self.paths.len() > 512 {
            let key = *self.paths.iter().min_by_key(|(_, e)| e.1).unwrap().0;
            self.paths.remove(&key);
        }
    }
}

/// What is left of `clip` around `core`, which is in it.
fn around(clip: Px, core: Px) -> impl IntoIterator<Item = Px> {
    let all = [
        Px { y1: core.y0, ..clip },
        Px { y0: core.y0, y1: core.y1, x1: core.x0, ..clip },
        Px { y0: core.y0, y1: core.y1, x0: core.x1, ..clip },
        Px { y0: core.y1, ..clip },
    ];
    all.into_iter().filter(|p| !p.is_empty())
}

/// The part of `clip` where a pane is nothing but the frosted picture behind it, well
/// within its rim, and that picture.
fn ground<'a>(d: &Drawn, on: &Under<'a>, clip: Px) -> Option<(Px, &'a super::glass::Behind)> {
    /// As far from the rim as the tiles it is painted by may go.
    const WELL: f32 = 24.0;
    let b = on.now.filter(|b| b.veil.is_none() && on.was.is_none() && on.rgba)?;
    if d.alpha < 1.0 || d.hole.is_some() || d.through.was.is_some() || d.look.rim <= 0.0 {
        return None;
    }
    let o = &d.outline;
    let hung = if o.joint > 0.0 { o.joint + o.shelf[0].max(o.shelf[1]) } else { 0.0 };
    let by = d.look.rim * (1.0 + d.through.swell.abs()) + WELL + o.r * 0.3 + hung;
    let core = Px { x0: (o.x0 + by).ceil() as i32, y0: (o.y0 + by).ceil() as i32, x1: (o.x1 - by).floor() as i32, y1: (o.y1 - by).floor() as i32 }.and(&clip);
    let there = [core.x0 + on.at.0, core.y0 + on.at.1, core.x1 + on.at.0, core.y1 + on.at.1];
    (!core.is_empty() && b.covers(there)).then_some((core, b))
}

/// The box of a style that hangs from an edge, or is of glass.
fn hanging(st: &Style, r: RectF) -> Option<Drawn> {
    let look = Look::of(st).filter(|l| st.joint > 0.0 || l.rim > 0.0)?;
    let rad = clamp_radius(st.radius, r.w, r.h);
    let outline = if st.joint > 0.0 { Outline::styled(r, rad, st.joint, st.hug).past(st.past) } else { Outline::of(r, rad.most(), 0.0, super::Side::Top) };
    Some(Drawn { outline, look, lift: 1.0, alpha: 1.0, hole: None, on_bar: false, through: Through::lit(st.lit) })
}
/// The panes of glass that hang in that tree: they are one body where they touch.
pub(super) fn panes<M>(el: &Element<M>, n: &LNode, out: &mut Vec<Outline>) {
    if !el.visible || !n.visible {
        return;
    }
    if el.style.made == Made::Glass && el.style.joint > 0.0 {
        out.extend(hanging(&el.style, n.rect).map(|d| d.outline));
    }
    for (i, c) in n.children.iter().enumerate() {
        if let Some(e) = child_at(el, i) {
            panes(e, c, out);
        }
    }
}
/// The box that hangs in that tree, of glass or of ink.
pub(super) fn hung<M>(el: &Element<M>, n: &LNode) -> Option<Outline> {
    if !el.visible || !n.visible {
        return None;
    }
    if el.style.joint > 0.0 {
        return hanging(&el.style, n.rect).map(|d| d.outline);
    }
    n.children.iter().enumerate().find_map(|(i, c)| hung(child_at(el, i)?, c))
}
/// The panes in that tree, hung, floating or that the window paints apart: what is in each is of
/// one ink.
fn regions<M>(el: &Element<M>, n: &LNode, path: &mut Vec<u32>, out: &mut Vec<super::glass::ground::Region>) {
    if !el.visible || !n.visible {
        return;
    }
    if el.style.made == Made::Glass {
        let r = n.rect;
        let rad = clamp_radius(el.style.radius, r.w, r.h);
        let mut past = [r.x, r.y, r.right(), r.bottom()];
        let hangs = (el.style.joint > 0.0).then(|| Outline::styled(r, rad, el.style.joint, el.style.hug).edge);
        if hangs.is_some() {
            // (One in a corner of the screen goes on past both of its sides.)
            const ON: f32 = 4096.0;
            for side in [hangs, el.style.hug].into_iter().flatten() {
                match side {
                    super::Side::Top => past[1] = r.y - ON,
                    super::Side::Bottom => past[3] = r.bottom() + ON,
                    super::Side::Left => past[0] = r.x - ON,
                    super::Side::Right => past[2] = r.right() + ON,
                }
            }
        }
        // (Its box was taken out of the tree: `wayland::panel::take`.)
        let apart = el.style.background.is_none();
        return out.push(super::glass::ground::Region { key: named(path), path: path.clone(), rect: r, r: rad.most(), out: past, apart, hangs });
    }
    for (i, c) in n.children.iter().enumerate() {
        if let Some(e) = child_at(el, i) {
            path.push(i as u32);
            regions(e, c, path, out);
            path.pop();
        }
    }
}
/// Something is written in it, no deeper than that.
fn says<M>(el: &Element<M>, deep: u8) -> bool {
    match &el.kind {
        Kind::Text { text, .. } => !text.is_empty(),
        Kind::Box { children, .. } | Kind::Overlay { children } if deep > 0 => children.iter().any(|c| says(c, deep - 1)),
        _ => false,
    }
}
/// The big lists in that tree, and what is seen of each.
fn lists<M>(el: &Element<M>, n: &LNode, path: &mut Vec<u32>, out: &mut Vec<(Vec<u32>, RectF)>) {
    if !el.visible || !n.visible {
        return;
    }
    if let Some(clip) = super::slide::is(el, n) {
        return out.push((path.clone(), clip));
    }
    for (i, c) in n.children.iter().enumerate() {
        if let Some(e) = child_at(el, i) {
            path.push(i as u32);
            lists(e, c, path, out);
            path.pop();
        }
    }
}
/// What is at that place of a tree (FNV: of some ten small numbers).
fn named(path: &[u32]) -> u64 {
    path.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, i| (h ^ u64::from(*i + 1)).wrapping_mul(0x0000_0100_0000_01b3))
}
/// Where there is glass in that tree, hung or floating, with its shadow.
pub(super) fn glass_area<M>(el: &Element<M>, n: &LNode) -> Option<Px> {
    if !el.visible || !n.visible {
        return None;
    }
    if el.style.made == Made::Glass {
        // What is in a pane is on it, and never another one.
        if let Some(d) = hanging(&el.style, n.rect) {
            return Some(d.bounds());
        }
    }
    let all = n.children.iter().enumerate().filter_map(|(i, c)| glass_area(child_at(el, i)?, c));
    all.reduce(|a, b| a.or(&b))
}
/// Some pane in it shows the page it is over.
fn has_page<M>(el: &Element<M>) -> bool {
    el.visible && (el.style.on_page && el.style.made == Made::Glass || (0..super::layout::child_count(el)).any(|i| child_at(el, i).is_some_and(has_page)))
}
/// Where a pane starts and ends along its edge, and where on the way out of it it hangs from:
/// a menu hangs from the bar, and is past it.
fn ends(o: &Outline) -> (f32, f32) {
    if super::shape::sideways(o.edge) { (o.y0, o.y1) } else { (o.x0, o.x1) }
}
fn root(o: &Outline) -> f32 {
    match o.edge {
        super::Side::Top => o.y0,
        super::Side::Bottom => o.y1,
        super::Side::Left => o.x0,
        super::Side::Right => o.x1,
    }
}
/// From where to where, along its edge, a pane paints the body it is a part of: up to half the
/// way to the one beside it. What is past that is the other's, with what it has on it.
fn share(o: &Outline, mates: &[Outline]) -> (Option<f32>, Option<f32>) {
    let (a, b) = ends(o);
    let beside = || mates.iter().filter(|m| m.edge == o.edge && m.joint > 0.0 && o.joint > 0.0 && root(m) == root(o)).map(ends);
    let from = beside().filter(|m| m.1 <= a).map(|m| (m.1 + a) / 2.0).max_by(f32::total_cmp);
    let to = beside().filter(|m| m.0 >= b).map(|m| (m.0 + b) / 2.0).min_by(f32::total_cmp);
    (from, to)
}
/// The same for an element that is nothing else: what changes of it is known to
/// the pixel (`Drawn::dirty`).
pub fn only_hangs<M>(el: &Element<M>, n: &LNode) -> Option<Drawn> {
    let empty = matches!(&el.kind, Kind::Box { children, .. } if children.is_empty());
    let plain = empty && el.visible && n.visible && el.style.opacity == 1.0 && el.hover.is_none() && el.pressed.is_none();
    hanging(&el.style, n.rect).filter(|_| plain)
}

/// Union of everything the tree may paint (element boxes plus their outer
/// shadows). Pixels outside stay transparent. It was worked out with the
/// layout: a frame asks for it at every element it goes through.
pub fn paint_bounds<M>(el: &Element<M>, n: &LNode) -> Option<RectF> {
    n.bounds.filter(|_| el.visible && n.visible)
}

/// The bounds of an element just laid out, whose children have theirs.
pub(super) fn bounds_of<M>(el: &Element<M>, n: &LNode) -> Option<RectF> {
    if !el.visible || !n.visible {
        return None;
    }
    // (And what hangs from a text, and its shadow.)
    // (A lens is bigger than what it is on.)
    let lens = if super::glass::lens::has(el, &[]).is_some() { n.rect.h * 0.62 } else { 0.0 };
    let e = reach(el).max(n.paint_outset).max(lens).ceil() + 8.0;
    let own = Some(n.rect.inset(-e, -e, -e, -e)).filter(|r| r.w > 0.0 && r.h > 0.0);
    let inner = n.children.iter().filter_map(|c| c.bounds.and_then(|r| n.clip.map_or(Some(r), |clip| r.intersect(&clip))));
    own.into_iter().chain(inner).reduce(|a, r| {
        let (x, y) = (a.x.min(r.x), a.y.min(r.y));
        RectF::new(x, y, a.right().max(r.right()) - x, a.bottom().max(r.bottom()) - y)
    })
}

/// How far out of its box it paints, under the pointer too.
pub(super) fn reach<M>(el: &Element<M>) -> f32 {
    [Some(&el.style), el.hover.as_deref(), el.pressed.as_deref()].into_iter().flatten().map(shadow_extent).fold(0.0, f32::max)
}

/// Conservative ink bounds, excluding transparent layout-only wrappers.
pub fn ink_bounds<M>(el: &Element<M>, n: &LNode) -> Option<RectF> {
    if !el.visible || !n.visible {
        return None;
    }
    let draws =
        |s: &Style| {
            s.background.is_some()
                || s.meter.is_some()
                || s.border_color.is_some()
                || !s.shadows.is_empty()
        };
    let container = matches!(
        el.kind,
        Kind::Box { .. }
            | Kind::CenterBox { .. }
            | Kind::Overlay { .. }
            | Kind::Scroll { bar: None, .. }
            | Kind::Spacer
    );
    let mut bounds = if !container
        || draws(&el.style)
        || el.hover.as_deref().is_some_and(draws)
        || el.pressed.as_deref().is_some_and(draws)
    {
        let e = shadow_extent(&el.style)
            .max(el.hover.as_deref().map_or(0.0, shadow_extent))
            .max(el.pressed.as_deref().map_or(0.0, shadow_extent))
            .max(n.paint_outset)
            .ceil()
            + 8.0;
        Some(n.rect.inset(-e, -e, -e, -e))
    } else {
        None
    };
    for (i, cn) in n.children.iter().enumerate() {
        if let Some(ce) = child_at(el, i) {
            if let Some(mut r) = ink_bounds(ce, cn) {
                if let Some(clip) = n.clip {
                    let Some(c) = r.intersect(&clip) else {
                        continue;
                    };
                    r = c;
                }
                bounds = Some(match bounds {
                    None => r,
                    Some(a) => {
                        let x = a.x.min(r.x);
                        let y = a.y.min(r.y);
                        RectF::new(
                            x,
                            y,
                            a.right().max(r.right()) - x,
                            a.bottom().max(r.bottom()) - y,
                        )
                    }
                });
            }
        }
    }
    bounds
}

fn shadow_extent(s: &Style) -> f32 {
    s.shadows
        .iter()
        .filter(|s| !s.inset)
        .map(|s| s.blur.max(0.0) + s.spread.max(0.0) + s.x.abs().max(s.y.abs()))
        .fold(if s.made == Made::Glass { super::glass::shadow_of(s.rim).1 } else { super::glass::piece::reach(s.made) }, f32::max)
        + s.joint
}

impl<'a> Painter<'a> {
    pub fn new(cx: &'a mut Ctx, vs: &'a ViewState) -> Self {
        let mut path = std::mem::take(&mut cx.paint_path);
        path.clear();
        Self {
            cx,
            vs,
            path,
            damage_clip: None,
            layer_depth: None,
            mates: Vec::new(),
            shaded: false,
            ink: Ink::Open,
            worst: None,
            seen: None,
            lined: None,
            nearer: Vec::new(),
            ground: None,
            grounded: false,
            still: false,
            way: false,
            level: None,
            below: Vec::new(),
        }
    }

    /// If the list of the window that moved (`ViewState::list`) is straight on the canvas:
    /// nothing around it cuts it or fades.
    fn way_to_list<M>(&mut self, el: &Element<M>, n: &LNode) {
        self.way = false;
        let Some(path) = self.vs.list.borrow().moved().map(<[u32]>::to_vec) else { return };
        let (mut el, mut n) = (el, n);
        for d in 0..=path.len() {
            let there = el.visible && n.visible && el.shows != Shows::Moving && (d == path.len() || n.clip.is_none());
            if !there || seen(el, self.vs, &path[..d]).opacity < 1.0 {
                return;
            }
            let Some(at) = path.get(d) else { break };
            let (Some(ce), Some(cn)) = (child_at(el, *at as usize), n.children.get(*at as usize)) else { return };
            (el, n) = (ce, cn);
        }
        self.way = true;
    }

    /// The list at the end of `rest`, over what is known to be behind it, and all that is
    /// painted after it.
    fn paint_from<M>(&mut self, el: &Element<M>, n: &LNode, inh: &Inherit, t: &mut Target, rest: &[u32]) {
        let st = seen(el, self.vs, &self.path);
        let inh = inh.child(&st);
        // The ink of what is on the way to it, as in `paint_self`. Its ground is there already.
        let (ink, ground, grounded, level, worst, light) = (self.ink, self.ground.clone(), self.grounded, self.level, self.worst, self.seen);
        let pane = (st.made == Made::Glass && self.ink == Ink::Open && self.on_glass()).then(|| {
            let key = self.name();
            self.vs.inks.borrow().panes.iter().find(|p| p.key == key).cloned()
        });
        if let Some(pane) = pane.flatten() {
            ((self.ink, self.ground), self.grounded) = (self.ink_of_pane(&pane), true);
        } else {
            self.ink = self.ink_of(el, &st, n);
        }
        if let Some((&at, rest)) = rest.split_first() {
            let shades = self.on_glass();
            let over = matches!(el.kind, Kind::Overlay { .. });
            for (i, cn) in n.children.iter().enumerate().skip(at as usize) {
                let Some(ce) = child_at(el, i) else { continue };
                self.path.push(i as u32);
                if i == at as usize {
                    self.paint_from(ce, cn, &inh, t, rest);
                } else {
                    // (Side by side, their shades are all under the first of them.)
                    if shades && over {
                        self.shades(ce, cn, &inh, t);
                    }
                    let was = std::mem::replace(&mut self.shaded, shades);
                    self.paint(ce, cn, &inh, t);
                    self.shaded = was;
                }
                self.path.pop();
            }
        } else if let Some(clip) = n.clip {
            self.level = self.level_of(clip);
            if !self.lay_list(el, n, &inh, clip, t, true) {
                self.vs.list.borrow().lay_behind(t.pm, (t.ox, t.oy));
                self.paint_clipped(el, n, &inh, clip, t);
            }
        }
        (self.ink, self.ground, self.grounded, self.level, self.worst, self.seen) = (ink, ground, grounded, level, worst, light);
    }

    /// What is in a list that moved (or moved a moment ago): its rows as they were painted,
    /// where they are now, and only what is new of them painted. False: it is any other, or its
    /// rows are of the light of their place.
    fn lay_list<M>(&mut self, el: &Element<M>, n: &LNode, inh: &Inherit, clip: RectF, t: &mut Target, over: bool) -> bool {
        if self.layer_depth.is_some() || !self.vs.list.borrow().is(&self.path, clip) || !self.vs.list.borrow_mut().wears(self.list_look()) {
            return false;
        }
        let bounds = RectF::new(t.ox, t.oy, t.pm.width() as f32, t.pm.height() as f32);
        let area = clip.intersect(&bounds).and_then(|a| self.damage_clip.map_or(Some(a), |d| a.intersect(&d)));
        let Some(area) = area else { return true };
        // (Damage is on whole pixels, and so is it.)
        let vs = self.vs;
        let missing = vs.list.borrow_mut().missing(area);
        let within = self.damage_clip.take();
        for part in missing {
            // With some around it: where a curve is cut its soft edge is another one.
            const M: f32 = super::slide::SPARE as f32;
            let Some(mut px) = Pixmap::new((part.w + 2.0 * M) as u32, (part.h + 2.0 * M) as u32) else { continue };
            let grounded = std::mem::replace(&mut self.grounded, false);
            self.paint_children(el, n, inh, &mut Target { pm: &mut px, ox: part.x - M, oy: part.y - M, mask: None, clip: None });
            self.grounded = grounded;
            vs.list.borrow_mut().put(part, &px);
        }
        self.damage_clip = within;
        if self.way && !over && area == clip {
            vs.list.borrow_mut().behind(t.pm, (t.ox, t.oy));
        }
        let stride = t.pm.width() as usize * 4;
        let (x, y) = ((area.x - t.ox) as usize * 4, (area.y - t.oy) as usize);
        let (kept, tall) = (vs.list.borrow(), area.h as usize);
        let kept = &*kept;
        let to = &mut t.pm.data_mut()[y * stride..(y + tall) * stride];
        super::crew::each(super::crew::bands(to, stride, area.w as usize * tall), |(from, rows)| {
            for (i, to) in rows.chunks_exact_mut(stride).enumerate() {
                let Some((row, under)) = kept.row(area, from + i) else { continue };
                let to = &mut to[x..x + row.len()];
                if let Some(under) = under.filter(|_| over) {
                    to.copy_from_slice(under);
                }
                over_row(to, row, 255);
            }
        });
        true
    }

    /// Of `t`, over what is under its layer, that much of it. None: nothing of it is there.
    fn page(&self, r: RectF, t: &Target) -> Option<Page> {
        let (ox, oy) = (t.ox as i32, t.oy as i32);
        let (x0, y0) = ((r.x.floor() as i32).max(ox), (r.y.floor() as i32).max(oy));
        let (x1, y1) = ((r.right().ceil() as i32).min(ox + t.pm.width() as i32), (r.bottom().ceil() as i32).min(oy + t.pm.height() as i32));
        let (w, h) = (x1 - x0, y1 - y0);
        if w < 4 || h < 4 {
            return None;
        }
        let (stride, from) = (t.pm.width() as usize, t.pm.data().as_chunks::<4>().0);
        let mut px = Vec::with_capacity((w * h) as usize);
        for y in y0..y1 {
            let row = &from[(y - oy) as usize * stride + (x0 - ox) as usize..][..w as usize];
            match self.below.last() {
                None => px.extend(row.iter().map(|p| u32::from_le_bytes(*p) | 0xff00_0000)),
                Some(b) => px.extend(row.iter().zip(x0..).map(|(p, x)| {
                    let (bx, by) = ((x - b.at.0).clamp(0, b.size.0 - 1), (y - b.at.1).clamp(0, b.size.1 - 1));
                    super::glass::over(b.px[(by * b.size.0 + bx) as usize], u32::from_le_bytes(*p)) | 0xff00_0000
                })),
            }
        }
        Some(Page { at: (x0, y0), size: (w, h), px })
    }

    /// What is behind a pane that floats over the page of its window.
    fn over_page(&mut self, r: RectF, t: &Target) -> Option<super::glass::On> {
        use std::hash::Hasher;
        const KEPT: usize = 8;
        let on = self.cx.on.clone()?;
        let recipe = super::glass::Recipe::now()?;
        let page = self.page(r, t)?;
        let mut h = super::hash::FrameHasher::default();
        page.px.iter().for_each(|p| h.write_u32(*p));
        for v in [page.at.0, page.at.1, page.size.0, page.size.1] {
            h.write_i32(v);
        }
        h.write(format!("{recipe:?}").as_bytes());
        let key = h.finish();
        let had = self.cx.pages.iter().position(|(k, _)| *k == key);
        let behind = match had {
            Some(i) => {
                let one = self.cx.pages.remove(i);
                self.cx.pages.push(one.clone());
                one.1
            }
            None => {
                let recipe = super::glass::Recipe { frost: (recipe.frost * PAGE_FROST).min(40.0), depth: (recipe.depth - PAGE_BODY).max(0.2), ..recipe };
                let (w, h) = (page.size.0 as usize, page.size.1 as usize);
                let b = std::sync::Arc::new(super::glass::Behind::of(&page.px, (w, h), page.at, on.scale, &recipe, None));
                if self.cx.pages.len() >= KEPT {
                    self.cx.pages.remove(0);
                }
                self.cx.pages.push((key, b.clone()));
                b
            }
        };
        // Its places are the ones of the page: it is as it was when the window moves.
        Some(super::glass::On { behind, at: (0, 0), clear: false, ground: None, ..on })
    }

    fn look_for_mates<M>(&mut self, el: &Element<M>, n: &LNode) {
        if self.cx.on.is_some() {
            self.mates.clone_from(&self.vs.mates);
            #[cfg(test)]
            super::BESIDE.with_borrow(|m| self.mates.extend(m));
            panes(el, n, &mut self.mates);
            if self.path.is_empty() && self.on_glass() {
                let mut inks = self.vs.inks.borrow_mut();
                inks.panes.clear();
                regions(el, n, &mut Vec::new(), &mut inks.panes);
                inks.lists.clear();
                if !inks.panes.is_empty() {
                    lists(el, n, &mut Vec::new(), &mut inks.lists);
                }
            }
        }
        self.enter();
    }
    /// What is painted now is in a pane, and that one is not: it has its ink.
    fn enter(&mut self) {
        self.level = None;
        if !self.on_glass() {
            return;
        }
        let pane = self.vs.inks.borrow().panes.iter().find(|p| p.path.len() < self.path.len() && self.path.starts_with(&p.path)).cloned();
        if let Some(pane) = pane {
            // (Something between the two hides the pane: `within` says so, and that is its ink.)
            let on_it = self.ink;
            (self.ink, self.ground) = self.ink_of_pane(&pane);
            if matches!(on_it, Ink::Solid(_)) {
                self.ink = on_it;
            }
        }
        let list = self.vs.inks.borrow().lists.iter().find(|l| l.0.len() < self.path.len() && self.path.starts_with(&l.0)).map(|l| l.1);
        self.level = list.and_then(|clip| self.level_of(clip));
    }
    /// The light of all that is written in a big list: only where its pane has one ink.
    fn level_of(&self, clip: RectF) -> Option<(u8, [u8; 2])> {
        let (Some(on), Ink::Turned(k)) = (self.cx.on.as_ref().filter(|on| on.behind.veil.is_none() && self.on_glass()), self.ink) else { return None };
        let dark = (k > 0.5) == crate::theme::is_light();
        let span = self.vs.inks.borrow_mut().span(clip, on, self.ground.as_ref(), dark);
        Some((span[usize::from(dark)], span))
    }
    /// How light the pane is in the place of `r` (`Piece::on`): in a list, in all of it.
    fn place(&self, r: RectF) -> Option<[u8; 2]> {
        if let Some((_, span)) = self.level {
            return Some(span);
        }
        let on = self.cx.on.as_ref().filter(|on| on.behind.veil.is_none() && self.seen.is_some())?;
        Some(super::glass::ink::lights_of(r, on, self.ground.as_ref()))
    }
    /// What the rows of a list look like for, but for what they say. None: for where they are.
    fn list_look(&self) -> Option<u64> {
        if !self.on_glass() {
            return Some(0);
        }
        let Ink::Turned(k) = self.ink else { return None };
        let veil = self.cx.on.as_ref().is_some_and(|on| on.behind.veil.is_some());
        let most = self.ground.as_ref().map_or(0.0, |g| g.most());
        let level = self.level.map(|l| u64::from(l.0)).or(veil.then_some(256))?;
        let place = self.level.map_or(0, |l| super::glass::piece::Place::of(l.1) as u64);
        let seen = || self.seen.map(|v| super::glass::piece::step(v, (k > 0.5) != crate::theme::is_light()));
        let worst = self.worst.or_else(seen).map_or(0, |v| u64::from(v) + 1);
        Some(1 | level << 1 | u64::from(k.to_bits()) << 10 ^ u64::from(most.to_bits()).rotate_left(32) ^ worst.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ place << 60)
    }
    /// How light the pane is there, of 255, if what is written on it is light.
    fn seen_light(&self, r: RectF) -> Option<f32> {
        let on = self.cx.on.as_ref().filter(|on| !on.clear && on.behind.veil.is_none())?;
        let Ink::Turned(k) = self.ink else { return None };
        if (k > 0.5) != crate::theme::is_light() {
            return None;
        }
        // (In a list all the rows have the same.)
        let seen = self.level.map_or_else(|| on.behind.light_at(on.there(r)), |l| f32::from(l.0));
        Some(if self.ground.is_some() { seen.min(super::glass::ground::ENDS.0) } else { seen })
    }
    /// The ink of a pane, and what it goes for it. What is on it is on that one from now on.
    fn ink_of_pane(&mut self, pane: &super::glass::ground::Region) -> (Ink, Option<super::glass::ground::Under>) {
        (self.worst, self.seen) = (None, None);
        let Some(on) = self.cx.on.as_ref().filter(|_| pane.rect.w > 0.0 && pane.rect.h > 0.0) else { return (Ink::Open, None) };
        let mut inks = self.vs.inks.borrow_mut();
        let light = crate::theme::is_light();
        let (k, ground) = inks.pane(pane, on, light, self.still, super::glass::ink::moment());
        if on.behind.veil.is_none() {
            self.seen = Some(inks.level(pane.rect, on, ground.as_ref(), (k > 0.5) == light));
            self.worst = self.seen.filter(|_| crate::theme::clearer() > 0.0);
        }
        (Ink::Turned(k), ground)
    }
    /// What is behind what is painted.
    fn on(&self) -> Option<super::glass::On> {
        self.cx.on.clone().map(|on| super::glass::On { ground: self.ground.clone().filter(|_| !self.grounded), ..on })
    }

    /// Transition layer: `el` (at `path`, inheriting `inh`) and its subtree
    /// without the named elements inside it, into `pm` whose (0,0) is at
    /// layout (ox, oy).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_layer<M>(
        &mut self,
        el: &Element<M>,
        node: &LNode,
        inh: &Inherit,
        path: &[u32],
        pm: &mut Pixmap,
        ox: f32,
        oy: f32,
    ) {
        self.path.clear();
        self.path.extend_from_slice(path);
        self.layer_depth = Some(path.len());
        self.still = true;
        self.look_for_mates(el, node);
        let mut t = Target {
            pm,
            ox,
            oy,
            mask: None,
            clip: None,
        };
        self.paint(el, node, inh, &mut t);
        self.layer_depth = None;
    }

    pub fn paint_root<M>(&mut self, el: &Element<M>, node: &LNode, pm: &mut Pixmap) {
        self.paint_region(el, node, pm, 0.0, 0.0);
    }

    /// Integer device-coordinate origin: rasterization stays on the same pixel grid.
    pub fn paint_region<M>(
        &mut self,
        el: &Element<M>,
        node: &LNode,
        pm: &mut Pixmap,
        ox: f32,
        oy: f32,
    ) {
        self.path.clear();
        self.look_for_mates(el, node);
        self.way_to_list(el, node);
        let mut t = Target {
            pm,
            ox,
            oy,
            mask: None,
            clip: None,
        };
        self.paint(el, node, &self.cx.inherit(), &mut t);
    }

    /// Clip writes without clipping/rebasing vector geometry at damage edges.
    /// Keeping the same raster target preserves tiny-skia's edge coverage.
    pub fn paint_damage<M>(
        &mut self,
        el: &Element<M>,
        node: &LNode,
        pm: &mut Pixmap,
        origin: (f32, f32),
        mask: &Mask,
        region: RectF,
    ) {
        self.path.clear();
        self.look_for_mates(el, node);
        self.damage_clip = Some(region);
        let clip = RectF::new(region.x - origin.0, region.y - origin.1, region.w, region.h);
        let complete = clip.x == 0.0
            && clip.y == 0.0
            && clip.w == pm.width() as f32
            && clip.h == pm.height() as f32;
        let mut t = Target {
            pm,
            ox: origin.0,
            oy: origin.1,
            mask: if complete { None } else { Some(mask) },
            clip: if complete { None } else { Some(clip) },
        };
        self.way_to_list(el, node);
        let list = self.vs.list.borrow().over(region);
        if let Some(path) = list {
            if self.way {
                return self.paint_from(el, node, &self.cx.inherit(), &mut t, &path);
            }
            // (Nobody cleared it for this.)
            let whole = Pixmap::new(clip.w as u32, clip.h as u32);
            for (y, row) in whole.iter().flat_map(|p| p.data().chunks_exact(clip.w as usize * 4)).enumerate() {
                let at = ((clip.y as usize + y) * t.pm.width() as usize + clip.x as usize) * 4;
                t.pm.data_mut()[at..at + row.len()].copy_from_slice(row);
            }
        }
        self.paint(el, node, &self.cx.inherit(), &mut t);
    }

    fn paint<M>(&mut self, el: &Element<M>, n: &LNode, inh: &Inherit, t: &mut Target) {
        if !el.visible || !n.visible {
            return;
        }
        if self.layer_depth.is_some_and(|d| self.path.len() > d) && el.transition.is_some() {
            return;
        }
        let moving = self.layer_depth.is_some();
        if el.shows == if moving { Shows::AtRest } else { Shows::Moving } {
            return;
        }
        let bounds = RectF::new(t.ox, t.oy, t.pm.width() as f32, t.pm.height() as f32);
        let cull = match self.damage_clip {
            Some(r) => match r.intersect(&bounds) {
                Some(r) => r,
                None => return,
            },
            None => bounds,
        };
        if paint_bounds(el, n).is_none_or(|r| r.intersect(&cull).is_none()) {
            return;
        }
        let st = seen(el, self.vs, &self.path);
        if st.opacity <= 0.0 {
            return;
        }
        if st.opacity < 1.0 {
            // Offscreen layer covering the element and its shadows.
            let Some(want) = paint_bounds(el, n) else {
                return;
            };
            let bounds = RectF::new(t.ox, t.oy, t.pm.width() as f32, t.pm.height() as f32);
            let Some(area) = want.intersect(&bounds) else {
                return;
            };
            let (lx, ly) = (area.x.floor(), area.y.floor());
            let (w, h) = (area.w.ceil() as u32 + 1, area.h.ceil() as u32 + 1);
            let cached = self
                .cx
                .layers
                .iter()
                .position(|p| p.width() == w && p.height() == h)
                .map(|i| self.cx.layers.swap_remove(i));
            let Some(mut layer) = cached.or_else(|| Pixmap::new(w, h)) else {
                return;
            };
            layer.data_mut().fill(0);
            // (What floats over the page is a pane of what is under this layer.)
            let below = if self.on_glass() && has_page(el) { self.page(area, t) } else { None };
            let under = below.map(|b| self.below.push(b)).is_some();
            {
                let mut lt = Target {
                    pm: &mut layer,
                    ox: lx,
                    oy: ly,
                    mask: None,
                    clip: None,
                };
                let grounded = std::mem::replace(&mut self.grounded, false);
                self.paint_self(el, &st, n, inh, &mut lt);
                self.grounded = grounded;
            }
            if under {
                self.below.pop();
            }
            t.draw(&layer, lx, ly, st.opacity);
            self.cx.recycle_layer(layer);
            return;
        }
        self.paint_self(el, &st, n, inh, t);
    }

    fn paint_self<M>(&mut self, el: &Element<M>, st: &Style, n: &LNode, inh: &Inherit, t: &mut Target) {
        if let Some(on) = if st.on_page && st.made == Made::Glass { self.over_page(n.rect, t) } else { None } {
            let r = n.rect;
            let pane = super::glass::ground::Region {
                key: self.name() ^ 0x7061_6765,
                path: self.path.to_vec(),
                rect: r,
                r: clamp_radius(st.radius, r.w, r.h).most(),
                out: [r.x, r.y, r.right(), r.bottom()],
                apart: false,
                hangs: None,
            };
            // It is a window over the one it is on: nothing of what is under it is of it.
            let (on, worst, light) = (self.cx.on.replace(on), self.worst, self.seen);
            let (ink, ground) = self.ink_of_pane(&pane);
            let around = (std::mem::replace(&mut self.ink, ink), std::mem::replace(&mut self.ground, ground), self.level.take());
            let (mates, shaded, grounded) = (std::mem::take(&mut self.mates), std::mem::replace(&mut self.shaded, false), std::mem::replace(&mut self.grounded, false));
            self.paint_whole(el, st, n, inh, t);
            (self.cx.on, self.mates, self.shaded, self.grounded) = (on, mates, shaded, grounded);
            (self.ink, self.ground, self.level) = around;
            (self.worst, self.seen) = (worst, light);
            return;
        }
        let pane = (st.made == Made::Glass && self.ink == Ink::Open && self.on_glass()).then(|| {
            let key = self.name();
            self.vs.inks.borrow().panes.iter().find(|p| p.key == key).cloned()
        });
        if let Some(pane) = pane.flatten() {
            (self.ink, self.ground) = self.ink_of_pane(&pane);
            self.paint_whole(el, st, n, inh, t);
            (self.ink, self.ground, self.grounded, self.worst, self.seen) = (Ink::Open, None, false, None, None);
            return;
        }
        let ink = self.ink_of(el, st, n);
        let around = std::mem::replace(&mut self.ink, ink);
        self.paint_whole(el, st, n, inh, t);
        self.ink = around;
    }
    fn paint_whole<M>(
        &mut self,
        el: &Element<M>,
        st: &Style,
        n: &LNode,
        inh: &Inherit,
        t: &mut Target,
    ) {
        let inh2 = inh.child(st);
        let r = n.rect;
        let rad = clamp_radius(st.radius, r.w, r.h);
        let on = if st.made == Made::Glass { self.cx.on.clone() } else { None };
        // One that floats is a box like any other until there is glass for it.
        let hangs = st.joint > 0.0 || on.is_some();
        if let Some(d) = hanging(st, r).filter(|_| hangs) {
            let own = on.as_ref().zip(self.ground.as_ref().filter(|g| g.0.apart)).and_then(|(on, g)| {
                let key = self.name();
                let mut inks = self.vs.inks.borrow_mut();
                let pane = inks.panes.iter().find(|p| p.key == key).cloned()?;
                inks.hung(&pane, on, g)
            });
            let under = on.as_ref().map_or_else(Under::default, |on| Under { now: Some(own.as_deref().unwrap_or(&on.behind)), at: on.at, scale: on.scale, mates: &self.mates, ..Under::default() });
            let mut panes = std::mem::take(&mut self.cx.panes);
            t.panel(&Drawn { look: d.look.swapped(), ..d }, &Under { rgba: true, ..under }, share(&d.outline, &self.mates), &mut panes);
            self.cx.panes = panes;
        }
        if let Some(g) = self.ground.as_ref().filter(|_| !self.grounded && st.made == Made::Glass) {
            if let Some(on) = self.cx.on.as_ref().filter(|_| !g.0.apart) {
                let at = (t.ox as i32 + on.at.0, t.oy as i32 + on.at.1);
                let s = t.sheet(Some(on));
                g.lay(&on.behind, s.px, s.stride, s.clip, at);
            }
            // (One that hangs in a bar showed it already, and one that its window paints apart has
            // nothing painted here.)
            self.grounded = !g.0.apart || st.joint > 0.0;
        }
        // It is of the light of its place, as its ink is.
        // (What marks where one is goes under the words of its row, and has none itself.)
        let piece = if hangs { None } else { self.piece(el, st, r, rad) }.map(|p| match self.seen_light(r).filter(|_| p.look.what == super::glass::piece::What::Chosen || says(el, 4)) {
            Some(seen) => Piece { look: p.look.under_words(seen), ..p },
            None => p,
        });
        let piece = piece.map(|p| Piece { turn: self.side(r, p.look.cast == super::glass::piece::Cast::Thin), seen: self.seen, on: if p.look.what == super::glass::piece::What::Chosen { self.place(r) } else { None }, ..p });
        // What goes around it goes as it does.
        let rad = piece.map_or(rad, |p| {
            let [tl, tr, br, bl] = p.block.r;
            Radius { tl, tr, br, bl }
        });
        let inside = if hangs { None } else { t.inside(r, rad, st.borders()) };
        // outer shadows (CSS: first shadow on top)
        for s in st
            .shadows
            .iter()
            .rev()
            .filter(|s| !hangs && !s.inset && s.color.a > 0 && inside.is_none())
        {
            self.outer_shadow(t, r, rad, s);
        }
        if let Some(p) = &piece {
            super::glass::ink::on_pane(self.worst, || t.piece(p));
        } else if let Some(bg) = st.background.filter(|_| !hangs).map(|c| self.full(c)) {
            if let Some(c) = inside.filter(|_| bg.a == 255) {
                t.pm.fill_rect(c, &solid(bg), Transform::identity(), None);
            } else if let Some(s) = self.cx.paths.stamp(r, rad) {
                t.stamp(s, r, bg);
            } else if let Some(p) = self.cx.paths.get(r, rad, None) {
                t.fill(p, bg, FillRule::Winding);
            }
        }
        if let Some(paint) = st.meter.and_then(|(v, c)| meter_paint(r, v, c)) {
            if let Some(p) = self.cx.paths.get(r, rad, None) {
                t.fill_with(p, &paint, FillRule::Winding);
            }
        }
        for s in st.shadows.iter().rev().filter(|s| s.inset && s.color.a > 0) {
            inset_shadow(self.cx, t, r, rad, s);
        }
        let bw = st.borders();
        if inside.is_none()
            && [bw.top, bw.right, bw.bottom, bw.left]
                .iter()
                .any(|w| *w > 0.0)
        {
            if let Some(bc) = st.border_color.filter(|_| !hangs) {
                border(self.cx, t, r, rad, bw, bc);
            }
        }
        // What it has under it is not what is under the one around it.
        let shaded = self.shaded && !self.is_ground(el, st, n);
        let around = std::mem::replace(&mut self.shaded, shaded);
        let lined = self.lined;
        if piece.is_some_and(|p| p.look.what == super::glass::piece::What::Chosen) {
            let by = self.cx.scale.px(2.0);
            self.lined = Some(RectF::new(r.x + by, r.y + by, (r.w - 2.0 * by).max(0.0), (r.h - 2.0 * by).max(0.0)));
        }
        self.paint_kind(el, st, n, &self.inked(inh2), t);
        // In the padding, beside the clipped children.
        if let Kind::Scroll { bar: Some([track, thumb]), .. } | Kind::TextArea { colors: AreaColors { bar: [track, thumb], .. }, .. } =
            el.kind
        {
            self.scroll_bar(n, track, thumb, t);
        }
        // children
        match n.clip {
            Some(clip) => {
                let level = super::slide::is(el, n).and_then(|c| self.level_of(c)).or(self.level);
                let level = std::mem::replace(&mut self.level, level);
                if !self.lay_list(el, n, &inh2, clip, t, false) {
                    self.paint_clipped(el, n, &inh2, clip, t);
                }
                self.level = level;
            }
            None => self.paint_children(el, n, &inh2, t),
        }
        (self.shaded, self.lined) = (around, lined);
    }

    /// What is in something that cuts it, by a layer.
    fn paint_clipped<M>(&mut self, el: &Element<M>, n: &LNode, inh: &Inherit, clip: RectF, t: &mut Target) {
        let bounds = RectF::new(t.ox, t.oy, t.pm.width() as f32, t.pm.height() as f32);
        // Only what is painted again of it: a small change in a big
        // one is a small layer.
        let area = clip.intersect(&bounds).and_then(|a| self.damage_clip.map_or(Some(a), |d| a.intersect(&d)));
        let Some(area) = area else { return };
        let (lx, ly) = (area.x.floor(), area.y.floor());
        let (w, h) = ((area.right().ceil() - lx) as u32, (area.bottom().ceil() - ly) as u32);
        let cached = self
            .cx
            .layers
            .iter()
            .position(|p| p.width() == w && p.height() == h)
            .map(|i| self.cx.layers.swap_remove(i));
        let Some(mut layer) = cached.or_else(|| Pixmap::new(w, h)) else { return };
        layer.data_mut().fill(0);
        let grounded = std::mem::replace(&mut self.grounded, false);
        self.paint_children(el, n, inh, &mut Target { pm: &mut layer, ox: lx, oy: ly, mask: None, clip: None });
        self.grounded = grounded;
        t.draw(&layer, lx, ly, 1.0);
        self.cx.recycle_layer(layer);
    }

    /// The piece of glass a box is (`glass::piece`). One that is only there under the pointer
    /// comes with it, and goes after it.
    fn piece<M>(&self, el: &Element<M>, st: &Style, r: RectF, rad: Radius) -> Option<Piece> {
        let of = super::glass::piece::is;
        if st.made == Made::Ink && st.background.is_some() && crate::theme::is_glass() {
            let touch = self.vs.icons.drops.at(&self.path);
            if let Some(p) = super::glass::piece::flat(el, st, r, rad, self.cx.scale.factor(), touch) {
                return Some(p);
            }
        }
        if !of(st.made) && !el.hover.as_ref().is_some_and(|h| h.made == Made::Film) {
            return None;
        }
        let touch = self.vs.icons.drops.at(&self.path);
        let scale = self.cx.scale.factor();
        let hover = el.hover.as_deref().filter(|h| h.made == Made::Film).zip(touch);
        if let Some((h, t)) = hover.filter(|_| el.style.made == Made::Film || !of(el.style.made)) {
            let rest = if el.style.made == Made::Film { el.style.rim } else { 0.0 };
            let look = if st.made == Made::Film { st } else { h };
            let there = rest + (h.rim - rest) * t.near;
            return super::glass::piece::of(look, r, rad, scale, Some(t)).map(|p| Piece { there, ..p });
        }
        super::glass::piece::of(st, r, rad, scale, touch)
    }

    /// The indicator of a scroll with more than fits: 3 px (or the right
    /// padding, if narrower) at the right edge, over the viewport's height.
    fn scroll_bar(&mut self, n: &LNode, track: Color, thumb: Color, t: &mut Target) {
        let view = n.content;
        let w = n.rect.right() - view.right();
        if n.scroll_max <= 0.0 || w <= 0.0 || view.h <= 0.0 {
            return;
        }
        let w = w.min(self.cx.scale.px(3.0));
        let x = n.rect.right() - w;
        let len = (view.h * view.h / (view.h + n.scroll_max)).max(2.0 * w).min(view.h);
        let y = view.y + (view.h - len) * (n.scroll_off / n.scroll_max).clamp(0.0, 1.0);
        let round = Radius::all(w / 2.0);
        for (r, c) in [(RectF::new(x, view.y, w, view.h), track), (RectF::new(x, y.round(), w, len.round()), thumb)] {
            if let Some(p) = self.cx.paths.get(r, round, None) {
                t.fill(p, c, FillRule::Winding);
            }
        }
    }

    /// Some of the children of `el`, one over another, in what `t` is.
    fn paint_some<M>(&mut self, el: &Element<M>, n: &LNode, inh: &Inherit, t: &mut Target, which: std::ops::Range<usize>) {
        let shades = !self.shaded && self.on_glass();
        for i in which {
            let (Some(cn), Some(ce)) = (n.children.get(i), child_at(el, i)) else { continue };
            self.path.push(i as u32);
            if shades {
                self.shades(ce, cn, inh, t);
            }
            let was = self.shaded;
            self.shaded |= shades;
            self.paint(ce, cn, inh, t);
            self.shaded = was;
            self.path.pop();
        }
    }

    /// The same by themselves, in a picture of what is in `area`. To be given back
    /// (`Ctx::recycle_layer`).
    fn some_apart<M>(&mut self, el: &Element<M>, n: &LNode, inh: &Inherit, area: RectF, which: std::ops::Range<usize>) -> Option<Pixmap> {
        let (w, h) = (area.w as u32, area.h as u32);
        let kept = self.cx.layers.iter().position(|p| p.width() == w && p.height() == h).map(|i| self.cx.layers.swap_remove(i));
        let mut layer = kept.or_else(|| Pixmap::new(w, h))?;
        layer.data_mut().fill(0);
        let mut lt = Target { pm: &mut layer, ox: area.x, oy: area.y, mask: None, clip: None };
        let grounded = std::mem::replace(&mut self.grounded, false);
        self.paint_some(el, n, inh, &mut lt, which);
        self.grounded = grounded;
        Some(layer)
    }

    /// An overlay with a lens (`Element::lens`).
    fn paint_lens<M>(&mut self, el: &Element<M>, has: &super::glass::lens::Has, n: &LNode, inh: &Inherit, t: &mut Target) {
        use super::glass::lens::{beside, lay, Pic, Shape, Way};
        // The face of a knob goes over it: in the ink it has at rest, and in the one of the lens.
        let faces = if let Way::Line { .. } = has.way { 2 } else { 0 };
        let last = n.children.len().saturating_sub(faces);
        if last < 2 {
            return;
        }
        // The whole row is of one ink, and so is what marks the chosen one.
        let around = self.ink;
        self.ink = self.ink_of_row(has, n);
        self.paint_some(el, n, inh, t, 0..last - 2);
        let whole = |r: RectF| {
            let (x, y) = (r.x.floor(), r.y.floor());
            RectF::new(x, y, r.right().ceil() - x, r.bottom().ceil() - y)
        };
        let bounds = RectF::new(t.ox, t.oy, t.pm.width() as f32, t.pm.height() as f32);
        let Some(cull) = self.damage_clip.map_or(Some(bounds), |d| d.intersect(&bounds)) else {
            self.ink = around;
            return;
        };
        let shape = Shape::of(has, n.content, self.cx.scale.factor()).map(|s| s.turned(self.ink.turn()).told(self.seen));
        let cells = child_at(el, last - 2).and_then(|c| paint_bounds(c, &n.children[last - 2]));
        if let Some(area) = cells.and_then(|c| c.intersect(&cull)).map(whole) {
            if let Some(pm) = self.some_apart(el, n, inh, area, last - 2..last - 1) {
                if let Some(pic) = Pic::of(&pm, (area.x as i32, area.y as i32)) {
                    t.glass_px(|s| beside(s, &pic, shape.as_ref()));
                }
                self.cx.recycle_layer(pm);
            }
        }
        let Some(shape) = shape.filter(|s| s.band().intersect(&cull).is_some()) else {
            self.ink = around;
            return;
        };
        let had = self.lens_on_ground(&shape);
        // All of it, for its edge shows what is further in than what is painted now.
        let (area, clip) = (shape.over(), self.damage_clip.take());
        let lit = self.seen_in(has, &shape, |p| p.some_apart(el, n, inh, area, last - 1..last));
        self.damage_clip = clip;
        if let Some(pm) = lit {
            if let Some(pic) = Pic::of(&pm, (area.x as i32, area.y as i32)) {
                let on = self.cx.on.clone();
                t.glass_px(|s| lay(s, &pic, on.as_ref().map(|on| (&*on.behind, on.at)), &shape, crate::theme::is_light()));
            }
            self.cx.recycle_layer(pm);
        }
        // One takes the place of the other in a moment, where both read: half of each is none.
        let turned = ((shape.clear() - 0.55) / 0.12).clamp(0.0, 1.0);
        for i in 0..faces {
            let much = if i == 0 { 1.0 - turned } else { turned };
            if much > 0.0 {
                let face = |p: &mut Self| p.some_apart(el, n, inh, area, last + i..last + i + 1);
                if let Some(pm) = if i == 0 { face(self) } else { self.seen_in(has, &shape, face) } {
                    t.draw(&pm, area.x, area.y, much);
                    self.cx.recycle_layer(pm);
                }
            }
        }
        if had.is_some() {
            self.cx.on = had;
        }
        self.ink = around;
    }
    /// The ink of an overlay with a lens, all of it.
    fn ink_of_row(&self, has: &super::glass::lens::Has, n: &LNode) -> Ink {
        let Some(on) = self.cx.on.as_ref().filter(|_| self.ink == Ink::Open && self.on_glass()) else { return self.ink };
        // (Half over a white window and half over a dark one, no ink reads in all of it.)
        if super::glass::ink::Inks::parts(&on.behind, on.there(n.content), crate::theme::is_light()) {
            return Ink::Open;
        }
        Ink::Turned(self.vs.inks.borrow_mut().of(has.key, n.rect, on.light(n.content), crate::theme::is_light(), super::glass::ink::moment()))
    }

    /// The parts of an overlay with a lens, for who paints them on its own (`transition`):
    /// what is under it, beside it and in it, each in a picture of `area`. And what is in it in
    /// the opposite ink, if a lens somewhere in it may ask for that, with how light the pane is.
    pub(crate) fn paint_apart<M>(&mut self, el: &Element<M>, n: &LNode, inh: &Inherit, path: &[u32], area: RectF) -> Option<Apart> {
        use super::glass::ink::asks;
        let last = n.children.len().checked_sub(2)?;
        self.path.clear();
        self.path.extend_from_slice(path);
        self.layer_depth = Some(path.len());
        self.still = true;
        self.enter();
        let inh = inh.child(&seen(el, self.vs, &self.path));
        if let Some(has) = super::glass::lens::has(el, path) {
            self.ink = self.ink_of_row(&has, n);
        }
        let turn = self.ink.turn();
        let mut of = |which| self.some_apart(el, n, &inh, area, which);
        let out = of(0..last).zip(of(last..last + 1)).zip(of(last + 1..last + 2)).map(|((a, b), c)| [a, b, c]);
        let (light, mut pane, mut other) = (crate::theme::is_light(), 0.0, None);
        let had = self.cx.on.clone().filter(|_| self.on_glass());
        if let Some(on) = &had {
            pane = self.lit(on, n.content);
            let far = 32.0 * self.cx.scale.factor();
            if let Some(own) = self.on_its_ground(on, RectF::new(area.x - far, area.y - far, area.w + 2.0 * far, area.h + 2.0 * far)) {
                self.cx.on = Some(own);
            }
        }
        if let Some(on) = self.cx.on.as_ref().filter(|_| had.is_some()) {
            let own = turn > 0.5;
            const PARTS: usize = 6;
            let wide = n.content.w / PARTS as f32;
            let asked = (0..PARTS).any(|i| {
                let part = RectF { x: n.content.x + i as f32 * wide, w: wide, ..n.content };
                (asks(on.behind.clear_light_at(on.there(part)), light) > 0.5) != own
            });
            if asked {
                self.ink = Ink::Turned(if own { 0.0 } else { 1.0 });
                self.lens_sees(true);
                other = self.some_apart(el, n, &inh, area, last + 1..last + 2);
                self.lens_sees(false);
            }
        }
        let behind = had.as_ref().and(self.cx.on.as_ref()).map(|on| on.behind.clone());
        if had.is_some() {
            self.cx.on = had;
        }
        (self.ink, self.ground) = (Ink::Open, None);
        self.layer_depth = None;
        Some(Apart { layers: out?, other, pane, turn, seen: self.seen, behind })
    }

    fn paint_children<M>(&mut self, el: &Element<M>, n: &LNode, inh: &Inherit, t: &mut Target) {
        if let Some(has) = el.lens.and_then(|_| super::glass::lens::has(el, &self.path)) {
            return self.paint_lens(el, &has, n, inh, t);
        }
        let shades = !self.shaded && self.on_glass();
        // What is over another one is painted after it, and so is its shade.
        let over = matches!(el.kind, Kind::Overlay { .. });
        if shades && !over {
            self.shades_in(el, n, inh, t);
        }
        for (i, cn) in n.children.iter().enumerate() {
            if let Some(ce) = child_at(el, i) {
                self.path.push(i as u32);
                if shades && over {
                    self.shades(ce, cn, inh, t);
                }
                self.shaded = shades || self.shaded;
                self.paint(ce, cn, inh, t);
                self.path.pop();
            }
        }
    }

    /// The ink of what is in `el`: decided by the first box that is one thing (a control, a
    /// row, a word), for all of it.
    fn ink_of<M>(&self, el: &Element<M>, st: &Style, n: &LNode) -> Ink {
        if !self.on_glass() || self.ink == Ink::Own {
            return Ink::Own;
        }
        if let Ink::Solid(_) = self.ink {
            return self.ink;
        }
        // On something that hides the glass it is the one of that.
        let hides = hides(st).is_some();
        let pictured = || matches!(&el.kind, Kind::Overlay { children } if children.iter().zip(&n.children).any(|(c, cn)| matches!(c.kind, Kind::Image { .. }) && cn.rect.w * cn.rect.h >= n.rect.w * n.rect.h * 0.8));
        if hides {
            return self.ink_on_solid(st);
        }
        if pictured() {
            return Ink::Own;
        }
        if let Ink::Turned(_) = self.ink {
            return self.ink;
        }
        let (r, s) = (n.rect, self.cx.scale.factor());
        // (What is drawn or written is one thing at any size.)
        let one = r.h <= 72.0 * s && r.w <= 420.0 * s || matches!(el.kind, Kind::Text { .. } | Kind::Input { .. } | Kind::TextArea { .. } | Kind::Canvas { .. });
        let Some(on) = self.cx.on.as_ref().filter(|_| one && r.w > 0.0 && r.h > 0.0) else { return Ink::Open };
        // (One that is painted, or is written, is of one ink whatever is behind it.)
        let holds = st.made == Made::Ink && st.background.is_none() && el.lens.is_none() && matches!(el.kind, Kind::Box { .. } | Kind::Overlay { .. });
        if holds && super::glass::ink::Inks::parts(&on.behind, on.there(r), crate::theme::is_light()) {
            return Ink::Open;
        }
        Ink::Turned(self.vs.inks.borrow_mut().of(self.name(), r, on.light(r), crate::theme::is_light(), super::glass::ink::moment()))
    }
    /// The accent is the one of the side of its pane, and what is read on it too.
    fn ink_on_solid(&self, st: &Style) -> Ink {
        let full = || st.background.is_some_and(|c| c == crate::theme::notch_gel() || c == crate::theme::notch_accent() || crate::theme::full_as(c, crate::theme::is_light(), Some(0), || c).is_some());
        Ink::Solid(full().then(|| self.ink.turn()))
    }
    /// For a picture of what is at `path` of that tree and no more of it (`paint_layer`): how light
    /// the pane is that it is on, and if something hides that pane under it. A word on the accent
    /// was painted as one on the pane while it moved, with the glow it would need there.
    pub(crate) fn within<M>(mut self, root: &Element<M>, node: &LNode, path: &[u32]) -> Self {
        if !self.on_glass() {
            return self;
        }
        let (mut el, mut n) = (root, node);
        self.still = true;
        for (d, at) in path.iter().enumerate() {
            self.path.clear();
            self.path.extend_from_slice(&path[..d]);
            let st = seen(el, self.vs, &self.path);
            if st.made == Made::Glass {
                let key = self.name();
                let pane = self.vs.inks.borrow().panes.iter().find(|p| p.key == key).cloned();
                if let Some(pane) = pane.filter(|_| !st.on_page) {
                    self.ink = self.ink_of_pane(&pane).0;
                }
            } else if hides(&st).is_some() && !matches!(self.ink, Ink::Solid(_)) {
                self.ink = self.ink_on_solid(&st);
            }
            let (Some(ce), Some(cn)) = (child_at(el, *at as usize), n.children.get(*at as usize)) else { break };
            (el, n) = (ce, cn);
        }
        // (The one of the pane it asks for by itself, where it is.)
        if !matches!(self.ink, Ink::Solid(_)) {
            self.ink = Ink::Open;
        }
        self
    }
    /// Of what is painted now, by its place in the tree.
    fn name(&self) -> u64 {
        super::glass::costs();
        named(&self.path)
    }
    /// How much of the other side a piece has: as the ink in it, and one that is too big for
    /// that (a wide row) as its own place asks. All the cards of a pane are of one side.
    fn side(&self, r: RectF, card: bool) -> f32 {
        if let Some(on) = self.cx.on.as_ref().filter(|_| card && self.on_glass() && self.ink == Ink::Open) {
            let (b, light) = (&on.behind, crate::theme::is_light());
            let seen = b.light_at([b.at.0, b.at.1, b.at.0 + b.w as i32, b.at.1 + b.h as i32]);
            return self.vs.inks.borrow_mut().of(self.name() ^ 0x6361_7264, r, seen, light, super::glass::ink::moment());
        }
        match self.ink {
            Ink::Turned(k) | Ink::Solid(Some(k)) => k,
            Ink::Open => self.cx.on.as_ref().filter(|_| self.on_glass()).map_or(0.0, |on| self.vs.inks.borrow_mut().of(self.name() ^ 0x7069_6563, r, on.light(r), crate::theme::is_light(), super::glass::ink::moment())),
            Ink::Own | Ink::Solid(None) => 0.0,
        }
    }
    /// How light the pane is there: on the side of its ink, whatever is behind it.
    fn lit(&self, on: &super::glass::On, r: RectF) -> f32 {
        let (seen, light) = (on.light(r), crate::theme::is_light());
        match (&self.ground, self.ink) {
            (Some(_), Ink::Turned(k)) if (k > 0.5) == light => seen.min(super::glass::ground::ENDS.0),
            (Some(_), Ink::Turned(_)) => seen.max(super::glass::ground::ENDS.1),
            _ => seen,
        }
    }
    /// The ink of what is seen in a lens: the lens is as light as what is behind, whatever the
    /// pane is, so it goes from the one to the other as it lifts.
    fn ink_in(&self, has: &super::glass::lens::Has, shape: &super::glass::lens::Shape) -> Ink {
        let clear = shape.clear();
        let Some(on) = self.cx.on.as_ref().filter(|_| clear > 0.0 && self.on_glass()) else { return self.ink };
        let light = crate::theme::is_light();
        // (On something of its own what is written has the ink of the theme.)
        let own = if matches!(self.ink, Ink::Own | Ink::Solid(_)) { if light { 255.0 } else { 0.0 } } else { self.lit(on, shape.at) };
        let seen = own + (on.behind.clear_light_at(on.there(shape.at)) - own) * clear;
        Ink::Turned(self.vs.inks.borrow_mut().of(has.key ^ 0x6c65_6e73, shape.band(), seen, light, super::glass::ink::moment()))
    }
    /// What is painted by `f` is seen in that lens.
    fn seen_in<R>(&mut self, has: &super::glass::lens::Has, shape: &super::glass::lens::Shape, f: impl FnOnce(&mut Self) -> R) -> R {
        let ink = self.ink_in(has, shape);
        let around = std::mem::replace(&mut self.ink, ink);
        // (A lens is as light as what is behind, whatever the pane is.)
        let worst = if shape.clear() > 0.5 { self.worst.take() } else { self.worst };
        self.lens_sees(shape.clear() > 0.5);
        let out = f(self);
        self.lens_sees(false);
        (self.ink, self.worst) = (around, worst);
        out
    }
    /// What is seen in that lens has the ground of its pane, on a glass that is clearer than the
    /// shell's own: there the pane says so little of itself that one over a dark wallpaper was a
    /// black hole in a light pane, with a light ink in it. What it had, to be put back.
    fn lens_on_ground(&mut self, shape: &super::glass::lens::Shape) -> Option<super::glass::On> {
        let had = self.cx.on.clone().filter(|_| shape.up > 0.0 && self.on_glass())?;
        // (As far as its edge looks, and more.)
        let far = 32.0 * self.cx.scale.factor();
        let band = shape.band();
        let area = RectF::new(band.x - far, band.y - far, band.w + 2.0 * far, band.h + 2.0 * far);
        self.cx.on = Some(self.on_its_ground(&had, area)?);
        Some(had)
    }
    /// The same of all that is in `area`. None: it has none.
    fn on_its_ground(&self, on: &super::glass::On, area: RectF) -> Option<super::glass::On> {
        let much = (self.ground.as_ref()?.1 as f32 * crate::theme::clearer()) as u32;
        let behind = self.ground.as_ref().filter(|_| much > 0)?.0.on(&on.behind, much, on.there(area))?;
        Some(super::glass::On { behind: std::sync::Arc::new(behind), ..on.clone() })
    }
    fn lens_sees(&mut self, clear: bool) {
        if let Some(on) = &mut self.cx.on {
            on.clear = clear;
        }
    }
    /// `inh` as it is seen here.
    fn inked(&self, inh: Inherit) -> Inherit {
        self.turns(inh.color).map_or(inh, |color| Inherit { color, shadow: None, ..inh })
    }
    /// `c`, a box that is no piece (it is too small, or too big), as it is here if it is full of the
    /// accent.
    fn full(&self, c: Color) -> Color {
        let Ink::Solid(Some(k)) = self.ink else { return c };
        crate::theme::full_as(c, (k > 0.5) != crate::theme::is_light(), self.worst, || c).unwrap_or(c)
    }
    /// What a color is here, if it is not the one it says. The ink of the accent is on it,
    /// though what is under it may be drawn apart (the chosen one of some tabs): it is the one that
    /// is read on the accent of this side.
    fn turns(&self, c: Color) -> Option<Color> {
        match (self.ink, &self.ground) {
            (Ink::Solid(Some(k)) | Ink::Turned(k), _) if c == crate::theme::on_notch_accent() => {
                // One or the other: half of each is read on neither.
                Some(crate::theme::full_accent((k > 0.5) != crate::theme::is_light(), self.worst).1).filter(|is| *is != c)
            }
            (Ink::Turned(k), Some(g)) => Some(super::glass::ink::firm(super::glass::ink::turned(c, k), g.most())).filter(|is| *is != c),
            (Ink::Turned(k), None) if k > 0.0 => Some(super::glass::ink::turned(c, k)),
            _ => None,
        }
    }

    /// The shade of an ink here: in a big list, the same in all of it.
    fn shading(&self, font: Font, ink: Color) -> super::glass::halo::Shade {
        let sure = self.level.is_some() && self.cx.on.as_ref().is_some_and(|on| on.behind.through.smoked() > 0.5);
        shade_of(font, ink, sure).level(self.level.map(|l| l.0))
    }

    /// The shade that `c`, a color of the theme, asks for here. An ink on its way to the
    /// opposite one is a gray that would ask for a lot of it in the middle: there it has none,
    /// and it goes from the one of the first to the one of the other.
    fn shade_for(&self, font: Font, c: Color) -> super::glass::halo::Shade {
        match self.ink {
            Ink::Turned(k) if self.turns(c).is_some() => {
                let c = if k >= 0.5 { super::glass::ink::turned(c, 1.0) } else { c };
                self.shading(font, self.ground.as_ref().map_or(c, |g| super::glass::ink::firm(c, g.most()))).part((2.0 * k - 1.0).abs())
            }
            _ => self.shading(font, c),
        }
    }

    /// What is written here is on glass, and has a shade under it (`glass::Halo`).
    fn on_glass(&self) -> bool {
        self.cx.on.is_some() && crate::theme::is_glass()
    }
    /// What is in it is over something else than what is under it: itself, or its layers.
    fn is_ground<M>(&self, el: &Element<M>, st: &Style, n: &LNode) -> bool {
        st.background.is_some() || st.made == Made::Glass || st.meter.is_some() || st.border_color.is_some() || !st.shadows.is_empty() || st.opacity < 1.0 || n.clip.is_some() || matches!(el.kind, Kind::Overlay { .. })
    }
    /// The shades of the texts in it, all before the first of them is painted: the one of a
    /// name would be over the glyph beside it.
    fn shades_in<M>(&mut self, el: &Element<M>, n: &LNode, inh: &Inherit, t: &mut Target) {
        for (i, cn) in n.children.iter().enumerate() {
            if let Some(ce) = child_at(el, i) {
                self.path.push(i as u32);
                self.shades(ce, cn, inh, t);
                self.path.pop();
            }
        }
    }
    fn shades<M>(&mut self, el: &Element<M>, n: &LNode, inh: &Inherit, t: &mut Target) {
        if !el.visible || !n.visible {
            return;
        }
        let moving = self.layer_depth.is_some();
        if self.layer_depth.is_some_and(|d| self.path.len() > d) && el.transition.is_some() || el.shows == if moving { Shows::AtRest } else { Shows::Moving } {
            return;
        }
        let bounds = RectF::new(t.ox, t.oy, t.pm.width() as f32, t.pm.height() as f32);
        let Some(cull) = self.damage_clip.map_or(Some(bounds), |r| r.intersect(&bounds)) else { return };
        if paint_bounds(el, n).is_none_or(|r| r.intersect(&cull).is_none()) {
            return;
        }
        let st = seen(el, self.vs, &self.path);
        // That one does it itself, once it is painted.
        if self.is_ground(el, &st, n) {
            return;
        }
        let inh = inh.child(&st);
        let ink = self.ink_of(el, &st, n);
        let around = std::mem::replace(&mut self.ink, ink);
        if let Kind::Text { text, ellipsize, wrap, angle, limit_chars } = &el.kind {
            let s = display_text(text, *limit_chars);
            let spec = Self::text_spec(&inh, &s, *ellipsize, *wrap);
            if let Some(is) = self.shade(t, &spec, n.content, *angle, el.halign == Align::Start && !is_vertical(*angle), inh.color, false) {
                self.nearer.push((self.name(), is));
            }
        }
        self.shade_mark(el, &st, n, t);
        self.shades_in(el, n, &inh, t);
        self.ink = around;
    }

    /// The one of a drawn mark: a canvas that says its color is a glyph of that ink.
    fn shade_mark<M>(&mut self, el: &Element<M>, st: &Style, n: &LNode, t: &mut Target) {
        let (Kind::Canvas { gen, draw }, Some(ink)) = (&el.kind, st.color) else { return };
        let c = n.content;
        let (w, h) = (c.w.round() as u32, c.h.round() as u32);
        if w == 0 || h == 0 || el.live.is_some() || el.magnifies.is_some() || matches!(self.ink, Ink::Solid(_)) {
            return;
        }
        let (on, shade) = (self.on(), self.shade_for(Font::Phosphor, ink));
        let at = ((c.x.round() - t.ox) as i32, (c.y.round() - t.oy) as i32);
        let at_of = (t.ox, t.oy);
        if !within(t.sheet(on.as_ref()), self.lined, at_of).asks(beside([at.0, at.1, at.0 + w as i32, at.1 + h as i32]), &shade) {
            return;
        }
        // (Kept: it is of its raster, and that is the same in every ink.)
        let all = &mut self.cx.halos;
        let halo = match all.iter().position(|(g, cw, ch, _)| (*g, *cw, *ch) == (*gen, w, h)) {
            Some(i) => all[i].3.clone(),
            None => {
                let kept = self.cx.canvases.iter().find(|(g, cw, ch, _)| (*g, *cw, *ch) == (*gen, w, h)).map(|k| k.3.clone());
                let Some(pm) = kept.or_else(|| draw(w, h).map(std::sync::Arc::new)) else { return };
                let halo = std::sync::Arc::new(super::glass::Halo::of(&pm, (0, 0), h as f32 * 0.7));
                const MOST: usize = 200;
                if self.cx.halos.len() >= MOST {
                    self.cx.halos.drain(..MOST / 2);
                }
                self.cx.halos.push((*gen, w, h, halo.clone()));
                halo
            }
        };
        halo.lay(&mut within(t.sheet(on.as_ref()), self.lined, at_of), at, &shade);
    }

    /// The shade under a text (`draw_text`): what is there goes as far from the color of the
    /// ink as it takes to read it. `inked`: `color` is the one it is painted in, and not the one
    /// it says.
    #[allow(clippy::too_many_arguments)]
    /// The ink it is to have, if that is another one: it goes nearer to the first one for as long as
    /// that is enough, and a shade is what is left.
    fn shade(&mut self, t: &mut Target, spec: &TextSpec, area: RectF, angle: f32, start: bool, color: Color, inked: bool) -> Option<Color> {
        if color.a == 0 || matches!(self.ink, Ink::Solid(_)) {
            return None;
        }
        // The ink of the accent is on it and reads, though the accent is drawn apart (the disc of a
        // lens): here only the pane around it was seen, that asked for a ring out of the disc.
        let text = || {
            let (dark, light) = crate::theme::palette().tones().text;
            Color::hex(if crate::theme::is_light() { light } else { dark })
        };
        if color == crate::theme::on_notch_accent() && color != text() {
            return None;
        }
        let vertical = is_vertical(angle);
        let max_w = Some(if vertical { area.h } else { area.w });
        let (tw, th) = self.cx.text.measure(spec, max_w);
        let (bw, bh) = if vertical { (th, tw) } else { (tw, th) };
        let x = (area.x + if start { 0.0 } else { (area.w - bw) / 2.0 }).round() - t.ox;
        let y = (area.y + (area.h - bh) / 2.0).round() - t.oy;
        // (Kept with the letters as they are painted.)
        let (shade, seen) = match self.ink {
            // Half way it is a gray: none there, and as much as it takes at its ends.
            Ink::Turned(k) if inked => (self.shading(spec.font, color).part((2.0 * k - 1.0).abs()), color),
            _ if inked => (self.shading(spec.font, color), color),
            _ => (self.shade_for(spec.font, color), self.turns(color).unwrap_or(color)),
        };
        let (on, at_of) = (self.on(), (t.ox, t.oy));
        // It is asked for by what the word is on, and not by what is beside that: a white number that
        // reads on the disc of the accent had a dark ring out of it, on the light pane around.
        let mut own = [x as i32, y as i32, x as i32 + bw.ceil() as i32, y as i32 + bh.ceil() as i32];
        let mut asks = within(t.sheet(on.as_ref()), self.lined, at_of).asks(beside(own), &shade);
        if asks && !vertical {
            // (The corners of its line are out of the disc: the letters are not.)
            if let Some(r) = self.cx.text.pixmap(spec, max_w, seen, 0.0) {
                let (x, y) = (own[0] + r.x as i32, own[1] + r.y as i32);
                own = [x, y, x + r.pixmap.width() as i32, y + r.pixmap.height() as i32];
            }
            asks = within(t.sheet(on.as_ref()), self.lined, at_of).asks(beside(own), &shade);
        }
        let around = beside(own);
        let is = self.nearer_ink(&within(t.sheet(on.as_ref()), self.lined, at_of), own, spec.font, seen, &shade, asks);
        let (shade, seen) = is.map_or((shade, seen), |c| (self.shading(spec.font, c), c));
        if !asks || is.is_some() && !within(t.sheet(on.as_ref()), self.lined, at_of).asks(around, &shade) {
            return is;
        }
        let Some(halo) = self.cx.text.halo(spec, max_w, seen) else { return is };
        let mut sheet = within(t.sheet(on.as_ref()), self.lined, at_of);
        if vertical {
            let turned = halo.turned(if angle.rem_euclid(360.0) < 180.0 { 1 } else { 3 }, (tw, th));
            turned.lay(&mut sheet, ((x + bw / 2.0).round() as i32, (y + bh / 2.0).round() as i32), &shade);
        } else {
            halo.lay(&mut sheet, (x as i32, y as i32), &shade);
        }
        is
    }
    /// The ink of the word that is painted now, if what is under it asks for another one than `c`
    /// (`ink::nearer`). `asks`: it would have a shade as it is.
    fn nearer_ink(&self, on: &super::glass::halo::Sheet, own: [i32; 4], font: Font, c: Color, shade: &super::glass::halo::Shade, asks: bool) -> Option<Color> {
        use super::glass::halo::{enough, GLYPH, TEXT};
        #[cfg(test)]
        if NOT_NEARER.get() {
            return None;
        }
        // (Half way to the other ink it is a gray, and in a lens it is over something else.)
        if on.clear || !matches!(self.ink, Ink::Open | Ink::Turned(0.0 | 1.0)) {
            return None;
        }
        let (name, all) = (self.name(), &self.vs.inks);
        // Only a part of it is painted, or it is apart from what it is on: as the rest of it is.
        let part = self.layer_depth.is_some() || !on.has(own);
        let had = if part { all.borrow().nearer.get(&name).filter(|had| had.0 == c).map(|had| had.1) } else { None };
        if had.is_some() {
            return had;
        }
        let least = enough(if matches!(font, Font::Phosphor | Font::Icons | Font::Nerd) { GLYPH } else { TEXT });
        let light = crate::theme::luminance(c) >= 0.18;
        let is = asks.then(|| on.worst(own, shade.leveled(), light)).flatten().map(|under| super::glass::ink::nearer(c, under, least)).filter(|is| *is != c);
        if !part {
            let mut inks = all.borrow_mut();
            let known = &mut inks.nearer;
            match is {
                Some(is) => {
                    if known.len() > 2000 {
                        known.clear();
                    }
                    known.insert(name, (c, is));
                }
                None if !known.is_empty() => { known.remove(&name); }
                None => {}
            }
        }
        is
    }

    fn outer_shadow(&mut self, t: &mut Target, r: RectF, rad: Radius, s: &Shadow) {
        let ext = s.blur.max(0.0).round() + s.spread.max(0.0).round();
        if s.blur <= 0.0 {
            let sr = RectF::new(
                r.x + s.x - s.spread,
                r.y + s.y - s.spread,
                r.w + 2.0 * s.spread,
                r.h + 2.0 * s.spread,
            );
            let grow = s.spread;
            let around = Radius {
                tl: rad.tl + grow,
                tr: rad.tr + grow,
                br: rad.br + grow,
                bl: rad.bl + grow,
            };
            if (s.x, s.y) == (0.0, 0.0) && grow > 0.0 {
                // A line around the box.
                border(self.cx, t, sr, around, super::Edges::all(grow), s.color);
                return;
            }
            let mut pb = PathBuilder::new();
            push_rrect(&mut pb, sr, around);
            push_rrect(&mut pb, r, rad);
            if let Some(p) = pb.finish() {
                t.fill(&p, s.color, FillRule::EvenOdd);
            }
            return;
        }
        let x = r.x + s.x - ext;
        let y = r.y + s.y - ext;
        let at = RectF::new(r.x - x.round(), r.y - y.round(), r.w, r.h);
        if let Some(img) = self.cx.shadows.outside(at, rad, s) {
            t.draw(img, x.round(), y.round(), 1.0);
            return;
        }
        if let Some((tile, size)) = self.cx.shadows.corners(at, rad, s) {
            t.frame(tile, (x.round(), y.round()), size);
            return;
        }
        let Some(img) = self.cx.shadows.get(r.w, r.h, rad, s) else {
            return;
        };
        // Draw the shadow outside the box only (CSS clips it under the box).
        let outer = RectF::new(x, y, img.width() as f32, img.height() as f32);
        if let Some(area) = self.cx.paths.get(outer, Radius::default(), Some((r, rad))) {
            let paint = pattern(img, x.round(), y.round());
            let tf = t.tf();
            t.pm.fill_path(area, &paint, FillRule::EvenOdd, tf, t.mask);
        }
    }

    fn text_spec<'t>(
        inh: &Inherit,
        text: &'t str,
        ellipsize: super::element::Ellipsize,
        wrap: bool,
    ) -> TextSpec<'t> {
        TextSpec {
            text,
            font: inh.font,
            size: inh.size,
            weight: inh.weight,
            wrap,
            ellipsize,
        }
    }

    /// Draw text centered in `area` (rotated by `angle`), with its shadow, and on glass with
    /// its shade.
    fn draw_text(
        &mut self,
        t: &mut Target,
        spec: &TextSpec,
        area: RectF,
        angle: f32,
        start: bool,
        inh: &Inherit,
    ) {
        let mut inh = *inh;
        if self.on_glass() {
            // (`inh` is `inked` by now.)
            let is = if !self.shaded {
                self.shade(t, spec, area, angle, start, inh.color, true)
            } else if self.nearer.is_empty() {
                None
            } else {
                let name = self.name();
                self.nearer.iter().rev().find(|n| n.0 == name).map(|n| n.1)
            };
            inh.color = is.unwrap_or(inh.color);
        }
        #[cfg(test)]
        if NO_INK.get() {
            return;
        }
        let vertical = is_vertical(angle);
        // Any other angle (a spinning icon) turns around the ink's center,
        // laid out as if it were not rotated.
        let turned = !vertical && angle.rem_euclid(360.0) > 0.01;
        let max_w = if vertical { area.h } else { area.w };
        let (tw, th) = self.cx.text.measure(spec, Some(max_w));
        let (bw, bh) = if vertical { (th, tw) } else { (tw, th) };
        let x = (area.x + if start { 0.0 } else { (area.w - bw) / 2.0 }).round();
        let y = (area.y + (area.h - bh) / 2.0).round();
        let shadow = inh.shadow.map(|s| (s.color, s.blur, s.x, s.y));
        for (color, blur_r, dx, dy) in shadow
            .into_iter()
            .chain(std::iter::once((inh.color, 0.0, 0.0, 0.0)))
        {
            // An icon that moves: by its parts, or a glyph all at once.
            let moving = self.vs.icons.at(&self.path, spec.text);
            let raster = match moving {
                Some((moves, at)) if !moves.whole() => self.cx.text.moved(moves, at, spec, color, blur_r),
                _ => self.cx.text.pixmap(spec, Some(max_w), color, blur_r),
            };
            let Some(raster) = raster else {
                return;
            };
            let pm = &raster.pixmap;
            if let Some((moves, at)) = moving.filter(|(m, _)| m.whole() && !vertical && !turned) {
                // Its grid is the one of the icons: 24 to the em.
                let k = spec.size / 24.0;
                let to = Transform::from_translate(x + dx + tw / 2.0 - t.ox, y + dy + th / 2.0 - t.oy)
                    .pre_scale(k, k)
                    .pre_translate(-12.0, -12.0)
                    .pre_concat(moves.transform(moves.all(), at))
                    .pre_translate(12.0, 12.0)
                    .pre_scale(1.0 / k, 1.0 / k)
                    .pre_translate(raster.x as f32 - tw / 2.0, raster.y as f32 - th / 2.0);
                let paint = PixmapPaint { opacity: 1.0, blend_mode: BlendMode::SourceOver, quality: FilterQuality::Bilinear };
                t.pm.draw_pixmap(0, 0, pm.as_ref(), &paint, to, t.mask);
            } else if turned {
                let (w, h) = (pm.width() as f32, pm.height() as f32);
                let cx = x + dx + raster.x as f32 + w / 2.0 - t.ox;
                let cy = y + dy + raster.y as f32 + h / 2.0 - t.oy;
                let rot = Transform::from_translate(cx, cy)
                    .pre_rotate(angle)
                    .pre_translate(-w / 2.0, -h / 2.0);
                let paint = PixmapPaint {
                    opacity: 1.0,
                    blend_mode: BlendMode::SourceOver,
                    quality: FilterQuality::Bilinear,
                };
                let contained = t
                    .mask_for(RectF::new(area.x - t.ox, area.y - t.oy, area.w, area.h))
                    .is_none();
                t.pm.draw_pixmap(0, 0, pm.as_ref(), &paint, rot, if contained { None } else { t.mask });
            } else if !vertical {
                t.draw(pm, x + dx + raster.x as f32, y + dy + raster.y as f32, 1.0);
            } else {
                // rotate around the block center
                let (cx, cy) = (x + bw / 2.0 + dx - t.ox, y + bh / 2.0 + dy - t.oy);
                let rot = Transform::from_translate(cx, cy)
                    .pre_rotate(angle)
                    .pre_translate(-tw / 2.0 + raster.x as f32, -th / 2.0 + raster.y as f32);
                let paint = PixmapPaint {
                    opacity: 1.0,
                    blend_mode: BlendMode::SourceOver,
                    quality: FilterQuality::Bilinear,
                };
                let contained = t
                    .mask_for(RectF::new(area.x - t.ox, area.y - t.oy, area.w, area.h))
                    .is_none();
                t.pm.draw_pixmap(
                    0,
                    0,
                    pm.as_ref(),
                    &paint,
                    rot,
                    if contained { None } else { t.mask },
                );
            }
        }
    }

    fn paint_kind<M>(
        &mut self,
        el: &Element<M>,
        st: &Style,
        n: &LNode,
        inh: &Inherit,
        t: &mut Target,
    ) {
        let c = n.content;
        match &el.kind {
            Kind::Text {
                text,
                ellipsize,
                wrap,
                angle,
                limit_chars,
            } => {
                let s = display_text(text, *limit_chars);
                let spec = Self::text_spec(inh, &s, *ellipsize, *wrap);
                // One cut short is narrower than its box, and still starts in it.
                let start = el.halign == Align::Start && !is_vertical(*angle);
                self.draw_text(t, &spec, c, *angle, start, inh);
            }
            Kind::Canvas { gen, draw } => {
                let (w, h) = (c.w.round() as u32, c.h.round() as u32);
                if w == 0 || h == 0 {
                    return;
                }
                let c_at = (c.x.round(), c.y.round());
                if let Some(f) = &el.magnifies {
                    let mut g = f(c.w, c.h);
                    (g.at.x, g.at.y) = (g.at.x + c.x, g.at.y + c.y);
                    let scale = self.cx.scale.factor();
                    return t.glass_px(|s| super::glass::piece::magnify(s, &g, scale));
                }
                if !self.shaded && self.on_glass() {
                    self.shade_mark(el, st, n, t);
                }
                if let Some(live) = &el.live {
                    let at = RectF::new(c.x.round(), c.y.round(), w as f32, h as f32);
                    let target = RectF::new(t.ox, t.oy, t.pm.width() as f32, t.pm.height() as f32);
                    let area = at.intersect(&target).and_then(|a| self.damage_clip.map_or(Some(a), |d| a.intersect(&d)));
                    let Some(a) = area else { return };
                    let (x, y) = ((a.x - at.x).floor(), (a.y - at.y).floor());
                    let (x1, y1) = ((a.right() - at.x).ceil(), (a.bottom() - at.y).ceil());
                    let part = [x as u32, y as u32, (x1 - x) as u32, (y1 - y) as u32];
                    if let Some(pm) = (live.draw)((w, h), part) {
                        t.draw(&pm, at.x + x, at.y + y, 1.0);
                    }
                    return;
                }
                let (turn, worst) = (self.ink.turn(), self.worst);
                let tinted = st.color.filter(|c| turn > 0.0 || matches!(self.ink, Ink::Solid(_)) && self.turns(*c).is_some());
                // (One with more than one ink asks for the one of its place: `ink::here`.)
                let mut one = |turned: bool| {
                    const TURNED: u64 = 0x7475_726e_6564_0001;
                    let gen = if turned { gen ^ TURNED } else { *gen };
                    // (The accent in it is told from its pane.)
                    let gen = worst.map_or(gen, |v| gen ^ (u64::from(v) + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
                    let old = &mut self.cx.canvases;
                    if let Some(i) = old.iter().position(|(g, cw, ch, _)| (*g, *cw, *ch) == (gen, w, h)) {
                        // To the end: the one used longest ago goes first.
                        let hit = old.remove(i);
                        let pm = hit.3.clone();
                        old.push(hit);
                        return Some(pm);
                    }
                    let pm = std::sync::Arc::new(super::glass::ink::on_pane(worst, || super::glass::ink::drawn(turned, || draw(w, h)).0)?);
                    // Keep a few: a window may have more than one canvas
                    // (the dashboard has a dozen, the emoji eighty). Big
                    // ones that move don't pile up.
                    const MOST: usize = 200;
                    const BUDGET: usize = 6 * 1024 * 1024;
                    let mut bytes = pm.data().len() + old.iter().map(|c| c.3.data().len()).sum::<usize>();
                    while !old.is_empty() && (old.len() >= MOST || bytes > BUDGET) {
                        bytes -= old.remove(0).3.data().len();
                    }
                    old.push((gen, w, h, pm.clone()));
                    Some(pm)
                };
                // A mark of one ink (`shade_mark`) is that one in another color.
                if let Some(c) = tinted {
                    let Some(pm) = one(false) else { return };
                    if is_of(&pm, c) {
                        let turned = self.turns(c).and_then(|c| dyed(&pm, c));
                        return t.draw(turned.as_ref().unwrap_or(&pm), c_at.0, c_at.1, 1.0);
                    }
                }
                for (turned, much) in [(false, 1.0 - turn), (true, turn)] {
                    if much > 0.0 {
                        let Some(pm) = one(turned) else { return };
                        t.draw(&pm, c_at.0, c_at.1, much);
                    }
                }
            }
            Kind::Image { path, cover } => {
                let (w, h) = (c.w.round() as u32, c.h.round() as u32);
                let pos = st.image_position.unwrap_or((0.5, 0.5));
                if let Some((img, x, y)) = self
                    .cx
                    .images
                    .clipped(path, w, h, *cover, pos, c, n.rect, st.radius)
                {
                    t.draw(img, x, y, 1.0);
                }
            }
            Kind::Icon { name, size } => {
                let s = size.round().max(1.0) as u32;
                let Some(path) = self
                    .cx
                    .images
                    .icon_path(name, s.min(u16::MAX as u32) as u16)
                else {
                    return;
                };
                if let Some((img, x, y)) =
                    self.cx
                        .images
                        .clipped(&path, s, s, false, (0.5, 0.5), c, n.rect, st.radius)
                {
                    t.draw(img, x, y, 1.0);
                }
            }
            Kind::TextArea { key, area, colors, .. } => {
                let (w, h) = (c.w.round() as u32, c.h.round() as u32);
                let cached = self
                    .cx
                    .layers
                    .iter()
                    .position(|p| p.width() == w && p.height() == h)
                    .map(|i| self.cx.layers.swap_remove(i));
                let Some(mut layer) = cached.or_else(|| Pixmap::new(w, h)) else {
                    return;
                };
                layer.data_mut().fill(0);
                let caret = self.vs.has_focus(key) && self.vs.blink_on;
                let seen = |c: Color| self.turns(c).unwrap_or(c);
                let turned = (self.ink.turn() > 0.0).then(|| AreaColors { dim: seen(colors.dim), code: Color { a: colors.code.a, ..seen(Color { a: 255, ..colors.code }) }, ..colors.clone() });
                area.lock().paint(&mut self.cx.text, inh.color, turned.as_ref().unwrap_or(colors), caret, &mut layer);
                if self.on_glass() {
                    let on = self.on();
                    let (x, y) = ((c.x - t.ox).round() as i32, (c.y - t.oy).round() as i32);
                    super::glass::halo::pool(&mut t.sheet(on.as_ref()), [x, y, x + w as i32, y + h as i32], self.cx.scale.px(12.0), &shade_of(Font::Sans, inh.color, false).level(self.level.map(|l| l.0)));
                }
                t.draw(&layer, c.x, c.y, 1.0);
                self.cx.recycle_layer(layer);
            }
            Kind::Slider {
                value,
                dir,
                track,
                fill,
                knob,
                grip,
                thickness,
                ..
            } => {
                let v = value.clamp(0.0, 1.0);
                let th = *thickness;
                let kd = knob_len(knob.is_some(), *grip, th, self.cx.scale);
                if let (true, Some(knob)) = (*grip, knob) {
                    let gap = self.cx.scale.px(3.0);
                    if crate::theme::is_glass() {
                        let scale = self.cx.scale.factor();
                        super::glass::ink::on_pane(self.worst, || slider_of_glass(c, *dir, v, kd, *fill, scale, self.ink.turn(), t, true));
                        // Held, its knob is a lens over all that.
                        let Some((has, shape)) = super::glass::lens::has(el, &self.path).and_then(|l| Some((l, super::glass::lens::Shape::of(&l, c, scale)?))).filter(|(_, s)| s.up > 0.0) else { return };
                        let area = shape.over();
                        let Some(mut layer) = Pixmap::new(area.w as u32, area.h as u32) else { return };
                        let had = self.lens_on_ground(&shape);
                        super::glass::ink::on_pane(None, || slider_of_glass(c, *dir, v, kd, *fill, scale, self.ink_in(&has, &shape).turn(), &mut Target { pm: &mut layer, ox: area.x, oy: area.y, mask: None, clip: None }, false));
                        if let Some(pic) = super::glass::lens::Pic::of(&layer, (area.x as i32, area.y as i32)) {
                            let on = self.cx.on.clone();
                            t.glass_px(|s| super::glass::lens::lay(s, &pic, on.as_ref().map(|on| (&*on.behind, on.at)), &shape, crate::theme::is_light()));
                        }
                        if had.is_some() {
                            self.cx.on = had;
                        }
                        return;
                    }
                    slider_grip(c, *dir, v, th, kd, gap, [*track, *fill, *knob], t);
                    return;
                }
                let (track_r, fill_r, kc) = match dir {
                    Direction::Row => {
                        let y = c.y + (c.h - th) / 2.0;
                        let x0 = c.x + kd / 2.0;
                        let len = (c.w - kd).max(0.0);
                        (
                            RectF::new(c.x, y, c.w, th),
                            RectF::new(c.x, y, highlight_length(c.w, th, v), th),
                            (x0 + len * v, c.y + c.h / 2.0),
                        )
                    }
                    Direction::Column => {
                        let x = c.x + (c.w - th) / 2.0;
                        let y1 = c.bottom() - kd / 2.0;
                        let len = (c.h - kd).max(0.0);
                        let top = y1 - len * v;
                        (
                            RectF::new(x, c.y, th, c.h),
                            RectF::new(
                                x,
                                c.bottom() - highlight_length(c.h, th, v),
                                th,
                                highlight_length(c.h, th, v),
                            ),
                            (c.x + c.w / 2.0, top),
                        )
                    }
                };
                let rr = Radius::all(th / 2.0);
                if let Some(p) = rrect(track_r, rr) {
                    t.fill(&p, *track, FillRule::Winding);
                }
                if fill_r.w > 0.0 && fill_r.h > 0.0 {
                    if let Some(p) = rrect(fill_r, rr) {
                        t.fill(&p, *fill, FillRule::Winding);
                    }
                }
                if let Some(kc_col) = knob {
                    if let Some(p) = PathBuilder::from_circle(kc.0, kc.1, kd / 2.0) {
                        t.fill(&p, *kc_col, FillRule::Winding);
                    }
                }
            }
            Kind::Progress {
                value,
                dir,
                track,
                fill,
                thickness,
            } => {
                let v = value.clamp(0.0, 1.0);
                let th = *thickness;
                let (tr, fr) = match dir {
                    Direction::Row => {
                        let y = c.y + (c.h - th) / 2.0;
                        (
                            RectF::new(c.x, y, c.w, th),
                            RectF::new(c.x, y, highlight_length(c.w, th, v), th),
                        )
                    }
                    Direction::Column => {
                        let x = c.x + (c.w - th) / 2.0;
                        (
                            RectF::new(x, c.y, th, c.h),
                            RectF::new(
                                x,
                                c.bottom() - highlight_length(c.h, th, v),
                                th,
                                highlight_length(c.h, th, v),
                            ),
                        )
                    }
                };
                let rr = Radius::all(th / 2.0);
                if let Some(p) = rrect(tr, rr) {
                    t.fill(&p, *track, FillRule::Winding);
                }
                if let Some(p) = rrect(fr, clamp_radius(rr, fr.w, fr.h)) {
                    t.fill(&p, *fill, FillRule::Winding);
                }
            }
            Kind::Ring {
                value,
                thickness,
                track,
                fill,
                ..
            } => {
                let th = *thickness;
                let (cx, cy) = (c.x + c.w / 2.0, c.y + c.h / 2.0);
                let rr = (c.w.min(c.h) - th) / 2.0;
                if rr <= 0.0 {
                    return;
                }
                let tf = t.tf();
                let stroke = Stroke {
                    width: th,
                    line_cap: LineCap::Butt,
                    ..Default::default()
                };
                if track.a > 0 {
                    if let Some(p) = PathBuilder::from_circle(cx, cy, rr) {
                        let none = t
                            .mask_for(RectF::new(
                                c.x - t.ox - 1.0,
                                c.y - t.oy - 1.0,
                                c.w + 2.0,
                                c.h + 2.0,
                            ))
                            .is_none();
                        t.pm.stroke_path(
                            &p,
                            &solid(*track),
                            &stroke,
                            tf,
                            if none { None } else { t.mask },
                        );
                    }
                }
                let v = value.clamp(0.0, 1.0);
                if v > 0.0 && fill.a > 0 {
                    if let Some(p) = arc(cx, cy, rr, v * 360.0) {
                        let none = t
                            .mask_for(RectF::new(
                                c.x - t.ox - 1.0,
                                c.y - t.oy - 1.0,
                                c.w + 2.0,
                                c.h + 2.0,
                            ))
                            .is_none();
                        t.pm.stroke_path(
                            &p,
                            &solid(*fill),
                            &stroke,
                            tf,
                            if none { None } else { t.mask },
                        );
                    }
                }
            }
            Kind::Input {
                key,
                value,
                placeholder,
                masked,
                ..
            } => {
                let shown_cow = super::element::shown_input(value, *masked);
                let value = &*shown_cow;
                let focused = self.vs.has_focus(key);
                let (shown, color) = if value.is_empty() {
                    let part = |much: f32| inh.color.alpha(inh.color.a as f32 / 255.0 * much);
                    // (On glass a half would not read over what may be behind it, and its ink is of
                    // the side of its pane already: a light one, in light, was made dark again.)
                    let color = if crate::theme::is_glass() { part(HINT) } else { crate::theme::readable_text(part(0.5)) };
                    (placeholder.as_str(), color)
                } else {
                    (value, inh.color)
                };
                // Without the focus, from the start and cut with "…".
                let (cut, room) = if focused {
                    (super::element::Ellipsize::None, None)
                } else {
                    (super::element::Ellipsize::End, Some(c.w))
                };
                let spec = Self::text_spec(inh, shown, cut, false);
                let lh = self.cx.text.line_height(&spec);
                let cursor_idx = self
                    .vs
                    .cursor
                    .get(key)
                    .copied()
                    .unwrap_or(usize::MAX)
                    .min(value.chars().count());
                let cur_x = if value.is_empty() {
                    0.0
                } else {
                    let vs = Self::text_spec(inh, value, super::element::Ellipsize::None, false);
                    self.cx.text.cursor_x(&vs, cursor_idx)
                };
                let scroll = if focused { (cur_x + self.cx.scale.px(2.0) - c.w).max(0.0) } else { 0.0 };
                let y = (c.y + (c.h - lh) / 2.0).round();
                // The selection, under the text.
                if let Some(anchor) = self.vs.anchor.get(key).filter(|_| focused && !value.is_empty()) {
                    let vs = Self::text_spec(inh, value, super::element::Ellipsize::None, false);
                    let x = self.cx.text.cursor_x(&vs, *anchor);
                    let (a, b) = (cur_x.min(x) - scroll, cur_x.max(x) - scroll);
                    let r = RectF::new((c.x + a).round(), y, (b - a).round(), lh);
                    if let Some(p) = r.intersect(&c).and_then(|r| rrect(r, Radius::default())) {
                        t.fill(&p, inh.color.alpha(0.25), FillRule::Winding);
                    }
                }
                if self.on_glass() {
                    let on = self.on();
                    if let Some(halo) = self.cx.text.halo(&spec, room, color) {
                        let (x0, x1) = ((c.x - t.ox - 8.0) as i32, (c.right() - t.ox + 8.0) as i32);
                        let at = ((c.x - scroll - t.ox).round() as i32, (y - t.oy) as i32);
                        let mut sheet = t.sheet(on.as_ref());
                        sheet.clip = [sheet.clip[0].max(x0), sheet.clip[1], sheet.clip[2].min(x1), sheet.clip[3]];
                        // (A hint is no more than that: with the shade of a word it was a blot.)
                        let shade = if value.is_empty() { super::glass::halo::Shade::of(color, super::glass::halo::GLYPH, comes(false)) } else { shade_of(spec.font, color, false) };
                        halo.lay(&mut sheet, at, &shade.level(self.level.map(|l| l.0)));
                    }
                }
                if let Some(pm) = self.cx.text.pixmap(&spec, room, color, 0.0) {
                    t.blit_clipped(
                        &pm.pixmap,
                        c.x - scroll + pm.x as f32,
                        y + pm.y as f32,
                        c,
                        Radius::default(),
                    );
                }
                if focused && self.vs.blink_on {
                    let x = (c.x + cur_x - scroll).round();
                    let cr = RectF::new(
                        x,
                        y + self.cx.scale.px(1.0),
                        self.cx.scale.px(1.5),
                        lh - self.cx.scale.px(2.0),
                    );
                    if let Some(p) = rrect(cr, Radius::default()) {
                        t.fill(&p, inh.color, FillRule::Winding);
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
thread_local! {
    static NO_INK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static NOT_NEARER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
/// What `paint` draws has the inks that it says, whatever they are on (`ink::nearer`).
#[cfg(test)]
pub(crate) fn as_it_says<R>(paint: impl FnOnce() -> R) -> R {
    NOT_NEARER.set(true);
    let out = paint();
    NOT_NEARER.set(false);
    out
}
/// What `paint` draws has no letters, and what was under them: their shades too.
#[cfg(test)]
pub(crate) fn without_ink<R>(paint: impl FnOnce() -> R) -> R {
    NO_INK.set(true);
    let out = paint();
    NO_INK.set(false);
    out
}

/// Whether all there is in `pm` is of one ink: that one.
fn is_of(pm: &Pixmap, c: Color) -> bool {
    pm.pixels().iter().filter(|p| p.alpha() > 250).all(|p| p.red().abs_diff(c.r).max(p.green().abs_diff(c.g)).max(p.blue().abs_diff(c.b)) < 12)
}
/// What is drawn in `pm`, all of it of that color.
fn dyed(pm: &Pixmap, c: Color) -> Option<Pixmap> {
    let mut out = pm.clone();
    for p in out.data_mut().as_chunks_mut::<4>().0 {
        let of = |v: u8| (u32::from(v) * u32::from(p[3]) / 255) as u8;
        *p = [of(c.r), of(c.g), of(c.b), p[3]];
    }
    Some(out)
}

/// The panes of glass that were painted and are as they were: their rims and their shades are
/// worked out once, by tiles, and a frame that paints a bit of one again copies it.
#[derive(Default)]
pub struct Panes {
    all: Vec<Pane>,
    /// The ones that were seen once: one that moves is another one in every frame, and there is
    /// no use in keeping it.
    seen: std::collections::VecDeque<u64>,
}
struct Pane {
    of: (Drawn, (i32, i32), u32, Vec<Outline>),
    area: Px,
    px: Vec<u32>,
    /// Which tiles of it are there.
    done: Vec<bool>,
    across: usize,
}
impl Panes {
    fn of(&mut self, d: &Drawn, on: &Under) -> Option<&mut Pane> {
        const MOST: usize = 8;
        const BYTES: usize = 16 << 20;
        let id = on.now.filter(|b| b.veil.is_none() && on.was.is_none() && d.through.was.is_none() && d.look.rim > 0.0)?.id;
        let d = Drawn { through: Through { behind: id, ..d.through }, ..*d };
        let area = d.bounds();
        // Only the ones that may meet it: an island is as it was while a menu hangs from another.
        const FAR: f32 = 120.0;
        let near = |m: &&Outline| m.x1 > area.x0 as f32 - FAR && m.x0 < area.x1 as f32 + FAR && m.y1 > area.y0 as f32 - FAR && m.y0 < area.y1 as f32 + FAR;
        let mates: Vec<Outline> = on.mates.iter().filter(near).copied().collect();
        if let Some(i) = self.all.iter().position(|p| p.of.0 == d && p.of.1 == on.at && p.of.2 == on.scale.to_bits() && p.of.3 == mates) {
            let last = self.all.len() - 1;
            self.all[i..].rotate_left(1);
            return self.all.get_mut(last);
        }
        let name = {
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut h = DefaultHasher::new();
            (format!("{d:?}"), on.at, on.scale.to_bits(), format!("{mates:?}")).hash(&mut h);
            h.finish()
        };
        if !self.seen.contains(&name) {
            self.seen.push_back(name);
            if self.seen.len() > 16 {
                self.seen.pop_front();
            }
            return None;
        }
        let (w, h) = ((area.x1 - area.x0).max(0) as usize, (area.y1 - area.y0).max(0) as usize);
        let size = |p: &Pane| p.px.len() * 4;
        if w * h == 0 || w * h * 4 > BYTES {
            return None;
        }
        while !self.all.is_empty() && (self.all.len() >= MOST || self.all.iter().map(size).sum::<usize>() + w * h * 4 > BYTES) {
            self.all.remove(0);
        }
        let across = w.div_ceil(Pane::TILE as usize);
        let done = vec![false; across * h.div_ceil(Pane::TILE as usize)];
        self.all.push(Pane { of: (d, on.at, on.scale.to_bits(), mates), area, px: vec![0; w * h], done, across });
        self.all.last_mut()
    }
    pub fn rest(&mut self) {
        self.all.clear();
        self.seen.clear();
    }
}
impl Pane {
    const TILE: i32 = 64;
    /// The rows of it that are in `clip`.
    fn rows(&mut self, clip: Px, d: &Drawn, on: &Under, mut put: impl FnMut(i32, i32, &[u32])) {
        let (a, w) = (self.area, (self.area.x1 - self.area.x0) as usize);
        let c = clip.and(&a);
        if c.is_empty() {
            return;
        }
        for j in (c.y0 - a.y0) / Self::TILE..=(c.y1 - 1 - a.y0) / Self::TILE {
            for i in (c.x0 - a.x0) / Self::TILE..=(c.x1 - 1 - a.x0) / Self::TILE {
                let k = j as usize * self.across + i as usize;
                if !std::mem::replace(&mut self.done[k], true) {
                    let (x, y) = (a.x0 + i * Self::TILE, a.y0 + j * Self::TILE);
                    let tile = Px { x0: x, y0: y, x1: x + Self::TILE, y1: y + Self::TILE }.and(&a);
                    let px = &mut self.px;
                    d.paint_over(tile, on, |y, x, row| px[(y - a.y0) as usize * w + (x - a.x0) as usize..][..row.len()].copy_from_slice(row));
                }
            }
        }
        for y in c.y0..c.y1 {
            put(y, c.x0, &self.px[(y - a.y0) as usize * w + (c.x0 - a.x0) as usize..][..(c.x1 - c.x0) as usize]);
        }
    }
}

/// What `Painter::paint_apart` makes.
pub(crate) struct Apart {
    /// What is under the lens, beside it and in it.
    pub layers: [Pixmap; 3],
    /// What is in it in the opposite ink.
    pub other: Option<Pixmap>,
    /// How light the pane is there, and how much of the opposite ink the row has.
    pub pane: f32,
    pub turn: f32,
    /// How light the pane is where that is worst.
    pub seen: Option<u8>,
    /// What its lens shows, with the ground of the pane in it (`Painter::on_its_ground`).
    pub behind: Option<std::sync::Arc<super::glass::Behind>>,
}

/// The ink of what is painted, on glass.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ink {
    /// Nobody said yet.
    Open,
    /// The one of the theme: it is on something of its own.
    Own,
    /// The same, and that something hides the glass: it reads there with no shade. If it is full of
    /// the accent, so much of the one of the other side.
    Solid(Option<f32>),
    /// So much of the opposite one (`glass::ink`).
    Turned(f32),
}
impl Ink {
    fn turn(self) -> f32 {
        if let Self::Turned(k) | Self::Solid(Some(k)) = self { k } else { 0.0 }
    }
}

/// The color of a box that hides the glass it is on.
pub(super) fn hides(st: &Style) -> Option<Color> {
    st.background.filter(|c| match st.made {
        Made::Ink => c.a >= 178,
        Made::Gel => true,
        Made::Drop | Made::Film => c.a == 255 && st.rim > 0.0,
        _ => false,
    })
}

/// What of that tree is painted with what is behind its glass in mind: what is written, and
/// the pieces of glass. As far as each goes.
pub(super) fn looks_behind<M>(el: &Element<M>, n: &LNode, out: &mut Vec<RectF>) {
    if !el.visible || !n.visible {
        return;
    }
    let of_glass = |s: &Style| !matches!(s.made, Made::Ink | Made::Glass);
    let looks = of_glass(&el.style) || el.hover.as_deref().is_some_and(of_glass) || match &el.kind {
        Kind::Text { .. } | Kind::Input { .. } | Kind::TextArea { .. } | Kind::Slider { .. } => true,
        Kind::Canvas { .. } => el.style.color.is_some() || el.magnifies.is_some(),
        _ => false,
    };
    if looks {
        let by = reach(el).max(n.paint_outset).ceil() + 2.0;
        out.extend(Some(n.rect.inset(-by, -by, -by, -by)).filter(|r| r.w > 0.0 && r.h > 0.0));
    }
    for (i, c) in n.children.iter().enumerate() {
        if let Some(e) = child_at(el, i) {
            let from = out.len();
            looks_behind(e, c, out);
            if let Some(clip) = n.clip {
                let mut k = from;
                while k < out.len() {
                    match out[k].intersect(&clip) {
                        Some(r) => (out[k], k) = (r, k + 1),
                        None => drop(out.swap_remove(k)),
                    }
                }
            }
        }
    }
}

/// How much of the ink of a field its hint has on glass: 4 to 1 over a white window in the dark,
/// with no shade under it, and still not what is written.
const HINT: f32 = 0.78;

/// `sheet`, whose first px is at `at` of the layout, in that part of it and no more.
fn within(mut sheet: super::glass::halo::Sheet, part: Option<RectF>, at: (f32, f32)) -> super::glass::halo::Sheet {
    if let Some(r) = part {
        let [x0, y0, x1, y1] = sheet.clip;
        sheet.clip = [x0.max((r.x - at.0).ceil() as i32), y0.max((r.y - at.1).ceil() as i32), x1.min((r.right() - at.0) as i32), y1.min((r.bottom() - at.1) as i32)];
    }
    sheet
}

/// What is right beside what is written there.
fn beside([x0, y0, x1, y1]: [i32; 4]) -> [i32; 4] {
    const BY: i32 = 2;
    [x0 - BY, y0 - BY, x1 + BY, y1 + BY]
}

/// The shade that a text of that color asks for, or a glyph.
fn shade_of(font: Font, ink: Color, sure: bool) -> super::glass::halo::Shade {
    use super::glass::halo::{Shade, GLYPH, TEXT};
    let least = if matches!(font, Font::Phosphor | Font::Icons | Font::Nerd) { GLYPH } else { TEXT };
    Shade::of(ink, least, comes(sure))
}
fn comes(sure: bool) -> super::glass::halo::Comes {
    use super::glass::halo::Comes;
    match () {
        () if sure => Comes::Sure,
        () if crate::theme::clearer() > 0.0 => Comes::Whole,
        () => Comes::Soft,
    }
}

/// Clockwise arc from 12 o'clock spanning `deg` degrees.
fn arc(cx: f32, cy: f32, r: f32, deg: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    let steps = ((deg / 90.0).ceil() as usize).max(1);
    let start = -std::f32::consts::FRAC_PI_2;
    let sweep = deg.to_radians();
    let seg = sweep / steps as f32;
    let k = 4.0 / 3.0 * (seg / 4.0).tan();
    pb.move_to(cx + r * start.cos(), cy + r * start.sin());
    for i in 0..steps {
        let a0 = start + seg * i as f32;
        let a1 = a0 + seg;
        let (c0, s0) = (a0.cos(), a0.sin());
        let (c1, s1) = (a1.cos(), a1.sin());
        pb.cubic_to(
            cx + r * (c0 - k * s0),
            cy + r * (s0 + k * c0),
            cx + r * (c1 + k * s1),
            cy + r * (s1 - k * c1),
            cx + r * c1,
            cy + r * s1,
        );
    }
    pb.finish()
}

/// The borders `bw` of a round box.
fn border(cx: &mut Ctx, t: &mut Target, r: RectF, rad: Radius, bw: super::Edges, c: Color) {
    if c.a == 0 {
        return;
    }
    if let Some(ring) = cx.paths.ring(r, rad, bw) {
        t.ring(ring, r, c);
    } else if let Some(p) = ring_path(r, rad, bw) {
        t.fill(&p, c, FillRule::EvenOdd);
    }
}

/// CSS inset box-shadow: the band between the box and the box shrunk by
/// `spread` and moved by (x, y), blurred, clipped to the box.
fn inset_shadow(cx: &mut Ctx, t: &mut Target, r: RectF, rad: Radius, s: &Shadow) {
    let inner = RectF::new(
        r.x + s.x + s.spread,
        r.y + s.y + s.spread,
        r.w - 2.0 * s.spread,
        r.h - 2.0 * s.spread,
    );
    let inner_rad = shrink_radius(rad, s.spread);
    if s.blur <= 0.0 && s.x == 0.0 && s.y == 0.0 {
        // The common case: Aylur's `inset 0 0 0 1px color` border.
        border(cx, t, r, rad, super::Edges::all(s.spread), s.color);
        return;
    }
    let (w, h) = (r.w.ceil() as u32, r.h.ceil() as u32);
    let Some(mut tmp) = Pixmap::new(w.max(1), h.max(1)) else {
        return;
    };
    tmp.fill(sk(s.color));
    let local = Transform::from_translate(-r.x, -r.y);
    if let Some(p) = rrect(inner, inner_rad) {
        let mut clear = solid(Color::rgba(0, 0, 0, 255));
        clear.blend_mode = BlendMode::Clear;
        tmp.fill_path(&p, &clear, FillRule::Winding, local, None);
    }
    blur(&mut tmp, s.blur);
    if let (Some(mut m), Some(clip)) = (Mask::new(tmp.width(), tmp.height()), rrect(r, rad)) {
        m.fill_path(&clip, FillRule::Winding, true, local);
        tmp.apply_mask(&m);
    }
    t.draw(&tmp, r.x, r.y, 1.0);
}

/// A slider with a `grip`: the filled track, the grip across it and the
/// empty track, apart by `gap`. `grip` is its length along the track; it
/// stands out `2 * gap` on each side.
#[allow(clippy::too_many_arguments)]
fn slider_grip(c: RectF, dir: Direction, v: f32, th: f32, grip: f32, gap: f32, [track, fill, knob]: [Color; 3], t: &mut Target) {
    let (len, cross) = match dir {
        Direction::Row => (c.w, c.h),
        Direction::Column => (c.h, c.w),
    };
    // Along the track from its start (the bottom of a vertical one).
    let at = ((len - grip).max(0.0) * v).round();
    let mut part = |from: f32, to: f32, size: f32, color: Color| {
        let l = to - from;
        if l <= 0.0 {
            return;
        }
        let side = (cross - size) / 2.0;
        let r = match dir {
            Direction::Row => RectF::new(c.x + from, c.y + side, l, size),
            Direction::Column => RectF::new(c.x + side, c.bottom() - to, size, l),
        };
        if let Some(p) = rrect(r, Radius::all((size / 2.0).min(l / 2.0))) {
            t.fill(&p, color, FillRule::Winding);
        }
    };
    part(0.0, at - gap, th, fill);
    part(at + grip + gap, len, th, track);
    part(at, at + grip, (th + 4.0 * gap).min(cross), knob);
}
/// The slider of a theme of glass: a thin track, what is done of it in the accent, and a white
/// capsule. `grip`: what the one of ink keeps for its knob, which says where a value is.
#[allow(clippy::too_many_arguments)]
fn slider_of_glass(c: RectF, dir: Direction, v: f32, grip: f32, fill: Color, s: f32, turn: f32, t: &mut Target, knob: bool) {
    use super::glass::piece::{Cast, Look};
    let light = crate::theme::is_light();
    let (len, cross) = if dir == Direction::Row { (c.w, c.h) } else { (c.h, c.w) };
    let (deep, tall) = ((6.0 * s).min(cross).round(), (24.0 * s).min(cross).round());
    let wide = (tall * 1.55).min(len).round();
    let at = ((len - grip).max(0.0) * v).round() + grip / 2.0;
    let mut one = |from: f32, to: f32, size: f32, look: Look| {
        let (l, side) = (to - from, ((cross - size) / 2.0).round());
        if l < 1.0 {
            return;
        }
        let r = if dir == Direction::Row { RectF::new(c.x + from, c.y + side, l, size) } else { RectF::new(c.x + side, c.bottom() - to, size, l) };
        t.piece(&Piece { turn, ..Piece::new(r, Radius::all(size / 2.0), look, s) });
    };
    let middle = at.clamp(wide / 2.0, (len - wide / 2.0).max(wide / 2.0));
    one(0.0, len, deep, Look::of(Cast::Groove, crate::theme::notch_track(false).0, light));
    one(0.0, middle, deep, Look::of(Cast::Groove, fill, light));
    if knob {
        one(middle - wide / 2.0, middle + wide / 2.0, tall, Look::knob(light));
    }
}

/// GTK highlight minimum size is the trough thickness, even at zero.
pub fn highlight_length(length: f32, thickness: f32, value: f32) -> f32 {
    let min = thickness.max(0.0).min(length.max(0.0));
    let value = if value.is_nan() { 0.0 } else { value.clamp(0.0, 1.0) };
    min + (length.max(0.0) - min) * value
}

#[cfg(test)]
mod perf_tests {
    use super::*;
    use std::{hint::black_box, time::Instant};
    fn spec(blur: f32, spread: f32, color: Color) -> Shadow {
        Shadow {
            x: 0.0,
            y: 0.0,
            blur,
            spread,
            color,
            inset: false,
        }
    }
    #[test]
    fn over_rounds_to_the_nearest() {
        for a in 0..=255u32 {
            for d in 0..=255u32 {
                let s = a / 3;
                let c = s + (d * (255 - a) + 127) / 255;
                let got = over(u32::from_le_bytes([s as u8, 0, s as u8, a as u8]), u32::from_le_bytes([d as u8; 4])).to_le_bytes();
                let rest = (d * (255 - a) + 127) / 255;
                assert_eq!(got, [c as u8, rest as u8, c as u8, (a + rest) as u8], "{a} {d}");
            }
        }
    }
    /// Kept boxes and shadows against their paths.
    #[test]
    fn copies_look_like_the_paths() {
        let paper = || {
            let mut pm = Pixmap::new(300, 260).unwrap();
            pm.fill(tiny_skia::Color::from_rgba8(90, 160, 220, 255));
            pm
        };
        let off = |a: &Pixmap, b: &Pixmap| a.data().iter().zip(b.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        let mut cx = Ctx::default();
        for (w, h, rad, color, clip) in [
            (45.0, 45.0, Radius::all(22.5), Color { r: 90, g: 10, b: 250, a: 255 }, None),
            (45.0, 46.0, Radius::all(22.5), Color { r: 90, g: 10, b: 250, a: 255 }, None),
            (250.0, 200.0, Radius { tl: 4.0, tr: 17.5, br: 0.0, bl: 8.2 }, Color { r: 90, g: 10, b: 250, a: 255 }, None),
            (115.0, 45.0, Radius::all(14.0), Color { r: 255, g: 255, b: 255, a: 40 }, Some(RectF::new(30.0, 5.0, 40.0, 20.0))),
            (180.0, 120.0, Radius::all(14.0), Color { r: 255, g: 255, b: 255, a: 40 }, None),
            (3.0, 60.0, Radius::all(1.5), Color { r: 1, g: 200, b: 3, a: 128 }, None),
            (70.0, 20.0, Radius::all(0.0), Color { r: 1, g: 200, b: 3, a: 255 }, None),
        ] {
            let mut mask = Mask::new(300, 260).unwrap();
            if let Some(c) = clip {
                for y in c.y as usize..c.bottom() as usize {
                    mask.data_mut()[y * 300 + c.x as usize..y * 300 + c.right() as usize].fill(255);
                }
            }
            let r = RectF::new(20.0, 12.0, w, h);
            let (mut a, mut b) = (paper(), paper());
            let target = |pm| Target { pm, ox: 2.0, oy: 1.0, mask: clip.map(|_| &mask), clip };
            target(&mut a).fill(&rrect(r, rad).unwrap(), color, FillRule::Winding);
            target(&mut b).stamp(cx.paths.stamp(r, rad).unwrap(), r, color);
            assert!(off(&a, &b) <= 1, "{w}x{h}: {}", off(&a, &b));
        }
        assert_eq!(cx.paths.stamps.len(), 6, "boxes that only differ in size share theirs");
        let s = Shadow { y: 1.0, ..spec(7.0, 0.0, Color { r: 0, g: 0, b: 0, a: 130 }) };
        let (r, rad) = (RectF::new(20.0, 12.0, 90.0, 44.0), Radius::all(22.0));
        let (mut a, mut b) = (paper(), paper());
        let mut shadows = ShadowCache::default();
        let cut = shadows.outside(RectF::new(7.0, 6.0, r.w, r.h), rad, &s).unwrap();
        blit_integer(&mut a, cut, 13, 6);
        let mut pb = PathBuilder::new();
        push_rrect(&mut pb, RectF::new(13.0, 6.0, cut.width() as f32, cut.height() as f32), Radius::default());
        push_rrect(&mut pb, r, rad);
        let whole = ShadowCache::default().get(r.w, r.h, rad, &s).unwrap().clone();
        b.fill_path(&pb.finish().unwrap(), &pattern(&whole, 13.0, 6.0), FillRule::EvenOdd, Transform::identity(), None);
        assert!(off(&a, &b) <= 1, "shadow: {}", off(&a, &b));
    }
    /// A border from its corners against the path it was, to the bit, and only
    /// what is asked for of it.
    #[test]
    fn a_ring_is_its_path() {
        use super::super::Edges;
        let mut cx = Ctx::default();
        let mut seed = 7u32;
        let mut dice = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % n
        };
        let mut paper = Pixmap::new(400, 300).unwrap();
        for (i, p) in paper.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let a = [255, 180, 0, 90][i / 700 % 4];
            *p = [(i % 251) as u8, (i % 83) as u8, 9, 255].map(|v| v.min(a));
            p[3] = a;
        }
        let mut soft = 0;
        for case in 0..400 {
            let r = RectF::new(dice(60) as f32, dice(40) as f32, 1.0 + dice(330) as f32, 1.0 + dice(250) as f32);
            let one = dice(24) as f32 + [0.0, 0.5, 0.25][dice(3) as usize];
            let rad = if dice(3) == 0 { Radius { tl: one, tr: 0.0, br: dice(30) as f32, bl: 4.5 } } else { Radius::all(one) };
            let bw = if dice(4) == 0 { Edges { top: dice(3) as f32, right: 1.0, bottom: 0.0, left: dice(4) as f32 } } else { Edges::all([1.0, 2.0, 1.25][dice(3) as usize]) };
            let color = Color { r: dice(256) as u8, g: 200, b: dice(256) as u8, a: [255, 1 + dice(254) as u8][dice(2) as usize] };
            let clip = (dice(2) == 0).then(|| RectF::new(dice(300) as f32, dice(200) as f32, 1.0 + dice(90) as f32, 1.0 + dice(90) as f32));
            let rad = clamp_radius(rad, r.w, r.h);
            let (mut a, mut b) = (paper.clone(), paper.clone());
            fn target(pm: &mut Pixmap, clip: Option<RectF>) -> Target<'_> {
                Target { pm, ox: 0.0, oy: 0.0, mask: None, clip }
            }
            if let Some(p) = ring_path(r, rad, bw) {
                target(&mut a, None).fill(&p, color, FillRule::EvenOdd);
            }
            // What is out of the clip stays as it was.
            for (i, (a, was)) in a.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(paper.data().as_chunks::<4>().0).enumerate() {
                if clip.is_some_and(|c| !c.contains((i % 400) as f32, (i / 400) as f32)) {
                    *a = *was;
                }
            }
            target(&mut b, clip).ring(cx.paths.ring(r, rad, bw).unwrap(), r, color);
            let off = a.data().iter().zip(b.data()).filter(|(a, b)| a != b).count();
            soft += usize::from(off > 0);
            let most = a.data().iter().zip(b.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            // A curve far from the corner of the picture is a hair elsewhere
            // than the same one beside it.
            assert!(most <= 16 && off <= 32, "case {case}: {r:?} {rad:?} {bw:?} {color:?} {clip:?}: {off} bytes, by {most} at most");
        }
        println!("{soft} of 400 with a pixel that is not the same");
        assert!(soft <= 8);
    }
    #[test]
    fn nine_slice_matches_full_blur() {
        let mut maximum = 0;
        for (w, h) in [(17, 11), (180, 151), (461, 731)] {
            for rad in [
                Radius::all(0.0),
                Radius::all(13.4),
                Radius {
                    tl: 4.0,
                    tr: 17.0,
                    br: 0.0,
                    bl: 8.0,
                },
            ] {
                for (blur, spread) in [(1.0, 0.0), (5.0, 0.0), (12.0, 3.0)] {
                    for color in [Color::rgba(0, 0, 0, 153), Color::rgba(27, 143, 218, 179)] {
                        let s = spec(blur, spread, color);
                        let old = whole(&s, rad, w, h);
                        let mut cache = ShadowCache::default();
                        let new = cache.get(w as f32, h as f32, rad, &s).unwrap();
                        let diff = old
                            .data()
                            .iter()
                            .zip(new.data())
                            .map(|(a, b)| a.abs_diff(*b))
                            .max()
                            .unwrap();
                        maximum = maximum.max(diff);
                        assert!(
                            diff <= 1,
                            "{w}x{h} {rad:?} blur={blur} spread={spread}: diff={diff}"
                        );
                    }
                }
            }
        }
        println!("shadow full/nine-slice max channel diff={maximum}");
    }
    #[test]
    fn a_frame_from_its_corners_is_the_shadow_of_the_whole_box() {
        let mut most = 0;
        for (x, y, w, h) in [(40.0, 30.0, 700.0, 500.0), (40.4, 29.7, 612.5, 433.25)] {
            for (blur, spread) in [(11.0, 0.0), (1.0, 1.0), (30.0, 2.0)] {
                for color in [Color::rgba(16, 20, 32, 52), Color::rgba(0, 0, 0, 160)] {
                    let s = Shadow { y: 3.0, ..spec(blur, spread, color) };
                    let (r, rad) = (RectF::new(x, y, w, h), Radius::all(25.0));
                    let ext = blur + spread;
                    let (sx, sy) = ((r.x + s.x - ext).round(), (r.y + s.y - ext).round());
                    let paper = || {
                        let mut p = Pixmap::new(800, 600).unwrap();
                        p.fill(tiny_skia::Color::from_rgba8(180, 200, 220, 255));
                        p
                    };
                    let (mut a, mut b) = (paper(), paper());
                    let mut cache = ShadowCache::default();
                    let (tile, size) = cache.corners(RectF::new(r.x - sx, r.y - sy, w, h), rad, &s).unwrap();
                    Target { pm: &mut a, ox: 0.0, oy: 0.0, mask: None, clip: None }.frame(tile, (sx, sy), size);
                    let whole = whole(&s, rad, w.round() as u32, h.round() as u32);
                    assert_eq!((whole.width() as i32, whole.height() as i32), size);
                    let mut pb = PathBuilder::new();
                    push_rrect(&mut pb, RectF::new(sx, sy, whole.width() as f32, whole.height() as f32), Radius::default());
                    push_rrect(&mut pb, r, rad);
                    b.fill_path(&pb.finish().unwrap(), &pattern(&whole, sx, sy), FillRule::EvenOdd, Transform::identity(), None);
                    // The box goes over them: what is under it is nobody's.
                    for p in [&mut a, &mut b] {
                        p.fill_path(&rrect(r, rad).unwrap(), &solid(Color::rgb(16, 18, 20)), FillRule::Winding, Transform::identity(), None);
                    }
                    let off = || a.data().iter().zip(b.data()).map(|(a, b)| a.abs_diff(*b));
                    most = most.max(off().max().unwrap());
                    // At the round corners a path this big and a small one may be
                    // a step of their soft edge apart (1/16), in a few pixels; all
                    // along an edge that is not on whole pixels.
                    let (step, soft) = (2 + color.a / 16, off().filter(|d| *d > 2).count() / 3);
                    assert!(most <= step.max(12) && off().all(|d| d <= step) && (soft <= 160 || x.fract() != 0.0), "{x} {y} {w}x{h} blur {blur} {spread} {color:?}: {most} off, {soft} px");
                }
            }
        }
        println!("frame from corners: {most} off at most");
    }
    /// The shadow of a box blurred all of it, without corners nor repeating.
    fn whole(s: &Shadow, rad: Radius, w: u32, h: u32) -> Pixmap {
        let c = Shape::of(rad, s).cover(w, h).unwrap();
        c.tinted(c.w as u32, c.h as u32, 0, s.color).unwrap()
    }
    /// A change of theme had the shadow of every open panel blurred again, all of
    /// it: 100 ms each. It was only drawn from its corners if it was black, and the
    /// ones of the pieces are not (`notch::kit::shadows`).
    #[test]
    fn another_color_and_another_size_blur_nothing() {
        let mut cache = ShadowCache::default();
        let mut paint = |color, w: f32, h: f32| {
            let s = spec(11.0, 0.0, color);
            cache.corners(RectF::new(11.0, 11.0, w, h), Radius::all(25.0), &s).unwrap();
            cache.end_frame();
            cache.blurred
        };
        assert_eq!(paint(Color::rgba(16, 20, 32, 52), 1220.0, 1000.0), 1);
        assert_eq!(paint(Color::rgba(0, 0, 0, 90), 1220.0, 1000.0), 1, "another color");
        assert_eq!(paint(Color::rgba(200, 20, 90, 255), 1561.0, 700.0), 1, "and another size");
        for i in 0..200u8 {
            assert_eq!(paint(Color::rgba(i, 20, 32, 52), 1220.0, 1000.0), 1, "a color that is being chosen");
        }
        assert!(cache.expanded.iter().all(|e| e.3.width() < 256 && e.3.height() < 256), "nothing as big as the panel");
    }
    /// Blurring how much there is and tinting it is what blurring the color was,
    /// without what each pass of it rounded down.
    #[test]
    fn a_tinted_shadow_is_the_one_of_its_color_blurred() {
        for color in [Color::rgba(16, 20, 32, 52), Color::rgba(0, 0, 0, 90), Color::rgba(27, 143, 218, 179)] {
            let (s, rad) = (spec(11.0, 1.0, color), Radius::all(25.0));
            let new = whole(&s, rad, 160, 120);
            let mut old = Pixmap::new(new.width(), new.height()).unwrap();
            old.fill_path(&rrect(RectF::new(11.0, 11.0, 162.0, 122.0), Radius::all(26.0)).unwrap(), &solid(color), FillRule::Winding, Transform::identity(), None);
            blur(&mut old, 11.0);
            let off = |a: &Pixmap, b: &Pixmap| a.data().iter().zip(b.data()).map(|(a, b)| i16::from(*a) - i16::from(*b)).fold((0, 0), |(lo, hi), d| (lo.min(d), hi.max(d)));
            let (lo, hi) = off(&new, &old);
            assert!(lo >= -1 && hi <= 6, "{color:?}: {lo} to {hi} levels");
        }
    }
    #[test]
    #[ignore = "microbenchmark: run in release with --ignored --nocapture"]
    fn bench_shadows() {
        let (rad, mut cache) = (Radius::all(20.0), ShadowCache::default());
        let t = Instant::now();
        for i in 0..40 {
            black_box(whole(&spec(16.0, 0.0, Color::rgba(0, 0, 0, 153)), rad, 640 + i, 900));
        }
        let old = t.elapsed();
        let t = Instant::now();
        for i in 0..40u8 {
            let s = spec(16.0, 0.0, Color::rgba(i, 0, 0, 153));
            black_box(cache.corners(RectF::new(16.0, 16.0, 640.0 + f32::from(i), 900.0), rad, &s));
        }
        println!("shadow of 40 sizes and colors: blurred whole {old:?}, from corners {:?}", t.elapsed());
    }
}

#[cfg(test)]
mod blit_tests {
    use super::*;
    use std::{hint::black_box, time::Instant};
    fn random_pixmap(w: u32, h: u32, seed: u32) -> Pixmap {
        let mut p = Pixmap::new(w, h).unwrap();
        let mut rng = seed;
        for px in p.data_mut().as_chunks_mut::<4>().0 {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            let a = rng as u8;
            *px = [
                ((rng >> 8) as u8).min(a),
                ((rng >> 16) as u8).min(a),
                ((rng >> 24) as u8).min(a),
                a,
            ];
        }
        p
    }
    #[test]
    fn integer_blit_matches_skia() {
        let src = random_pixmap(259, 67, 123456);
        for (x, y) in [(0, 0), (-71, -11), (17, 23), (290, 90), (-1000, 0)] {
            let mut a = random_pixmap(301, 99, 9876);
            let mut b = a.clone();
            a.draw_pixmap(
                x,
                y,
                src.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
            blit_integer(&mut b, &src, x, y);
            assert_eq!(a.data(), b.data(), "offset {x},{y}");
        }
    }
    /// What fades is mixed as the pipeline of tiny-skia does it.
    #[test]
    fn a_faded_blit_is_the_one_of_skia() {
        let src = random_pixmap(259, 67, 4321);
        for opacity in [0.01, 0.25, 0.5, 0.77, 0.996] {
            let mut a = random_pixmap(301, 99, 9876);
            let mut b = a.clone();
            a.draw_pixmap(17, -9, src.as_ref(), &PixmapPaint { opacity, ..PixmapPaint::default() }, Transform::identity(), None);
            Target { pm: &mut b, ox: 0.0, oy: 0.0, mask: None, clip: None }.draw(&src, 17.0, -9.0, opacity);
            let off = a.data().iter().zip(b.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(off <= 2, "{opacity}: {off}");
        }
    }
    /// A clip scrolled entirely off the top/left (negative right/bottom)
    /// used to wrap to a huge usize and index out of the source.
    #[test]
    fn integer_blit_with_a_clip_off_the_canvas_draws_nothing() {
        let src = random_pixmap(65, 12, 7);
        let mut dst = random_pixmap(200, 150, 8);
        let before = dst.clone();
        for (x, y, clip) in [
            (-246, 68, RectF::new(-121.1, -42.0, 25.2, 6.3)),
            (10, -40, RectF::new(0.0, -90.0, 100.0, 20.0)),
            (-80, -30, RectF::new(-300.0, -300.0, 100.0, 100.0)),
        ] {
            blit_integer_clipped(&mut dst, &src, x, y, Some(clip));
        }
        assert_eq!(dst.data(), before.data());
        // Partly visible clips still draw the overlap.
        blit_integer_clipped(&mut dst, &src, -10, -4, Some(RectF::new(-50.0, -50.0, 60.0, 60.0)));
        assert_ne!(dst.data(), before.data());
    }
    #[test]
    #[ignore = "microbenchmark: run in release with --ignored --nocapture"]
    fn bench_integer_blit() {
        let mut src = random_pixmap(700, 800, 1234);
        // Typical scroll layer: mostly transparent, with opaque row content.
        for (i, px) in src.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
            if i % 5 < 3 {
                *px = [0; 4];
            } else if i % 5 == 3 {
                *px = [71, 113, 201, 255];
            }
        }
        let mut dst = Pixmap::new(900, 1000).unwrap();
        let t = Instant::now();
        for _ in 0..100 {
            dst.draw_pixmap(
                17,
                23,
                black_box(src.as_ref()),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
        }
        let old = t.elapsed();
        let t = Instant::now();
        for _ in 0..100 {
            blit_integer(black_box(&mut dst), black_box(&src), 17, 23);
        }
        let new = t.elapsed();
        println!(
            "integer blit: skia={old:?}, direct={new:?}, speedup={:.2}x",
            old.as_secs_f64() / new.as_secs_f64()
        );
    }
}
