//! An icon of a bar that was moving when the colors changed (the bell, that rings as a notice
//! comes) goes on moving in the ones it had, over the picture the bar shows, until the bar sets
//! off. The bar in its new colors is several turns to paint, 8 to 12 ms, and it can't go on as a
//! notice does (`Win::stays`); the icon alone is a small piece of it.

use tiny_skia::Pixmap;

use super::super::glass::{self, ink::Inks};
use super::super::layout::{node_at, LNode, RectF};
use super::super::paint::Painter;
use super::super::recolor::Area;
use super::super::scale::Scale;
use super::super::state::Path;
use super::super::x11::step_time;
use super::super::{frames, Element, Rect};
use super::{is_dock, App, Engine, Win, Wl};

/// The bar as it was, to paint an icon of it.
pub(super) struct Rings<M> {
    /// Its tree; None: it is still the one of the window, that was not viewed yet.
    pub tree: Option<Element<M>>,
    node: LNode,
    origin: (f32, f32),
    scale: Scale,
    wore: crate::theme::Wore,
    on: Option<glass::On>,
    inks: Inks,
    /// An icon moved, and it is not painted.
    pub due: bool,
    /// The ones of the last frame: when one is at rest that is painted too.
    last: Vec<Path>,
}

/// Where the element at `path` paints, in the picture of a window that starts at `origin` and is
/// as big as `at`.
fn place(node: &LNode, path: &[u32], origin: (f32, f32), at: Rect) -> Option<Area> {
    let n = node_at(node, path)?;
    let r = n.bounds.unwrap_or(n.rect).offset((-origin.0, -origin.1)).intersect(&RectF::new(0.0, 0.0, at.w as f32, at.h as f32))?;
    let (x, y) = (r.x.floor() as usize, r.y.floor() as usize);
    let (w, h) = ((r.right().ceil() as usize).min(at.w as usize) - x, (r.bottom().ceil() as usize).min(at.h as usize) - y);
    (w > 0 && h > 0).then_some((x, y, w, h))
}

impl<M> Rings<M> {
    /// The colors of `w` are about to change, and an icon of it moves.
    pub fn of(wl: &Wl, w: &mut Win<M>, wore: crate::theme::Wore) -> Option<Self> {
        if let Some(r) = w.rings.take() {
            // Another change before it set off: what it shows is the same.
            return Some(r);
        }
        let alone = w.mapped && w.panel.is_none() && is_dock(&w.spec.kind) && w.recolor.is_none() && w.anim.is_none() && w.making.is_none() && w.painted.is_none();
        if !alone || !w.vs.icons.moving() || wore == crate::theme::Wore::now() {
            return None;
        }
        let on = wl.on(w).filter(|_| w.vs.glass != 0);
        if on.as_ref().is_some_and(|on| on.behind.id != w.vs.glass) {
            return None;
        }
        Some(Self { tree: None, node: w.node.clone()?, origin: w.origin, scale: w.scale, wore, on, inks: w.vs.inks.get_mut().clone(), due: false, last: Vec::new() })
    }
}

impl<A: App> Engine<A> {
    /// The icons that moved in the bars that wait for their new colors. With a notice that goes on
    /// too it is in the same frame as it; and nothing that is painted for the new colors waits for
    /// it (`Engine::beat`), or all of them would set off later for a bell.
    pub(super) fn ring(&mut self) {
        let mut on: Vec<&Win<A::Msg>> = self.wins.iter().filter(|w| w.stays.is_some()).collect();
        let had = !on.is_empty();
        on.retain(|w| w.dirty && w.surf.as_ref().is_some_and(|s| s.configured && !s.frame_pending));
        if had && on.is_empty() {
            return;
        }
        for i in 0..self.wins.len() {
            let w = &mut self.wins[i];
            if w.rings.as_ref().is_some_and(|r| r.scale != w.scale) || !w.waits() {
                w.rings = None;
            }
            if w.rings.as_ref().is_some_and(|r| r.due) && w.surf.as_ref().is_some_and(|s| s.configured && !s.frame_pending) {
                let began = std::time::Instant::now();
                self.ring_in(i);
                step_time("rings", &self.wins[i].spec.name, began);
            }
        }
    }

    fn ring_in(&mut self, i: usize) {
        let w = &mut self.wins[i];
        let Some(mut r) = w.rings.take() else { return };
        r.due = false;
        let now = w.vs.icons.moving_ones();
        // (One that came to rest is painted so too.)
        let mut paths = std::mem::replace(&mut r.last, now.clone());
        for p in now {
            if !paths.contains(&p) {
                paths.push(p);
            }
        }
        let (Some(tree), Some(was)) = (r.tree.as_ref().or(w.tree.as_ref()), w.recolor.as_mut()) else { return };
        let at = was.shows();
        self.cx.scale = w.scale;
        let on = std::mem::replace(&mut self.cx.on, r.on.clone());
        std::mem::swap(w.vs.inks.get_mut(), &mut r.inks);
        let mut areas = Vec::new();
        for area in paths.iter().filter_map(|p| place(&r.node, p, r.origin, at)) {
            let Some(mut part) = Pixmap::new(area.2 as u32, area.3 as u32) else { continue };
            r.wore.on(|| Painter::new(&mut self.cx, &w.vs).paint_region(tree, &r.node, &mut part, r.origin.0 + area.0 as f32, r.origin.1 + area.1 as f32));
            if !self.wl.rgba {
                part.data_mut().as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
            }
            was.redrawn(area, part.data());
            areas.push(area);
        }
        std::mem::swap(w.vs.inks.get_mut(), &mut r.inks);
        self.cx.on = on;
        w.rings = Some(r);
        let Some(s) = w.surf.as_mut().filter(|_| !areas.is_empty()) else { return };
        if let Err(err) = self.wl.attach(s, was.showing(), at.w, at.h, Some(&areas), None, w.scale.surface()) {
            eprintln!("nosbar: icon of {}: {err}", w.spec.name);
            return;
        }
        frames::committed(&w.spec.name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icon_is_painted_where_it_is_and_inside_of_its_bar() {
        let at = Rect { x: 0, y: 0, w: 200, h: 80 };
        let icon = |x: f32| LNode { rect: RectF::new(x, 20.0, 24.0, 24.0), bounds: Some(RectF::new(x - 8.5, 11.5, 41.0, 41.0)), ..Default::default() };
        let all = LNode { children: vec![icon(40.0), icon(185.0), icon(400.0)], ..Default::default() };
        assert_eq!(place(&all, &[0], (0.0, 0.0), at), Some((31, 11, 42, 42)));
        assert_eq!(place(&all, &[0], (10.0, 4.0), at), Some((21, 7, 42, 42)));
        assert_eq!(place(&all, &[1], (0.0, 0.0), at), Some((176, 11, 24, 42)), "what is past the end of the bar is not in its picture");
        assert_eq!(place(&all, &[2], (0.0, 0.0), at), None);
        assert_eq!(place(&all, &[3], (0.0, 0.0), at), None, "it is not there any more");
    }
}
