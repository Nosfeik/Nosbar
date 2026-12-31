//! UI engine. `element` is the declarative API (contract); everything else
//! in this module is the engine and is free to change.

pub mod element;
pub mod glass;
pub mod icon_motion;
pub mod icons;

pub mod rows;
pub mod scale;
pub mod shape;

pub mod transition;
pub mod tween;

mod crew;
mod damage;
mod edit;
mod field;
pub mod frames;
mod hash;
mod images;
mod keys;
mod layout;
mod markdown;
mod morph;
pub(crate) mod paint;
mod press;
mod recolor;
mod slide;
pub(crate) mod state;
mod style;
mod text;
mod textarea;
mod tooltip;
mod wayland;
mod x11;

#[cfg(test)]
mod tests;
/// "Nothing moves" probes for the views' tests (`views::stability`).
#[cfg(test)]
pub mod probe;
/// What a view loses at a scale (`views::notch::scales`).
#[cfg(test)]
pub mod fit;
/// What a frame of a view costs (`views::settings_bench`).
#[cfg(test)]
pub mod bench;
#[cfg(test)]
pub use hash::frame_hash;
#[cfg(test)]
pub use press::{acts_on, Acts};

pub use element::*;
pub use layout::{center_slot, child_at, child_count, element_at, keyed_mut, RectF};
pub use scale::{give, whole, within};
#[cfg(test)]
pub use text::has_glyph;
#[cfg(test)]
pub use tooltip::{condensed as tip_condensed, element as tip};
pub use text::has_nerd;
pub use transition::{Side, Transition};

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

/// Whether translucent pixels reach the screen: always on Wayland, only with
/// a compositor on X11 (without one the engine shapes them away).
static TRANSLUCENT: AtomicBool = AtomicBool::new(true);

pub fn translucent() -> bool {
    TRANSLUCENT.load(Ordering::Relaxed)
}

pub(crate) fn set_translucent(on: bool) {
    TRANSLUCENT.store(on, Ordering::Relaxed);
}

/// When a frame was handed to the screen last, ms since the first one that asked.
static MOVED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn since_start() -> std::time::Duration {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed()
}
/// A frame goes to the screen.
pub(crate) fn moved() {
    MOVED.store(since_start().as_millis() as u64, Ordering::Relaxed);
}
/// How long nothing has changed on the screen, from any thread: who has something long to do
/// that a frame would wait for waits for that.
pub(crate) fn still_for() -> std::time::Duration {
    since_start().saturating_sub(std::time::Duration::from_millis(MOVED.load(Ordering::Relaxed)))
}

/// Make freed pictures leave the process: glibc learns to keep blocks as big
/// as the biggest one freed, and a decoded wallpaper teaches it to keep every
/// canvas. Call it before any thread starts.
pub fn tune_heap() {
    #[cfg(target_env = "gnu")]
    // SAFETY: plain libc calls, no pointers involved.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 256 * 1024);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 512 * 1024);
        libc::mallopt(libc::M_ARENA_MAX, 2);
    }
}

thread_local! {
    /// Shared fonts/images/shadow caches for offscreen rendering.
    static OFFSCREEN: RefCell<Option<layout::Ctx>> = const { RefCell::new(None) };
}

fn render_pixmap<M>(
    el: &Element<M>,
    w: u32,
    h: u32,
    pointer: Option<(f32, f32)>,
) -> Result<tiny_skia::Pixmap, String> {
    OFFSCREEN.with(|c| {
        let mut c = c.borrow_mut();
        let cx = c.get_or_insert_with(layout::Ctx::default);
        let mut vs = state::ViewState::default();
        let node = layout::Layouter::new(cx, &vs).layout(el, w as f32, h as f32);
        if let Some((x, y)) = pointer {
            vs.hover = layout::hit_test(&node, x, y);
        }
        // Hover styles may change sizes: lay out again with the hover state.
        let node = layout::Layouter::new(cx, &vs).layout(el, w as f32, h as f32);
        let mut pm = tiny_skia::Pixmap::new(w.max(1), h.max(1)).ok_or("bad size")?;
        paint::Painter::new(cx, &vs).paint_root(el, &node, &mut pm);
        cx.end_frame();
        Ok(pm)
    })
}

/// A rounded rectangle at the origin, for what a `canvas` paints.
pub fn rrect(w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    paint::rrect(layout::RectF::new(0.0, 0.0, w, h), Radius::all(r))
}

