//! Box layout. Two passes over the element tree: `measure` (natural outer
//! size within the available space, used by parents to distribute space) and
//! `arrange` (final rectangles, producing an `LNode` tree that mirrors the
//! element tree and is used for painting and hit-testing).
//!
//! Size semantics (GTK3 CSS + eww):
//! - `margin` is outside the border box; `padding` and `border_width` inside.
//! - `min_width`/`min_height` are content-box minimums (like GTK CSS).
//! - `width`/`height` (eww `:width`/`:height`) and `max_*` are border-box sizes.
//! - Elements fill their allocation on an axis when their align is `Fill`,
//!   otherwise they take their natural size and are positioned by the align.

use std::borrow::Cow;

use super::element::{Align, Direction, Element, Kind, Style};
use super::images::ImageCache;
use super::state::{Path, ViewState};
use super::style::{effective, Inherit};
use super::text::{TextEngine, TextSpec};

pub const INF: f32 = f32::INFINITY;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn inset(&self, t: f32, r: f32, b: f32, l: f32) -> RectF {
        RectF {
            x: self.x + l,
            y: self.y + t,
            w: (self.w - l - r).max(0.0),
            h: (self.h - t - b).max(0.0),
        }
    }
    /// Moved by `(dx, dy)`.
    pub fn offset(&self, (dx, dy): (f32, f32)) -> RectF {
        RectF::new(self.x + dx, self.y + dy, self.w, self.h)
    }
    pub fn intersect(&self, o: &RectF) -> Option<RectF> {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        let r = self.right().min(o.right());
        let b = self.bottom().min(o.bottom());
        (r > x && b > y).then(|| RectF::new(x, y, r - x, b - y))
    }
}

/// Laid-out element. `children` mirrors the element's children by index
/// (CenterBox: start, center, end; Ring/Scroll: the child).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LNode {
    /// Border box in window coordinates (scroll offsets already applied).
    pub rect: RectF,
    /// Content box (border box minus border and padding).
    pub content: RectF,
    pub visible: bool,
    pub children: Vec<LNode>,
    /// Scroll viewport: descendants are clipped to it.
    pub clip: Option<RectF>,
    /// Largest scroll offset of a Scroll element.
    pub scroll_max: f32,
    /// Its offset now (0..=scroll_max).
    pub scroll_off: f32,
    /// Ink and inherited text shadow outside the logical border box.
    pub paint_outset: f32,
    /// All it and what is in it may paint (`paint::paint_bounds`).
    pub bounds: Option<RectF>,
    /// `Element::untouched`.
    pub untouched: bool,
    /// It does something with the pointer.
    pub takes: bool,
}

impl LNode {
    /// The same `by` further down.
    pub fn lower(&mut self, by: f32) {
        self.rect.y += by;
        self.content.y += by;
        for r in [&mut self.clip, &mut self.bounds].into_iter().flatten() {
            r.y += by;
        }
        self.children.iter_mut().for_each(|c| c.lower(by));
    }
}

/// Where the element of `key` is in the tree.
pub fn path_of<M>(el: &Element<M>, key: &str) -> Option<Path> {
    fn rec<M>(el: &Element<M>, key: &str, path: &mut Path) -> bool {
        el.key.as_deref() == Some(key)
            || (0..child_count(el)).any(|i| {
                path.push(i as u32);
                let is = child_at(el, i).is_some_and(|c| rec(c, key, path));
                if !is {
                    path.pop();
                }
                is
            })
    }
    let mut path = Path::new();
    rec(el, key, &mut path).then_some(path)
}

/// The elements of these keys go where they are now (`App::glided`), in the tree and in its
/// layout: true if any did. None: one of them is not there, or lies where a margin is not all.
pub fn glide<M>(tree: &mut Element<M>, node: &mut LNode, scale: super::scale::Scale, at: &[(&str, f32)]) -> Option<bool> {
    let mut moved = false;
    for (key, top) in at {
        let path = path_of(tree, key)?;
        let (mut el, mut n) = (&mut *tree, &mut *node);
        for i in &path {
            (el, n) = (child_mut(el, *i as usize)?, n.children.get_mut(*i as usize)?);
        }
        let by = scale.px(*top) - el.style.margin.top;
        if by != 0.0 {
            el.style.margin.top += by;
            n.lower(by);
            moved = true;
        }
    }
    Some(moved)
}

