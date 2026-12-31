//! What the canvas shows: the framed image previewed at a few megapixels
//! (at full size once it is zoomed past that), placed by the zoom and pan,
//! with the annotations and the editing overlays (selection, crop, text
//! cursor) drawn on top at screen resolution. The expensive layers are
//! cached, and any piece of the canvas can be painted alone.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use tiny_skia::{Pixmap, Transform};

use super::annot::{self, Annot};
use super::censor::Under;
use super::frame::{self, Balance, FrameCfg, Geom, Pill, Rgba, R};
use super::overlay::Overlay;
use super::pixels;

/// The preview never goes over this many pixels.
const PREVIEW_PX: f32 = 2_500_000.0;
/// Empty space around the image at "fit", in logical pixels.
pub const MARGIN: f32 = 24.0;
/// Room kept at the bottom of the canvas for the floating tools, in logical
/// pixels, so the picture doesn't move when their options change.
pub const DOCK: f32 = 128.0;
pub const ZOOM_MIN: f32 = 0.25;
/// Screen pixels a small picture's pixel takes at most at "fit".
const FIT_MAX: f32 = 2.0;
/// The same for the closest zoom.
const CLOSEST: f32 = 16.0;

/// A number for a picture, to tell it from any other.
pub fn new_id() -> u64 {
    static N: AtomicU64 = AtomicU64::new(1);
    N.fetch_add(1, Ordering::Relaxed)
}

/// Frame pixels to canvas pixels: `canvas = frame * s + o`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub s: f32,
    pub ox: f32,
    pub oy: f32,
}

/// The canvas a view is for: its size, and `MARGIN` and `DOCK` in its pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    pub w: f32,
    pub h: f32,
    pub margin: f32,
    pub dock: f32,
}

impl Room {
    pub fn new(w: f32, h: f32, ui: f32) -> Self {
        Self { w, h, margin: MARGIN * ui, dock: DOCK * ui }
    }

    /// The scale that shows all of `shown`.
    pub fn fit(&self, shown: R) -> f32 {
        let w = (self.w - 2.0 * self.margin).max(1.0) / shown.w.max(1.0);
        let h = (self.h - self.margin - self.dock).max(1.0) / shown.h.max(1.0);
        w.min(h).min(FIT_MAX)
    }

    pub fn zoom_max(&self, shown: R) -> f32 {
        (CLOSEST / self.fit(shown)).max(4.0)
    }
}

impl View {
    /// `shown` (frame pixels) fit in `room`, times `zoom`, moved by `pan`
    /// canvas pixels.
    pub fn fit(room: Room, shown: R, zoom: f32, pan: (f32, f32)) -> View {
        let s = room.fit(shown) * zoom;
        let cy = room.margin + (room.h - room.margin - room.dock) / 2.0;
        View { s, ox: room.w / 2.0 - shown.cx() * s + pan.0, oy: cy - shown.cy() * s + pan.1 }
    }
    /// Its picture starts on a whole pixel: sharp at 1:1.
    pub fn snapped(self, shown: R) -> View {
        let (x, y) = self.to_canvas(shown.x, shown.y);
        View { ox: self.ox + x.round() - x, oy: self.oy + y.round() - y, ..self }
    }
    pub fn to_canvas(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.s + self.ox, y * self.s + self.oy)
    }
    pub fn rect(&self, r: R) -> R {
        R::new(r.x * self.s + self.ox, r.y * self.s + self.oy, r.w * self.s, r.h * self.s)
    }
    pub fn to_frame(&self, x: f32, y: f32) -> (f32, f32) {
        ((x - self.ox) / self.s, (y - self.oy) / self.s)
    }
    pub fn transform(&self) -> Transform {
        Transform::from_row(self.s, 0.0, 0.0, self.s, self.ox, self.oy)
    }
}

/// Preview scale of an image `w`x`h`.
pub fn preview_scale(w: f32, h: f32) -> f32 {
    (PREVIEW_PX / (w * h).max(1.0)).sqrt().min(1.0)
}

/// Everything a canvas picture depends on (a snapshot of the editor).
#[derive(Clone)]
pub struct Job {
    /// The turned image at full resolution and its number.
    pub src: Arc<Pixmap>,
    pub src_id: u64,
    pub frame: FrameCfg,
    pub bal: Option<Balance>,
    pub pill: Option<Arc<Pill>>,
    pub geom: Geom,
    /// Frame pixels to show (the crop, or the whole frame).
    pub shown: R,
    pub view: View,
    /// Device pixels per logical pixel.
    pub ui_scale: f32,
    pub annots: Arc<Vec<Annot>>,
    pub overlay: Overlay,
    pub backdrop: Rgba,
    pub accent: Rgba,
    /// Corner radius of the canvas (device pixels) and the color around it; with no alpha, nothing.
    pub round: (f32, Rgba),
}