/// `el` as it takes room, without what it says: a copy to scale.
fn bare<M>(el: &Element<M>) -> Element<()> {
    let of = |e: &Option<Box<Element<M>>>| e.as_ref().map(|e| Box::new(bare(e)));
    let kind = match &el.kind {
        Kind::Box { dir, spacing, homogeneous, children } => {
            Kind::Box { dir: *dir, spacing: *spacing, homogeneous: *homogeneous, children: children.iter().map(bare).collect() }
        }
        Kind::CenterBox { dir, start, center, end, halfway } => {
            Kind::CenterBox { dir: *dir, start: of(start), center: of(center), end: of(end), halfway: *halfway }
        }
        Kind::Overlay { children } => Kind::Overlay { children: children.iter().map(bare).collect() },
        Kind::Text { text, ellipsize, wrap, angle, limit_chars } => {
            Kind::Text { text: text.clone(), ellipsize: *ellipsize, wrap: *wrap, angle: *angle, limit_chars: *limit_chars }
        }
        Kind::Image { path, cover } => Kind::Image { path: path.clone(), cover: *cover },
        Kind::Icon { name, size } => Kind::Icon { name: name.clone(), size: *size },
        Kind::Slider { value, dir, track, fill, knob, grip, thickness, .. } => {
            Kind::Slider { value: *value, dir: *dir, on_change: None, track: *track, fill: *fill, knob: *knob, grip: *grip, thickness: *thickness }
        }
        Kind::Ring { value, thickness, track, fill, child } => Kind::Ring { value: *value, thickness: *thickness, track: *track, fill: *fill, child: of(child) },
        Kind::Progress { value, dir, track, fill, thickness } => Kind::Progress { value: *value, dir: *dir, track: *track, fill: *fill, thickness: *thickness },
        Kind::Input { key, value, placeholder, autofocus, masked, .. } => Kind::Input {
            key: key.clone(),
            value: value.clone(),
            placeholder: placeholder.clone(),
            on_change: Arc::new(|_| ()),
            on_submit: None,
            autofocus: *autofocus,
            masked: *masked,
        },
        Kind::Scroll { key, child, bar } => Kind::Scroll { key: key.clone(), child: Box::new(bare(child)), bar: *bar },
        // They take what they are given.
        Kind::TextArea { .. } | Kind::Canvas { .. } | Kind::Spacer => Kind::Spacer,
    };
    let mut out = Element::new(kind).style(el.style.clone());
    (out.halign, out.valign, out.expand, out.visible) = (el.halign, el.valign, el.expand, el.visible);
    (out.clips, out.key) = (el.clips, el.key.clone());
    out
}

/// `f` with a layouter at the scale of the window being viewed, that scale
/// and `el` in its pixels. What a view measures or looks for is as it will be
/// drawn: a letter is not as wide on another screen, and each length rounds
/// on its own.
fn at_scale<M, R>(el: &Element<M>, f: impl FnOnce(&mut layout::Layouter, &Element<()>, scale::Scale) -> R) -> R {
    let scale = scale::global();
    let mut el = bare(el);
    scale.element(&mut el);
    OFFSCREEN.with(|c| {
        let mut c = c.borrow_mut();
        let cx = c.get_or_insert_with(layout::Ctx::default);
        let old = std::mem::replace(&mut cx.scale, scale);
        let vs = state::ViewState::default();
        let out = f(&mut layout::Layouter::new(cx, &vs), &el, scale);
        cx.scale = old;
        cx.measured();
        out
    })
}

/// What the app measures from now on is with the words of the engine, or (`false`) no more: a
/// view that measures its texts leaves them shaped for its layout, and finds the ones there are.
/// Each had its own, and what was new in a page was shaped twice.
pub(crate) fn lend_words(text: &mut text::TextEngine, lent: bool) {
    OFFSCREEN.with(|c| {
        let mut c = c.borrow_mut();
        std::mem::swap(&mut c.get_or_insert_with(layout::Ctx::default).text, text);
        if let Some(cx) = c.as_mut() {
            cx.text.lent = lent;
        }
    });
    text.lent = false;
}

/// Logical border box `(x, y, w, h)` of the first element keyed `key` when
/// `el` is laid out in a `w`x`h` canvas (popups anchored to a bar button).
pub fn locate<M>(el: &Element<M>, w: f32, h: f32, key: &str) -> Option<(f32, f32, f32, f32)> {
    fn find(el: &Element<()>, n: &layout::LNode, key: &str) -> Option<layout::RectF> {
        if el.key.as_deref() == Some(key) {
            return Some(n.rect);
        }
        (0..layout::child_count(el))
            .find_map(|i| find(layout::child_at(el, i)?, n.children.get(i)?, key))
    }
    at_scale(el, |l, el, scale| {
        let node = l.layout(el, scale.px(w), scale.px(h));
        find(el, &node, key).map(|r| scale.logical(r))
    })
}

/// Logical border boxes `(x, y, w, h)` of the elements at these paths when
/// `el` is laid out in a `w`x`h` canvas with nothing scrolled.
pub fn boxes<M>(el: &Element<M>, w: f32, h: f32, paths: &[&[u32]]) -> Vec<(f32, f32, f32, f32)> {
    at_scale(el, |l, el, scale| {
        let root = l.layout(el, scale.px(w), scale.px(h));
        paths.iter().map(|p| layout::node_at(&root, p).map_or((0.0, 0.0, 0.0, 0.0), |n| scale.logical(n.rect))).collect()
    })
}

/// What the panes drawn off the screen on this thread are over, from its corner, and its
/// scale: the pictures of the views in glass.
#[cfg(test)]
pub fn over_glass(behind: Option<(std::sync::Arc<glass::Behind>, f32)>) {
    let on = behind.map(|(behind, scale)| glass::On { behind, at: (0, 0), scale, clear: false, ground: None });
    OFFSCREEN.with(|c| c.borrow_mut().get_or_insert_with(layout::Ctx::default).on = on);
}