/// Engine resources shared by every window.
#[derive(Default)]
pub struct Ctx {
    pub scale: super::scale::Scale,
    pub text: TextEngine,
    pub images: ImageCache,
    pub shadows: super::paint::ShadowCache,
    pub layers: Vec<tiny_skia::Pixmap>,
    pub paint_path: Path,
    pub paths: super::paint::PathCache,
    /// Last pictures of `Kind::Canvas` elements: (gen, w, h, pixels).
    pub canvases: Vec<(u64, u32, u32, std::sync::Arc<tiny_skia::Pixmap>)>,
    /// The shades of the ones that are marks, on glass (`glass::Halo`).
    pub halos: Vec<(u64, u32, u32, std::sync::Arc<super::glass::Halo>)>,
    /// The panes of glass in the trees, as they were painted last.
    pub panes: super::paint::Panes,
    /// Frames let go of memory since the last `release_heap`.
    pub loose: bool,
    /// What the window that is painted is over, if anybody knows.
    pub(crate) on: Option<super::glass::On>,
    /// What the panes that float over a page had under them last (`Style::on_page`), and what
    /// each was made of.
    pub(crate) pages: Vec<(u64, std::sync::Arc<super::glass::Behind>)>,
}

impl Ctx {
    pub fn inherit(&self) -> Inherit {
        Inherit {
            size: self.scale.px(14.0),
            ..Inherit::default()
        }
    }

    pub fn recycle_layer(&mut self, layer: tiny_skia::Pixmap) {
        const BUDGET: usize = 2 * 1024 * 1024;
        let size = layer.data().len();
        if size > BUDGET {
            return;
        }
        let mut bytes: usize = self.layers.iter().map(|p| p.data().len()).sum();
        while bytes + size > BUDGET {
            bytes -= self.layers.remove(0).data().len();
        }
        self.layers.push(layer);
    }

    /// Enforce byte budgets without discarding warm popup resources.
    pub fn trim(&mut self) {
        let evicted = self.images.trim() | self.shadows.trim() | std::mem::take(&mut self.loose);
        Self::release_heap(evicted);
    }

    /// Nothing but the bars has shown for a while: keep icons and texts, let
    /// go of the big pictures.
    pub fn rest(&mut self) {
        self.images.rest();
        self.shadows.rest();
        self.layers.clear();
        self.canvases.retain(|(_, w, h, _)| w * h < 128 * 128);
        self.halos.clear();
        self.panes.rest();
        self.pages.clear();
        Self::release_heap(true);
    }

    fn release_heap(evicted: bool) {
        if evicted {
            crate::services::memory::give_back();
        }
    }

    /// Giving memory back to the system takes milliseconds: not in a frame,
    /// but when a window closes (`trim`) or nothing shows (`rest`).
    pub fn end_frame(&mut self) {
        self.paths.trim();
        self.text.end_frame();
        self.loose |= self.images.end_frame() | self.shadows.end_frame();
    }

    /// The end of something measured for a view (`ui::measure`).
    pub fn measured(&mut self) {
        self.text.measured();
        self.images.end_frame();
    }
}

pub fn child_count<M>(el: &Element<M>) -> usize {
    match &el.kind {
        Kind::Box { children, .. } | Kind::Overlay { children } => children.len(),
        Kind::CenterBox { .. } => 3,
        Kind::Ring { child: Some(_), .. } | Kind::Scroll { .. } => 1,
        _ => 0,
    }
}

pub fn child_at<M>(el: &Element<M>, i: usize) -> Option<&Element<M>> {
    match &el.kind {
        Kind::Box { children, .. } | Kind::Overlay { children } => children.get(i),
        Kind::CenterBox {
            start, center, end, ..
        } => match i {
            0 => start.as_deref(),
            1 => center.as_deref(),
            2 => end.as_deref(),
            _ => None,
        },
        Kind::Ring { child, .. } => child.as_deref().filter(|_| i == 0),
        Kind::Scroll { child, .. } => (i == 0).then_some(&**child),
        _ => None,
    }
}

fn child_mut<M>(el: &mut Element<M>, i: usize) -> Option<&mut Element<M>> {
    match &mut el.kind {
        Kind::Box { children, .. } | Kind::Overlay { children } => children.get_mut(i),
        Kind::CenterBox { start, center, end, .. } => [start, center, end].into_iter().nth(i)?.as_deref_mut(),
        Kind::Ring { child, .. } => child.as_deref_mut().filter(|_| i == 0),
        Kind::Scroll { child, .. } => (i == 0).then_some(&mut **child),
        _ => None,
    }
}

