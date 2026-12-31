//! The keyboard on the controls of the window: Tab goes from one to the next of
//! the tree the view built, in reading order, and the arrows change the one it
//! is on or walk a group of them (`ui::Nav`). Without a control the keys are the
//! timeline's (`walk.rs`), or the recordings', and Escape goes back there. The mark
//! is `views::focus`'s, and a click puts it out.

use super::app::{Msg, Studio};
use super::view;
use crate::editor::app::WINDOW;
use crate::ui::{self, child_at, child_count, element_at, Align, App, Chord, Edges, Effect, Element, Key, KeyPress, Kind, Nav, Shadow};
use crate::views::focus::{element_mut, horizontal, light, middle, round, vertical, Rect};
use crate::views::notch::kit;

type Path = Vec<u32>;

/// Room kept around what comes into view.
const AIR: f32 = 8.0;
/// A step of a slider, and one with Shift.
const STEP: f32 = 0.05;
const FINE: f32 = 0.01;
/// The first control of the panel.
const PANEL: &str = "st_tabs_0";
/// What the recordings are in: they have keys of their own.
const SHELF: &str = "st_shelf";

#[derive(Default)]
pub struct Focus {
    /// The control the keyboard is on, and where it was.
    at: Option<String>,
    rect: Rect,
    /// The one that brought up what is over the window, to return to.
    back: Option<String>,
}

impl Focus {
    /// The pointer takes over. True if a mark goes out.
    pub fn clear(&mut self) -> bool {
        self.at.take().is_some()
    }
    pub fn is_on(&self) -> bool {
        self.at.is_some()
    }
    #[cfg(test)]
    pub fn at(&self) -> &str {
        self.at.as_deref().unwrap_or("")
    }
}

/// What is over the window and has the keys to itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    Keys,
    Delete,
    Ask,
    Menu,
    Letters,
    Tongues,
    Picker,
    Looks,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Does {
    Press,
    Pick,
    Slide,
    Field,
}

/// The buttons that start a long work, and the ones that are there while it
/// lasts.
const SWAPS: [(&str, &str); 3] = [("st_export", "st_export_stop"), ("st_export_go", "st_export_stop2"), ("st_generate", "st_generate_stop")];

struct Stop {
    id: String,
    path: Path,
    /// What lights up.
    shows: Path,
    does: Does,
    grid: Option<usize>,
    /// The scrolls it is in, the outermost first.
    scrolls: Vec<Path>,
}

#[derive(Default)]
struct Walk {
    stops: Vec<Stop>,
    /// The one Tab prefers in each `Nav::Grid`.
    grids: Vec<Key>,
}

/// A layer that takes the clicks: what is under it is off.
fn covers<M>(el: &Element<M>) -> bool {
    match &el.kind {
        Kind::Overlay { children } => children.first().is_some_and(covers),
        Kind::Box { children, .. } => children.is_empty() && el.on_click.is_some() && (el.halign, el.valign) == (Align::Fill, Align::Fill),
        _ => false,
    }
}

/// The parts of a `Nav::Pick`: the ones with a key.
fn options<M>(el: &Element<M>) -> Vec<&Element<M>> {
    let mut out = Vec::new();
    for c in (0..child_count(el)).filter_map(|i| child_at(el, i)) {
        if c.key.is_some() { out.push(c) } else { out.extend(options(c)) }
    }
    out
}

fn does<M>(el: &Element<M>) -> Option<Does> {
    match (&el.kind, &el.nav) {
        (Kind::Input { .. }, _) => Some(Does::Field),
        (Kind::Slider { on_change: Some(_), .. }, _) => Some(Does::Slide),
        (_, Some(Nav::Pick)) => options(el).iter().any(|o| o.on_click.is_some()).then_some(Does::Pick),
        _ if covers(el) => None,
        _ => el.on_click.is_some().then_some(Does::Press),
    }
}

fn id<M>(el: &Element<M>) -> Option<String> {
    let key = match &el.kind {
        Kind::Input { key, .. } => Some(key.clone()),
        _ => el.key.clone().or_else(|| options(el).first().and_then(|o| o.key.clone())),
    };
    key.map(|k| k.to_string())
}

/// What lights up for the control at `path`: the box a field is in, and the
/// switch of a line that has one.
fn shown<M>(root: &Element<M>, path: &Path, does: Does) -> Path {
    let mut p = path.clone();
    if does == Does::Field {
        while !element_at(root, &p).is_some_and(round) {
            if p.pop().is_none() || path.len() - p.len() > 3 {
                return path.clone();
            }
        }
        return p;
    }
    if let Some(el) = element_at(root, &p).filter(|el| does == Does::Press && !round(*el) && el.style.background.is_none()) {
        let last = child_count(el).wrapping_sub(1);
        if child_at(el, last).is_some_and(round) {
            p.push(last as u32);
        }
    }
    p
}

