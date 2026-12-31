//! Lists that rest on whole rows, whatever each one is tall: where the wheel
//! takes them, where they go when the fingers let go of them, and where they
//! are left when what they have changes.
//!
//! `Element::rows` says whose children are rows: every scroll around some of
//! them does all of this on its own. The views that keep their own offset ask
//! `Stops`.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::element::{Element, Key, Kind};
use super::layout::{child_at, LNode};
use super::transition::{self, lerp, Motion};
use super::tween;

/// What a step of the wheel scrolls where there are no rows.
pub const STEP: f32 = 48.0;
/// Two offsets this near are the same one.
const SAME: f32 = 0.5;
/// This much of a row and the list goes on to the next one.
const TURN: f32 = 0.2;
/// Fingers this long without moving have stopped, also without letting go.
const STILL: Duration = Duration::from_millis(300);

/// Where a list can rest: with a row at its start, or at its end.
#[derive(Clone, Debug, PartialEq)]
pub struct Stops {
    at: Vec<f32>,
    /// `STEP` in the pixels of the list.
    unit: f32,
}

impl Stops {
    /// `tops`: where each row starts, from the first one down, in a list that
    /// shows `view` of it and scrolls `max` at most.
    pub fn new(tops: impl IntoIterator<Item = f32>, view: f32, max: f32, unit: f32) -> Self {
        let mut at = vec![0.0];
        // One taller than the view is seen in parts.
        let part = (view - unit).max(view / 2.0).max(unit / 2.0);
        for top in tops.into_iter().chain([max + view]) {
            let mut last = at[at.len() - 1];
            while top - last > view + SAME && last < max {
                last += part;
                at.push(last);
            }
            if top > last + SAME {
                at.push(top);
            }
        }
        at.retain(|y| *y < max - SAME);
        at.push(max.max(0.0));
        Self { at, unit }
    }

    fn end(&self) -> f32 {
        self.at[self.at.len() - 1]
    }

    /// One step of the wheel from `off`: the next row. The ones that are next
    /// to nothing go with the one after them.
    pub fn step(&self, off: f32, down: bool) -> f32 {
        let (most, least) = (self.end(), self.unit / 2.0);
        if down {
            let to = self.at.iter().copied().find(|y| *y > off + least).unwrap_or(most);
            if most - to < least { most } else { to }
        } else {
            let to = self.at.iter().rev().copied().find(|y| *y < off - least).unwrap_or(0.0);
            if to < least { 0.0 } else { to }
        }
    }

    /// Where it goes from `off` when it stops being moved (`down`: that way).
    pub fn settle(&self, off: f32, down: bool) -> f32 {
        let after = self.at.iter().copied().find(|y| *y >= off - SAME).unwrap_or(self.end());
        let before = self.at.iter().rev().copied().find(|y| *y <= off + SAME).unwrap_or(0.0);
        let share = (off - before) / (after - before).max(1.0);
        if share > if down { TURN } else { 1.0 - TURN } { after } else { before }
    }

    /// Where it rests if it was left at `off`: there, or on the next row. What
    /// was brought into view at its end stays whole.
    pub fn rest(&self, off: f32) -> f32 {
        if self.at.iter().any(|y| (y - off).abs() <= SAME) {
            return off;
        }
        // (The air that `Effect::Reveal` leaves around does not count.)
        let air = self.unit / 6.0;
        self.at.iter().copied().find(|y| *y >= off - air - SAME).unwrap_or(self.end())
    }
}

/// Where the scroll `el` can rest, laid out as `node`; None: it has no rows.
pub(super) fn stops<M>(el: &Element<M>, node: &LNode, unit: f32) -> Option<Stops> {
    let mut tops = Vec::new();
    find(el, node, node.content.y - node.scroll_off.round(), &mut tops);
    (!tops.is_empty()).then(|| Stops::new(tops, node.content.h, node.scroll_max, unit))
}

fn find<M>(el: &Element<M>, node: &LNode, start: f32, tops: &mut Vec<f32>) {
    for (i, n) in node.children.iter().enumerate().filter(|(_, n)| n.visible) {
        let Some(e) = child_at(el, i) else { continue };
        if el.rows {
            tops.push(n.rect.y - start);
        }
        // Rows in a row: a group and what is in it.
        if (!el.rows || e.rows) && !matches!(e.kind, Kind::Scroll { .. }) {
            find(e, n, start, tops);
        }
    }
}

