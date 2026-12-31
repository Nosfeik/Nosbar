//! Test probes over laid-out trees, for the "nothing moves" checks of the
//! views (`views::stability`):
//!
//! * `Probe::interaction_shifts`: hover and press every interactive element
//!   of a tree and report anything that moves or changes size, and any
//!   hover/pressed style that touches more than backgrounds and colors.
//! * `Probe::ink`: where the texts, icons and images of a tree end up, so a
//!   view built in two states (a toggle on and off, another clock width)
//!   can be compared with `moved`.

use super::element::{Element, Kind, Shows, Style};
use super::layout::{child_at, child_count, hit_test, Ctx, LNode, Layouter, RectF};
use super::state::ViewState;
use super::style::effective;

/// One thing that moved while an element was hovered or pressed.
#[derive(Clone, Debug, PartialEq)]
pub struct Shift {
    /// The element hovered or pressed (key, tooltip or first text) and its path.
    pub element: String,
    /// "hover" or "pressed".
    pub state: &'static str,
    pub detail: String,
}

impl std::fmt::Display for Shift {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} [{}]: {}", self.element, self.state, self.detail)
    }
}

/// A text, icon or image of a laid-out tree.
#[derive(Clone, Debug, PartialEq)]
pub struct Ink {
    /// Key (or transition name) of the nearest named ancestor, "" = root.
    pub anchor: String,
    /// Path from that ancestor.
    pub rel: Vec<u32>,
    /// "text:…", "icon:…" or "image:…".
    pub what: String,
    /// Border box (x, y, w, h), logical px.
    pub rect: (f32, f32, f32, f32),
}

impl Ink {
    fn id(&self) -> (&str, &[u32], &str) {
        (&self.anchor, &self.rel, &self.what)
    }
}

/// Keeps one engine context (fonts, images) across many layouts.
#[derive(Default)]
pub struct Probe {
    cx: Ctx,
}

/// Style fields a hover or press may change: they repaint, never move.
fn moving_fields(base: &Style, s: &Style) -> Vec<&'static str> {
    let mut out = Vec::new();
    macro_rules! check {
        ($($f:ident),*) => { $( if base.$f != s.$f { out.push(stringify!($f)); } )* };
    }
    check!(
        border_width,
        border_sides,
        radius,
        padding,
        margin,
        min_width,
        min_height,
        width,
        height,
        max_width,
        max_height,
        font,
        font_size,
        font_weight,
        image_position
    );
    out
}

fn interactive<M>(el: &Element<M>) -> bool {
    el.on_click.is_some()
        || el.on_right_click.is_some()
        || el.on_middle_click.is_some()
        || el.on_scroll.is_some()
        || el.on_drag.is_some()
        || el.on_pointer.is_some()
        || el.hover.is_some()
        || el.pressed.is_some()
        || matches!(el.kind, Kind::Slider { .. } | Kind::Input { .. })
}

/// Short name of an element for reports.
pub fn describe<M>(el: &Element<M>, path: &[u32]) -> String {
    fn first_text<M>(el: &Element<M>) -> Option<String> {
        if let Kind::Text { text, .. } = &el.kind {
            return Some(text.chars().take(24).collect());
        }
        (0..child_count(el)).find_map(|i| child_at(el, i).and_then(first_text))
    }
    let name = el
        .key
        .as_deref()
        .map(str::to_owned)
        .or_else(|| el.transition.as_deref().map(|t| format!("~{t}")))
        .or_else(|| el.tooltip.clone().map(|t| format!("\"{t}\"")))
        .or_else(|| first_text(el).map(|t| format!("'{t}'")))
        .unwrap_or_else(|| "?".into());
    format!("{name} @{path:?}")
}

/// First difference between two layouts of the same tree.
fn first_diff(a: &LNode, b: &LNode, path: &mut Vec<u32>) -> Option<String> {
    if a.visible != b.visible || (a.visible && (a.rect != b.rect || a.content != b.content || a.clip != b.clip)) {
        return Some(format!("{path:?} {:?} -> {:?}", a.rect, b.rect));
    }
    if a.children.len() != b.children.len() {
        return Some(format!("{path:?} children {} -> {}", a.children.len(), b.children.len()));
    }
    for (i, (ca, cb)) in a.children.iter().zip(&b.children).enumerate() {
        path.push(i as u32);
        if let Some(d) = first_diff(ca, cb, path) {
            return Some(d);
        }
        path.pop();
    }
    None
}