impl Walk {
    fn of(el: &Element<Msg>) -> Walk {
        let mut w = Walk::default();
        w.visit(el, &mut Vec::new(), None, &[]);
        for s in &mut w.stops {
            s.shows = shown(el, &s.path, s.does);
        }
        w
    }

    fn visit(&mut self, el: &Element<Msg>, path: &mut Path, mut grid: Option<usize>, scrolls: &[Path]) {
        if !el.visible || el.style.opacity <= 0.0 {
            return;
        }
        let from = self.stops.len();
        if let Some(Nav::Grid(key)) = &el.nav {
            grid = Some(self.grids.len());
            self.grids.push(key.clone());
        }
        let mut scrolls = scrolls.to_vec();
        if let Kind::Scroll { key, .. } = &el.kind {
            if &**key == SHELF {
                return;
            }
            scrolls.push(path.clone());
        }
        if let Some((does, id)) = does(el).zip(id(el)) {
            self.stops.push(Stop { id, path: path.clone(), shows: Vec::new(), does, grid, scrolls: scrolls.clone() });
            return;
        }
        for i in 0..child_count(el) {
            let Some(child) = child_at(el, i) else { continue };
            if i > 0 && matches!(el.kind, Kind::Overlay { .. }) && covers(child) {
                self.stops.truncate(from);
            }
            path.push(i as u32);
            self.visit(child, path, grid, &scrolls);
            path.pop();
        }
    }

    /// Where it is, or what took its place: the work it started may end by
    /// itself.
    fn find(&self, id: &str) -> Option<usize> {
        let twin = SWAPS.iter().find_map(|(a, b)| if *a == id { Some(*b) } else { (*b == id).then_some(*a) });
        let at = |id: &str| self.stops.iter().position(|s| s.id == id);
        at(id).or_else(|| at(twin?))
    }

    /// The one Tab prefers in the group of `i`, or its first.
    fn landing(&self, i: usize) -> usize {
        let Some(g) = self.stops[i].grid else { return i };
        let mut all = (0..self.stops.len()).filter(|&j| self.stops[j].grid == Some(g));
        let first = all.clone().next().unwrap_or(i);
        all.find(|&j| self.stops[j].id == *self.grids[g]).unwrap_or(first)
    }

    /// Where Tab goes from `i`: a group is one place. None: past the end.
    fn tab(&self, i: usize, back: bool) -> Option<usize> {
        let next = |i: usize| if back { i.checked_sub(1) } else { Some(i + 1).filter(|i| *i < self.stops.len()) };
        let mut to = next(i)?;
        while self.stops[i].grid.is_some() && self.stops[to].grid == self.stops[i].grid {
            to = next(to)?;
        }
        Some(self.landing(to))
    }
}

/// The tree of the window with its controls and where everything is.
struct Seen {
    el: Element<Msg>,
    walk: Walk,
    rects: Vec<Rect>,
    /// Of the scrolls of each: what shows, and what it has inside.
    views: Vec<Vec<(Rect, Rect)>>,
}

impl Seen {
    fn new(st: &Studio) -> Seen {
        let screen = st.screen.get();
        let el = ui::tween::at_rest(|| view::view(st, screen));
        let walk = Walk::of(&el);
        let mut paths: Vec<Path> = walk.stops.iter().map(|s| s.shows.clone()).collect();
        for p in walk.stops.iter().flat_map(|s| &s.scrolls) {
            paths.push(p.clone());
            paths.push([p.as_slice(), &[0]].concat());
        }
        let of: Vec<&[u32]> = paths.iter().map(Vec::as_slice).collect();
        let mut rects = ui::boxes(&el, screen.width as f32, screen.height as f32, &of);
        let mut rest = rects.split_off(walk.stops.len()).into_iter();
        let views = walk.stops.iter().map(|s| s.scrolls.iter().filter_map(|_| rest.next().zip(rest.next())).collect()).collect();
        Seen { el, walk, rects, views }
    }

    fn element(&self, i: usize) -> Option<&Element<Msg>> {
        element_at(&self.el, &self.walk.stops[i].path)
    }
}

