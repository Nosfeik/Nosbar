//! When a click does its thing, the same on both backends: as the button goes
//! down, like a key. A touchpad says that a finger tapped at once, but keeps
//! back that it left (it may come back to drag), so waiting for the button to
//! come up is felt.
//!
//! It waits for the release where holding the button is something else:
//! what is dragged or holds what is dragged, sliders and text fields. A view
//! says so itself (`Element::on_release`) where a slip has to be let go of
//! somewhere else: what cannot be undone and does not ask, and what gives the
//! pointer to somebody else (a region to capture).

use std::time::{Duration, Instant};

use super::element::{Element, Key, Kind};
use super::layout::{child_count, element_at, node_at, LNode};
use super::state::{Path, ViewState};

/// The least a press is seen, however short.
pub const SEEN: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Acts {
    Press,
    Release,
}

/// When a click with `button` on the element at `path` does its thing. The
/// closest one to it that says something decides.
pub fn acts<M>(root: &Element<M>, path: &[u32], button: u8) -> Acts {
    (0..=path.len())
        .rev()
        .filter_map(|n| element_at(root, &path[..n]))
        .find_map(|el| {
            // Only the left button drags and selects.
            let holds = button == 1
                && (el.on_drag.is_some() || matches!(el.kind, Kind::Slider { .. } | Kind::Input { .. } | Kind::TextArea { .. }));
            el.acts.or(holds.then_some(Acts::Release))
        })
        .unwrap_or(Acts::Press)
}

/// When a click with `button` on what is called `key` does its thing.
#[cfg(test)]
pub fn acts_on<M>(root: &Element<M>, key: &str, button: u8) -> Acts {
    fn find<M>(el: &Element<M>, key: &str, path: &mut Path) -> bool {
        el.key.as_deref() == Some(key)
            || (0..child_count(el) as u32).any(|i| {
                path.push(i);
                let found = element_at(el, &[i]).is_some_and(|c| find(c, key, path));
                if !found {
                    path.pop();
                }
                found
            })
    }
    let mut path = Vec::new();
    assert!(find(root, key, &mut path), "no {key}");
    acts(root, &path, button)
}

fn message<M: Clone>(el: &Element<M>, button: u8) -> Option<M> {
    match button {
        1 => el.on_click.clone(),
        2 => el.on_middle_click.clone(),
        3 => el.on_right_click.clone(),
        _ => None,
    }
}

/// A button that is down, on the element that takes it.
#[derive(Clone, Debug)]
pub struct Press {
    pub button: u8,
    pub path: Path,
    key: Option<Key>,
    at: Instant,
    /// It did its thing already: the release does nothing.
    pub spent: bool,
}

impl Press {
    /// It goes down on the element at `path`, with what it does right away.
    pub fn down<M: Clone>(root: &Element<M>, path: Path, button: u8, now: Instant) -> (Self, Option<M>) {
        let el = element_at(root, &path);
        let spent = acts(root, &path, button) == Acts::Press;
        let does = el.filter(|_| spent).and_then(|el| message(el, button));
        (Self { button, key: el.and_then(|el| el.key.clone()), path, at: now, spent }, does)
    }

    /// It comes up at (x, y). Not on what took the place of the element.
    pub fn up<M: Clone>(&self, root: &Element<M>, node: &LNode, x: f32, y: f32) -> Option<M> {
        let el = element_at(root, &self.path).filter(|el| !self.spent && el.key == self.key)?;
        let inside = node_at(node, &self.path).is_some_and(|n| n.rect.contains(x, y));
        inside.then(|| message(el, self.button)).flatten()
    }

    /// It came up and it shows for a bit more: until then.
    pub fn seen(&self, now: Instant) -> Option<Instant> {
        Some(self.at + SEEN).filter(|t| self.spent && *t > now)
    }
}

/// Nothing looks pressed any more: true if something has to be painted.
pub fn look_up<M>(tree: Option<&Element<M>>, vs: &mut ViewState) -> bool {
    vs.icons.drops.let_go();
    let path = vs.pressed.take();
    path.and_then(|p| element_at(tree?, &p)).is_some_and(|el| el.pressed.is_some())
}

/// The view was made again: what was pressed may not be there any more. A
/// `held` button that waits for its release keeps its look.
pub fn look_again<M>(old: Option<&Element<M>>, new: &Element<M>, held: Option<&Press>, vs: &mut ViewState) {
    let gone = |p: &Path| old.is_some_and(|old| !stays(old, new, p));
    if held.is_none_or(|p| p.spent) && vs.pressed.as_ref().is_some_and(gone) {
        vs.pressed = None;
        vs.icons.drops.let_go();
    }
}