fn ink_of(what: String, n: &LNode) -> (String, (f32, f32, f32, f32)) {
    let r: RectF = n.rect;
    (what, (r.x, r.y, r.w, r.h))
}

impl Probe {
    pub fn new() -> Self {
        Self::default()
    }

    fn layout<M>(&mut self, el: &Element<M>, w: f32, h: f32, vs: &ViewState) -> LNode {
        let n = Layouter::new(&mut self.cx, vs).layout(el, w, h);
        self.cx.end_frame();
        n
    }

    /// Hover, then press, every visible interactive element of `el` laid
    /// out in `w`x`h`: everything that moves or resizes, and every
    /// hover/pressed style that changes a size field.
    pub fn interaction_shifts<M>(&mut self, el: &Element<M>, w: f32, h: f32) -> Vec<Shift> {
        let base = self.layout(el, w, h, &ViewState::default());
        let mut targets = Vec::new();
        collect(el, &base, &mut Vec::new(), &mut targets);
        let mut out = Vec::new();
        for path in targets {
            let Some(target) = super::layout::element_at(el, &path) else { continue };
            let name = describe(target, &path);
            for (state, hovered, pressed) in [("hover", true, false), ("pressed", true, true)] {
                let st = effective(target, hovered, pressed);
                let fields = moving_fields(&target.style, &st);
                if !fields.is_empty() {
                    out.push(Shift { element: name.clone(), state, detail: format!("style changes {fields:?}") });
                }
            }
            let node = super::layout::node_at(&base, &path).expect("laid out");
            let (cx, cy) = (node.rect.x + node.rect.w / 2.0, node.rect.y + node.rect.h / 2.0);
            let hover = hit_test(&base, cx, cy).filter(|p| p.starts_with(&path)).unwrap_or_else(|| path.clone());
            let mut vs = ViewState { hover: Some(hover), ..Default::default() };
            let hovered = self.layout(el, w, h, &vs);
            if let Some(d) = first_diff(&base, &hovered, &mut Vec::new()) {
                out.push(Shift { element: name.clone(), state: "hover", detail: d });
            }
            if target.on_click.is_some() || target.pressed.is_some() {
                vs.pressed = Some(path.clone());
                let pressed = self.layout(el, w, h, &vs);
                if let Some(d) = first_diff(&base, &pressed, &mut Vec::new()) {
                    out.push(Shift { element: name, state: "pressed", detail: d });
                }
            }
        }
        out
    }

    /// Number of interactive elements `interaction_shifts` would try.
    pub fn interactive_count<M>(&mut self, el: &Element<M>, w: f32, h: f32) -> usize {
        let base = self.layout(el, w, h, &ViewState::default());
        let mut targets = Vec::new();
        collect(el, &base, &mut Vec::new(), &mut targets);
        targets.len()
    }

    /// Texts, icons and images of `el` laid out in `w`x`h`.
    pub fn ink<M>(&mut self, el: &Element<M>, w: f32, h: f32) -> Vec<Ink> {
        let base = self.layout(el, w, h, &ViewState::default());
        let mut out = Vec::new();
        walk_ink(el, &base, String::new(), &mut Vec::new(), &mut out);
        out
    }

    /// Border box of the first element keyed (or transition-named) `key`
    /// (logical px).
    pub fn rect_of<M>(&mut self, el: &Element<M>, w: f32, h: f32, key: &str) -> Option<(f32, f32, f32, f32)> {
        fn find<M>(el: &Element<M>, n: &LNode, key: &str) -> Option<RectF> {
            if !el.visible || !n.visible {
                return None;
            }
            if el.key.as_deref() == Some(key) || el.transition.as_deref() == Some(key) {
                return Some(n.rect);
            }
            (0..child_count(el)).find_map(|i| find(child_at(el, i)?, n.children.get(i)?, key))
        }
        let base = self.layout(el, w, h, &ViewState::default());
        find(el, &base, key).map(|r| (r.x, r.y, r.w, r.h))
    }
}