/// The first element with this key, in the order they are painted.
pub fn keyed_mut<'a, M>(el: &'a mut Element<M>, key: &str) -> Option<&'a mut Element<M>> {
    if el.key.as_deref() == Some(key) {
        return Some(el);
    }
    match &mut el.kind {
        Kind::Box { children, .. } | Kind::Overlay { children } => children.iter_mut().find_map(|c| keyed_mut(c, key)),
        Kind::CenterBox { start, center, end, .. } => [start, center, end].into_iter().flatten().find_map(|c| keyed_mut(c, key)),
        Kind::Ring { child, .. } => keyed_mut(child.as_deref_mut()?, key),
        Kind::Scroll { child, .. } => keyed_mut(child, key),
        _ => None,
    }
}

/// Element at `path` from `root`.
pub fn element_at<'a, M>(root: &'a Element<M>, path: &[u32]) -> Option<&'a Element<M>> {
    let mut el = root;
    for &i in path {
        el = child_at(el, i as usize)?;
    }
    Some(el)
}

/// What the pointer says as it goes from what is at `old` to what is at `new`: to the ones that are
/// not around both.
pub fn pointed<M>(tree: &Element<M>, old: Option<&[u32]>, new: Option<&[u32]>) -> Vec<M> {
    let from = old.zip(new).map_or(0, |(a, b)| a.iter().zip(b).take_while(|(x, y)| x == y).count() + 1);
    let each = |p: &[u32], entered: bool| (from..=p.len()).filter_map(|n| Some(element_at(tree, &p[..n])?.on_hover.as_ref()?(entered))).collect::<Vec<_>>();
    let left = old.map_or_else(Vec::new, |p| each(p, false));
    left.into_iter().chain(new.map_or_else(Vec::new, |p| each(p, true))).collect()
}

pub fn node_at<'a>(root: &'a LNode, path: &[u32]) -> Option<&'a LNode> {
    let mut n = root;
    for &i in path {
        n = n.children.get(i as usize)?;
    }
    Some(n)
}

/// Text actually displayed after `limit_chars`.
pub fn display_text(text: &str, limit: Option<usize>) -> Cow<'_, str> {
    match limit {
        Some(n) if text.chars().count() > n => {
            let mut s: String = text.chars().take(n).collect();
            s.push('…');
            Cow::Owned(s)
        }
        _ => Cow::Borrowed(text),
    }
}

pub fn is_vertical(angle: f32) -> bool {
    let a = angle.rem_euclid(360.0);
    (a - 90.0).abs() < 1.0 || (a - 270.0).abs() < 1.0
}

fn main_cross(dir: Direction, w: f32, h: f32) -> (f32, f32) {
    match dir {
        Direction::Row => (w, h),
        Direction::Column => (h, w),
    }
}

fn from_main_cross(dir: Direction, m: f32, c: f32) -> (f32, f32) {
    main_cross(dir, m, c)
}

fn resolve(
    content_plus: f32,
    min: Option<f32>,
    fixed: Option<f32>,
    max: Option<f32>,
    extra: f32,
) -> f32 {
    if let Some(f) = fixed {
        return f.max(0.0);
    }
    let mut v = content_plus.max(min.map(|m| m + extra).unwrap_or(0.0));
    if let Some(m) = max {
        v = v.min(m);
    }
    v.max(0.0)
}

/// Length along the track of a slider's knob (0 without one).
pub fn knob_len(knob: bool, grip: bool, thickness: f32, scale: super::scale::Scale) -> f32 {
    match (knob, grip) {
        (false, _) => 0.0,
        (true, true) => scale.px(4.0),
        (true, false) => knob_size(thickness, scale),
    }
}

/// Knob diameter of a slider.
pub fn knob_size(thickness: f32, scale: super::scale::Scale) -> f32 {
    thickness + scale.px(8.0)
}

/// Place a child of natural outer size `nat` inside `alloc` per its aligns.
fn place(alloc: RectF, nat: (f32, f32), halign: Align, valign: Align) -> RectF {
    let ax = |a: Align, start: f32, len: f32, n: f32| -> (f32, f32) {
        let n = n.min(len);
        match a {
            Align::Fill => (start, len),
            Align::Start => (start, n),
            Align::Center => (start + (len - n) / 2.0, n),
            Align::End => (start + len - n, n),
        }
    };
    let (x, w) = ax(halign, alloc.x, alloc.w, nat.0);
    let (y, h) = ax(valign, alloc.y, alloc.h, nat.1);
    RectF::new(x, y, w, h)
}

pub struct Layouter<'a> {
    pub cx: &'a mut Ctx,
    pub vs: &'a ViewState,
    path: Path,
}