/// The panes that hang in `el` laid out in a `w`x`h` canvas, px of it.
#[cfg(test)]
pub(crate) fn hung<M>(el: &Element<M>, w: f32, h: f32) -> Vec<shape::Outline> {
    at_scale(el, |l, el, scale| {
        let root = l.layout(el, scale.px(w), scale.px(h));
        let mut out = Vec::new();
        paint::panes(el, &root, &mut out);
        out
    })
}
/// What hangs from the bar that is drawn off the screen (`Wl::join_glass`).
#[cfg(test)]
pub(crate) fn beside(mates: Vec<shape::Outline>) {
    BESIDE.set(mates.into_iter().map(shape::Outline::as_a_mate).collect());
}
#[cfg(test)]
thread_local! {
    static BESIDE: std::cell::RefCell<Vec<shape::Outline>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// What there is to read in `el` laid out in a `w`x`h` canvas, and the part
/// of each text's box that shows.
#[cfg(test)]
pub fn texts<M>(el: &Element<M>, w: f32, h: f32) -> Vec<(String, (f32, f32, f32, f32))> {
    marks(el, w, h).into_iter().filter(|m| !m.0.is_empty()).map(|m| (m.0, m.1)).collect()
}
/// The same with the pictures, which say nothing, and how much each one shows.
#[cfg(test)]
pub fn marks<M>(el: &Element<M>, w: f32, h: f32) -> Vec<(String, (f32, f32, f32, f32), f32)> {
    type Mark = (String, (f32, f32, f32, f32), f32);
    fn read<M>(el: &Element<M>, n: &layout::LNode, clip: layout::RectF, over: f32, out: &mut Vec<Mark>) {
        let seen = over * el.style.opacity;
        if !el.visible || seen <= 0.0 {
            return;
        }
        let said = match &el.kind {
            Kind::Text { text, .. } => Some(text.as_str()),
            Kind::Image { .. } | Kind::Canvas { .. } => Some(""),
            _ => None,
        };
        if let (Some(text), Some(r)) = (said, n.rect.intersect(&clip)) {
            out.push((text.to_owned(), (r.x, r.y, r.w, r.h), seen));
        }
        let Some(clip) = n.clip.map_or(Some(clip), |c| c.intersect(&clip)) else { return };
        for i in 0..layout::child_count(el) {
            if let (Some(e), Some(n)) = (layout::child_at(el, i), n.children.get(i)) {
                read(e, n, clip, seen, out);
            }
        }
    }
    OFFSCREEN.with(|c| {
        let mut c = c.borrow_mut();
        let cx = c.get_or_insert_with(layout::Ctx::default);
        let vs = state::ViewState::default();
        let root = layout::Layouter::new(cx, &vs).layout(el, w, h);
        cx.end_frame();
        let mut out = Vec::new();
        read(el, &root, layout::RectF::new(0.0, 0.0, w, h), 1.0, &mut out);
        out
    })
}

/// The panes of glass in `el` laid out in a `w`x`h` canvas: the box of each, the edge it
/// hangs from, if any, and how wide its rim is.
#[cfg(test)]
pub fn panes<M>(el: &Element<M>, w: f32, h: f32) -> Vec<((f32, f32, f32, f32), Option<Side>, f32)> {
    fn read<M>(el: &Element<M>, n: &layout::LNode, out: &mut Vec<((f32, f32, f32, f32), Option<Side>, f32)>) {
        if !el.visible {
            return;
        }
        if el.style.made == Made::Glass {
            let r = n.rect;
            // It hangs where its corners are square.
            let c = el.style.radius;
            let from = [(Side::Top, c.tl + c.tr), (Side::Right, c.tr + c.br), (Side::Bottom, c.br + c.bl), (Side::Left, c.bl + c.tl)];
            let from = from.into_iter().find(|(_, r)| el.style.joint > 0.0 && *r == 0.0).map(|f| f.0);
            out.push(((r.x, r.y, r.w, r.h), from, el.style.rim));
        }
        for i in 0..layout::child_count(el) {
            if let (Some(e), Some(n)) = (layout::child_at(el, i), n.children.get(i)) {
                read(e, n, out);
            }
        }
    }
    OFFSCREEN.with(|c| {
        let mut c = c.borrow_mut();
        let cx = c.get_or_insert_with(layout::Ctx::default);
        let root = layout::Layouter::new(cx, &state::ViewState::default()).layout(el, w, h);
        cx.end_frame();
        let mut out = Vec::new();
        read(el, &root, &mut out);
        out
    })
}

/// The windows of the app as the compositor of GNOME gets them, without one
/// (`wayland::Rehearsal`): the panel of each, by name.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct Stage {
    cx: layout::Ctx,
    panels: std::collections::BTreeMap<String, wayland::Rehearsal>,
    /// Every frame of the boxes shows, also while the content waits.
    box_first: bool,
}
#[cfg(test)]
impl Stage {
    /// For what the boxes do at every moment.
    pub fn boxes() -> Self {
        Self { box_first: true, ..Default::default() }
    }
    /// A window was viewed, at `now`.
    pub fn view<M>(&mut self, name: &str, el: Element<M>, screen: Screen, scale: scale::Scale, now: std::time::Instant) {
        let (monitor, mut p) = (Self::monitor(screen, scale), self.panels.remove(name).unwrap_or_default());
        p.box_first = self.box_first;
        if p.view(&mut self.cx, el, monitor, scale, now) {
            self.panels.insert(name.to_owned(), p);
        }
    }
    /// The ones that are gone are forgotten.
    pub fn keep(&mut self, open: &[String]) {
        self.panels.retain(|name, _| open.contains(name));
    }
    pub fn close(&mut self, now: std::time::Instant) {
        self.panels.values_mut().for_each(|p| p.close(now));
    }
    /// The size of some of them goes with a value of the view.
    pub fn glides(&self) -> bool {
        self.panels.values().any(wayland::Rehearsal::glides)
    }
    /// A frame of all of them. `whole`: every pixel is looked at. False: nothing
    /// moves.
    pub fn frame(&mut self, screen: Screen, scale: scale::Scale, whole: bool, now: std::time::Instant) -> bool {
        let monitor = Self::monitor(screen, scale);
        // Every one of them, also after one that moves.
        self.panels.values_mut().fold(false, |moving, p| p.frame(monitor, scale.factor(), whole, now) | moving)
    }
    /// What the last frame of this one has painted, and where on the output.
    pub fn shown(&self, name: &str) -> Option<(shape::Px, &[u32], shape::Drawn)> {
        self.panels.get(name)?.shown()
    }
    /// Where the box of this one ends up.
    pub fn goes(&self, name: &str) -> Option<shape::Outline> {
        self.panels.get(name)?.goes()
    }
    pub fn settled(&self) -> Result<(), String> {
        self.panels.iter().try_for_each(|(name, p)| p.settled().map_err(|e| format!("{name}: {e}")))
    }
    fn monitor(screen: Screen, scale: scale::Scale) -> Rect {
        let px = |v: u32| (scale.px(v as f32) as u32).max(1);
        Rect { x: 0, y: 0, w: px(screen.width), h: px(screen.height) }
    }
}