/// The lists of a window that are not resting.
#[derive(Default)]
pub struct Moving {
    /// On their way.
    rolls: HashMap<Key, Roll>,
    /// The one under two fingers.
    held: Option<Held>,
    /// Some moved since `saw`.
    moved: bool,
}

struct Roll {
    from: f32,
    to: f32,
    start: Instant,
    dur: Duration,
}

struct Held {
    list: Key,
    off: f32,
    /// Where it goes once they let go.
    to: f32,
    since: Instant,
}

impl Moving {
    /// It may be between two rows now.
    pub fn loose(&self, list: &Key) -> bool {
        self.rolls.contains_key(list) || self.held.as_ref().is_some_and(|h| h.list == *list)
    }
    pub fn rolling(&self) -> bool {
        !self.rolls.is_empty()
    }
    /// When fingers that stopped count as gone.
    pub fn deadline(&self) -> Option<Instant> {
        self.held.as_ref().map(|h| h.since + STILL)
    }
    /// Something else says where it is.
    pub fn forget(&mut self, list: &Key) {
        self.rolls.remove(list);
        self.held.take_if(|h| h.list == *list);
    }
    /// They moved and all of them rest, and nobody said yet that it `saw` it.
    pub fn settled(&self) -> bool {
        self.moved && !self.rolling() && self.held.is_none()
    }
    pub fn saw(&mut self) {
        self.moved = false;
    }

    /// A step of the wheel over a list at `off`: where it is now, on its way
    /// to the next row from the one it was going to.
    pub fn step(&mut self, list: Key, off: f32, stops: &Stops, down: bool) -> f32 {
        self.held = None;
        let from = self.rolls.get(&list).map_or(off, |r| r.to);
        self.roll(list, off, stops.step(from, down))
    }

    /// The fingers moved it `by` from `off`: where it is now.
    pub fn follow(&mut self, list: Key, off: f32, stops: &Stops, by: f32) -> f32 {
        self.rolls.remove(&list);
        // From where they left it: the layout may have it a little apart.
        let off = self.held.take().filter(|h| h.list == list).map_or(off, |h| h.off);
        let to = (off + by).clamp(0.0, stops.end());
        self.held = Some(Held { list, off: to, to: stops.settle(to, by > 0.0), since: transition::now() });
        self.moved = true;
        to
    }

    /// The fingers let go, or stopped: which list goes to its row, and where
    /// it is now.
    pub fn let_go(&mut self) -> Option<(Key, f32)> {
        let h = self.held.take()?;
        let off = self.roll(h.list.clone(), h.off, h.to);
        Some((h.list, off))
    }

    fn roll(&mut self, list: Key, from: f32, to: f32) -> f32 {
        self.moved = true;
        self.rolls.remove(&list);
        if (to - from).abs() <= SAME || transition::motion() != Motion::Full {
            return to;
        }
        let dur = Duration::from_millis(u64::from(transition::scaled_ms(tween::DEFAULT_MS)));
        self.rolls.insert(list, Roll { from, to, start: transition::now(), dur });
        from
    }