struct Line {
    /// (main, cross) outer sizes of each child; hidden children are (0, 0).
    sizes: Vec<(f32, f32)>,
    total: f32,
    cross: f32,
    /// The room between two of them.
    spacing: f32,
}

impl<'a> Layouter<'a> {
    pub fn new(cx: &'a mut Ctx, vs: &'a ViewState) -> Self {
        Self {
            cx,
            vs,
            path: Vec::new(),
        }
    }

    fn style<'e, M>(&self, el: &'e Element<M>) -> Cow<'e, Style> {
        if el.hover.is_none() && el.pressed.is_none() {
            return Cow::Borrowed(&el.style);
        }
        effective(
            el,
            self.vs.is_hovered(&self.path),
            self.vs.is_pressed(&self.path),
        )
    }

    /// Lay out `root` to fill `w`x`h`.
    pub fn layout<M>(&mut self, root: &Element<M>, w: f32, h: f32) -> LNode {
        self.path.clear();
        let inh = self.cx.inherit();
        let nat = self.measure(root, &inh, w, h);
        let r = place(RectF::new(0.0, 0.0, w, h), nat, root.halign, root.valign);
        self.arrange(root, &inh, r)
    }

    /// The same, if the words in it that are new are shaped by then. None: there is more to do,
    /// that goes on from there the next time.
    pub fn layout_by<M>(&mut self, root: &Element<M>, w: f32, h: f32, until: std::time::Instant) -> Option<LNode> {
        self.cx.text.hurry(until);
        let node = self.layout(root, w, h);
        self.cx.text.kept_up().then_some(node)
    }

    fn with_child<R>(&mut self, i: usize, f: impl FnOnce(&mut Self) -> R) -> R {
        self.path.push(i as u32);
        let r = f(self);
        self.path.pop();
        r
    }

    /// Natural outer size (margins included) within `maxw` x `maxh`.
    pub fn measure<M>(
        &mut self,
        el: &Element<M>,
        inh: &Inherit,
        maxw: f32,
        maxh: f32,
    ) -> (f32, f32) {
        if !el.visible {
            return (0.0, 0.0);
        }
        let st = self.style(el);
        let (m, p, min_width, min_height) = super::style::css_box(&st);
        if let (Some(w), Some(h)) = (st.width, st.height) {
            return (w.max(0.0) + m.left + m.right, h.max(0.0) + m.top + m.bottom);
        }
        let inh2 = inh.child(&st);
        let bw = st.borders();
        let ph = p.left + p.right + bw.left + bw.right;
        let pv = p.top + p.bottom + bw.top + bw.bottom;
        let bw_avail = st
            .width
            .unwrap_or_else(|| (maxw - m.left - m.right).min(st.max_width.unwrap_or(INF)));
        let bh_avail = st
            .height
            .unwrap_or_else(|| (maxh - m.top - m.bottom).min(st.max_height.unwrap_or(INF)));
        let (cw, ch) = self.content_size(
            el,
            &inh2,
            (bw_avail - ph).max(0.0),
            (bh_avail - pv).max(0.0),
        );
        let w = resolve(cw + ph, min_width, st.width, st.max_width, ph);
        let h = resolve(ch + pv, min_height, st.height, st.max_height, pv);
        (w + m.left + m.right, h + m.top + m.bottom)
    }

    #[allow(clippy::too_many_arguments)]
    fn line<'e, M: 'e>(
        &mut self,
        n: usize,
        get: impl Fn(usize) -> Option<&'e Element<M>>,
        dir: Direction,
        spacing: f32,
        homogeneous: bool,
        l: f32,
        c: f32,
        inh: &Inherit,
    ) -> Line {
        let mut sizes = vec![(0.0, 0.0); n];
        let mut vis = Vec::new();
        for (i, s) in sizes.iter_mut().enumerate() {
            let Some(ch) = get(i) else { continue };
            if !ch.visible {
                continue;
            }
            vis.push(i);
            let (mw, mh) = from_main_cross(dir, l, c);
            let (w, h) = self.with_child(i, |me| me.measure(ch, inh, mw, mh));
            *s = main_cross(dir, w, h);
        }
        let gaps = vis.len().saturating_sub(1) as f32;
        let mut spacing = spacing;
        // On a fractional scale each part of a line rounds on its own and they
        // may add up to some pixels more than the line. The gaps give them, not
        // the longest of the parts.
        if gaps > 0.0 && spacing > 0.0 && l.is_finite() && self.cx.scale.factor().fract() != 0.0 && !homogeneous {
            let over = vis.iter().map(|&i| sizes[i].0).sum::<f32>() + spacing * gaps - l;
            if over > 0.01 && over <= gaps + 1.0 {
                spacing -= (over / gaps).min(spacing / 2.0);
            }
        }
        let sp = spacing * gaps;
        let remeasure = |me: &mut Self, i: usize, main: f32| -> (f32, f32) {
            let ch = get(i).expect("visible child");
            let (mw, mh) = from_main_cross(dir, main, c);
            let (w, h) = me.with_child(i, |me| me.measure(ch, inh, mw, mh));
            main_cross(dir, w, h)
        };
        if homogeneous && !vis.is_empty() {
            let mut each = vis.iter().map(|&i| sizes[i].0).fold(0.0, f32::max);
            if l.is_finite() && each * vis.len() as f32 + sp > l {
                each = ((l - sp) / vis.len() as f32).max(0.0);
                for &i in &vis {
                    sizes[i] = remeasure(self, i, each);
                }
            }
            for &i in &vis {
                sizes[i].0 = sizes[i].0.max(each);
            }
        } else {
            let total: f32 = vis.iter().map(|&i| sizes[i].0).sum::<f32>() + sp;
            if l.is_finite() && total > l + 0.01 {
                let mut deficit = total - l;
                let mut order = vis.clone();
                order.sort_by(|&a, &b| sizes[b].0.total_cmp(&sizes[a].0));
                for i in order {
                    if deficit <= 0.01 {
                        break;
                    }
                    let old = sizes[i].0;
                    let target = (old - deficit).max(0.0);
                    let new = remeasure(self, i, target);
                    if new.0 < old {
                        deficit -= old - new.0;
                        sizes[i] = new;
                    }
                }
            }
        }
        let total = vis.iter().map(|&i| sizes[i].0).sum::<f32>() + sp;
        let cross = vis.iter().map(|&i| sizes[i].1).fold(0.0, f32::max);
        Line {
            sizes,
            total,
            cross,
            spacing,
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

    fn content_size<M>(&mut self, el: &Element<M>, inh: &Inherit, cw: f32, ch: f32) -> (f32, f32) {
        match &el.kind {
            Kind::Box {
                dir,
                spacing,
                homogeneous,
                children,
            } => {
                let (l, c) = main_cross(*dir, cw, ch);
                let line = self.line(
                    children.len(),
                    |i| children.get(i),
                    *dir,
                    *spacing,
                    *homogeneous,
                    l,
                    c,
                    inh,
                );
                from_main_cross(*dir, line.total, line.cross)
            }
            Kind::CenterBox { dir, .. } => {
                let (l, c) = main_cross(*dir, cw, ch);
                let mut s = [(0.0, 0.0); 3];
                for (i, slot) in s.iter_mut().enumerate() {
                    if let Some(chd) = child_at(el, i) {
                        let (mw, mh) = from_main_cross(*dir, l, c);
                        let (w, h) = self.with_child(i, |me| me.measure(chd, inh, mw, mh));
                        *slot = main_cross(*dir, w, h);
                    }
                }
                let min = s[0].0 + s[1].0 + s[2].0;
                let nat = if s[1].0 > 0.0 {
                    s[0].0.max(s[2].0) * 2.0 + s[1].0
                } else {
                    min
                };
                let main = nat.min(l).max(min);
                let cross = s.iter().map(|v| v.1).fold(0.0, f32::max);
                from_main_cross(*dir, main, cross)
            }
            Kind::Overlay { children } => {
                let mut r: (f32, f32) = (0.0, 0.0);
                for (i, c) in children.iter().enumerate() {
                    let (w, h) = self.with_child(i, |me| me.measure(c, inh, cw, ch));
                    r = (r.0.max(w), r.1.max(h));
                }
                r
            }
            Kind::Text {
                text,
                ellipsize,
                wrap,
                angle,
                limit_chars,
            } => {
                let t = display_text(text, *limit_chars);
                let spec = Self::text_spec(inh, &t, *ellipsize, *wrap);
                if is_vertical(*angle) {
                    let (w, h) = self.cx.text.measure(&spec, Some(ch));
                    (h, w)
                } else {
                    self.cx.text.measure(&spec, Some(cw))
                }
            }
            Kind::Image { path, .. } => match self.cx.images.dimensions(path) {
                Some((iw, ih)) => {
                    let (iw, ih) = (self.cx.scale.px(iw as f32), self.cx.scale.px(ih as f32));
                    let s = (cw / iw).min(ch / ih).min(1.0);
                    (iw * s, ih * s)
                }
                None => (0.0, 0.0),
            },
            Kind::Icon { size, .. } => (*size, *size),
            Kind::Slider {
                dir,
                thickness,
                knob,
                grip,
                ..
            } => {
                let cross = if *grip {
                    *thickness + self.cx.scale.px(12.0)
                } else if knob.is_some() {
                    knob_size(*thickness, self.cx.scale)
                } else {
                    *thickness
                };
                from_main_cross(*dir, self.cx.scale.px(32.0), cross)
            }
            Kind::Progress { dir, thickness, .. } => from_main_cross(*dir, 0.0, *thickness),
            Kind::Ring {
                thickness, child, ..
            } => {
                let inner = match child {
                    Some(c) => self.with_child(0, |me| me.measure(c, inh, cw, ch)),
                    None => (0.0, 0.0),
                };
                let d = inner.0.max(inner.1) + 2.0 * thickness;
                (d, d)
            }
            Kind::Input {
                value, placeholder, masked, ..
            } => {
                let shown_cow = super::element::shown_input(value, *masked);
                let value = &*shown_cow;
                let shown = if value.is_empty() { placeholder.as_str() } else { value };
                let spec = Self::text_spec(inh, shown, super::element::Ellipsize::None, false);
                let (w, h) = self.cx.text.measure(&spec, None);
                ((w + self.cx.scale.px(2.0)).min(cw), h)
            }
            Kind::Scroll { child, .. } => {
                let (w, h) = self.with_child(0, |me| me.measure(child, inh, cw, INF));
                (w, if ch.is_finite() { h.min(ch) } else { h })
            }
            Kind::Spacer | Kind::Canvas { .. } | Kind::TextArea { .. } => (0.0, 0.0),
        }
    }

    /// Final layout of `el` in its allocation `outer` (margins included).
    pub fn arrange<M>(&mut self, el: &Element<M>, inh: &Inherit, outer: RectF) -> LNode {
        if !el.visible {
            return LNode {
                rect: RectF::new(outer.x, outer.y, 0.0, 0.0),
                ..Default::default()
            };
        }
        let st = self.style(el);
        let (m, p, ..) = super::style::css_box(&st);
        let inh2 = inh.child(&st);
        let mut b = outer.inset(m.top, m.right, m.bottom, m.left);
        // max_* caps even a Fill allocation
        b.w = b.w.min(st.max_width.unwrap_or(INF));
        b.h = b.h.min(st.max_height.unwrap_or(INF));
        // Snap to whole pixels for crisp edges.
        let (x0, y0) = (b.x.round(), b.y.round());
        let rect = RectF::new(
            x0,
            y0,
            (b.right().round() - x0).max(0.0),
            (b.bottom().round() - y0).max(0.0),
        );
        let bw = st.borders();
        let content = rect.inset(
            p.top + bw.top,
            p.right + bw.right,
            p.bottom + bw.bottom,
            p.left + bw.left,
        );
        let mut node = LNode {
            rect,
            content,
            visible: true,
            children: Vec::new(),
            clip: None,
            scroll_max: 0.0,
            scroll_off: 0.0,
            paint_outset: 0.0,
            bounds: None,
            untouched: el.untouched,
            takes: takes(el),
        };
        if matches!(el.kind, Kind::Canvas { .. }) && st.color.is_some() && crate::theme::is_glass() {
            node.paint_outset = super::glass::halo::reach(rect.h * 0.7) as f32;
        }
        if let Kind::Text {
            text,
            ellipsize,
            wrap,
            angle,
            limit_chars,
        } = &el.kind
        {
            let shown = display_text(text, *limit_chars);
            let spec = Self::text_spec(&inh2, &shown, *ellipsize, *wrap);
            let max_w = if is_vertical(*angle) {
                content.h
            } else {
                content.w
            };
            node.paint_outset = self.cx.text.overhang(&spec, Some(max_w));
            if let Some(s) = inh2.shadow {
                node.paint_outset += s.blur.max(0.0).round() * 2.0 + s.x.abs().max(s.y.abs());
            }
            if crate::theme::is_glass() {
                node.paint_outset = node.paint_outset.max(super::glass::halo::reach(inh2.size) as f32);
            }
        }
        match &el.kind {
            Kind::Box {
                dir,
                spacing,
                homogeneous,
                children,
            } => {
                let dir = *dir;
                let (l, c) = main_cross(dir, content.w, content.h);
                let line = self.line(
                    children.len(),
                    |i| children.get(i),
                    dir,
                    *spacing,
                    *homogeneous,
                    l,
                    c,
                    &inh2,
                );
                let vis: Vec<usize> = (0..children.len())
                    .filter(|&i| children[i].visible)
                    .collect();
                let mut mains: Vec<f32> = line.sizes.iter().map(|s| s.0).collect();
                let spacing = line.spacing;
                let sp_total = spacing * vis.len().saturating_sub(1) as f32;
                if *homogeneous && !vis.is_empty() {
                    let each = ((l - sp_total) / vis.len() as f32).max(0.0);
                    for &i in &vis {
                        mains[i] = each;
                    }
                } else {
                    let extra = l - line.total;
                    let exp: Vec<usize> = vis
                        .iter()
                        .copied()
                        .filter(|&i| children[i].expand)
                        .collect();
                    if extra > 0.0 && !exp.is_empty() {
                        for &i in &exp {
                            mains[i] += extra / exp.len() as f32;
                        }
                    }
                }
                let (start_main, start_cross) = main_cross(dir, content.x, content.y);
                let mut pos = start_main;
                for (i, ch) in children.iter().enumerate() {
                    if !ch.visible {
                        let (x, y) = from_main_cross(dir, pos, start_cross);
                        node.children.push(LNode {
                            rect: RectF::new(x, y, 0.0, 0.0),
                            ..Default::default()
                        });
                        continue;
                    }
                    let (ax, ay) = from_main_cross(dir, pos, start_cross);
                    let (aw, ah) = from_main_cross(dir, mains[i], c);
                    let alloc = RectF::new(ax, ay, aw, ah);
                    let nat = from_main_cross(dir, line.sizes[i].0, line.sizes[i].1);
                    let r = place(alloc, nat, ch.halign, ch.valign);
                    let n = self.with_child(i, |me| me.arrange(ch, &inh2, r));
                    node.children.push(n);
                    pos += mains[i] + spacing;
                }
            }
            Kind::CenterBox { dir, halfway, .. } => {
                let dir = *dir;
                let (l, c) = main_cross(dir, content.w, content.h);
                let (sm, sc) = main_cross(dir, content.x, content.y);
                let mut nat = [(0.0f32, 0.0f32); 3];
                for (i, slot) in nat.iter_mut().enumerate() {
                    if let Some(ch) = child_at(el, i) {
                        let (mw, mh) = from_main_cross(dir, l, c);
                        let (w, h) = self.with_child(i, |me| me.measure(ch, &inh2, mw, mh));
                        *slot = main_cross(dir, w, h);
                    }
                }
                let s = nat[0].0.min(l);
                let e = nat[2].0.min((l - s).max(0.0));
                let (cx, cm) = center_slot(l, s, e, nat[1].0, *halfway);
                let slots = [(0.0, s), (cx, cm), (l - e, e)];
                for (i, (off, len)) in slots.into_iter().enumerate() {
                    match child_at(el, i) {
                        Some(ch) => {
                            let (ax, ay) = from_main_cross(dir, sm + off, sc);
                            let (aw, ah) = from_main_cross(dir, len, c);
                            let n = from_main_cross(dir, nat[i].0.min(len), nat[i].1);
                            let r = place(RectF::new(ax, ay, aw, ah), n, ch.halign, ch.valign);
                            let n = self.with_child(i, |me| me.arrange(ch, &inh2, r));
                            node.children.push(n);
                        }
                        None => node.children.push(LNode::default()),
                    }
                }
            }
            Kind::Overlay { children } => {
                for (i, ch) in children.iter().enumerate() {
                    let n = self.with_child(i, |me| {
                        let nat = me.measure(ch, &inh2, content.w, content.h);
                        let r = place(content, nat, ch.halign, ch.valign);
                        me.arrange(ch, &inh2, r)
                    });
                    node.children.push(n);
                }
            }
            Kind::Ring {
                child: Some(ch),
                thickness,
                ..
            } => {
                let t = *thickness;
                let inner = content.inset(t, t, t, t);
                let n = self.with_child(0, |me| {
                    let nat = me.measure(ch, &inh2, inner.w, inner.h);
                    let r = place(inner, nat, ch.halign, ch.valign);
                    me.arrange(ch, &inh2, r)
                });
                node.children.push(n);
            }
            Kind::TextArea { key, area, .. } => {
                let (unit, focused) = (self.cx.scale.factor(), self.vs.has_focus(key));
                (node.scroll_max, node.scroll_off) =
                    area.lock().layout(&mut self.cx.text, &inh2, unit, content.w, content.h, focused);
            }
            Kind::Scroll { key, child, .. } => {
                let h = self.with_child(0, |me| me.measure(child, &inh2, content.w, INF).1);
                node.scroll_max = (h - content.h).max(0.0);
                node.scroll_off = self.vs.scroll_offset(key).clamp(0.0, node.scroll_max);
                let at = |me: &mut Self, off: f32| {
                    me.with_child(0, |me| {
                        let alloc = RectF::new(
                            content.x,
                            content.y - off.round(),
                            content.w,
                            h.max(content.h),
                        );
                        let nat = me.measure(child, &inh2, content.w, alloc.h);
                        let r = place(alloc, nat, child.halign, Align::Fill);
                        me.arrange(child, &inh2, r)
                    })
                };
                node.children.push(at(self, node.scroll_off));
                node.clip = Some(content);
                // A list that changed while it rested still does it on a row.
                if node.scroll_off > 0.0 && !self.vs.moving.loose(key) {
                    let unit = self.cx.scale.px(super::rows::STEP);
                    let rest = super::rows::stops(el, &node, unit).map_or(node.scroll_off, |s| s.rest(node.scroll_off));
                    if rest != node.scroll_off {
                        node.scroll_off = rest;
                        node.children = vec![at(self, rest)];
                    }
                }
            }
            _ => {}
        }
        if el.clips {
            node.clip = Some(content);
        }
        node.bounds = super::paint::bounds_of(el, &node);
        node
    }
}

/// Where the center of a `center_box` goes and what it takes, `cm` long, on a
/// line of `l` between a start of `s` and an end of `e`.
pub fn center_slot(l: f32, s: f32, e: f32, cm: f32, halfway: Option<f32>) -> (f32, f32) {
    let mut cm = cm.min((l - s - e).max(0.0));
    let mut cx = match halfway {
        Some(off) => (s + l - e - cm) / 2.0 + off,
        None => (l - cm) / 2.0,
    };
    if cx < s {
        cx = s;
    }
    if cx + cm > l - e {
        cx = (l - e - cm).max(s);
        cm = cm.min(l - e - cx);
    }
    (cx, cm)
}

fn takes<M>(el: &Element<M>) -> bool {
    el.on_click.is_some()
        || el.on_right_click.is_some()
        || el.on_middle_click.is_some()
        || el.on_scroll.is_some()
        || el.on_hover.is_some()
        || el.on_drag.is_some()
        || el.on_pointer.is_some()
        || el.hover.is_some()
        || el.tooltip.is_some()
}

/// Deepest element under (x, y), as a path. None if outside the root.
///
/// What a negative margin takes out of its box is painted there, and the
/// pointer finds it too if it does something with it.
pub fn hit_test(root: &LNode, x: f32, y: f32) -> Option<Path> {
    /// `out`: a box over this one doesn't reach there, and nothing since then
    /// takes the pointer.
    fn rec(n: &LNode, x: f32, y: f32, out: bool, path: &mut Path) -> bool {
        if !n.visible || n.untouched {
            return false;
        }
        let on = n.rect.contains(x, y);
        let out = !on || out && !n.takes;
        if n.clip.is_none_or(|c| c.contains(x, y)) {
            for (i, c) in n.children.iter().enumerate().rev() {
                path.push(i as u32);
                if rec(c, x, y, out, path) {
                    return true;
                }
                path.pop();
            }
        }
        on && !out
    }
    let mut p = Vec::new();
    root.rect.contains(x, y).then_some(())?;
    rec(root, x, y, false, &mut p).then_some(p)
}

/// Rectangles of the visible content of a window: elements that paint
/// something or react to input, without descending into them. Used for the
/// click-through input shape and close-on-outside.
pub fn content_rects<M>(el: &Element<M>, n: &LNode, out: &mut Vec<RectF>) {
    if !el.visible || el.untouched || !n.visible || n.rect.w <= 0.0 || n.rect.h <= 0.0 {
        return;
    }
    let paints = el.style.background.is_some_and(|c| c.a > 0)
        || el.style.shadows.iter().any(|s| !s.inset && s.color.a > 0)
        || el.on_click.is_some()
        || el.on_right_click.is_some()
        || el.on_middle_click.is_some()
        || el.on_scroll.is_some()
        || el.on_drag.is_some()
        || !matches!(
            el.kind,
            Kind::Box { .. } | Kind::CenterBox { .. } | Kind::Overlay { .. } | Kind::Spacer
        );
    if paints {
        out.push(n.rect);
        return;
    }
    for (i, c) in n.children.iter().enumerate() {
        if let Some(ce) = child_at(el, i) {
            content_rects(ce, c, out);
        }
    }
}