/// The windows of the app painted one after another as the engine does, to
/// know what they cost (`views::recolor_tests`).
#[cfg(test)]
#[derive(Default)]
pub(crate) struct Easel {
    cx: layout::Ctx,
}
#[cfg(test)]
impl Easel {
    /// The pixels of `el` and the room they take. `parts`: some rows at a time, and some columns
    /// of them, as in a change of colors.
    pub fn paint<M>(&mut self, spec: &WindowSpec, mut el: Element<M>, screen: Screen, scale: scale::Scale, parts: bool) -> (Vec<u8>, Rect) {
        self.cx.scale = scale;
        scale.element(&mut el);
        let vs = state::ViewState::default();
        let all = scale.geometry(&spec.kind, Stage::monitor(screen, scale));
        let node = layout::Layouter::new(&mut self.cx, &vs).layout(&el, all.w as f32, all.h as f32);
        let r = x11::crop_rect(&spec.kind, &el, &node, all.w, all.h);
        let (w, h) = (r.w as u32, r.h as u32);
        let mut px = vec![0u8; (w * h * 4) as usize];
        let (high, wide) = if parts { (wayland::BAND, 448) } else { (h, w) };
        for (y, x) in (0..h).step_by(high as usize).flat_map(|y| (0..w).step_by(wide as usize).map(move |x| (y, x))) {
            let (rows, cols) = (high.min(h - y), wide.min(w - x));
            let mut pm = tiny_skia::Pixmap::new(cols, rows).expect("a canvas");
            paint::Painter::new(&mut self.cx, &vs).paint_region(&el, &node, &mut pm, r.x + x as f32, r.y + y as f32);
            for (i, from) in pm.data().chunks_exact(cols as usize * 4).enumerate() {
                px[((y as usize + i) * w as usize + x as usize) * 4..][..from.len()].copy_from_slice(from);
            }
        }
        self.cx.end_frame();
        let at = Rect { x: all.x + r.x as i32, y: all.y + r.y as i32, w, h };
        (px, at)
    }
}
/// What `el` looks like, and nothing else.
pub(crate) use recolor::after;
pub(crate) use recolor::wave;
#[cfg(test)]
pub(crate) use recolor::{Pace, Recolor, Way};

/// What is wrong with the boxes of `el` laid out in a `w`x`h` canvas: one that
/// has no place, or no size there is.
#[cfg(test)]
pub fn unsound<M>(el: &Element<M>, w: f32, h: f32) -> Option<String> {
    fn odd(n: &layout::LNode, path: &mut Vec<usize>) -> Option<String> {
        let r = n.rect;
        if [r.x, r.y, r.w, r.h].iter().any(|v| !v.is_finite() || v.abs() > 1e9) || r.w < 0.0 || r.h < 0.0 {
            return Some(format!("{path:?} is {r:?}"));
        }
        n.children.iter().enumerate().find_map(|(i, c)| {
            path.push(i);
            let found = odd(c, path);
            path.pop();
            found
        })
    }
    at_scale(el, |l, el, scale| odd(&l.layout(el, scale.px(w), scale.px(h)), &mut Vec::new()))
}

/// Natural width of `el`, margins included, on whole pixels of its screen.
pub fn width_of<M>(el: &Element<M>, max_w: f32, h: f32) -> f32 {
    size_of(el, max_w, h).0
}
/// The same with its height.
pub fn size_of<M>(el: &Element<M>, max_w: f32, max_h: f32) -> (f32, f32) {
    at_scale(el, |l, el, scale| {
        let inh = l.cx.inherit();
        let (w, h) = l.measure(el, &inh, scale.px(max_w), scale.px(max_h));
        (w.round() / scale.factor(), h.round() / scale.factor())
    })
}