/// What is at `path` was already there in the `old` tree: what the press
/// changed around it must not look pressed in its place.
fn stays<M>(old: &Element<M>, new: &Element<M>, path: &[u32]) -> bool {
    for n in (0..=path.len()).rev() {
        let (Some(a), Some(b)) = (element_at(old, &path[..n]), element_at(new, &path[..n])) else { return false };
        // Without a name, one more or one less and it may be another.
        if n < path.len() && child_count(a) != child_count(b) {
            return false;
        }
        if a.key.is_some() || b.key.is_some() {
            return a.key == b.key;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::element::{column, input, overlay, row, slider, text, Color, Direction, Drag};
    use crate::ui::layout::{hit_test, Ctx, Layouter};

    type E = Element<u8>;

    fn laid(e: &E) -> LNode {
        Layouter::new(&mut Ctx::default(), &ViewState::default()).layout(e, 100.0, 100.0)
    }
    fn cell(e: E) -> E {
        e.with(|s| (s.width, s.height) = (Some(100.0), Some(20.0)))
    }
    fn button(m: u8) -> E {
        cell(row(vec![]).on_click(m))
    }
    /// What the press and the release at the middle of the element say.
    fn click(e: &E, path: &[u32], button: u8) -> (Option<u8>, Option<u8>) {
        let node = laid(e);
        let r = node_at(&node, path).unwrap().rect;
        let (press, down) = Press::down(e, path.to_vec(), button, Instant::now());
        (down, press.up(e, &node, r.x + r.w / 2.0, r.y + r.h / 2.0))
    }

    #[test]
    fn a_button_acts_as_it_goes_down_and_only_once() {
        let e = column(vec![cell(row(vec![text("label")]).on_click(1).on_middle_click(2).on_right_click(3))]);
        assert_eq!(click(&e, &[0], 1), (Some(1), None));
        assert_eq!(click(&e, &[0], 2), (Some(2), None));
        assert_eq!(click(&e, &[0], 3), (Some(3), None));
        // Nothing for the wheel and the buttons of the side.
        assert_eq!(click(&e, &[0], 8), (None, None));
    }

    #[test]
    fn what_is_dragged_waits_for_the_release() {
        let e = column(vec![button(1).on_drag(|_: Drag| 9).on_right_click(3).on_middle_click(2)]);
        assert_eq!(click(&e, &[0], 1), (None, Some(1)));
        // Only the left button drags.
        assert_eq!(click(&e, &[0], 3), (Some(3), None));
        assert_eq!(click(&e, &[0], 2), (Some(2), None));
        // So does what is inside of it, unless it says otherwise.
        let e = overlay(vec![button(1), button(2).on_press()]).on_drag(|_: Drag| 9);
        assert_eq!(click(&e, &[0], 1), (None, Some(1)));
        assert_eq!(click(&e, &[1], 1), (Some(2), None));
    }

    #[test]
    fn sliders_and_fields_wait_for_the_release() {
        let s = slider(0.5, Direction::Row, Color::default(), Color::default(), 4.0, |_| 5).on_click(1);
        let f = input("q", "", "", |_| 2, None).on_click(1).on_right_click(3);
        let e = column(vec![cell(s), cell(f), cell(row(vec![input("r", "", "", |_| 2, None)]).on_click(7))]);
        assert_eq!(click(&e, &[0], 1), (None, Some(1)));
        assert_eq!(click(&e, &[1], 1), (None, Some(1)));
        assert_eq!(click(&e, &[1], 3), (Some(3), None));
        // The row around a field is a button like any other.
        assert_eq!(click(&e, &[2], 1), (Some(7), None));
    }

    #[test]
    fn a_view_says_when_and_the_closest_one_decides() {
        let e = column(vec![
            button(1).on_release().on_right_click(3),
            column(vec![button(2), button(3).on_press()]).on_release(),
            button(4).on_drag(|_: Drag| 9).on_press(),
        ]);
        assert_eq!(click(&e, &[0], 1), (None, Some(1)));
        assert_eq!(click(&e, &[0], 3), (None, Some(3)));
        assert_eq!(click(&e, &[1, 0], 1), (None, Some(2)));
        assert_eq!(click(&e, &[1, 1], 1), (Some(3), None));
        assert_eq!(click(&e, &[2], 1), (Some(4), None));
    }

    #[test]
    fn a_release_far_from_the_press_does_nothing() {
        let e = column(vec![button(1).on_release(), button(2)]);
        let node = laid(&e);
        let (press, down) = Press::down(&e, vec![0], 1, Instant::now());
        assert_eq!((down, press.up(&e, &node, 50.0, 30.0)), (None, None));
        assert_eq!(press.up(&e, &node, 50.0, 10.0), Some(1));
        // Nor one that started on the other.
        let (press, down) = Press::down(&e, vec![1], 1, Instant::now());
        assert_eq!((down, press.up(&e, &node, 50.0, 10.0)), (Some(2), None));
    }

    /// The press opened another page: what is now under the pointer hears
    /// nothing, whether the press acted or waited.
    #[test]
    fn a_release_does_not_land_on_what_appeared() {
        let page = |name: &str, m: u8| column(vec![button(m).on_release().key(name)]);
        let (before, after) = (page("list", 1), page("sure", 2));
        let node = laid(&after);
        assert_eq!(hit_test(&node, 50.0, 10.0), Some(vec![0]));
        let (press, _) = Press::down(&before, vec![0], 1, Instant::now());
        assert_eq!(press.up(&after, &node, 50.0, 10.0), None);
        assert_eq!(press.up(&before, &node, 50.0, 10.0), Some(1));
        // The page went away with it.
        let none = column(vec![]);
        assert_eq!(press.up(&none, &laid(&none), 50.0, 10.0), None);
        let (press, down) = Press::down(&column(vec![button(1)]), vec![0], 1, Instant::now());
        assert_eq!((down, press.up(&after, &node, 50.0, 10.0)), (Some(1), None));
    }

    #[test]
    fn it_looks_pressed_for_a_moment() {
        let e = column(vec![button(1), button(2).on_release()]);
        let now = Instant::now();
        let ms = Duration::from_millis;
        let (press, _) = Press::down(&e, vec![0], 1, now);
        assert_eq!(press.seen(now), Some(now + SEEN));
        assert_eq!(press.seen(now + ms(40)), Some(now + SEEN));
        assert_eq!(press.seen(now + SEEN), None);
        // One that waited changes when it acts.
        let (press, _) = Press::down(&e, vec![1], 1, now);
        assert_eq!(press.seen(now), None);
    }

    #[test]
    fn the_look_ends_with_the_press_or_with_the_page() {
        let look = || crate::ui::Style { opacity: 0.5, ..crate::ui::Style::new() };
        let page = |name: &str| column(vec![button(1).pressed(look()).key(name), button(2)]);
        let on = |path: Path| ViewState { pressed: Some(path), ..Default::default() };
        let mut vs = on(vec![0]);
        assert!(look_up(Some(&page("a")), &mut vs) && vs.pressed.is_none());
        assert!(!look_up(Some(&page("a")), &mut vs), "nothing was");
        assert!(!look_up(Some(&page("a")), &mut on(vec![1])), "it has no look");
        // Its press made another page, or the same one.
        let after = |new: &str, press: &Press| {
            let mut vs = on(vec![0]);
            look_again(Some(&page("a")), &page(new), Some(press), &mut vs);
            vs.pressed.is_some()
        };
        let (acted, _) = Press::down(&page("a"), vec![0], 1, Instant::now());
        assert!(after("a", &acted) && !after("b", &acted));
        // One that waits is still held.
        let e = column(vec![button(1).on_release().key("a"), button(2)]);
        let (waits, _) = Press::down(&e, vec![0], 1, Instant::now());
        assert!(after("b", &waits));
    }

    #[test]
    fn only_what_stays_goes_on_looking_pressed() {
        let list = |n: u8| column((0..n).map(button).collect()).key("list");
        assert!(stays(&list(3), &list(3), &[1]));
        assert!(!stays(&list(3), &list(2), &[1]), "a row went away");
        let named = |a: &str| column(vec![button(1).key(a), button(2)]);
        assert!(stays(&named("tab"), &named("tab"), &[0]));
        assert!(!stays(&named("tab"), &named("other"), &[0]));
        assert!(!stays(&named("tab"), &list(2), &[0]), "another page");
        assert!(!stays(&named("tab"), &column(vec![]), &[0]));
        // Nothing here has a name: nobody knows.
        assert!(!stays(&named("tab"), &named("tab"), &[1]));
    }
}