impl Job {
    /// Annotation (image) coordinates to frame pixels.
    pub fn doc_to_frame(&self) -> Transform {
        Transform::from_translate(self.geom.content.cx(), self.geom.content.cy())
    }
}

#[derive(Clone, PartialEq)]
struct Key {
    src: u64,
    frame: FrameCfg,
    geom: Geom,
    pill: Option<String>,
    p: f32,
}

/// The framed image at scale `key.p`.
struct Base {
    id: u64,
    key: Key,
    pm: Pixmap,
    /// See-through pixels (only a bare picture has them: a lasso capture).
    clear: bool,
}

/// A base on its backdrop for one view and canvas size.
struct Placed {
    base: u64,
    view: View,
    backdrop: Rgba,
    pm: Arc<Pixmap>,
}

#[derive(Default)]
pub struct Cache {
    /// The image at the preview scale.
    source: Option<(u64, (u32, u32), Arc<Pixmap>)>,
    preview: Option<Arc<Base>>,
    full: Option<Arc<Base>>,
    /// A thread is making `full`.
    making: bool,
    /// Wait for `full` instead (pictures of the editor, tests).
    pub wait: bool,
    placed: Option<Placed>,
    /// Size of the last canvas painted (device pixels).
    pub size: (u32, u32),
}

fn lock(c: &Mutex<Cache>) -> MutexGuard<'_, Cache> {
    c.lock().unwrap_or_else(|e| e.into_inner())
}

fn key(job: &Job, p: f32) -> Key {
    Key { src: job.src_id, frame: job.frame.clone(), geom: job.geom, pill: job.pill.as_ref().map(|p| p.text.clone()), p }
}

fn make(job: &Job, src: &Pixmap, key: Key) -> Option<Arc<Base>> {
    let pm = frame::render(src, &job.geom, key.p, &job.frame, job.bal.as_ref(), job.pill.as_deref())?;
    let clear = !job.frame.framed() && pm.pixels().iter().any(|p| p.alpha() < 255);
    Some(Arc::new(Base { id: new_id(), key, pm, clear }))
}

/// The base to draw `job` from.
fn base(cache: &Arc<Mutex<Cache>>, job: &Job) -> Option<Arc<Base>> {
    let mut c = lock(cache);
    let p = preview_scale(job.geom.w, job.geom.h);
    if job.view.s > p * 1.01 && p < 1.0 {
        let want = key(job, 1.0);
        if let Some(b) = c.full.as_ref().filter(|b| b.key == want) {
            return Some(b.clone());
        }
        if c.wait {
            let b = make(job, &job.src, want)?;
            c.full = Some(b.clone());
            return Some(b);
        }
        // Meanwhile, the preview.
        if !c.making {
            c.making = true;
            let (cache, job) = (cache.clone(), job.clone());
            std::thread::spawn(move || {
                let b = make(&job, &job.src, want);
                let mut c = lock(&cache);
                c.making = false;
                c.full = b;
                drop(c);
                super::wake();
            });
        }
    }
    let want = key(job, p);
    if let Some(b) = c.preview.as_ref().filter(|b| b.key == want) {
        return Some(b.clone());
    }
    let size = frame::sized(job.geom.content, p);
    let src = match &c.source {
        Some((id, s, pm)) if *id == job.src_id && *s == size => pm.clone(),
        _ if size == (job.src.width(), job.src.height()) => job.src.clone(),
        _ => {
            let pm = Arc::new(pixels::resize(&job.src, size.0, size.1));
            c.source = Some((job.src_id, size, pm.clone()));
            pm
        }
    };
    let b = make(job, &src, want)?;
    c.preview = Some(b.clone());
    Some(b)
}

/// Make what the first picture needs ahead of it, on another thread.
pub fn warm(cache: Arc<Mutex<Cache>>, mut job: Job) {
    job.view.s = 0.0;
    std::thread::spawn(move || base(&cache, &job));
}

