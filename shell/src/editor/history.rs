//! Undo and redo: snapshots of what the drawing tools, crop and rotation
//! change (the frame sliders are settings, like in Gradia, and stay).

use super::annot::Annot;
use super::frame::R;

/// The part of the edit that undo/redo walks through.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub annots: Vec<Annot>,
    /// Fractions of the frame.
    pub crop: Option<R>,
    /// Quarter turns clockwise.
    pub rotation: u8,
    /// Mirrored left to right, before it is turned.
    pub flip: bool,
}

/// A change of the picture's orientation, as it is seen now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Right,
    Left,
    /// Mirrored left to right, or upside down.
    FlipH,
    FlipV,
}

impl Turn {
    /// Where the point (x, y) from the picture's center goes.
    pub fn point(self, (x, y): (f32, f32)) -> (f32, f32) {
        match self {
            Turn::Right => (-y, x),
            Turn::Left => (y, -x),
            Turn::FlipH => (-x, y),
            Turn::FlipV => (x, -y),
        }
    }
}

impl Scene {
    /// Mirroring what is already turned: the turn goes the other way.
    pub fn turn(&mut self, t: Turn) {
        self.rotation = match t {
            Turn::Right => self.rotation + 1,
            Turn::Left => self.rotation + 3,
            Turn::FlipH => 4 - self.rotation,
            Turn::FlipV => 6 - self.rotation,
        } % 4;
        self.flip ^= matches!(t, Turn::FlipH | Turn::FlipV);
    }
}

const LIMIT: usize = 200;

#[derive(Clone, Debug, Default)]
pub struct History {
    undo: Vec<Scene>,
    redo: Vec<Scene>,
}

impl History {
    /// Remember `before`, the scene right before a change. A new change
    /// drops what could be redone.
    pub fn push(&mut self, before: Scene) {
        if self.undo.last() == Some(&before) {
            return;
        }
        self.undo.push(before);
        if self.undo.len() > LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn undo(&mut self, cur: &mut Scene) -> bool {
        match self.undo.pop() {
            Some(prev) => {
                self.redo.push(std::mem::replace(cur, prev));
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self, cur: &mut Scene) -> bool {
        match self.redo.pop() {
            Some(next) => {
                self.undo.push(std::mem::replace(cur, next));
                true
            }
            None => false,
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene(n: u8) -> Scene {
        Scene { rotation: n, ..Default::default() }
    }

    #[test]
    fn undo_and_redo_walk_the_snapshots() {
        let mut h = History::default();
        let mut cur = scene(0);
        assert!(!h.undo(&mut cur) && !h.can_undo());
        for n in 1..=3 {
            h.push(cur.clone());
            cur = scene(n);
        }
        assert!(h.undo(&mut cur));
        assert_eq!(cur, scene(2));
        assert!(h.undo(&mut cur));
        assert_eq!(cur, scene(1));
        assert!(h.can_redo());
        assert!(h.redo(&mut cur));
        assert_eq!(cur, scene(2));
        // A new change forgets the redo.
        h.push(cur.clone());
        cur = scene(9);
        assert!(!h.can_redo() && !h.redo(&mut cur));
        assert!(h.undo(&mut cur));
        assert_eq!(cur, scene(2));
        assert!(h.undo(&mut cur) && h.undo(&mut cur));
        assert_eq!(cur, scene(0));
        assert!(!h.undo(&mut cur));
    }

    /// The stored turn and flip give the same picture as doing each change
    /// on what is seen.
    #[test]
    fn turns_and_flips_add_up() {
        use crate::editor::frame::orient;
        let mut src = tiny_skia::Pixmap::new(3, 2).unwrap();
        for (i, p) in src.pixels_mut().iter_mut().enumerate() {
            *p = tiny_skia::PremultipliedColorU8::from_rgba(i as u8, 0, 0, 255).unwrap();
        }
        let mut s = Scene::default();
        let mut seen = src.clone();
        for t in [Turn::Right, Turn::FlipH, Turn::Right, Turn::FlipV, Turn::Left, Turn::Left, Turn::FlipH, Turn::FlipV, Turn::Right] {
            s.turn(t);
            seen = match t {
                Turn::Right => orient(&seen, false, 1),
                Turn::Left => orient(&seen, false, 3),
                Turn::FlipH => orient(&seen, true, 0),
                Turn::FlipV => orient(&seen, true, 2),
            };
            assert_eq!(orient(&src, s.flip, s.rotation).data(), seen.data(), "{t:?}");
        }
    }

    #[test]
    fn history_is_bounded_and_skips_repeats() {
        let mut h = History::default();
        h.push(scene(1));
        h.push(scene(1));
        let mut cur = scene(2);
        assert!(h.undo(&mut cur) && !h.undo(&mut cur));
        for n in 0..(LIMIT as u32 + 50) {
            h.push(scene((n % 250) as u8));
        }
        assert_eq!(h.undo.len(), LIMIT);
    }
}
