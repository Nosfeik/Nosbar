//! Hover lifetime and presentation shared by the X11 tooltip window.
use std::time::{Duration, Instant};

use super::element::{text_with, Color, Direction, Edges, Element, Ellipsize, Font, FontWeight, Kind, Radius, Shadow, Shows};
use super::layout::{child_at, child_count, element_at, node_at, LNode, RectF};
use super::state::Path;
use super::Rect;

pub const DELAY: Duration = Duration::from_millis(600);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub window: u32,
    pub path: Path,
    pub text: String,
}

#[derive(Default)]
pub struct Hover {
    pub target: Option<Target>,
    pub deadline: Option<Instant>,
    pub pointer: (i32, i32),
}

impl Hover {
    /// Returns true when an existing popup must be removed. Motion inside the
    /// same target does not restart the timer or revive a clicked tooltip.
    pub fn update(&mut self, target: Option<Target>, now: Instant) -> bool {
        if self.target == target {
            return false;
        }
        self.deadline = target.as_ref().map(|_| now + DELAY);
        self.target = target;
        true
    }

    pub fn dismiss(&mut self) {
        self.deadline = None;
    }

    pub fn take_due(&mut self, now: Instant) -> Option<&Target> {
        if self.deadline.is_some_and(|d| d <= now) {
            self.deadline = None;
            self.target.as_ref()
        } else {
            None
        }
    }
}

/// Corner of a tip of `size` for the control at `path`, out of its box: below
/// it, above or at a side, where it covers the least of what is around. Its
/// window is laid out in `root`, `shift` from the screen. None: over something
/// too big for that, or with no room.
pub fn place<M>(tree: &Element<M>, root: &LNode, path: &[u32], shift: (f32, f32), size: (u32, u32), mon: Rect) -> Option<(i32, i32)> {
    let on = node_at(root, path)?.rect;
    if on.w > mon.w as f32 / 2.0 || on.h > mon.h as f32 / 3.0 {
        return None;
    }
    let mut around = Vec::new();
    leaves(tree, root, &mut Vec::new(), path, None, &mut around);
    let (w, h) = (size.0 as f32, size.1 as f32);
    let (cx, cy) = (on.x + (on.w - w) / 2.0, on.y + (on.h - h) / 2.0);
    let (x0, y0) = (mon.x as f32 - shift.0, mon.y as f32 - shift.1);
    let (x1, y1) = (x0 + mon.w as f32, y0 + mon.h as f32);
    // Centered on it, or against the edge of the screen.
    let along = |v: f32, len: f32, lo: f32, hi: f32| v.min(hi - len).max(lo);
    let mut spots = [
        (along(cx, w, x0, x1), on.bottom()),
        (along(cx, w, x0, x1), on.y - h),
        (on.x - w, along(cy, h, y0, y1)),
        (on.right(), along(cy, h, y0, y1)),
    ];
    // The ones of a column, all at the same side.
    let parent = path.split_last().and_then(|(_, up)| element_at(tree, up));
    if parent.is_some_and(|p| matches!(p.kind, Kind::Box { dir: Direction::Column, .. }) && child_count(p) > 1) {
        spots.rotate_left(2);
    }
    let fits = |&(x, y): &(f32, f32)| x >= x0 && y >= y0 && x + w <= x1 && y + h <= y1;
    let covers = |&(x, y): &(f32, f32)| {
        let tip = RectF::new(x, y, w, h);
        around.iter().filter(|r| r.intersect(&tip).is_some_and(|i| i.w > 1.0 && i.h > 1.0)).count()
    };
    let (x, y) = spots.into_iter().filter(fits).min_by_key(covers)?;
    Some(((x + shift.0).round() as i32, (y + shift.1).round() as i32))
}

/// What shows by itself, but not inside `skip`.
fn leaves<M>(el: &Element<M>, n: &LNode, path: &mut Vec<u32>, skip: &[u32], clip: Option<RectF>, out: &mut Vec<RectF>) {
    if !el.visible || el.style.opacity <= 0.0 || path == skip || el.shows == Shows::Moving {
        return;
    }
    let count = child_count(el);
    if count == 0 {
        let empty = matches!(el.kind, Kind::Spacer | Kind::Box { .. } | Kind::Overlay { .. }) && el.style.background.is_none();
        let seen = clip.map_or(Some(n.rect), |c| c.intersect(&n.rect));
        out.extend(seen.filter(|_| !empty));
    }
    let clip = match (n.clip, clip) {
        (Some(a), Some(b)) => Some(a.intersect(&b).unwrap_or_default()),
        (a, b) => a.or(b),
    };
    for i in 0..count {
        if let (Some(c), Some(cn)) = (child_at(el, i), n.children.get(i)) {
            path.push(i as u32);
            leaves(c, cn, path, skip, clip, out);
            path.pop();
        }
    }
}