/// A grey checkerboard inside `r`, for see-through pixels.
fn checker(pm: &mut Pixmap, r: R, cell: f32) {
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    let (x0, y0) = (r.x.round().clamp(0.0, w) as usize, r.y.round().clamp(0.0, h) as usize);
    let (x1, y1) = ((r.x + r.w).round().clamp(0.0, w) as usize, (r.y + r.h).round().clamp(0.0, h) as usize);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let stride = pm.width() as usize * 4;
    let at = |v: usize, from: f32| ((v as f32 - from) / cell.max(2.0)).floor() as i64;
    let odd: Vec<bool> = (x0..x1).map(|x| at(x, r.x) & 1 == 1).collect();
    pixels::bands(&mut pm.data_mut()[y0 * stride..y1 * stride], stride, |first, band| {
        for (i, row) in band.chunks_exact_mut(stride).enumerate() {
            let flip = at(y0 + first + i, r.y) & 1 == 1;
            for (o, odd) in row[x0 * 4..x1 * 4].as_chunks_mut::<4>().0.iter_mut().zip(&odd) {
                *o = if odd ^ flip { [0x99, 0x99, 0x99, 255] } else { [0xcc, 0xcc, 0xcc, 255] };
            }
        }
    });
}

/// The base layer placed for the job's view on a `w`x`h` canvas.
fn placed(cache: &Mutex<Cache>, job: &Job, base: &Base, w: u32, h: u32) -> Option<Arc<Pixmap>> {
    let mut c = lock(cache);
    c.size = (w, h);
    let old = c.placed.take();
    if let Some(p) = old.as_ref().filter(|p| {
        p.base == base.id && p.view == job.view && p.backdrop == job.backdrop && (p.pm.width(), p.pm.height()) == (w, h)
    }) {
        let pm = p.pm.clone();
        c.placed = old;
        return Some(pm);
    }
    // Zooming makes one of these per frame: reuse the last one.
    let mut pm = match old.and_then(|p| Arc::try_unwrap(p.pm).ok()).filter(|p| (p.width(), p.height()) == (w, h)) {
        Some(pm) => pm,
        None => Pixmap::new(w.max(1), h.max(1))?,
    };
    pm.fill(frame::sk_color(job.backdrop));
    let (s, p) = (job.view.s, base.key.p);
    if base.clear {
        let on = job.view.rect(R::new(0.0, 0.0, base.pm.width() as f32 / p, base.pm.height() as f32 / p));
        checker(&mut pm, on, 8.0 * job.ui_scale);
    }
    // At 1:1 to the bit, whatever the divisions left.
    let k = if (s / p - 1.0).abs() < 1e-4 { 1.0 } else { s / p };
    pixels::place(&mut pm, &base.pm, (k, k), (job.view.ox, job.view.oy));
    let pm = Arc::new(pm);
    c.placed = Some(Placed { base: base.id, view: job.view, backdrop: job.backdrop, pm: pm.clone() });
    Some(pm)
}

/// The piece `[x, y, w, h]` of the canvas picture for `job` at `size`
/// device pixels.
pub fn draw(cache: &Arc<Mutex<Cache>>, job: &Job, (cw, ch): (u32, u32), [x, y, w, h]: [u32; 4]) -> Option<Pixmap> {
    let base = base(cache, job)?;
    let placed = placed(cache, job, &base, cw, ch)?;
    let mut pm = Pixmap::new(w.max(1), h.max(1))?;
    let (row, stride) = (cw as usize * 4, w as usize * 4);
    let from = placed.data();
    pixels::bands(pm.data_mut(), stride, |first, band| {
        for (i, out) in band.chunks_exact_mut(stride).enumerate() {
            let at = (y as usize + first + i) * row + x as usize * 4;
            if let Some(line) = from.get(at..at + stride) {
                out.copy_from_slice(line);
            }
        }
    });
    drop(placed);
    // The canvas seen from this piece.
    let view = View { ox: job.view.ox - x as f32, oy: job.view.oy - y as f32, ..job.view };
    let t = view.transform().pre_concat(job.doc_to_frame());
    let unit = frame::unit(job.geom.content.w, job.geom.content.h);
    let p = base.key.p;
    let under = Under { pm: &base.pm, t: Transform::from_scale(p, p).pre_concat(job.doc_to_frame()), id: base.id };
    let clip = R::new(-t.tx / t.sx, -t.ty / t.sy, w as f32 / t.sx, h as f32 / t.sy);
    annot::draw_all(&mut pm, &job.annots, t, unit, Some(&under), Some(clip));
    if !job.annots.is_empty() || job.shown != R::new(0.0, 0.0, job.geom.w, job.geom.h) {
        outside(&mut pm, view.rect(job.shown), job.backdrop);
    }
    super::overlay::draw(&mut pm, job, view);
    round_corners(&mut pm, (cw, ch), (x, y), job.round.0, job.round.1);
    Some(pm)
}

