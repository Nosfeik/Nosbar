//! What a frame of a window costs, step by step, without a compositor: the
//! same steps as the engine's `render` between a view and its pixels
//! (`views::settings_bench`).

use std::time::Duration;

use super::damage::Damage;
use super::hash::frame_hash_with_path;
use super::layout::{child_at, child_count, hit_test, Ctx, LNode, Layouter, RectF};
use super::paint::{ink_bounds, Painter};
use super::scale::{viewing, Scale};
use super::state::ViewState;
use super::Element;

/// The time this thread was at work: what else the machine does meanwhile is
/// not in it.
pub fn worked() -> Duration {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `t` is a valid timespec to write to.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
    Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}

/// How much longer the same work takes this thread than alone: with the rest of
/// the suite beside it, it has half a core and a part of the memory.
pub fn crowd() -> f32 {
    let others = std::fs::read_dir("/proc/self/task").map_or(1, |d| d.count());
    if others > 4 { 2.0 } else { 1.0 }
}

/// What a frame took, and how much there was in it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Cost {
    pub view: Duration,
    pub layout: Duration,
    pub paint: Duration,
    /// Elements in the tree.
    pub nodes: usize,
    /// Pixels painted again.
    pub pixels: usize,
}

impl Cost {
    pub fn all(&self) -> Duration {
        self.view + self.layout + self.paint
    }
}

pub struct Window {
    cx: Ctx,
    vs: ViewState,
    scale: Scale,
    size: (u32, u32),
    hash: Option<u64>,
    path: Vec<u32>,
    damage: Damage,
    crop: Option<RectF>,
    pub canvas: Option<tiny_skia::Pixmap>,
    mask: Option<tiny_skia::Mask>,
    /// Where the last frame has everything.
    node: Option<LNode>,
    /// The share of the window painted again under a mask at most: past it,
    /// all of it is painted.
    pub most: f32,
}

/// How many elements there are in `el`.
pub fn nodes<M>(el: &Element<M>) -> usize {
    1 + (0..child_count(el)).filter_map(|i| child_at(el, i)).map(nodes).sum::<usize>()
}

impl Window {
    /// On a monitor of `size` device pixels at `scale`.
    pub fn new(size: (u32, u32), scale: f32) -> Self {
        let scale = Scale::output(scale);
        Self {
            // Over what the pictures of this thread are (`ui::over_glass`).
            cx: Ctx { scale, on: super::OFFSCREEN.with(|c| c.borrow().as_ref().and_then(|c| c.on.clone())), ..Ctx::default() },
            vs: ViewState::default(),
            scale,
            size,
            hash: None,
            path: Vec::new(),
            damage: Damage::default(),
            crop: None,
            canvas: None,
            mask: None,
            node: None,
            most: 0.4,
        }
    }

    /// The pointer goes to `(x, y)` of the output, in device pixels: what is
    /// there lights up in the next frame.
    pub fn point(&mut self, x: f32, y: f32) {
        self.vs.hover = self.node.as_ref().and_then(|n| hit_test(n, x, y));
    }

    /// A window opens with that view, as the engine does it: what each turn of its layout takes
    /// with `by` for the words that are new in it, how many of them were shaped in the layout, and
    /// if it is the one that is made at once.
    pub fn opens<M>(&mut self, by: Duration, view: impl FnOnce() -> Element<M>) -> (Vec<Duration>, usize, bool) {
        super::lend_words(&mut self.cx.text, true);
        let mut el = viewing(self.scale, view);
        super::lend_words(&mut self.cx.text, false);
        self.scale.element(&mut el);
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let (had, mut turns) = (self.cx.text.shaped, Vec::new());
        let node = loop {
            let t = worked();
            let node = Layouter::new(&mut self.cx, &self.vs).layout_by(&el, w, h, std::time::Instant::now() + by);
            turns.push(worked() - t);
            assert!(turns.len() < 1000, "it never ends");
            if let Some(node) = node {
                break node;
            }
        };
        let shaped = self.cx.text.shaped - had;
        let mut anew = Ctx { scale: self.scale, ..Ctx::default() };
        let same = node == Layouter::new(&mut anew, &self.vs).layout(&el, w, h);
        self.cx.end_frame();
        (turns, shaped, same)
    }

