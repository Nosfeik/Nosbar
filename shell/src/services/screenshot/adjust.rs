//! Fine-tuning a selection before taking it: eight handles, moving it whole
//! and the arrow keys. Pure logic, in the overlay's pixels.

use super::geom::{Rect, MIN_SIZE};

/// What the pointer holds: -1 the left/top side, 1 the right/bottom one, 0
/// neither. Both 0 = the whole selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    pub x: i8,
    pub y: i8,
}

impl Part {
    pub const WHOLE: Part = Part { x: 0, y: 0 };
    pub const HANDLES: [Part; 8] = [
        Part { x: -1, y: -1 },
        Part { x: 0, y: -1 },
        Part { x: 1, y: -1 },
        Part { x: 1, y: 0 },
        Part { x: 1, y: 1 },
        Part { x: 0, y: 1 },
        Part { x: -1, y: 1 },
        Part { x: -1, y: 0 },
    ];

    /// Center of the handle on `r`.
    pub fn center(self, r: Rect) -> (i32, i32) {
        let on = |side: i8, from: i32, len: i32| match side {
            -1 => from,
            1 => from + len,
            _ => from + len / 2,
        };
        (on(self.x, r.x, r.w), on(self.y, r.y, r.h))
    }
}

pub struct Adjust {
    pub rect: Rect,
    /// The monitor it is on: it never leaves it.
    bounds: Rect,
    held: Option<(Part, (i32, i32), Rect)>,
}

impl Adjust {
    pub fn new(rect: Rect, bounds: Rect) -> Self {
        Self { rect: rect.intersect(bounds), bounds, held: None }
    }

    pub fn holding(&self) -> bool {
        self.held.is_some()
    }

    /// The part under `p`; `reach` is how far from a side it still counts.
    pub fn part(&self, p: (i32, i32), reach: i32) -> Option<Part> {
        let r = self.rect;
        if !r.inflate(reach).contains(p.0, p.1) {
            return None;
        }
        // A small selection keeps a middle to grab it from.
        let near = |v: i32, from: i32, to: i32| {
            let reach = reach.min(((to - from) / 4).max(1));
            match () {
                _ if v < from + reach => -1,
                _ if v >= to - reach => 1,
                _ => 0,
            }
        };
        Some(Part { x: near(p.0, r.x, r.right()), y: near(p.1, r.y, r.bottom()) })
    }

    /// Take hold of what is under `p`. False: the press was outside.
    pub fn press(&mut self, p: (i32, i32), reach: i32) -> bool {
        self.held = self.part(p, reach).map(|part| (part, p, self.rect));
        self.held.is_some()
    }

    pub fn motion(&mut self, p: (i32, i32)) {
        if let Some((part, from, rect)) = self.held {
            self.rect = moved(rect, part, (p.0 - from.0, p.1 - from.1), self.bounds);
        }
    }

    pub fn release(&mut self) {
        self.held = None;
    }

    /// Arrow keys: move it, or its bottom right corner with `resize`.
    pub fn nudge(&mut self, by: (i32, i32), resize: bool) {
        let part = if resize { Part { x: i8::from(by.0 != 0), y: i8::from(by.1 != 0) } } else { Part::WHOLE };
        self.rect = moved(self.rect, part, by, self.bounds);
    }
}

fn moved(r: Rect, part: Part, (dx, dy): (i32, i32), b: Rect) -> Rect {
    if part == Part::WHOLE {
        let x = (r.x + dx).clamp(b.x, (b.right() - r.w).max(b.x));
        let y = (r.y + dy).clamp(b.y, (b.bottom() - r.h).max(b.y));
        return Rect::new(x, y, r.w, r.h);
    }
    // A side dragged past the other one turns the selection around.
    let axis = |side: i8, from: i32, to: i32, d: i32, lo: i32, hi: i32| {
        let (a, b) = match side {
            -1 => ((from + d).clamp(lo, hi), to),
            1 => (from, (to + d).clamp(lo, hi)),
            _ => (from, to),
        };
        let (a, b) = (a.min(b), a.max(b));
        if b - a >= MIN_SIZE {
            (a, b)
        } else if a + MIN_SIZE <= hi {
            (a, a + MIN_SIZE)
        } else {
            (hi - MIN_SIZE, hi)
        }
    };
    let (x0, x1) = axis(part.x, r.x, r.right(), dx, b.x, b.right());
    let (y0, y1) = axis(part.y, r.y, r.bottom(), dy, b.y, b.bottom());
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MON: Rect = Rect::new(1000, 0, 800, 600);

    fn adjust() -> Adjust {
        Adjust::new(Rect::new(1100, 100, 200, 100), MON)
    }

    #[test]
    fn finds_sides_corners_and_the_middle() {
        let a = adjust();
        assert_eq!(a.part((1096, 98), 8), Some(Part { x: -1, y: -1 }));
        assert_eq!(a.part((1200, 200), 8), Some(Part { x: 0, y: 1 }));
        assert_eq!(a.part((1200, 150), 8), Some(Part::WHOLE));
        assert_eq!(a.part((1050, 150), 8), None);
        // Tiny: the center still moves it.
        let t = Adjust::new(Rect::new(1100, 100, 8, 8), MON);
        assert_eq!(t.part((1104, 104), 8), Some(Part::WHOLE));
    }

    #[test]
    fn drags_a_side_and_turns_around_past_the_other() {
        let mut a = adjust();
        assert!(a.press((1300, 150), 8));
        a.motion((1350, 400));
        assert_eq!(a.rect, Rect::new(1100, 100, 250, 100));
        a.motion((1050, 150));
        assert_eq!(a.rect, Rect::new(1050, 100, 50, 100));
        a.release();
        assert!(!a.holding());
        assert!(!a.press((1700, 500), 8));
    }

    #[test]
    fn never_leaves_the_monitor_nor_vanishes() {
        let mut a = adjust();
        a.press((1200, 150), 8);
        a.motion((0, 5000));
        assert_eq!(a.rect, Rect::new(1000, 500, 200, 100));
        a.release();
        let mut a = adjust();
        a.press((1100, 100), 8);
        a.motion((1300, 200));
        assert!(a.rect.is_capture());
        let mut a = adjust();
        a.press((1300, 150), 8);
        a.motion((9000, 150));
        assert_eq!(a.rect.right(), MON.right());
    }

    #[test]
    fn arrows_move_and_resize() {
        let mut a = adjust();
        a.nudge((-1, 0), false);
        a.nudge((0, 10), false);
        assert_eq!(a.rect, Rect::new(1099, 110, 200, 100));
        a.nudge((1, 0), true);
        a.nudge((0, -10), true);
        assert_eq!(a.rect, Rect::new(1099, 110, 201, 90));
    }

    #[test]
    fn handles_sit_on_the_border() {
        let r = Rect::new(10, 20, 100, 50);
        assert_eq!(Part { x: -1, y: -1 }.center(r), (10, 20));
        assert_eq!(Part { x: 1, y: 0 }.center(r), (110, 45));
    }
}