fn collect<M>(el: &Element<M>, n: &LNode, path: &mut Vec<u32>, out: &mut Vec<Vec<u32>>) {
    if !el.visible || !n.visible || n.rect.w <= 0.0 || n.rect.h <= 0.0 {
        return;
    }
    if interactive(el) {
        out.push(path.clone());
    }
    for i in 0..child_count(el) {
        if let (Some(c), Some(cn)) = (child_at(el, i), n.children.get(i)) {
            path.push(i as u32);
            collect(c, cn, path, out);
            path.pop();
        }
    }
}

fn walk_ink<M>(el: &Element<M>, n: &LNode, anchor: String, rel: &mut Vec<u32>, out: &mut Vec<Ink>) {
    if !el.visible || !n.visible || el.shows == Shows::Moving {
        return;
    }
    let (anchor, mut fresh) = match el.key.as_deref().or(el.transition.as_deref()) {
        Some(k) => (k.to_owned(), Vec::new()),
        None => (anchor, rel.clone()),
    };
    let what = match &el.kind {
        Kind::Text { text, .. } => Some(format!("text:{text}")),
        Kind::Icon { name, .. } => Some(format!("icon:{name}")),
        Kind::Image { path, .. } => Some(format!("image:{}", path.display())),
        _ => None,
    };
    if let Some(what) = what {
        let (what, rect) = ink_of(what, n);
        out.push(Ink { anchor: anchor.clone(), rel: fresh.clone(), what, rect });
    }
    for i in 0..child_count(el) {
        if let (Some(c), Some(cn)) = (child_at(el, i), n.children.get(i)) {
            fresh.push(i as u32);
            walk_ink(c, cn, anchor.clone(), &mut fresh, out);
            fresh.pop();
        }
    }
}

/// Inks present in both `a` and `b` (same anchor, path and content) that
/// moved or changed size by more than `tolerance` px.
pub fn moved(a: &[Ink], b: &[Ink], tolerance: f32) -> Vec<String> {
    let mut out = Vec::new();
    for (i, x) in a.iter().enumerate() {
        // The n-th of a repeated name pairs with the n-th one in `b`.
        let nth = a[..i].iter().filter(|p| p.id() == x.id()).count();
        let Some(y) = b.iter().filter(|y| y.id() == x.id()).nth(nth) else { continue };
        let (ax, ay, aw, ah) = x.rect;
        let (bx, by, bw, bh) = y.rect;
        let off = (ax - bx).abs().max((ay - by).abs()).max((aw - bw).abs()).max((ah - bh).abs());
        if off > tolerance {
            out.push(format!("{} {:?} {}: {:?} -> {:?}", x.anchor, x.rel, x.what, x.rect, y.rect));
        }
    }
    out
}

/// Inks of `a` with the same content as one in `b`: used to tell that a
/// scenario compared what it meant to.
pub fn matched(a: &[Ink], b: &[Ink]) -> usize {
    a.iter().filter(|x| b.iter().any(|y| y.id() == x.id())).count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{row, text, Edges};

    #[test]
    fn a_hover_that_pads_is_caught_and_one_that_paints_is_not() {
        let painted = row::<()>(vec![text("a"), text("b")
            .hover(Style { background: Some(crate::ui::Color::rgb(1, 2, 3)), ..Style::new() })
            .on_click(())]);
        assert!(Probe::new().interaction_shifts(&painted, 200.0, 40.0).is_empty());
        let padded = row::<()>(vec![text("a")
            .hover(Style { padding: Edges::all(2.0), ..Style::new() })
            .on_click(()), text("b")]);
        let found = Probe::new().interaction_shifts(&padded, 200.0, 40.0);
        assert!(found.iter().any(|s| s.detail.contains("padding")), "{found:?}");
        assert!(found.iter().any(|s| s.state == "hover" && s.detail.contains("->")), "{found:?}");
    }

    #[test]
    fn repeated_names_pair_in_order() {
        let ink = |x: f32| Ink { anchor: "a".into(), rel: vec![], what: "text:x".into(), rect: (x, 0.0, 1.0, 1.0) };
        assert!(moved(&[ink(0.0), ink(5.0)], &[ink(0.0), ink(5.0)], 0.0).is_empty());
        assert_eq!(moved(&[ink(0.0), ink(5.0)], &[ink(0.0), ink(6.0)], 0.0).len(), 1);
    }
}