/// Paint `color` around `r`: what the crop or the frame leaves out.
fn outside(pm: &mut Pixmap, r: R, color: Rgba) {
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    let (x0, y0) = (r.x.round().clamp(0.0, w), r.y.round().clamp(0.0, h));
    let (x1, y1) = ((r.x + r.w).round().clamp(x0, w), (r.y + r.h).round().clamp(y0, h));
    let mut paint = frame::paint(color);
    paint.anti_alias = false;
    for (x, y, w, h) in [(0.0, 0.0, w, y0), (0.0, y1, w, h - y1), (0.0, y0, x0, y1 - y0), (x1, y0, w - x1, y1 - y0)] {
        if w > 0.0 && h > 0.0 {
            if let Some(r) = tiny_skia::Rect::from_xywh(x, y, w, h) {
                pm.fill_rect(r, &paint, Transform::identity(), None);
            }
        }
    }
}

/// Paint `color` outside the rounded corners of a canvas of `size` pixels;
/// `pm` is the piece of it at `at`.
fn round_corners(pm: &mut Pixmap, size: (u32, u32), at: (u32, u32), radius: f32, color: Rgba) {
    let r = radius.min(size.0.min(size.1) as f32 / 2.0);
    let n = r.ceil() as u32;
    if n == 0 {
        return;
    }
    let (w, h) = (pm.width(), pm.height());
    let ends = |from: u32, len: u32, size: u32| {
        let hit = move |v: &u32| *v + from < n || *v + from >= size - n;
        (0..len).filter(hit).collect::<Vec<_>>()
    };
    let (xs, ys) = (ends(at.0, w, size.0), ends(at.1, h, size.1));
    let into = |v: u32, size: u32| {
        let c = v as f32 + 0.5;
        (r - c).max(c - (size as f32 - r)).max(0.0)
    };
    let data = pm.data_mut();
    for y in ys {
        let dy = into(y + at.1, size.1);
        for x in &xs {
            let dx = into(x + at.0, size.0);
            let k = ((dx * dx + dy * dy).sqrt() - r + 0.5).clamp(0.0, 1.0);
            if k > 0.0 {
                let i = ((y * w + x) * 4) as usize;
                // (A color is opaque: its alpha is the one there is.)
                for (o, c) in data[i..i + 4].iter_mut().zip(color) {
                    *o = (*o as f32 + (c as f32 - *o as f32) * k + 0.5) as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On glass there is nothing in the corners of the canvas, and it is all there in the rest.
    #[test]
    fn its_corners_are_cut_or_painted() {
        let full = || {
            let mut pm = Pixmap::new(60, 40).unwrap();
            pm.fill(tiny_skia::Color::WHITE);
            pm
        };
        let px = |pm: &Pixmap, x: usize, y: usize| pm.data()[(y * 60 + x) * 4..][..4].to_vec();
        let (mut cut, mut painted) = (full(), full());
        round_corners(&mut cut, (60, 40), (0, 0), 12.0, [0; 4]);
        round_corners(&mut painted, (60, 40), (0, 0), 12.0, [10, 20, 30, 255]);
        for (x, y) in [(0, 0), (59, 0), (0, 39), (59, 39)] {
            assert_eq!((px(&cut, x, y), px(&painted, x, y)), (vec![0; 4], vec![10, 20, 30, 255]));
        }
        assert_eq!((px(&cut, 30, 0), px(&cut, 0, 20), px(&painted, 30, 20)), (vec![255; 4], vec![255; 4], vec![255; 4]));
        // (Its colors have the alpha in them all along the edge.)
        assert!(cut.pixels().iter().all(|p| p.red() <= p.alpha()));
        assert!(painted.pixels().iter().all(|p| p.alpha() == 255));
    }

    #[test]
    fn fit_centers_and_zoom_scales() {
        let shown = R::new(0.0, 0.0, 200.0, 100.0);
        let room = Room { w: 340.0, h: 230.0, margin: 20.0, dock: 60.0 };
        let v = View::fit(room, shown, 1.0, (0.0, 0.0));
        assert_eq!(v.s, 1.5);
        assert_eq!(v.to_canvas(0.0, 0.0), (20.0, 20.0));
        assert_eq!(v.to_canvas(100.0, 50.0), (170.0, 95.0));
        let z = View::fit(room, shown, 2.0, (10.0, 0.0));
        assert_eq!(z.to_canvas(100.0, 50.0), (180.0, 95.0));
        let (x, y) = z.to_frame(180.0, 95.0);
        assert!((x - 100.0).abs() < 1e-4 && (y - 50.0).abs() < 1e-4);
        // A tiny picture isn't blown up to fill the canvas.
        assert_eq!(room.fit(R::new(0.0, 0.0, 10.0, 10.0)), FIT_MAX);
    }
}