impl Studio {
    pub(super) fn over_it(&self) -> Option<Over> {
        let is = [
            (self.shortcuts, Over::Keys),
            (self.shelf.asking(), Over::Delete),
            (self.asks.is_some(), Over::Ask),
            (self.menu.is_some(), Over::Menu),
            (self.looks.open, Over::Looks),
            (self.letters.is_some() && !self.library, Over::Letters),
            (self.tongues.is_some() && !self.library, Over::Tongues),
            (self.picker.is_some() && !self.library, Over::Picker),
        ];
        is.into_iter().find(|x| x.0).map(|x| x.1)
    }

    /// The controls that are over the window with their keys, when `was` was
    /// there: something came by key, or went.
    pub(super) fn refocus(&mut self, was: Option<Over>) {
        let now = self.over_it();
        if now == was {
            return;
        }
        if was.is_none() {
            self.focus.back = self.focus.at.take();
        }
        let Some(over) = now else {
            self.focus.at = self.focus.back.take();
            if self.focus.is_on() && Walk::of(&view::view(self, self.screen.get())).find(self.focus.at.as_deref().unwrap_or("")).is_none() {
                self.focus.at = None;
            }
            return;
        };
        let seen = Seen::new(self);
        let i = self.first(&seen, over);
        if let Some(i) = i.filter(|i| *i < seen.walk.stops.len()) {
            let fx = self.land(&seen, i, false);
            fx.into_iter().for_each(|e| self.effects_push(e));
        }
    }

    /// Where the keyboard starts in what is over the window: on what Enter does
    /// there.
    fn first(&self, seen: &Seen, over: Over) -> Option<usize> {
        match over {
            Over::Keys => seen.walk.find("st_keys_close"),
            // It comes by itself, maybe under an Enter that is still down, and
            // there is no way back.
            Over::Delete if self.shelf.for_good => seen.walk.find("st_keep"),
            Over::Delete => seen.walk.find("st_delete_yes"),
            Over::Ask if self.asks == Some(super::ask::Ask::DropKeys) => seen.walk.find("st_ask_no"),
            Over::Ask => seen.walk.find("st_ask_yes"),
            Over::Letters => seen.walk.find("st_font_q"),
            // On the name of a new one, so that what is written there does
            // nothing to the video; in the library, on the first of them.
            Over::Looks => seen.walk.find("st_look_name").or(Some(0)),
            Over::Tongues => seen.walk.find("st_tongue_q"),
            Over::Menu | Over::Picker => (!seen.walk.stops.is_empty()).then_some(0),
        }
    }

    /// From no control: into the panel, or the one before it.
    fn enter(&self, seen: &Seen, back: bool) -> Option<usize> {
        let walk = &seen.walk;
        if let Some(over) = self.over_it() {
            let first = self.first(seen, over)?;
            // From the one that is on, though it does not say so.
            return if over == Over::Menu { Some(first) } else { walk.tab(first, back).or(Some(first)) };
        }
        let last = walk.stops.len().checked_sub(1)?;
        match walk.find(PANEL) {
            Some(p) if back => walk.tab(p, true).or(Some(last)),
            // What is picked goes first.
            Some(p) if view::inspected(self) => walk.tab(p, false).or(Some(p)),
            Some(p) => Some(p),
            None if back => Some(walk.landing(last)),
            None => Some(walk.landing(0)),
        }
    }

    /// The keyboard is on control `i` now, which comes into view.
    fn land(&mut self, seen: &Seen, i: usize, typing: bool) -> Vec<Effect> {
        let s = &seen.walk.stops[i];
        (self.focus.at, self.focus.rect) = (Some(s.id.clone()), seen.rects[i]);
        let mut fx = Vec::new();
        if s.does == Does::Field {
            fx.push(Effect::Focus { window: WINDOW.into(), field: s.id.clone(), all: true });
        } else if typing {
            fx.push(unfocus());
        }
        let mut target = seen.rects[i];
        for (path, (shows, inside)) in s.scrolls.iter().zip(&seen.views[i]).rev() {
            if let Some(Kind::Scroll { key, .. }) = element_at(&seen.el, path).map(|e| &e.kind) {
                let from = (target.1 - inside.1 - AIR).max(0.0);
                fx.push(Effect::Reveal { window: WINDOW.into(), scroll: key.clone(), from, to: target.1 + target.3 - inside.1 + AIR, view: shows.3 });
            }
            target = *shows;
        }
        fx
    }