    /// Where there is glass in that view, px of the window.
    pub fn glass_at<M>(&mut self, view: impl FnOnce() -> Element<M>) -> Option<[i32; 4]> {
        let (el, node) = self.laid(view);
        super::paint::glass_area(&el, &node).map(|r| [r.x0, r.y0, r.x1, r.y1])
    }

    /// What each picture of a transition to that view takes: the engine paints
    /// some in each turn, and one can't be cut.
    pub fn pictures<M>(&mut self, view: impl FnOnce() -> Element<M>) -> Vec<Duration> {
        let mut el = viewing(self.scale, view);
        self.scale.element(&mut el);
        let (w, h) = self.size;
        let node = Layouter::new(&mut self.cx, &self.vs).layout(&el, w as f32, h as f32);
        let r = ink_bounds(&el, &node).unwrap_or_default();
        let window = super::Rect { x: r.x.floor() as i32, y: r.y.floor() as i32, w: r.w.ceil() as u32, h: r.h.ceil() as u32 };
        let mut sketch = super::transition::Sketch::new(&self.cx, &self.vs, &el, &node, (0.0, 0.0), window, None);
        let mut took = Vec::new();
        while !sketch.ready() {
            let t = worked();
            sketch.piece(&mut self.cx, &self.vs, &el, &node);
            took.push(worked() - t);
        }
        self.cx.end_frame();
        took
    }

    /// The pictures of a transition that goes on to another view: `transition::renewed`.
    pub fn renewed<M>(&mut self, was: impl FnOnce() -> Element<M>, is: impl FnOnce() -> Element<M>) -> (usize, usize, bool) {
        let (was, is) = (self.laid(was), self.laid(is));
        let r = ink_bounds(&is.0, &is.1).unwrap_or_default();
        let window = super::Rect { x: r.x.floor() as i32, y: r.y.floor() as i32, w: r.w.ceil() as u32, h: r.h.ceil() as u32 };
        super::transition::renewed(&mut self.cx, &self.vs, (&was.0, &was.1), (&is.0, &is.1), window)
    }

    /// The next frame, with what changed since the last one.
    pub fn frame<M>(&mut self, view: impl FnOnce() -> Element<M>) -> Cost {
        let mut cost = Cost::default();
        let t = worked();
        let mut el = viewing(self.scale, view);
        self.scale.element(&mut el);
        let hash = frame_hash_with_path(&el, &self.vs, self.size.0, self.size.1, &mut self.path);
        cost.view = worked() - t;
        cost.nodes = nodes(&el);
        if self.hash.replace(hash) == Some(hash) {
            return cost;
        }
        let t = worked();
        let node: LNode = Layouter::new(&mut self.cx, &self.vs).layout(&el, self.size.0 as f32, self.size.1 as f32);
        let whole = Cost { layout: worked() - t, ..cost };
        let shown = self.show(&el, &node);
        self.node = Some(node);
        Cost { layout: whole.layout + shown.layout, ..Cost { paint: shown.paint, pixels: shown.pixels, ..whole } }
    }

