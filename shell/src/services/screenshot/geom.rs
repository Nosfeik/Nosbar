//! Rectangles of the selection overlay (physical pixels, root coordinates).

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// A capture smaller than this on either side is a cancelled click.
pub const MIN_SIZE: i32 = 4;

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    /// From the press point to the pointer, both pixels included (like
    /// slop: a click without moving is 1x1), clamped to `bounds`.
    pub fn from_drag(start: (i32, i32), end: (i32, i32), bounds: Rect) -> Self {
        let x0 = start.0.min(end.0);
        let y0 = start.1.min(end.1);
        let x1 = start.0.max(end.0) + 1;
        let y1 = start.1.max(end.1) + 1;
        Rect::new(x0, y0, x1 - x0, y1 - y0).intersect(bounds)
    }

    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    /// Big enough to be a capture and not a click.
    pub fn is_capture(&self) -> bool {
        self.w >= MIN_SIZE && self.h >= MIN_SIZE
    }

    pub fn right(&self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }

    pub fn intersect(&self, o: Rect) -> Rect {
        let x0 = self.x.max(o.x);
        let y0 = self.y.max(o.y);
        let x1 = self.right().min(o.right());
        let y1 = self.bottom().min(o.bottom());
        if x1 <= x0 || y1 <= y0 {
            Rect::default()
        } else {
            Rect::new(x0, y0, x1 - x0, y1 - y0)
        }
    }

    pub fn union(&self, o: Rect) -> Rect {
        if self.is_empty() {
            return o;
        }
        if o.is_empty() {
            return *self;
        }
        let x0 = self.x.min(o.x);
        let y0 = self.y.min(o.y);
        let x1 = self.right().max(o.right());
        let y1 = self.bottom().max(o.bottom());
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }

    pub fn inflate(&self, d: i32) -> Rect {
        if self.is_empty() {
            return *self;
        }
        Rect::new(self.x - d, self.y - d, self.w + 2 * d, self.h + 2 * d)
    }

    /// `self` minus `o`: up to four disjoint rectangles.
    pub fn subtract(&self, o: Rect) -> Vec<Rect> {
        let i = self.intersect(o);
        if self.is_empty() {
            return Vec::new();
        }
        if i.is_empty() {
            return vec![*self];
        }
        let mut out = Vec::with_capacity(4);
        // Top and bottom bands across the whole width, then the sides.
        if i.y > self.y {
            out.push(Rect::new(self.x, self.y, self.w, i.y - self.y));
        }
        if i.bottom() < self.bottom() {
            out.push(Rect::new(self.x, i.bottom(), self.w, self.bottom() - i.bottom()));
        }
        if i.x > self.x {
            out.push(Rect::new(self.x, i.y, i.x - self.x, i.h));
        }
        if i.right() < self.right() {
            out.push(Rect::new(i.right(), i.y, self.right() - i.right(), i.h));
        }
        out
    }
}

/// Distance in pixels from (x, y) to the nearest edge of `sel`, 0 on the
/// border row/column. Only meaningful inside `sel`.
pub fn edge_distance(sel: &Rect, x: i32, y: i32) -> i32 {
    (x - sel.x)
        .min(sel.right() - 1 - x)
        .min(y - sel.y)
        .min(sel.bottom() - 1 - y)
}

/// Pixels to repaint when the selection goes from `old` to `new`: where
/// inside/outside changed, grown by the outline width (an outline pixel
/// depends on the pixels up to `outline` away).
pub fn selection_damage(old: Option<Rect>, new: Option<Rect>, outline: i32) -> Vec<Rect> {
    let mut out = Vec::new();
    match (old, new) {
        (None, None) => {}
        (Some(r), None) | (None, Some(r)) => out.push(r.inflate(outline)),
        (Some(a), Some(b)) if a == b => {}
        (Some(a), Some(b)) => {
            for r in a.subtract(b).into_iter().chain(b.subtract(a)) {
                out.push(r.inflate(outline));
            }
        }
    }
    out
}