/// What the pointer has under it at `(x, y)` in a `w`x`h` canvas, as a path.
#[cfg(test)]
pub fn under<M>(el: &Element<M>, (w, h): (f32, f32), (x, y): (f32, f32)) -> Option<Vec<u32>> {
    OFFSCREEN.with(|c| {
        let vs = state::ViewState::default();
        let node = layout::Layouter::new(c.borrow_mut().get_or_insert_with(layout::Ctx::default), &vs).layout(el, w, h);
        layout::hit_test(&node, x, y)
    })
}

/// Natural size (logical px) of `el` within `max_w`, however tall: for views
/// that place wrapped text themselves.
pub fn measure<M>(el: Element<M>, max_w: f32) -> (f32, f32) {
    extent(&el, max_w)
}

/// `measure` of what is used afterwards.
pub fn extent<M>(el: &Element<M>, max_w: f32) -> (f32, f32) {
    at_scale(el, |l, el, scale| {
        let inh = l.cx.inherit();
        let (w, h) = l.measure(el, &inh, scale.px(max_w), layout::INF);
        (w / scale.factor(), h / scale.factor())
    })
}

/// Render `el` laid out in a `w`x`h` transparent canvas to a PNG file.
/// Works without an X server (tests, visual checks).
pub fn render_to_png<M>(
    el: &Element<M>,
    w: u32,
    h: u32,
    path: &std::path::Path,
) -> Result<(), String> {
    render_to_png_at(el, w, h, None, path)
}

/// Like `render_to_png`, with the pointer at `pointer` (hover styles applied).
pub fn render_to_png_at<M>(
    el: &Element<M>,
    w: u32,
    h: u32,
    pointer: Option<(f32, f32)>,
    path: &std::path::Path,
) -> Result<(), String> {
    let pm = render_pixmap(el, w, h, pointer)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    pm.save_png(path).map_err(|e| e.to_string())
}

/// Render a logical canvas at an explicit scale, rasterizing text, SVGs and
/// images directly at device resolution. Pointer coordinates are physical.
pub fn render_to_png_scaled<M>(
    mut el: Element<M>,
    w: u32,
    h: u32,
    scale: scale::Scale,
    pointer: Option<(f32, f32)>,
    path: &std::path::Path,
) -> Result<(), String> {
    scale.element(&mut el);
    OFFSCREEN.with(|c| {
        let mut c = c.borrow_mut();
        c.get_or_insert_with(layout::Ctx::default).scale = scale;
    });
    let result = render_to_png_at(
        &el,
        scale.px(w as f32) as u32,
        scale.px(h as f32) as u32,
        pointer,
        path,
    );
    OFFSCREEN.with(|c| {
        if let Some(cx) = c.borrow_mut().as_mut() {
            cx.scale = scale::Scale::default();
        }
    });
    result
}

/// Render a logical tree at `scale` into a physical-size pixmap
/// (premultiplied RGBA). For windows drawn outside the engine, such as the
/// screenshot overlay's size label. Uses the calling thread's offscreen caches.
pub fn render_pixmap_scaled<M>(
    mut el: Element<M>,
    w: u32,
    h: u32,
    scale: scale::Scale,
) -> Result<tiny_skia::Pixmap, String> {
    scale.element(&mut el);
    OFFSCREEN.with(|c| {
        let mut c = c.borrow_mut();
        c.get_or_insert_with(layout::Ctx::default).scale = scale;
    });
    let result = render_pixmap(&el, scale.px(w as f32) as u32, scale.px(h as f32) as u32, None);
    OFFSCREEN.with(|c| {
        if let Some(cx) = c.borrow_mut().as_mut() {
            cx.scale = scale::Scale::default();
        }
    });
    result
}

/// The same where there is a picture of what is behind its panes of glass; `at`: its corner
/// there, in pixels.
pub(crate) fn render_over<M>(el: Element<M>, w: u32, h: u32, scale: scale::Scale, behind: &std::sync::Arc<glass::Behind>, at: (i32, i32)) -> Result<tiny_skia::Pixmap, String> {
    let on = |on| OFFSCREEN.with(|c| c.borrow_mut().get_or_insert_with(layout::Ctx::default).on = on);
    on(Some(glass::On { behind: behind.clone(), at, scale: scale.factor(), clear: false, ground: None }));
    let result = render_pixmap_scaled(el, w, h, scale);
    on(None);
    result
}