    /// Runs what a control does and stays on it, or on what took its place, or
    /// goes to what it brought up.
    fn run(&mut self, msg: Msg, before: &Seen) -> Vec<Effect> {
        let over = self.over_it();
        let mut fx = self.update(msg);
        if self.crop.is_some() {
            // Enter and Escape are the crop's.
            self.focus.clear();
            return fx;
        }
        if self.over_it() != over {
            self.refocus(over);
            fx.extend(self.take_effects());
            return fx;
        }
        let Some(at) = self.focus.at.clone() else { return fx };
        let seen = Seen::new(self);
        if seen.walk.find(&at).is_none() {
            let (x, y) = middle(self.focus.rect);
            let there = |r: Rect| (r.0..=r.0 + r.2).contains(&x) && (r.1..=r.1 + r.3).contains(&y);
            let new = |s: &Stop| before.walk.find(&s.id).is_none();
            match (0..seen.rects.len()).find(|&i| new(&seen.walk.stops[i]) && there(seen.rects[i])) {
                Some(i) => fx.extend(self.land(&seen, i, false)),
                None => self.focus.at = None,
            }
        }
        fx
    }

    /// `el` with one of its steps more, or less: as far as the next place it
    /// stops at.
    fn slid(&self, el: &Element<Msg>, by: f32) -> Option<Msg> {
        let Kind::Slider { value, on_change: Some(f), .. } = &el.kind else { return None };
        let moves = |m: &Msg| match m {
            Msg::Edit(_, f) => {
                let mut p = (*self.p).clone();
                f(&mut p);
                p != *self.p
            }
            _ => true,
        };
        (1..=40).map(|i| f((value + by * i as f32).clamp(0.0, 1.0))).find(moves)
    }

    /// Escape and Enter where something is written. None: the field's.
    fn done_writing(&mut self, field: &str, escape: bool) -> Option<Vec<Effect>> {
        let over = self.over_it();
        match field {
            "st_search" if escape && self.shelf.forget() => return Some(Vec::new()),
            "st_name" | "st_look_name" | "st_look_new" | "st_folder" if !escape => return None,
            "st_name" => drop(self.shelf.step_back()),
            // To the first one found.
            "st_font_q" if !escape => {
                let seen = Seen::new(self);
                let i = seen.walk.find(field).and_then(|i| seen.walk.tab(i, false))?;
                return Some(self.land(&seen, i, true));
            }
            _ if over.is_some() => {
                self.step_back(escape);
                self.refocus(over);
            }
            _ => drop(self.focus.clear()),
        }
        Some(vec![unfocus()])
    }

    /// A key before anything else has it but the shortcuts. None: it goes on.
    pub(super) fn focus_key(&mut self, c: &Chord) -> Option<Vec<Effect>> {
        use KeyPress::*;
        if self.rebind.is_some() || c.mods & 0x4c != 0 {
            return None;
        }
        let over = self.over_it();
        let on = self.focus.is_on();
        let step = matches!(c.key, Tab | BackTab);
        if let Some(field) = c.field {
            match c.key {
                Escape => return self.done_writing(field, true),
                Enter => return self.done_writing(field, false),
                Up | Down if on => {}
                _ if step => {}
                _ => return None,
            }
        }
        let space = matches!(c.key, Char(s) if s == " ");
        match c.key {
            Escape if on && over.is_none() => {
                if self.exporting.is_some() && self.focus.at.as_deref().is_some_and(|k| k.starts_with("st_export")) {
                    return None;
                }
                self.focus.clear();
                return Some(Vec::new());
            }
            Up | Down if over.is_some() => {}
            Enter if !on && over == Some(Over::Menu) => return Some(Vec::new()),
            Enter | Left | Right | Up | Down | Home | End | Delete | Backspace if on => {}
            _ if step || space && on => {}
            _ => return None,
        }
        let seen = Seen::new(self);
        let walk = &seen.walk;
        if walk.stops.is_empty() {
            return None;
        }
        let at = self.focus.at.as_ref().and_then(|id| walk.find(id)).or_else(|| c.field.and_then(|f| walk.find(f)));
        let typing = c.field.is_some();
        let Some(i) = at else {
            let to = if step || over.is_some() { self.enter(&seen, *c.key == BackTab)? } else { return None };
            return Some(self.land(&seen, to, typing));
        };
        let stop = &walk.stops[i];
        let el = seen.element(i)?;
        let fine = if c.mods & 1 != 0 { FINE } else { STEP };
        let click = |el: &Element<Msg>| {
            el.on_click.clone().inspect(|_| {
                if let Some(key) = &el.key {
                    ui::icon_motion::press(key.clone());
                }
            })
        };
        let picked = |by: isize| {
            let all = options(el);
            let to = match (all.iter().position(|o| o.on_click.is_none()), by) {
                (Some(i), 0) => (i + 1) % all.len(),
                (Some(i), by) => i.checked_add_signed(by)?,
                (None, -1) => all.len() - 1,
                (None, _) => 0,
            };
            all.get(to).and_then(|el| click(el))
        };
        let msg = match (c.key, stop.does) {
            (Tab | BackTab, _) => {
                let back = *c.key == BackTab;
                let to = match walk.tab(i, back) {
                    Some(to) => to,
                    // The recordings are one more place.
                    None if self.library && over.is_none() => {
                        self.focus.clear();
                        return Some(if typing { vec![unfocus()] } else { Vec::new() });
                    }
                    None => walk.landing(if back { walk.stops.len() - 1 } else { 0 }),
                };
                return Some(self.land(&seen, to, typing));
            }
            (Enter | Char(_), Does::Press) => click(el),
            (Enter | Char(_), Does::Pick) => picked(0),
            (Enter | Char(_), Does::Field) => return Some(self.land(&seen, i, false)),
            // The one of the right button: a shortcut without keys.
            (Delete | Backspace, _) => {
                let msg = el.on_right_click.clone()?;
                return Some(self.run(msg, &seen));
            }
            (Left, Does::Pick) => picked(-1),
            (Right, Does::Pick) => picked(1),
            (Left, Does::Slide) => self.slid(el, -fine),
            (Right, Does::Slide) => self.slid(el, fine),
            (Home, Does::Slide) => self.slid(el, -1.0),
            (End, Does::Slide) => self.slid(el, 1.0),
            (Up | Down | Left | Right, _) => {
                let to = match c.key {
                    Left | Right => horizontal(&seen.rects, seen.rects[i], *c.key == Right),
                    _ => vertical(&seen.rects, seen.rects[i], *c.key == Down),
                };
                // Around, where there is nothing else to go to.
                let around = |i: usize| if over == Some(Over::Menu) && matches!(c.key, Up | Down) { Some(i) } else { None };
                let to = to.or_else(|| around(if *c.key == Down { 0 } else { walk.stops.len() - 1 }));
                return Some(to.map(|to| self.land(&seen, to, typing)).unwrap_or_default());
            }
            _ => None,
        };
        Some(msg.map(|m| self.run(m, &seen)).unwrap_or_default())
    }