/// Where the size label goes: below and right of the pointer, flipped to the
/// other side when it would leave `bounds`.
pub fn label_position(pointer: (i32, i32), size: (i32, i32), gap: i32, bounds: Rect) -> (i32, i32) {
    let mut x = pointer.0 + gap;
    if x + size.0 > bounds.right() {
        x = pointer.0 - gap - size.0;
    }
    let mut y = pointer.1 + gap;
    if y + size.1 > bounds.bottom() {
        y = pointer.1 - gap - size.1;
    }
    (
        x.clamp(bounds.x, (bounds.right() - size.0).max(bounds.x)),
        y.clamp(bounds.y, (bounds.bottom() - size.1).max(bounds.y)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect::new(0, 0, 1280, 800);

    #[test]
    fn drag_normalizes_and_clamps() {
        assert_eq!(Rect::from_drag((10, 20), (10, 20), SCREEN), Rect::new(10, 20, 1, 1));
        assert_eq!(Rect::from_drag((50, 60), (10, 20), SCREEN), Rect::new(10, 20, 41, 41));
        assert_eq!(Rect::from_drag((10, 60), (50, 20), SCREEN), Rect::new(10, 20, 41, 41));
        assert_eq!(Rect::from_drag((1270, 790), (2000, -5), SCREEN), Rect::new(1270, 0, 10, 791));
    }

    #[test]
    fn min_size_is_a_cancel() {
        assert!(!Rect::from_drag((5, 5), (5, 5), SCREEN).is_capture());
        assert!(!Rect::from_drag((5, 5), (7, 100), SCREEN).is_capture());
        assert!(Rect::from_drag((5, 5), (8, 8), SCREEN).is_capture());
    }

    #[test]
    fn subtract_covers_exactly_the_difference() {
        let a = Rect::new(0, 0, 10, 10);
        let b = Rect::new(3, 4, 4, 3);
        let parts = a.subtract(b);
        assert_eq!(parts.len(), 4);
        let area: i32 = parts.iter().map(|r| r.w * r.h).sum();
        assert_eq!(area, 100 - 12);
        for y in 0..10 {
            for x in 0..10 {
                let n = parts.iter().filter(|r| r.contains(x, y)).count();
                assert_eq!(n, usize::from(!b.contains(x, y)), "{x},{y}");
            }
        }
        assert_eq!(a.subtract(Rect::new(20, 20, 5, 5)), vec![a]);
        assert!(a.subtract(Rect::new(-1, -1, 20, 20)).is_empty());
    }

    #[test]
    fn damage_includes_every_changed_pixel() {
        // Brute force: a pixel's look depends on inside() of pixels up to
        // 2 away; every pixel whose look changes must be damaged.
        let look = |sel: Option<Rect>, x: i32, y: i32| match sel {
            Some(s) if s.contains(x, y) => edge_distance(&s, x, y).min(2),
            _ => -1,
        };
        let cases = [
            (Some(Rect::new(5, 5, 10, 8)), Some(Rect::new(5, 5, 12, 8))),
            (Some(Rect::new(5, 5, 10, 8)), Some(Rect::new(5, 3, 10, 10))),
            (Some(Rect::new(5, 5, 10, 8)), Some(Rect::new(8, 7, 3, 3))),
            (None, Some(Rect::new(2, 2, 1, 1))),
            (Some(Rect::new(2, 2, 6, 6)), None),
        ];
        for (old, new) in cases {
            let dmg = selection_damage(old, new, 2);
            for y in 0..30 {
                for x in 0..30 {
                    if look(old, x, y) != look(new, x, y) {
                        assert!(dmg.iter().any(|r| r.contains(x, y)), "{old:?}->{new:?} {x},{y}");
                    }
                }
            }
        }
    }

    #[test]
    fn label_stays_on_screen() {
        assert_eq!(label_position((100, 100), (80, 30), 10, SCREEN), (110, 110));
        assert_eq!(label_position((1270, 790), (80, 30), 10, SCREEN), (1180, 750));
        assert_eq!(label_position((5, 5), (80, 30), 10, Rect::new(0, 0, 50, 20)), (0, 0));
    }
}