    /// Where the ones on their way go, with nothing left of them.
    pub fn arrive(&mut self) -> impl Iterator<Item = (Key, f32)> + '_ {
        self.rolls.drain().map(|(list, r)| (list, r.to))
    }

    /// Where the ones on their way are at `now`, and the ones that got there
    /// are left.
    pub fn roll_on(&mut self, now: Instant) -> Vec<(Key, f32)> {
        let at = |r: &Roll| match transition::progress(r.start, Duration::ZERO, r.dur, now) {
            p if p < 1.0 => lerp(r.from, r.to, p),
            _ => r.to,
        };
        let out = self.rolls.iter().map(|(list, r)| (list.clone(), at(r))).collect();
        self.rolls.retain(|_, r| now < r.start + r.dur);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::super::element::{column, overlay, scroll, Align};
    use super::super::layout::{Ctx, Layouter};
    use super::super::state::ViewState;
    use super::*;

    const UNIT: f32 = 48.0;

    /// Rows that tall in a list of `view`.
    fn list(tall: &[f32], view: f32) -> Stops {
        let tops = tall.iter().scan(0.0, |y, h| Some(std::mem::replace(y, *y + h)));
        Stops::new(tops, view, (tall.iter().sum::<f32>() - view).max(0.0), UNIT)
    }
    /// Everywhere the wheel stops from `off` on, until nothing moves.
    fn turns(s: &Stops, off: f32, down: bool) -> Vec<f32> {
        std::iter::successors(Some(off), |off| Some(s.step(*off, down)).filter(|to| to != off)).skip(1).collect()
    }

    #[test]
    fn a_step_of_the_wheel_is_a_row() {
        let even = list(&[62.0; 9], 310.0);
        assert_eq!(turns(&even, 0.0, true), [62.0, 124.0, 186.0, 248.0]);
        assert_eq!(turns(&even, 248.0, false), [186.0, 124.0, 62.0, 0.0]);
        // Folded, a group that is open with its three, one with actions.
        let uneven = list(&[62.0, 56.0, 80.0, 74.0, 120.0, 62.0, 62.0, 62.0, 62.0], 310.0);
        // The end is there whole; back from it the rows are where they were.
        assert_eq!(turns(&uneven, 0.0, true), [62.0, 118.0, 198.0, 272.0, 330.0]);
        assert_eq!(turns(&uneven, 330.0, false), [272.0, 198.0, 118.0, 62.0, 0.0]);
        // From in between, the next one that way.
        assert_eq!((uneven.step(80.0, true), uneven.step(110.0, false)), (118.0, 62.0));
        // Nowhere to go.
        assert_eq!((list(&[62.0; 3], 310.0).step(0.0, true), even.step(248.0, true), even.step(0.0, false)), (0.0, 248.0, 0.0));
    }

    /// What moves a list next to nothing is not worth a turn of the wheel.
    #[test]
    fn no_step_is_next_to_nothing() {
        // A line between two rows.
        let s = list(&[60.0, 9.0, 60.0, 60.0, 60.0, 70.0], 200.0);
        assert_eq!(turns(&s, 0.0, true), [60.0, 119.0]);
        assert_eq!(turns(&s, 119.0, false), [69.0, 0.0]);
        // The end, a bit past a row.
        let s = list(&[60.0; 6], 235.0);
        assert_eq!(turns(&s, 0.0, true), [60.0, 125.0]);
        assert_eq!(turns(&s, 125.0, false), [60.0, 0.0]);
    }

    #[test]
    fn one_taller_than_the_list_is_read_in_parts() {
        let s = list(&[60.0, 700.0, 60.0, 60.0], 300.0);
        assert_eq!(turns(&s, 0.0, true), [60.0, 312.0, 580.0]);
        assert_eq!(s.rest(312.0), 312.0, "and stays where it was being read");
        // Or one that is all there is, and with no room at all.
        assert_eq!(turns(&list(&[1000.0], 300.0), 0.0, true), [252.0, 504.0, 700.0]);
        assert_eq!(turns(&list(&[60.0, 60.0], 0.0), 0.0, true).last(), Some(&120.0));
    }

    /// The fingers go on to the next row with a bit of it, and back with a bit.
    #[test]
    fn the_fingers_leave_it_on_a_row() {
        let s = list(&[60.0; 9], 300.0);
        assert_eq!((s.settle(70.0, true), s.settle(80.0, true)), (60.0, 120.0));
        assert_eq!((s.settle(110.0, false), s.settle(100.0, false)), (120.0, 60.0));
        assert_eq!((s.settle(120.0, true), s.settle(0.0, false), s.settle(240.0, true)), (120.0, 0.0, 240.0));
    }

    fn rows(tall: &[f32]) -> Element<()> {
        let one = |h: &f32| Element::new(Kind::Spacer).expand(false).with(|s| s.height = Some(*h));
        column(tall.iter().map(one).collect()).rows()
    }
    fn at(el: &Element<()>, vs: &ViewState) -> LNode {
        Layouter::new(&mut Ctx::default(), vs).layout(el, 100.0, 300.0)
    }

    /// The rows of a group are rows too; the ones of a list inside are its own.
    #[test]
    fn the_rows_are_found_wherever_they_are() {
        let inner = scroll("in", rows(&[10.0, 10.0])).with(|s| s.height = Some(15.0));
        let all = column(vec![rows(&[50.0]), rows(&[40.0, 60.0]), column(vec![rows(&[30.0, 30.0])]), inner, rows(&[200.0])]).rows();
        let el = scroll("k", overlay(vec![all.valign(Align::Start)]));
        let mut vs = ViewState::default();
        let tops = |vs: &ViewState| stops(&el, &at(&el, vs), UNIT).unwrap().at;
        assert_eq!(tops(&vs), [0.0, 50.0, 90.0, 125.0]);
        vs.scroll.insert("k".into(), 90.0);
        assert_eq!(tops(&vs), [0.0, 50.0, 90.0, 125.0], "wherever it is");
        assert!(stops(&scroll::<()>("k", column(vec![])), &at(&el, &vs), UNIT).is_none());
    }

    /// Something else in the list, and what it starts with is still whole.
    #[test]
    fn a_list_that_changes_is_left_on_a_row() {
        let mut vs = ViewState::default();
        let of = |tall: &[f32]| scroll("k", rows(tall));
        vs.scroll.insert("k".into(), 120.0);
        let top = |vs: &ViewState, tall: &[f32]| at(&of(tall), vs).scroll_off;
        assert_eq!(top(&vs, &[60.0; 9]), 120.0);
        // One of the first is open now.
        assert_eq!(top(&vs, &[60.0, 100.0, 60.0, 60.0, 60.0, 60.0, 60.0]), 160.0);
        // Shorter: its end.
        assert_eq!(top(&vs, &[70.0; 5]), 50.0);
        // While it moves it is where it says.
        vs.moving.follow("k".into(), 0.0, &list(&[60.0; 9], 300.0), 130.0);
        vs.scroll.insert("k".into(), 130.0);
        assert_eq!(top(&vs, &[60.0; 9]), 130.0);
    }

    /// What the keyboard goes to is whole, with whole rows over it.
    #[test]
    fn what_comes_into_view_is_whole() {
        const AIR: f32 = 8.0;
        let tall = [60.0, 100.0, 60.0, 74.0, 60.0, 120.0, 60.0, 60.0];
        let el = scroll("k", rows(&tall));
        let top = |i: usize| tall[..i].iter().sum::<f32>();
        let mut vs = ViewState::default();
        for i in (0..tall.len()).chain((0..tall.len()).rev()) {
            vs.reveal("k".into(), top(i) - AIR, top(i) + tall[i] + AIR, 300.0);
            let off = at(&el, &vs).scroll_off;
            assert!(off <= top(i) + SAME && off + 300.0 >= top(i) + tall[i] - SAME, "{i} at {off}");
            assert!(off == at(&el, &vs).scroll_max || (0..tall.len()).any(|i| (top(i) - off).abs() <= SAME), "{i} at {off}");
        }
        // One at a time, with no more than it takes.
        let el = scroll("k", rows(&[60.0; 9]));
        let mut vs = ViewState::default();
        for (i, off) in [(4, 0.0), (5, 60.0), (6, 120.0), (3, 120.0), (1, 60.0)] {
            vs.reveal("k".into(), i as f32 * 60.0 - AIR, i as f32 * 60.0 + 60.0 + AIR, 300.0);
            assert_eq!(at(&el, &vs).scroll_off, off, "{i}");
        }
    }

    /// In a page that moves (`render_anim`) it doesn't glide too.
    #[test]
    fn it_can_be_there_at_once() {
        transition::set_motion(Motion::Full);
        let s = list(&[60.0; 9], 300.0);
        let mut vs = ViewState::default();
        vs.turn("k".into(), 0.0, &s, true);
        vs.turn("k".into(), 0.0, &s, true);
        assert!(vs.moving.rolling() && vs.scroll_offset(&"k".into()) == 0.0);
        vs.arrive();
        assert_eq!(vs.scroll_offset(&"k".into()), 120.0);
        assert!(vs.moving.settled() && !vs.moving.loose(&"k".into()));
        // The fingers still have theirs.
        vs.follow("k".into(), 120.0, &s, 7.0);
        vs.arrive();
        assert!(vs.moving.loose(&"k".into()) && vs.scroll_offset(&"k".into()) == 127.0);
    }

    /// Nor is the light of the pointer another page in each frame: Ajustes was laid out and its
    /// pictures taken again in every other one as it opened with the pointer over a card.
    #[test]
    fn a_page_that_moves_is_not_painted_again_for_a_light() {
        transition::set_motion(Motion::Full);
        let t0 = Instant::now();
        let at = |ms: u64| transition::set_now(Some(t0 + Duration::from_millis(ms)));
        let card = || crate::ui::row::<()>(vec![]).on_click(()).with(|s| (s.background, s.made) = (Some(crate::ui::Color::rgb(9, 9, 9)), crate::ui::element::Made::Film));
        let el = column(vec![card(), card()]);
        let hash = |vs: &ViewState| crate::ui::hash::frame_hash(&el, vs, 100, 100);
        at(0);
        let mut vs = ViewState::default();
        let bare = hash(&vs);
        vs.hover = Some(vec![1]);
        vs.look_at_icons(&el);
        vs.arrive();
        let lit = hash(&vs);
        assert_ne!(lit, bare, "it is lit at once");
        // It comes from another place, and goes on meanwhile.
        for ms in (4..240).step_by(4) {
            at(ms);
            vs.icons.drops.hold(transition::now());
            assert!(!vs.icons.drops.goes((ms as f32, 2.0)) && !vs.icons.drops.step(), "{ms} ms");
            assert_eq!(hash(&vs), lit, "{ms} ms");
        }
        // Once the page is there the light goes to where the pointer is, and with it.
        at(400);
        assert!(vs.icons.drops.moving() && vs.icons.drops.step());
        assert_ne!(hash(&vs), lit);
        assert!(!vs.icons.drops.moving() && vs.icons.drops.goes((7.0, 2.0)));
        transition::set_now(None);
    }

    #[test]
    fn it_glides_and_the_next_step_counts_from_where_it_goes() {
        if transition::motion() != Motion::Full {
            return;
        }
        let s = list(&[60.0; 9], 300.0);
        let t0 = Instant::now();
        let ms = |ms: u64| t0 + Duration::from_millis(ms);
        let mut m = Moving::default();
        let k: Key = "k".into();
        let at = |m: &mut Moving, t: u64| m.roll_on(ms(t)).first().map(|(_, y)| *y);
        transition::set_now(Some(t0));
        assert_eq!(m.step(k.clone(), 0.0, &s, true), 0.0, "it starts from where it is");
        let half = at(&mut m, 80).unwrap();
        assert!(half > 0.0 && half < 60.0 && m.loose(&k) && !m.settled());
        transition::set_now(Some(ms(80)));
        assert_eq!(m.step(k.clone(), half, &s, true), half);
        assert_eq!(at(&mut m, 2000), Some(120.0));
        assert!(!m.loose(&k) && !m.rolling() && m.settled());
        m.saw();
        assert!(!m.settled(), "until the next time");
        // The fingers take it from where it is, and leave it on its way.
        assert_eq!(m.follow(k.clone(), 120.0, &s, 7.0), 127.0);
        assert_eq!(m.follow(k.clone(), 120.0, &s, 20.0), 147.0);
        assert_eq!((m.loose(&k), m.rolling(), m.deadline()), (true, false, Some(ms(80) + STILL)));
        assert_eq!(m.let_go(), Some((k.clone(), 147.0)));
        assert_eq!((at(&mut m, 2000), m.deadline(), m.let_go()), (Some(180.0), None, None));
        // Not past its ends.
        assert_eq!(m.follow(k.clone(), 180.0, &s, 900.0), 240.0);
        assert_eq!(m.follow(k.clone(), 240.0, &s, -900.0), 0.0);
        m.forget(&k);
        assert!(!m.loose(&k));
        transition::set_now(None);
    }
}