/// As the notch and its bar have it, which have a font of their own.
pub fn condensed<M>(tip: &mut Element<M>) {
    let s = &mut tip.style;
    s.font = Some(Font::Condensed);
    s.font_size = Some(13.0);
    s.padding = Edges::vh(6.0, 10.0);
    s.radius = Radius::all(11.0);
    s.font_weight = Some(FontWeight::Bold);
    s.fill(crate::theme::notch_surface_thin());
    s.border_color = Some(crate::theme::notch_line());
}

pub fn element<M>(value: &str) -> Element<M> {
    text_with(value, Ellipsize::None, true, None).with(|s| {
        s.fill(crate::theme::surface_thin());
        s.radius = Radius::all(if crate::theme::is_glass() { 11.0 } else { 13.0 });
        s.border_width = 1.0;
        // It floats over panels of its own color: the edge is what tells it apart.
        s.border_color = Some(crate::theme::fg().alpha(0.14));
        s.padding = Edges::all(8.0);
        // On glass its shadow goes further, and down: cut by its window it would be a square.
        s.margin = if crate::theme::is_glass() { Edges::trbl(4.0, 10.0, 14.0, 10.0) } else { Edges::all(4.0) };
        s.shadows = vec![Shadow {
            x: 0.0,
            y: 0.0,
            blur: 3.0,
            spread: 0.0,
            color: Color::rgba(0, 0, 0, 102),
            inset: false,
        }];
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(path: Path) -> Target {
        Target {
            window: 1,
            path,
            text: "Tooltip".into(),
        }
    }

    #[test]
    fn a_tip_goes_where_it_covers_the_least() {
        use crate::ui::element::{column, row, text, Style};
        let mon = Rect { x: 0, y: 0, w: 1000, h: 800 };
        // A column of three buttons at (300, 100), 48 px each, and a text on
        // the right of it.
        let button = |i: usize| {
            row(vec![text(i.to_string()).expand(true)]).with(|s| *s = Style { width: Some(48.0), height: Some(48.0), ..Style::new() })
        };
        let page = |more: bool| {
            let tabs = column::<()>((0..3).map(button).collect());
            let mut parts = vec![tabs];
            if more {
                parts.push(text("some words here"));
            }
            column(vec![row(parts)])
        };
        let at = |el: &Element<()>, i: u32, x: f32| {
            let mut cx = crate::ui::layout::Ctx::default();
            let node = crate::ui::layout::Layouter::new(&mut cx, &Default::default()).layout(el, 400.0, 144.0);
            place(el, &node, &[0, 0, i], (x, 100.0), (90, 40), mon).unwrap()
        };
        // The next one is below: at the side with nothing in it.
        assert_eq!(at(&page(true), 0, 300.0), (210, 104));
        assert_eq!(at(&page(true), 1, 300.0), (210, 152));
        assert_eq!(at(&page(true), 2, 300.0), (210, 200));
        // No room on that side: on the other one if it is free.
        assert_eq!(at(&page(false), 1, 20.0), (68, 152));
        // In a row, below.
        let row = column::<()>(vec![row((0..3).map(button).collect())]);
        let mut cx = crate::ui::layout::Ctx::default();
        let node = crate::ui::layout::Layouter::new(&mut cx, &Default::default()).layout(&row, 400.0, 144.0);
        assert_eq!(place(&row, &node, &[0, 1], (300.0, 100.0), (90, 40), mon), Some((327, 148)));
    }

    #[test]
    fn delay_motion_dismissal_and_reentry() {
        let mut h = Hover::default();
        let now = Instant::now();
        assert!(h.update(Some(target(vec![0])), now));
        assert!(h.take_due(now + Duration::from_millis(599)).is_none());
        assert!(!h.update(Some(target(vec![0])), now + Duration::from_millis(300)));
        assert!(h.take_due(now + DELAY).is_some());
        assert!(h.deadline.is_none());
        h.dismiss();
        assert!(!h.update(Some(target(vec![0])), now + DELAY));
        assert!(h.deadline.is_none());
        assert!(h.update(None, now + DELAY));
        assert!(h.deadline.is_none());
        assert!(h.update(Some(target(vec![0])), now + DELAY));
        assert_eq!(h.deadline, Some(now + DELAY + DELAY));
        assert!(h.update(Some(target(vec![1])), now));
        assert_eq!(h.deadline, Some(now + DELAY));
    }
}