    /// The mark on the control the keyboard is on.
    pub(super) fn mark_focus(&self, el: &mut Element<Msg>) {
        let Some(id) = &self.focus.at else { return };
        let walk = Walk::of(el);
        let Some(i) = walk.find(id) else { return };
        let path = &walk.stops[i].shows;
        match element_mut(el, path).filter(|e| e.nav == Some(Nav::Picture)) {
            Some(e) => light_cell(e),
            None => light(el, path, kit::accent(), kit::text(), kit::bg()),
        }
    }
}

/// What is in a cell covers all of it, and a ring in the accent says that it is
/// the one in use: this one goes around, in the ink.
fn light_cell(e: &mut Element<Msg>) {
    let band = |spread, color, inset| Shadow { x: 0.0, y: 0.0, blur: 0.0, spread, color, inset };
    let (on, dot) = (e.style.border_width > 0.0, e.style.width.is_some());
    let s = &mut e.style;
    if on {
        s.shadows.insert(0, band(4.0, kit::accent(), true));
    } else if dot {
        s.shadows = vec![band(2.0, kit::pane(), false), band(4.0, kit::text(), false)];
        return;
    }
    (s.border_width, s.border_color) = (2.0, Some(kit::text()));
    if !dot {
        s.padding = Edges::all(if on { 3.0 } else { 1.0 });
    }
}

/// No field has the keyboard.
pub(super) fn unfocus() -> Effect {
    Effect::Focus { window: WINDOW.into(), field: String::new(), all: false }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::view::{picked, swatch};

    #[test]
    fn a_picture_with_the_keyboard_looks_unlike_the_one_in_use() {
        let lit = |mut e: Element<Msg>| {
            light_cell(&mut e);
            (e.style.border_width, e.style.border_color, e.style.shadows.iter().map(|s| s.color).collect::<Vec<_>>())
        };
        let cell = |on| lit(picked(ui::row(Vec::new()), 38.0, on, Msg::Nothing, "a".into()));
        assert_eq!(cell(false), (2.0, Some(kit::text()), Vec::new()));
        assert_eq!(cell(true), (2.0, Some(kit::text()), vec![kit::accent()]));
        let dot = |on| lit(swatch([1, 2, 3, 255], on, Msg::Nothing, "a".into(), "", 26.0));
        assert_eq!(dot(false).2, [kit::pane(), kit::text()]);
        assert_eq!(dot(true), (2.0, Some(kit::text()), vec![kit::accent()]));
    }
}
