//! Engine-side interaction state of one window, kept across view rebuilds.

use std::collections::HashMap;

use super::element::Key;

/// Index path from the root element: child indices at each level.
/// CenterBox children are 0 = start, 1 = center, 2 = end; Ring/Scroll child is 0.
pub type Path = Vec<u32>;

#[derive(Default)]
pub struct ViewState {
    /// Deepest element under the pointer.
    pub hover: Option<Path>,
    /// Element that received the left button press (the one with a handler).
    pub pressed: Option<Path>,
    /// Vertical scroll offsets by `Scroll` key.
    pub scroll: HashMap<Key, f32>,
    /// The lists that are not on a row yet.
    pub moving: super::rows::Moving,
    /// The icons that move.
    pub icons: super::icon_motion::Playing,
    /// Text cursor (char index) by `Input` key. Missing = end of value.
    pub cursor: HashMap<Key, usize>,
    /// Other end of the selection of an `Input` (char index).
    pub anchor: HashMap<Key, usize>,
    /// Undo history of the `Input`s, by key.
    pub edits: HashMap<Key, super::edit::Edit>,
    /// Input with keyboard focus.
    pub focus: Option<Key>,
    /// Cursor blink phase of the focused input.
    pub blink_on: bool,
    /// What its panes of glass have behind (`Behind::id`), 0 nothing: another one
    /// is another picture of them.
    pub glass: u64,
    /// The panes of other windows that hang from this one.
    pub mates: Vec<super::shape::Outline>,
    /// Where those were or are, and it has to be painted again for them.
    pub spoiled: Vec<super::layout::RectF>,
    /// The ink of what is written in it, where it is of glass.
    pub inks: std::cell::RefCell<super::glass::ink::Inks>,
    /// The list that scrolled last, as it was painted.
    pub list: std::cell::RefCell<super::slide::Kept>,
}

impl ViewState {
    pub fn is_hovered(&self, path: &[u32]) -> bool {
        self.hover.as_deref().is_some_and(|h| h.starts_with(path))
    }
    pub fn is_pressed(&self, path: &[u32]) -> bool {
        self.pressed.as_deref() == Some(path)
    }
    pub fn scroll_offset(&self, key: &Key) -> f32 {
        self.scroll.get(key).copied().unwrap_or(0.0)
    }
    /// `Effect::Reveal`, in device px. The layout keeps it inside the content.
    pub fn reveal(&mut self, key: Key, from: f32, to: f32, view: f32) {
        let off = self.scroll_offset(&key).max(to - view).min(from).max(0.0);
        self.moving.forget(&key);
        self.scroll.insert(key, off);
    }
    /// A step of the wheel over a list of rows that is at `off`.
    pub fn turn(&mut self, key: Key, off: f32, stops: &super::rows::Stops, down: bool) {
        let off = self.moving.step(key.clone(), off, stops, down);
        self.scroll.insert(key, off);
    }
    /// Two fingers moved it `by`.
    pub fn follow(&mut self, key: Key, off: f32, stops: &super::rows::Stops, by: f32) {
        let off = self.moving.follow(key.clone(), off, stops, by);
        self.scroll.insert(key, off);
    }
    /// They let go of the one they had: true if there was one.
    pub fn let_go(&mut self) -> bool {
        let Some((key, off)) = self.moving.let_go() else { return false };
        self.scroll.insert(key, off);
        true
    }
    /// The window is on its way to another view: the lists on their way to a
    /// row are there at once, and so is the light under the pointer; the icons wait.
    pub fn arrive(&mut self) {
        self.scroll.extend(self.moving.arrive());
        self.icons.drops.arrive();
        self.icons.wait();
    }
    /// The lists on their way to a row, where they are at `now`: true if
    /// there is one.
    pub fn roll_on(&mut self, now: std::time::Instant) -> bool {
        let at = self.moving.roll_on(now);
        let any = !at.is_empty();
        self.scroll.extend(at);
        any
    }
    /// The pointer is on something else: which icons move.
    pub fn look_at_icons<M>(&mut self, tree: &super::element::Element<M>) {
        self.icons.look(tree, self.hover.as_deref());
    }
    /// The view was made again.
    pub fn view_icons<M>(&mut self, tree: &super::element::Element<M>) {
        self.icons.viewed(tree, self.hover.as_deref());
    }
    pub fn has_focus(&self, key: &Key) -> bool {
        self.focus.as_ref() == Some(key)
    }
}
