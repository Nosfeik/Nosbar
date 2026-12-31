//! Undo and redo: whole projects, which are small. A slider being dragged is
//! one step, not one per pixel.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::services::recorder::project::Project;

const LIMIT: usize = 200;
/// Changes of the same thing this close are one step.
const CLOSE: Duration = Duration::from_millis(900);

#[derive(Default)]
pub struct History {
    undo: Vec<Arc<Project>>,
    redo: Vec<Arc<Project>>,
    last: Option<(String, Instant)>,
    /// A button is held: whatever it changes is one step.
    held: bool,
}

impl History {
    /// `now` is about to change by `step`.
    pub fn note(&mut self, now: &Arc<Project>, step: &str, at: Instant) {
        let same = self.last.as_ref().is_some_and(|(s, t)| s == step && (self.held || at.duration_since(*t) < CLOSE));
        self.last = Some((step.to_owned(), at));
        self.redo.clear();
        if same {
            return;
        }
        self.undo.push(now.clone());
        if self.undo.len() > LIMIT {
            self.undo.remove(0);
        }
    }

    pub fn hold(&mut self, on: bool) {
        self.held = on;
        self.last = None;
    }

    fn go(from: &mut Vec<Arc<Project>>, to: &mut Vec<Arc<Project>>, now: &Arc<Project>) -> Option<Arc<Project>> {
        let p = from.pop()?;
        to.push(now.clone());
        Some(p)
    }

    pub fn undo(&mut self, now: &Arc<Project>) -> Option<Arc<Project>> {
        self.last = None;
        Self::go(&mut self.undo, &mut self.redo, now)
    }

    pub fn redo(&mut self, now: &Arc<Project>) -> Option<Arc<Project>> {
        self.last = None;
        Self::go(&mut self.redo, &mut self.undo, now)
    }

    /// Something true of the past too (a recording has another name): not a
    /// step, every one of them knows it.
    pub fn rewrite(&mut self, f: impl Fn(&mut Project) -> bool) {
        for p in self.undo.iter_mut().chain(&mut self.redo) {
            let mut new = (**p).clone();
            if f(&mut new) {
                *p = Arc::new(new);
            }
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

    #[test]
    fn a_slider_is_one_step_and_a_change_forgets_what_was_undone() {
        let mut h = History::default();
        let t = Instant::now();
        let of = |v| Arc::new(Project { version: v, ..Default::default() });
        let mut now = of(0);
        for (i, step) in ["pad", "pad", "radius", "pad"].iter().enumerate() {
            h.note(&now, step, t + Duration::from_millis(100 * i as u64));
            now = of(i as u32 + 1);
        }
        let mut seen = Vec::new();
        while let Some(p) = h.undo(&now) {
            now = p;
            seen.push(now.version);
        }
        assert_eq!(seen, [3, 2, 0]);
        now = h.redo(&now).unwrap();
        assert_eq!((now.version, h.can_redo()), (2, true));
        h.note(&now, "pad", t);
        assert!(!h.can_redo());
        // Much later the same slider is another step; held, it is not.
        now = of(9);
        h.note(&now, "pad", t + Duration::from_secs(5));
        assert_eq!(h.undo(&now).unwrap().version, 9);
        h.hold(true);
        h.note(&of(1), "drag", t);
        h.note(&of(2), "drag", t + Duration::from_secs(60));
        h.hold(false);
        h.note(&of(3), "drag", t + Duration::from_secs(60));
        assert_eq!([h.undo(&now).unwrap().version, h.undo(&now).unwrap().version], [3, 1]);
    }
}