/// Where and how a window is placed. Logical coordinates are relative to monitor 0.
#[derive(Clone, Debug, PartialEq)]
pub enum WindowKind {
    /// `_NET_WM_WINDOW_TYPE_DOCK`, override-redirect, always above.
    /// `edge` is the screen edge, `thickness` the size across it (width for a
    /// left/right bar, height for a top/bottom bar). Length = the edge from
    /// `start` on (room for another bar across that end). `zone` is the
    /// space windows leave free (on X11, the thickness). With
    /// 0 it floats over them and takes the pointer only where it paints.
    Dock { edge: Edge, thickness: u32, zone: u32, start: u32 },
    /// Override-redirect, never focused. `rect` None = full monitor. Clicks
    /// on fully transparent pixels go to `App::on_outside_click` when
    /// `close_on_outside` (popups), or pass through when `click_through`
    /// (notifications, osd) via an X Shape input region built from the
    /// laid-out root content.
    Overlay {
        rect: Option<Rect>,
        close_on_outside: bool,
        click_through: bool,
    },
    /// Override-redirect dialog, gets keyboard focus and a keyboard grab.
    /// `rect` None = full monitor. Escape / focus-out call `App::on_outside_click`.
    Dialog { rect: Option<Rect> },
    /// A regular top-level window that the window manager places, focuses
    /// and may resize (an editor). `size` is the logical size it asks for;
    /// views get its current size as `Screen`. `class` is its WM_CLASS
    /// (for i3 rules) and `title` its name. Escape and the other keys go to
    /// `App::on_key`; closing it from the window manager calls
    /// `App::on_outside_click`.
    Normal { size: (u32, u32), class: &'static str, title: String },
}

/// How far in from the edge of the screen the pointer counts on a bar that
/// is there (logical px): past the gap its pieces keep with the edge.
pub const EDGE_REACH: f32 = 12.0;

/// Where the pointer at (`x`, `y`) of a `w`x`h` window counts. On a bar
/// that takes room at an edge of the screen, its last `reach` px there and
/// at both corners are the ones right after them: throwing the pointer at
/// the edge is enough to get to what is next to it.
pub(crate) fn reached(kind: &WindowKind, (w, h): (f32, f32), (x, y): (f32, f32), reach: f32) -> (f32, f32) {
    let WindowKind::Dock { edge, zone, .. } = *kind else { return (x, y) };
    // One that floats only takes the pointer where it paints; and a point
    // out of the window (something is being dragged) is where it is.
    if zone == 0 || !(0.0..w).contains(&x) || !(0.0..h).contains(&y) {
        return (x, y);
    }
    let within = |v: f32, long: f32| if long > 2.0 * reach { v.clamp(reach, long - reach) } else { v };
    match edge {
        Edge::Top => (within(x, w), y.max(reach.min(h))),
        Edge::Bottom => (within(x, w), y.min((h - reach).max(0.0))),
        Edge::Left => (x.max(reach.min(w)), within(y, h)),
        Edge::Right => (x.min((w - reach).max(0.0)), within(y, h)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WindowSpec {
    /// Stable id: "bar_left", "calendar", ...
    pub name: String,
    pub kind: WindowKind,
}

impl WindowSpec {
    /// The title of `to`, when that is all that changed: the window stays.
    pub(crate) fn retitled<'a>(&self, to: &'a WindowSpec) -> Option<&'a str> {
        match (&self.kind, &to.kind) {
            (WindowKind::Normal { size: a, class: b, title: old }, WindowKind::Normal { size: c, class: d, title })
                if self.name == to.name && (a, b) == (c, d) && old != title =>
            {
                Some(title)
            }
            _ => None,
        }
    }
}

/// Side effects the engine performs after `update`.
pub enum Effect {
    /// Run the command line through `sh -c` detached (like eww onclick).
    Spawn(String),
    /// Re-read `App::windows()`: map new ones, unmap and cache missing ones.
    WindowsChanged,
    /// Rebuild and fully repaint all open windows after a palette change.
    Repaint,
    /// The same when the colors are others (theme, accent, palette): every
    /// window goes from the old ones to the new ones at once and in step
    /// (`recolor`). It says it all: no transition of theirs plays meanwhile.
    Recolor,
    /// Call `App::on_timer(id)` once after `ms` milliseconds. Re-arming an id
    /// that is already pending replaces its deadline (OSD hide timers).
    Timer { id: &'static str, ms: u64 },
    /// Give the keyboard to the text field `field` of `window`, as soon as
    /// the view has it; `all` selects what an `Input` holds. No name: no field
    /// has it any more.
    Focus { window: String, field: String, all: bool },
    /// Move the `Scroll` named `scroll` of `window` just enough to have all of
    /// `from..to` in view: logical px of what scrolls, which shows `view` of them.
    Reveal { window: String, scroll: Key, from: f32, to: f32, view: f32 },
    /// Drop a pending timer.
    CancelTimer(&'static str),
    /// The next change of `window` (new content, opening or closing) in
    /// this batch animates with `transition` instead of being instant.
    /// Ignored with Ajustes → Animaciones off (`transition::set_motion`).
    Transition { window: String, transition: Transition },
    /// Let go of the keyboard of the open popups and dialogs (they stay
    /// open) and take it back once it is free: a screenshot overlay needs it.
    ReleaseKeyboard,
    /// Wayland: `true` lets go of the keyboard like `ReleaseKeyboard` but
    /// keeps it away until `false` (the compositor would hand it back to
    /// the popup while slurp still needs it). X11 treats `true` as
    /// `ReleaseKeyboard` and ignores `false`.
    HoldKeyboard(bool),
    /// Something for a normal window's compositor (Wayland; elsewhere the
    /// window manager's own frame does it).
    Window { window: &'static str, action: WindowAction },
    /// Own the clipboard with one picture or text, ready now or later. It
    /// outlives the window (Wayland).
    Copy(ClipData),
    /// Ask for the clipboard, in the first of `App::accepts` it has:
    /// `App::on_data` gets it.
    Paste { window: &'static str },
    /// Stop the event loop.
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowAction {
    Minimize,
    /// Maximize, or back to its size.
    Maximize,
    /// The whole screen, or back.
    Fullscreen,
}

/// How the compositor shows a normal window (`App::window_state`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowState {
    pub active: bool,
    pub maximized: bool,
    pub fullscreen: bool,
    /// Edges against the screen's or another window: top, right, bottom, left.
    pub tiled: [bool; 4],
}

impl WindowState {
    /// Loose on every side: it has a shadow and round corners.
    pub fn floating(&self) -> bool {
        !self.maximized && !self.fullscreen && self.tiled == [false; 4]
    }
}

/// Corner radius of a floating window that draws its own frame.
pub const WINDOW_RADIUS: f32 = 18.0;

/// Bytes for the clipboard that may still be on their way: the copy starts
/// at once (the compositor only takes it right after a key or click) and
/// whoever pastes waits for `set`.
#[derive(Clone)]
pub struct ClipData {
    pub mime: &'static str,
    slot: Arc<(Mutex<Option<Arc<Vec<u8>>>>, Condvar)>,
}

impl ClipData {
    pub fn new(mime: &'static str) -> Self {
        Self { mime, slot: Arc::new((Mutex::new(None), Condvar::new())) }
    }

    pub const TEXT: &'static str = "text/plain;charset=utf-8";

    pub fn text(text: &str) -> Self {
        let data = Self::new(Self::TEXT);
        data.set(text.as_bytes().to_vec());
        data
    }

    /// Empty: it could not be made.
    pub fn set(&self, data: Vec<u8>) {
        *self.slot.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(data));
        self.slot.1.notify_all();
    }

    pub fn wait(&self) -> Arc<Vec<u8>> {
        let mut g = self.slot.0.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            match g.as_ref() {
                Some(d) => return d.clone(),
                None => g = self.slot.1.wait(g).unwrap_or_else(|e| e.into_inner()),
            }
        }
    }
}

/// Something pasted or dropped on a window.
#[derive(Clone, Debug, PartialEq)]
pub struct Incoming {
    pub mime: String,
    pub bytes: Vec<u8>,
    pub dropped: bool,
}

/// The normal window as portals name it (`parent_window`), empty until the
/// compositor said so.
static WINDOW_HANDLE: Mutex<String> = Mutex::new(String::new());

pub fn window_handle() -> String {
    WINDOW_HANDLE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn set_window_handle(h: String) {
    *WINDOW_HANDLE.lock().unwrap_or_else(|e| e.into_inner()) = h;
}

thread_local! {
    static PRESSED: std::cell::Cell<(f32, f32)> = const { std::cell::Cell::new((0.0, 0.0)) };
}

/// Where a button of the pointer last went down, in device pixels of its
/// window: a menu opens there.
pub fn pressed_at() -> (f32, f32) {
    PRESSED.get()
}

thread_local! {
    static PRESSED_MODS: std::cell::Cell<u16> = const { std::cell::Cell::new(0) };
}

/// Shift (1) and Control (4), as they were when a button of the pointer went
/// down. Once: what comes later from a key has none of them.
pub fn pressed_mods() -> u16 {
    PRESSED_MODS.take()
}

/// Logical monitor geometry (physical size divided by scale), given to views.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Screen {
    pub width: u32,
    pub height: u32,
}

pub trait App: 'static {
    type Msg: Clone + Send + 'static;

    /// Windows that must be open right now. Called at start and after
    /// `Effect::WindowsChanged`.
    fn windows(&self) -> Vec<WindowSpec>;

    /// Build the content of one open window. Called only when the engine
    /// decides the window may have changed (after `update`/`on_topic`).
    fn view(&self, window: &str, screen: Screen) -> Element<Self::Msg>;

    /// The same, for the copy of the window that is on the output named
    /// `output` (Wayland: a bar has one on each).
    fn view_on(&self, window: &str, screen: Screen, output: &str) -> Element<Self::Msg> {
        let _ = output;
        self.view(window, screen)
    }

    fn update(&mut self, msg: Self::Msg) -> Vec<Effect>;

    /// The only window that `msg` changes (a list that moves), unless it has
    /// effects. None: it may be any of them.
    fn only(&self, _msg: &Self::Msg) -> Option<&'static str> {
        None
    }

    /// New value of a bus topic. Return the names of windows whose content
    /// depends on it (empty = nothing to redraw).
    fn on_topic(&mut self, topic: &str, value: &serde_json::Value) -> Vec<String>;

    /// An IPC command (`nosbar toggle calendar`, ...). Err is sent back
    /// to the client.
    fn on_command(&mut self, args: &[String]) -> (Result<(), String>, Vec<Effect>);

    /// Click outside the content of an Overlay with close_on_outside, Escape
    /// or focus loss in a Dialog.
    fn on_outside_click(&mut self, window: &str) -> Vec<Effect>;

    /// Key press in a focused Dialog that the focused Input did not consume.
    fn on_key(&mut self, window: &str, key: KeyPress) -> Vec<Effect>;

    /// Escape in a window that holds the keyboard, even while an Input has
    /// the focus. Closes it like a click outside unless the app steps back
    /// first (a sub-view of a popup).
    fn on_escape(&mut self, window: &str) -> Vec<Effect> {
        self.on_outside_click(window)
    }

    /// A key in a window that holds the keyboard, before the window uses it
    /// (Escape excepted). When the app ran a window-manager shortcut, the
    /// engine lets go of the keyboard so the shortcut's program can take it
    /// (a screenshot), and grabs it again once it is free.
    fn on_shortcut(&mut self, window: &str, key: ShortcutKey) -> ShortcutStep<Effect> {
        let _ = (window, key);
        ShortcutStep::Ignore
    }

    /// A key before the focused text field gets it: a page's own shortcuts.
    /// None leaves it to the field, then to `on_key` (Escape: `on_escape`).
    fn on_chord(&mut self, window: &str, chord: Chord) -> Option<Vec<Effect>> {
        let _ = (window, chord);
        None
    }

    /// A button of the pointer went down on `window`. True: it is viewed again.
    fn on_press(&mut self, window: &str) -> bool {
        let _ = window;
        false
    }

    /// A timer armed with `Effect::Timer` expired. All open windows are
    /// re-viewed afterwards, like after `update`.
    fn on_timer(&mut self, id: &'static str) -> Vec<Effect> {
        let _ = id;
        Vec::new()
    }

    /// Something on this window moves on its own (a spinner): while true the
    /// engine views it again every frame, using `transition::now()`. It must
    /// turn false as soon as nothing moves, so an idle bar never wakes up.
    fn animating(&self, window: &str) -> bool {
        let _ = window;
        false
    }

    /// While `animating`: what moves only changes after this long, and is one
    /// element that `moving_part` makes on its own. None: every frame of the
    /// whole view.
    fn still_for(&self, window: &str) -> Option<std::time::Duration> {
        let _ = window;
        None
    }

    /// The element that moves (`still_for`) as the view would have it now:
    /// it takes the place of the one with its key.
    fn moving_part(&self, window: &str) -> Option<Element<Self::Msg>> {
        let _ = window;
        None
    }

    /// All that is new in the window since its last view: how far down from where
    /// their room starts (their top margin) the elements of these keys are. None:
    /// more than that, it has to be viewed.
    fn glided(&self, window: &str) -> Option<Vec<(&'static str, f32)>> {
        let _ = window;
        None
    }

    /// Where the glass of a window is going to be on a monitor like that, logical px, if it is
    /// known before it is laid out: what is behind it is asked for as it opens.
    fn spot(&self, window: &str, screen: Screen) -> Option<Rect> {
        let _ = (window, screen);
        None
    }

    /// Extra scale for one window's tree on top of the HiDPI scale (the
    /// bar's size setting). 1.0 = logical units as they are.
    fn view_scale(&self, window: &str) -> f32 {
        let _ = window;
        1.0
    }

    /// Lay this window out on the monitor under the pointer when it opens,
    /// instead of the primary one (meant for `rect: None` dialogs/overlays;
    /// `Screen` is then that monitor's size).
    fn on_pointer_monitor(&self, window: &str) -> bool {
        let _ = window;
        false
    }

    /// Wayland: the output, by its name, where `window` opens, if it is not
    /// the main one: what comes out by itself, and no click says where.
    fn opens_on(&self, window: &str) -> Option<String> {
        let _ = window;
        None
    }

    /// Wayland: whether the bar or the dock called `window` is on `output`,
    /// by its name ("" if it has none yet).
    fn on_monitor(&self, window: &str, output: &str) -> bool {
        let _ = (window, output);
        true
    }

    /// Wayland: a popup whose monitor goes away closes, unless this says it
    /// goes on in the main one.
    fn outlives_monitor(&self, window: &str) -> bool {
        let _ = window;
        false
    }

    /// The same for one that has to be there and nowhere else: it moves as
    /// soon as this says another one.
    fn belongs_on(&self, window: &str) -> Option<String> {
        let _ = window;
        None
    }

    /// Wayland opened `window` (not a bar) on the output named `output`.
    fn opened_on(&mut self, window: &str, output: &str) {
        let _ = (window, output);
    }

    /// A normal window that draws its own title bar and frame: it gets a
    /// shadow and round corners while it floats, resizes from its edges and
    /// moves from its `Element::titlebar` parts.
    fn decorated(&self, window: &str) -> bool {
        let _ = window;
        false
    }

    /// A normal window that opens over most of the monitor.
    fn large(&self, window: &str) -> bool {
        let _ = window;
        false
    }

    /// The compositor changed how a normal window is shown. It is viewed
    /// again afterwards.
    fn window_state(&mut self, window: &str, state: WindowState) {
        let _ = (window, state);
    }

    /// Types a normal window takes when something is pasted or dropped,
    /// best first.
    fn accepts(&self, window: &str) -> &'static [&'static str] {
        let _ = window;
        &[]
    }

    /// What was pasted (`Effect::Paste`) or dropped; None: the clipboard had
    /// nothing for it.
    fn on_data(&mut self, window: &str, data: Option<Incoming>) -> Vec<Effect> {
        let _ = (window, data);
        Vec::new()
    }

    /// Something the window accepts is being dragged over it, or left.
    fn on_drag_over(&mut self, window: &str, over: bool) {
        let _ = (window, over);
    }

    /// Effects queued by callbacks that cannot return them (`on_topic`).
    /// Drained by the engine after every batch of bus items.
    fn take_effects(&mut self) -> Vec<Effect> {
        Vec::new()
    }
}

/// Run the event loop until `Effect::Quit`. Implemented by the engine.
pub fn run<A: App>(app: A) -> Result<(), String> {
    match crate::session::backend() {
        crate::session::Backend::X11 => x11::run(app),
        crate::session::Backend::Wayland => wayland::run(app),
    }
}