    /// The tree of that view and where everything is, to move it without another one
    /// (`App::glided`).
    pub fn laid<M>(&mut self, view: impl FnOnce() -> Element<M>) -> (Element<M>, LNode) {
        let mut el = viewing(self.scale, view);
        self.scale.element(&mut el);
        let node = Layouter::new(&mut self.cx, &self.vs).layout(&el, self.size.0 as f32, self.size.1 as f32);
        (el, node)
    }
    /// That view painted at once, and as a transition has it: each thing with a name by itself, one
    /// over the other. And the px where each of those is, by its name.
    pub fn by_names<M>(&mut self, view: impl FnOnce() -> Element<M>) -> ([tiny_skia::Pixmap; 2], Vec<(String, RectF)>) {
        let (el, node) = self.laid(view);
        let mut whole = tiny_skia::Pixmap::new(self.size.0, self.size.1).unwrap();
        Painter::new(&mut self.cx, &self.vs).paint_root(&el, &node, &mut whole);
        let all = super::Rect { x: 0, y: 0, w: self.size.0, h: self.size.1 };
        let is = super::transition::Snapshot::paint(&mut self.cx, &self.vs, &el, &node, (0.0, 0.0), all, None);
        let mut over = tiny_skia::Pixmap::new(self.size.0, self.size.1).unwrap();
        for l in is.root.iter().chain(is.parts.iter().filter_map(|p| p.layer.as_ref())) {
            over.draw_pixmap(l.x, l.y, l.pm.as_ref(), &Default::default(), Default::default(), None);
        }
        ([whole, over], is.parts.iter().map(|p| (p.name.to_string(), p.rect)).collect())
    }
    /// It moves: false if it has to be viewed.
    pub fn glide<M>(&self, (el, node): &mut (Element<M>, LNode), at: &[(&str, f32)]) -> bool {
        super::layout::glide(el, node, self.scale, at).is_some()
    }
    /// The first and the last row of pixels of the canvas that `key` has.
    pub fn edges_of<M>(&self, (el, node): &(Element<M>, LNode), key: &str) -> [usize; 2] {
        let path = super::layout::path_of(el, key).expect("it is there");
        let (r, top) = (super::layout::node_at(node, &path).expect("it too").rect, self.crop.map_or(0.0, |c| c.y));
        [(r.y - top) as usize, (r.bottom() - top) as usize - 1]
    }
    /// How many pixels of the list that moves were painted so far (`ViewState::list`).
    pub fn of_list(&self) -> usize {
        self.vs.list.borrow().painted
    }

    /// The next frame, of a tree that is laid out.
    pub fn show<M>(&mut self, el: &Element<M>, node: &LNode) -> Cost {
        let mut cost = Cost::default();
        let t = worked();
        let r = ink_bounds(el, node).unwrap_or_default();
        let crop = RectF::new(r.x.floor(), r.y.floor(), r.right().ceil() - r.x.floor(), r.bottom().ceil() - r.y.floor());
        let new = self.crop.replace(crop) != Some(crop);
        let (w, h) = (crop.w.max(1.0) as u32, crop.h.max(1.0) as u32);
        if new {
            self.canvas = tiny_skia::Pixmap::new(w, h);
            self.mask = tiny_skia::Mask::new(w, h);
        }
        self.damage.update(el, node, &self.vs, crop, new);
        cost.layout = worked() - t;
        cost.pixels = self.damage.rects.iter().map(|r| r.w * r.h).sum::<f32>() as usize;
        let t = worked();
        let (canvas, mask) = (self.canvas.as_mut().expect("canvas"), self.mask.as_mut().expect("mask"));
        let mut painter = Painter::new(&mut self.cx, &self.vs);
        // (As in `render`.)
        let most = if self.vs.list.borrow().moves() { 0.9 } else { self.most };
        if cost.pixels as f32 > crop.w * crop.h * most {
            canvas.data_mut().fill(0);
            painter.paint_region(el, node, canvas, crop.x, crop.y);
        } else {
            let stride = w as usize;
            for r in &self.damage.rects {
                let (x, y, rw, rh) = ((r.x - crop.x) as usize, (r.y - crop.y) as usize, r.w as usize, r.h as usize);
                let laid = self.vs.list.borrow().over(*r).is_some();
                for row in y..y + rh {
                    if !laid {
                        canvas.data_mut()[(row * stride + x) * 4..(row * stride + x + rw) * 4].fill(0);
                    }
                    mask.data_mut()[row * stride + x..row * stride + x + rw].fill(255);
                }
                painter.paint_damage(el, node, canvas, (crop.x, crop.y), mask, *r);
                for row in y..y + rh {
                    mask.data_mut()[row * stride + x..row * stride + x + rw].fill(0);
                }
            }
        }
        drop(painter);
        cost.paint = worked() - t;
        self.cx.end_frame();
        cost
    }
}
