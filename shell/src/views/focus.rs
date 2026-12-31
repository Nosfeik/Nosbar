//! The keyboard in Ajustes, the dashboard and the popups of the bar: Tab and the
//! arrows go from control to control of the tree the view built, so a view
//! only says what its groups are (`ui::Nav`). The mark shows while the
//! keyboard is what is used: a click puts it out (`App::on_press`).

use std::cell::Cell;
use std::collections::HashMap;

use super::notch::{self, kit as k, Page, Pop};
use super::settings::{contrast, over};
use super::{settings, settings_p2, Msg, ShellApp, State};
use crate::theme as t;
use crate::ui::{
    self, child_at, child_count, element_at, Color, Drag, DragPhase, Effect, Element, Key, KeyPress, Kind, Nav, Pointer,
    PointerPhase, Radius, Screen, ScrollDir, Shadow,
};

pub(crate) type Rect = (f32, f32, f32, f32);
type Path = Vec<u32>;

/// Room kept around what comes into view.
const AIR: f32 = 8.0;
/// A step of a slider.
const STEP: f32 = 0.05;

#[derive(Default)]
pub struct Model {
    /// The control the keyboard is on, and where it was.
    at: Option<String>,
    rect: Rect,
    /// The one that brought up a text field, to return to.
    back: Option<String>,
    /// The page or popup it is in.
    place: String,
    /// The monitor that showed the window last.
    screen: Cell<Screen>,
}

impl Model {
    /// The mouse takes over, or the window goes. True if a mark goes out.
    pub fn clear(&mut self) -> bool {
        self.at.take().is_some()
    }
    /// The keyboard is on a control.
    pub fn is_on(&self) -> bool {
        self.at.is_some()
    }
    /// Which.
    pub fn on(&self) -> Option<&str> {
        self.at.as_deref()
    }
    /// It goes to that one, of what comes up now.
    pub fn put(&mut self, id: String) {
        self.at = Some(id);
    }
}

// ---------------------------------------------------------------- controls

#[derive(Clone, Copy, Debug, PartialEq)]
enum Does {
    Press,
    Pick,
    Step,
    Carry,
    Slide,
    Field,
}

struct Stop {
    id: String,
    path: Path,
    /// What lights up.
    shows: Path,
    does: Does,
    /// Its place in `Walk::grids`.
    grid: Option<usize>,
    row: Option<Path>,
    /// The scrolls it is in, the outermost first.
    scrolls: Vec<Path>,
}

#[derive(Clone, Default)]
struct Inside {
    page: bool,
    grid: Option<usize>,
    row: Option<Path>,
    scrolls: Vec<Path>,
}

/// The controls of a window, in reading order.
#[derive(Default)]
struct Walk {
    stops: Vec<Stop>,
    /// The element Tab prefers in each `Nav::Grid`.
    grids: Vec<Key>,
    scrolls: Vec<Path>,
}

/// `page`: only what is in the element with this transition.
fn collect(el: &Element<Msg>, page: Option<&str>) -> Walk {
    let mut w = Walk::default();
    w.visit(el, &mut Vec::new(), Inside { page: page.is_none(), ..Inside::default() }, page);
    // What is over a list (the reset button) comes after it.
    w.stops.sort_by_key(|s| page.is_some() && s.scrolls.is_empty());
    for s in &mut w.stops {
        if s.shows.is_empty() {
            s.shows = shown(el, &s.path, s.does);
        }
    }
    w
}

impl Walk {
    fn visit(&mut self, el: &Element<Msg>, path: &mut Path, mut c: Inside, page: Option<&str>) {
        if !el.visible || el.style.opacity <= 0.0 {
            return;
        }
        c.page |= page.is_some() && el.transition.as_deref() == page;
        let from = self.stops.len();
        match &el.nav {
            Some(Nav::Row) => c.row = Some(path.clone()),
            Some(Nav::Grid(key)) => {
                c.grid = Some(self.grids.len());
                self.grids.push(key.clone());
            }
            _ => {}
        }
        if matches!(el.kind, Kind::Scroll { .. }) {
            c.scrolls.push(path.clone());
            if c.page {
                self.scrolls.push(path.clone());
            }
        }
        if let Some(does) = does(el).filter(|_| c.page) {
            let mut stop = |id: String, shows: Path, does: Does| {
                self.stops.push(Stop { id, path: path.clone(), shows, does, grid: c.grid, row: c.row.clone(), scrolls: c.scrolls.clone() });
            };
            // What mutes a level, if it is told apart (`pieces::stops`): the
            // click of the level.
            if let Some(key) = child_at(el, 0).filter(|_| does == Does::Slide && el.on_click.is_some()).and_then(|b| b.key.as_ref()) {
                stop(key.to_string(), [path.as_slice(), &[0]].concat(), Does::Press);
            }
            stop(id(el), Vec::new(), does);
            if does != Does::Press {
                return;
            }
        }
        for i in 0..child_count(el) {
            let Some(child) = child_at(el, i) else { continue };
            // A layer that takes the clicks: what is under it is off.
            if i > 0 && matches!(el.kind, Kind::Overlay { .. }) && covers(child) {
                self.stops.truncate(from);
            }
            path.push(i as u32);
            self.visit(child, path, c.clone(), page);
            path.pop();
        }
        if el.nav == Some(Nav::Row) && self.stops.len() == from + 1 {
            self.stops[from].shows = path.clone();
        }
    }

    fn find(&self, id: &str) -> Option<usize> {
        self.stops.iter().position(|s| s.id == id)
    }
}

fn does(el: &Element<Msg>) -> Option<Does> {
    match (&el.kind, &el.nav) {
        (Kind::Input { .. }, _) => Some(Does::Field),
        (Kind::Slider { on_change: Some(_), .. }, _) | (_, Some(Nav::Level(_))) => Some(Does::Slide),
        (_, Some(Nav::Pick)) => options(el).iter().any(|o| o.on_click.is_some()).then_some(Does::Pick),
        (_, Some(Nav::Step)) => Some(Does::Step),
        (_, Some(Nav::Carry)) => Some(Does::Carry),
        (Kind::Spacer, _) => None,
        _ => el.on_click.as_ref().filter(|m| !matches!(m, Msg::Many(l) if l.is_empty())).map(|_| Does::Press),
    }
}

fn covers(el: &Element<Msg>) -> bool {
    match &el.kind {
        Kind::Overlay { children } => children.first().is_some_and(covers),
        Kind::Spacer => el.on_click.is_some(),
        _ => false,
    }
}

/// The parts of a `Nav::Pick`: the ones with a key.
fn options(el: &Element<Msg>) -> Vec<&Element<Msg>> {
    let mut out = Vec::new();
    for c in (0..child_count(el)).filter_map(|i| child_at(el, i)) {
        if c.key.is_some() { out.push(c) } else { out.extend(options(c)) }
    }
    out
}

/// The same one after a change: its key, or what it does.
fn id(el: &Element<Msg>) -> String {
    if let Kind::Input { key, .. } = &el.kind {
        return key.to_string();
    }
    let key = el.key.clone().or_else(|| options(el).first().and_then(|o| o.key.clone()).filter(|_| el.nav.is_some()));
    key.map_or_else(|| format!("{:?}", el.on_click), |k| k.to_string())
}

pub(crate) fn round<M>(el: &Element<M>) -> bool {
    el.style.radius.tl > 0.0
}

/// What lights up for the control at `path`: a cell around the circle that
/// is seen shows the circle, and a field the box it is in.
fn shown(root: &Element<Msg>, path: &Path, does: Does) -> Path {
    let mut p = path.clone();
    if does == Does::Field {
        while !element_at(root, &p).is_some_and(round) {
            if p.pop().is_none() || path.len() - p.len() > 3 {
                return path.clone();
            }
        }
        return p;
    }
    while let Some(el) = element_at(root, &p) {
        let plain = !round(el) && el.style.background.is_none() && matches!(el.kind, Kind::Box { .. });
        if !plain || child_count(el) != 1 || !child_at(el, 0).is_some_and(round) {
            break;
        }
        p.push(0);
    }
    p
}

// ---------------------------------------------------------------- geometry

pub(crate) fn middle(r: Rect) -> (f32, f32) {
    (r.0 + r.2 / 2.0, r.1 + r.3 / 2.0)
}
/// They share half of the shorter one's height.
fn same_line(a: Rect, b: Rect) -> bool {
    (a.1 + a.3).min(b.1 + b.3) - a.1.max(b.1) >= a.3.min(b.3) / 2.0
}

/// The nearest one above or below `from`: of the first line there is, the
/// one it has over or under it.
pub(crate) fn vertical(rects: &[Rect], from: Rect, down: bool) -> Option<usize> {
    let gap = |r: Rect| if down { r.1 - (from.1 + from.3) } else { from.1 - (r.1 + r.3) };
    let past = |r: Rect| if down { middle(r).1 > from.1 + from.3 - 1.0 } else { middle(r).1 < from.1 + 1.0 };
    let line = rects.iter().copied().filter(|r| past(*r)).min_by(|a, b| gap(*a).total_cmp(&gap(*b)))?;
    let aside = |r: Rect| (r.0 - (from.0 + from.2)).max(from.0 - (r.0 + r.2)).max(0.0);
    let far = |i: usize| (aside(rects[i]), (middle(rects[i]).0 - middle(from).0).abs());
    (0..rects.len()).filter(|&i| past(rects[i]) && same_line(rects[i], line)).min_by(|&i, &j| {
        let (a, b) = (far(i), far(j));
        a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)).then(gap(rects[i]).total_cmp(&gap(rects[j])))
    })
}

/// Only the ones that count: the rest are nowhere.
fn only(rects: &[Rect], counts: impl Fn(usize) -> bool) -> Vec<Rect> {
    let nan = f32::NAN;
    rects.iter().enumerate().map(|(i, r)| if counts(i) { *r } else { (nan, nan, nan, nan) }).collect()
}

/// The next one in its line.
pub(crate) fn horizontal(rects: &[Rect], from: Rect, right: bool) -> Option<usize> {
    let far = |r: Rect| (middle(r).0 - middle(from).0) * if right { 1.0 } else { -1.0 };
    (0..rects.len())
        .filter(|&i| far(rects[i]) > 1.0 && same_line(rects[i], from))
        .min_by(|&a, &b| far(rects[a]).total_cmp(&far(rects[b])))
}

fn nearest(rects: &[Rect], to: Rect) -> Option<usize> {
    let far = |r: Rect| (middle(r).0 - middle(to).0).hypot(middle(r).1 - middle(to).1);
    (0..rects.len()).min_by(|&a, &b| far(rects[a]).total_cmp(&far(rects[b])))
}

impl Walk {
    /// Where Tab goes, around: a grid is one place.
    fn tab(&self, from: Option<usize>, back: bool) -> Option<usize> {
        let n = self.stops.len();
        if n == 0 {
            return None;
        }
        let next = |i: usize| if back { (i + n - 1) % n } else { (i + 1) % n };
        let mut to = match from {
            None if back => n - 1,
            None => 0,
            Some(i) => next(i),
        };
        if let Some(i) = from.filter(|&i| self.stops[i].grid.is_some()) {
            while to != i && self.stops[to].grid == self.stops[i].grid {
                to = next(to);
            }
        }
        Some(self.landing(to))
    }

    /// The end of the list.
    fn last(&self) -> usize {
        self.stops.iter().rposition(|s| !s.scrolls.is_empty()).unwrap_or(self.stops.len() - 1)
    }

    /// The one Tab prefers in the grid of `i`, or its first.
    fn landing(&self, i: usize) -> usize {
        let Some(g) = self.stops[i].grid else { return i };
        let mut all = (0..self.stops.len()).filter(|&j| self.stops[j].grid == Some(g));
        let first = all.clone().next().unwrap_or(i);
        all.find(|&j| self.stops[j].id == *self.grids[g]).unwrap_or(first)
    }
}

// ---------------------------------------------------------------- what they do

/// Left and Right on a control, or Enter (`by` 0). None: nothing to do.
fn turn(root: &Element<Msg>, s: &Stop, by: i32) -> Option<Msg> {
    let el = element_at(root, &s.path)?;
    let click = |el: &Element<Msg>| {
        el.on_click.clone().inspect(|_| {
            // Its icon moves as with the pointer.
            if let Some(key) = &el.key {
                ui::icon_motion::press(key.clone());
            }
        })
    };
    match s.does {
        // A sound is muted with a click.
        Does::Press | Does::Slide if by == 0 => click(el),
        Does::Press => None,
        Does::Pick => {
            let all = options(el);
            let now = all.iter().position(|o| o.on_click.is_none());
            let to = match (now, by) {
                (Some(i), 0) => (i + 1) % all.len(),
                (Some(i), _) => i.checked_add_signed(by as isize)?,
                (None, -1) => all.len() - 1,
                (None, _) => 0,
            };
            click(all.get(to)?)
        }
        Does::Step | Does::Carry if by == 0 => el.on_right_click.clone(),
        Does::Step | Does::Carry => child_at(el, if by < 0 { 0 } else { child_count(el) - 1 })?.on_click.clone(),
        Does::Slide if by != 0 => slide(root, s, el, by > 0),
        _ => None,
    }
}

fn slide(root: &Element<Msg>, s: &Stop, el: &Element<Msg>, up: bool) -> Option<Msg> {
    // The wheel over it knows its step.
    let from = s.scrolls.last().map_or(0, |p| p.len() + 1);
    let wheel = (from..=s.path.len()).rev().find_map(|n| element_at(root, &s.path[..n])?.on_scroll.as_ref());
    if let Some(f) = wheel {
        return Some(f(if up { ScrollDir::Up } else { ScrollDir::Down }));
    }
    if let Some(f) = (from..=s.path.len()).rev().find_map(|n| element_at(root, &s.path[..n])?.on_pointer.as_ref()) {
        let phase = PointerPhase::Scroll(if up { ScrollDir::Up } else { ScrollDir::Down });
        return Some(f(Pointer { phase, x: 0.0, y: 0.0, w: 1.0, h: 1.0, button: 0, mods: 0 }));
    }
    let (value, at): (f32, Box<dyn Fn(f32) -> Msg + '_>) = match (&el.kind, &el.nav, &el.on_drag) {
        (Kind::Slider { value, on_change: Some(f), .. }, ..) => (*value, Box::new(|v| f(v))),
        (_, Some(Nav::Level(v)), Some(f)) => (*v, Box::new(|v| f(Drag { phase: DragPhase::End, x: v, y: 0.5, at: (0.0, 0.0) }))),
        _ => return None,
    };
    // Some only stop at a few places: as far as the next one.
    let now = format!("{:?}", at(value));
    let step = if up { STEP } else { -STEP };
    (1..=20).map(|i| at((value + step * i as f32).clamp(0.0, 1.0))).find(|m| format!("{m:?}") != now)
}

// ---------------------------------------------------------------- keys

/// The part of `window` that is walked (`collect`), if it is one of ours.
fn scope(st: &State, window: &str) -> Option<Option<&'static str>> {
    match window {
        settings::WINDOW if settings_p2::modal_open(st) => Some(None),
        settings::WINDOW => Some(Some(settings::PAGE)),
        super::welcome::WINDOW => Some(None),
        // A menu of the tray has its own.
        notch::POP => notch::pop(st).filter(|p| *p != Pop::Tray || !notch::pop_tray::in_menu(st)).map(|_| None),
        // The other pages have their own keys.
        notch::NOTCH => match notch::page(st) {
            Some(Page::Widgets) => Some(None),
            Some(Page::Rog) => Some(Some(notch::rog::PAGE)),
            _ => None,
        },
        _ => None,
    }
}

fn place(st: &State, window: &str) -> String {
    match window {
        settings::WINDOW => format!("{:?}", settings::page(st)),
        notch::NOTCH => format!("{:?}", notch::page(st)),
        _ => format!("{:?}", notch::pop(st)),
    }
}

/// Where the window is. One that opens has not been drawn, maybe none has.
fn screen(app: &ShellApp) -> Screen {
    Some(app.focus.screen.get()).filter(|s| s.width > 0).unwrap_or(app.st.screen)
}

/// The tree of the window with its controls and where everything is.
struct Seen {
    el: Element<Msg>,
    walk: Walk,
    places: HashMap<Path, Rect>,
}

impl Seen {
    fn new(app: &ShellApp, window: &str, page: Option<&str>) -> Self {
        let screen = screen(app);
        let out = if window == notch::NOTCH { &app.st.notch.page_out } else { &app.st.notch.pop_out };
        let el = settings::whole(|| notch::bar::on_output(out, || ui::App::view(app, window, screen)));
        let walk = collect(&el, page);
        let mut paths: Vec<Path> = Vec::new();
        for s in &walk.stops {
            paths.push(s.shows.clone());
            paths.extend(s.row.clone());
        }
        for s in &walk.scrolls {
            paths.push(s.clone());
            paths.push([s.as_slice(), &[0]].concat());
        }
        let of: Vec<&[u32]> = paths.iter().map(Vec::as_slice).collect();
        let rects = ui::boxes(&el, screen.width as f32, screen.height as f32, &of);
        let places = paths.into_iter().zip(rects).collect();
        Self { el, walk, places }
    }

    fn rect(&self, p: &Path) -> Rect {
        self.places.get(p).copied().unwrap_or_default()
    }
    fn rects(&self) -> Vec<Rect> {
        self.walk.stops.iter().map(|s| self.rect(&s.shows)).collect()
    }
    /// The one `m` is on, or what is there now.
    fn at(&self, m: &Model) -> Option<usize> {
        let id = m.at.as_ref()?;
        self.walk.find(id).or_else(|| nearest(&self.rects(), m.rect))
    }
    /// The message that moves a scroll the view itself keeps, `by` px.
    fn scrolled(&self, path: &Path, by: f32) -> Option<Msg> {
        match element_at(&self.el, path)?.on_scroll.as_ref()?(ScrollDir::Down) {
            Msg::ScrollUi(offset, list, id, _, max) => Some(Msg::ScrollUi(offset, list, id, by.round() as i64, max)),
            _ => None,
        }
    }
    /// Where an arrow goes from `i`. Where a list that moves by itself has
    /// its rows isn't known here: it is left from its ends, and what it has
    /// out of view counts as at its edge. `column`: only over or under it.
    fn arrow(&self, i: usize, key: &KeyPress, column: bool) -> Option<usize> {
        let go = |rects: &[Rect]| match key {
            KeyPress::Left | KeyPress::Right => horizontal(rects, rects[i], *key == KeyPress::Right),
            _ => vertical(rects, rects[i], *key == KeyPress::Down),
        };
        let mut rects = self.rects();
        let list = |j: usize| self.walk.stops[j].scrolls.last().filter(|p| self.scrolled(p, 0.0).is_none());
        if list(i).is_some() {
            if let Some(to) = go(&only(&rects, |j| list(j) == list(i))) {
                return Some(to);
            }
        }
        for (j, r) in rects.iter_mut().enumerate() {
            if let Some(view) = list(j).map(|p| self.rect(p)) {
                let y = r.1.clamp(view.1, (view.1 + view.3 - r.3).max(view.1));
                // Still one after the other.
                r.1 = y + (r.1 - y) * 1e-3;
            }
        }
        let over = |j: usize| (rects[j].0 + rects[j].2).min(rects[i].0 + rects[i].2) > rects[j].0.max(rects[i].0);
        go(&only(&rects, |j| !column || over(j)))
    }
    /// The first control in view of a list that is scrolled.
    fn first(&self, window: &str) -> usize {
        if window == notch::NOTCH {
            return 0;
        }
        if window == super::welcome::WINDOW {
            // What there is to choose, not the × over it.
            return self.walk.stops.iter().position(|s| s.grid.is_some()).unwrap_or(0);
        }
        let top = self.walk.scrolls.first().map_or(f32::MIN, |s| self.rect(s).1);
        self.rects().iter().position(|r| r.1 >= top - 1.0).unwrap_or(0)
    }
}

/// The page's shortcuts in Ajustes and the popups. None: the key goes on to
/// the text field and to `App::on_key`.
pub fn key(app: &mut ShellApp, window: &str, c: &ui::Chord) -> Option<Vec<Effect>> {
    let page = scope(&app.st, window)?;
    let ajustes = window == settings::WINDOW;
    let modal = ajustes && page.is_none();
    let was = place(&app.st, window);
    if app.focus.place != was {
        app.focus.at = None;
        app.focus.place = was;
    }
    if c.mods & 0x4c != 0 {
        if window == notch::NOTCH {
            // `notch::chord` has the tabs.
            return None;
        }
        let step = match c.key {
            KeyPress::Tab | KeyPress::PageDown => KeyPress::Down,
            KeyPress::BackTab | KeyPress::PageUp => KeyPress::Up,
            _ => return None,
        };
        let msg = settings::key(&app.st, &step).filter(|_| ajustes && !modal && c.mods & 0x4c == 4)?;
        app.focus.clear();
        return Some(app.update_msg(msg));
    }
    let on = app.focus.at.is_some();
    // The field of a row: the search is where everything else is typed.
    let field = c.field.filter(|f| *f != settings::SEARCH);
    let typing = field.is_some() && (!on || app.focus.at.as_deref() == field);
    use KeyPress::*;
    // The Menu key, or Shift+F10: what the right button does.
    let menu = on && (c.sym == 0xff67 || c.sym == 0xffc7 && c.mods & 1 != 0);
    let space = matches!(c.key, Char(s) if s == " ");
    match c.key {
        Escape => {
            if !ajustes || modal || !(on || field.is_some()) {
                return None;
            }
            app.focus.clear();
            return Some(vec![to_search()]);
        }
        Char(_) | Backspace | Delete | Other if !menu && !(space && on && !typing) => {
            if !typing && *c.key != Other {
                app.focus.clear();
            }
            return None;
        }
        Enter | Left | Right | Home | End if typing => return None,
        _ if on => {}
        // Nothing marked yet: what these keys already did comes first.
        Enter if !ajustes || modal => return None,
        // The arrows are the page's and the tabs' until Tab goes in.
        Up | Down | Left | Right | Home | End | PageUp | PageDown if window == notch::NOTCH && field.is_none() => return None,
        _ if !ajustes => {
            if let Some(msgs) = notch::own_key(&mut app.st, window, c.key) {
                return Some(app.update_all(msgs));
            }
        }
        _ if modal || field.is_some() => {}
        // From the search and the categories into the rows.
        Up | Left => return None,
        Down if matches!(settings::page(&app.st), settings::Page::Section(_)) => return None,
        Right | Home | End if !settings::query().is_empty() => return None,
        _ => {}
    }

    if let Some(id) = app.focus.at.clone().filter(|_| window == notch::NOTCH) {
        if let Some(msgs) = notch::rog::marked(&mut app.st, &id, c.key, c.mods & 1 != 0) {
            return Some(app.update_all(msgs));
        }
    }
    let seen = Seen::new(app, window, page);
    let paged = matches!(c.key, PageUp | PageDown | Home | End);
    if ajustes && paged && !on && !typing {
        let path = seen.walk.scrolls.first()?;
        let view = seen.rect(path).3;
        let by = match c.key {
            PageUp => -0.85 * view,
            PageDown => 0.85 * view,
            Home => f32::from(i16::MIN),
            _ => f32::from(i16::MAX),
        };
        return Some(seen.scrolled(path, by).map(|m| app.update_msg(m)).unwrap_or_default());
    }
    if on && !ajustes && matches!(c.key, PageUp | PageDown) {
        if let Some(msgs) = notch::own_key(&mut app.st, window, c.key) {
            return Some(run(app, window, page, msgs));
        }
    }
    let walk = &seen.walk;
    let at = match seen.at(&app.focus) {
        Some(i) => Some(i),
        None => field.and_then(|f| walk.find(f)),
    };
    let rects = seen.rects();
    if walk.stops.is_empty() {
        return on.then(Vec::new);
    }
    let Some(i) = at else {
        let to = match c.key {
            End | PageDown => walk.last(),
            BackTab | Up => walk.tab(None, true)?,
            _ => walk.landing(seen.first(window)),
        };
        return Some(land(app, window, &seen, to, field));
    };
    // It went away by itself (the time to undo was over): what took its place
    // is marked before any key does something to it.
    if app.focus.at.as_ref().is_some_and(|id| walk.find(id).is_none()) {
        return Some(land(app, window, &seen, i, field));
    }
    let turned = |by: i32| turn(&seen.el, &walk.stops[i], by);
    let to = match c.key {
        _ if menu => {
            // As the button's: the closest around it that has something.
            let path = &walk.stops[i].path;
            let msg = (0..=path.len()).rev().find_map(|n| element_at(&seen.el, &path[..n])?.on_right_click.clone());
            return Some(msg.map(|m| run(app, window, page, vec![m])).unwrap_or_default());
        }
        Enter | Char(_) => return Some(turned(0).map(|m| run(app, window, page, vec![m])).unwrap_or_default()),
        Left | Right if match walk.stops[i].does {
            Does::Press => false,
            Does::Carry => c.mods & 1 != 0,
            _ => true,
        } =>
        {
            let by = if *c.key == Left { -1 } else { 1 };
            return Some(turned(by).map(|m| run(app, window, page, vec![m])).unwrap_or_default());
        }
        Left | Right => {
            let to = seen.arrow(i, c.key, false);
            if to.is_none() && *c.key == Left && ajustes && !modal {
                // Back to the categories.
                app.focus.clear();
            }
            to
        }
        Tab => walk.tab(Some(i), false),
        BackTab => walk.tab(Some(i), true),
        // The dashboard has columns that share no lines.
        Up | Down => seen.arrow(i, c.key, window == notch::NOTCH).map(|to| {
            // Into a grid by the line of the one in use: that one.
            let grid = |j: usize| walk.stops[j].grid;
            let its = walk.landing(to);
            if grid(to) != grid(i) && same_line(rects[to], rects[its]) { its } else { to }
        }),
        Home => Some(0),
        End => Some(walk.last()),
        PageUp | PageDown => {
            let down = *c.key == PageDown;
            let view = walk.stops[i].scrolls.first().map_or(300.0, |s| seen.rect(s).3);
            let line = middle(rects[i]).1 + if down { 0.85 * view } else { -0.85 * view };
            // From the edge of a box as far as that, less the box.
            let from = (rects[i].0, if down { line - 1.0 } else { line + 1.0 }, rects[i].2, 0.0);
            vertical(&rects, from, down).or(Some(if down { walk.last() } else { 0 }))
        }
        _ => return None,
    };
    Some(to.map(|to| land(app, window, &seen, to, field)).unwrap_or_default())
}

fn to_search() -> Effect {
    Effect::Focus { window: settings::WINDOW.into(), field: settings::SEARCH.into(), all: false }
}

/// The keyboard is on control `i` now, which comes into view.
fn land(app: &mut ShellApp, window: &str, seen: &Seen, i: usize, field: Option<&str>) -> Vec<Effect> {
    let s = &seen.walk.stops[i];
    let rect = seen.rect(&s.shows);
    (app.focus.at, app.focus.rect) = (Some(s.id.clone()), rect);
    let mut fx = Vec::new();
    if s.does == Does::Field {
        fx.push(Effect::Focus { window: window.into(), field: s.id.clone(), all: true });
    } else if window == settings::WINDOW && field.is_some() {
        fx.push(to_search());
    }
    fx.extend(scroll_to(app, window, seen, i));
    fx
}

/// Control `id` comes into view, wherever the keyboard is.
pub fn into_view(app: &mut ShellApp, window: &str, id: &str) -> Vec<Effect> {
    if !app.st.open.contains(window) {
        return Vec::new();
    }
    let was = app.focus.rect;
    let seen = Seen::new(app, window, None);
    let fx = seen.walk.find(id).map(|i| scroll_to(app, window, &seen, i));
    app.focus.rect = was;
    fx.unwrap_or_default()
}

/// Runs `msg` with control `id` staying where it is, whatever comes or goes
/// over it; then it comes into view with its row.
pub fn hold(app: &mut ShellApp, window: &str, id: &str, msg: Msg) -> Vec<Effect> {
    let place = |seen: &Seen| seen.walk.find(id).map(|i| (i, seen.rect(&seen.walk.stops[i].shows).1));
    let was = place(&Seen::new(app, window, None));
    let mut fx = app.update_msg(msg);
    let seen = Seen::new(app, window, None);
    if let (Some((_, was)), Some((i, now))) = (was, place(&seen)) {
        let list = seen.walk.stops[i].scrolls.last().filter(|_| now != was);
        if let Some(m) = list.and_then(|l| seen.scrolled(l, now - was)) {
            fx.extend(app.update_msg(m));
        }
    }
    fx.extend(into_view(app, window, id));
    settings::jump();
    fx
}

/// At least half of the element with this key shows in the list with that one.
pub fn in_view(app: &ShellApp, window: &str, list: &str, key: &str) -> bool {
    if !app.st.open.contains(window) {
        return false;
    }
    let screen = screen(app);
    let el = ui::tween::at_rest(|| ui::App::view(app, window, screen));
    // What is scrolled out is not there (`settings::shown_on`).
    let (Some(list), Some(it)) = (path_of(&el, list), path_of(&el, key)) else { return false };
    let [list, it] = ui::boxes(&el, screen.width as f32, screen.height as f32, &[&list, &it])[..] else { return false };
    let middle = middle(it).1;
    (list.1..list.1 + list.3).contains(&middle)
}

/// Where the element with this key is in the tree.
fn path_of(el: &Element<Msg>, key: &str) -> Option<Path> {
    if el.key.as_deref() == Some(key) {
        return Some(Path::new());
    }
    (0..child_count(el)).find_map(|i| {
        let mut path = path_of(child_at(el, i)?, key)?;
        path.insert(0, i as u32);
        Some(path)
    })
}

fn scroll_to(app: &mut ShellApp, window: &str, seen: &Seen, i: usize) -> Vec<Effect> {
    let s = &seen.walk.stops[i];
    let rect = seen.rect(&s.shows);
    let mut fx = Vec::new();
    // With the label of its row, if both fit.
    let mut target = s.row.as_ref().map_or(rect, |r| seen.rect(r));
    for path in s.scrolls.iter().rev() {
        let (view, inside) = (seen.rect(path), seen.rect(&[path.as_slice(), &[0]].concat()));
        if target.3 > view.3 {
            target = rect;
        }
        let from = if i == 0 { 0.0 } else { target.1 - inside.1 - AIR };
        let to = target.1 + target.3 - inside.1 + AIR;
        let off = view.1 - inside.1;
        let by = off.max(to - view.3).min(from).max(0.0) - off;
        if let Some(m) = seen.scrolled(path, by) {
            fx.extend(app.update_msg(m));
            app.focus.rect.1 -= by;
        } else if let Some(Kind::Scroll { key, .. }) = element_at(&seen.el, path).map(|e| &e.kind) {
            fx.push(Effect::Reveal { window: window.into(), scroll: key.clone(), from, to, view: view.3 });
        }
        target = view;
    }
    fx
}

/// Runs what a control does, and stays on it, or goes to the text field that
/// comes up. When it goes: on what took its place, or back to what brought the
/// field.
fn run(app: &mut ShellApp, window: &str, page: Option<&str>, msgs: Vec<Msg>) -> Vec<Effect> {
    let before: Vec<String> = Seen::new(app, window, page).walk.stops.into_iter().map(|s| s.id).collect();
    let returns = msgs.iter().find_map(|m| notch::pop_presets::returns(&app.st, m));
    let mut fx = app.update_all(msgs);
    if !app.st.open.contains(window) || scope(&app.st, window) != Some(page) {
        return fx;
    }
    let seen = Seen::new(app, window, page);
    let stops = &seen.walk.stops;
    app.focus.place = place(&app.st, window);
    if returns.is_some() {
        app.focus.at = returns;
        return fx;
    }
    let new = |s: &Stop| !before.contains(&s.id);
    let mut to = stops.iter().position(|s| window != settings::WINDOW && s.does == Does::Field && new(s));
    if to.is_some() {
        app.focus.back = app.focus.at.clone();
    } else if app.focus.at.as_ref().is_some_and(|id| seen.walk.find(id).is_none()) {
        let (x, y) = middle(app.focus.rect);
        let there = |r: Rect| (r.0..=r.0 + r.2).contains(&x) && (r.1..=r.1 + r.3).contains(&y);
        let back = app.focus.back.take();
        to = stops.iter().position(|s| new(s) && there(seen.rect(&s.shows))).or_else(|| seen.walk.find(&back?));
    }
    if let Some(i) = to.or_else(|| seen.at(&app.focus)) {
        fx.extend(land(app, window, &seen, i, None));
    }
    fx
}

// ---------------------------------------------------------------- the mark

/// Remembers where `window` is shown and marks the control the keyboard is on.
pub fn mark(app: &ShellApp, window: &str, screen: Screen, el: &mut Element<Msg>) {
    let Some(page) = scope(&app.st, window) else { return };
    app.focus.screen.set(screen);
    let Some(id) = &app.focus.at else { return };
    let walk = collect(el, page);
    let Some(i) = walk.find(id) else { return };
    let ajustes = window == settings::WINDOW;
    let (line, ink, under) = if ajustes {
        t::in_notch_look(notch::on(), || (t::accent(), t::fg(), t::bg()))
    } else {
        (k::accent(), k::text(), k::bg())
    };
    light(el, &walk.stops[i].shows, line, ink, under);
}

/// The mark on the element at `path` of `el`: of `line`, over `under`, where
/// what is written is of `ink`.
pub(crate) fn light<M>(mut el: &mut Element<M>, path: &[u32], line: Color, ink: Color, mut under: Color) {
    for &i in path {
        if let Some(c) = el.style.background {
            under = over(c, under);
        }
        let Some(child) = child_mut(el, i as usize) else { return };
        el = child;
    }
    // A button of a row in the accent: its own ink.
    let line = if contrast(under, line) < 2.0 { over(el.style.color.unwrap_or(ink), under) } else { line };
    ring(el, line, over(ink, under), under);
}

pub(crate) fn element_mut<'a, M>(mut el: &'a mut Element<M>, path: &[u32]) -> Option<&'a mut Element<M>> {
    for &i in path {
        el = child_mut(el, i as usize)?;
    }
    Some(el)
}

fn child_mut<M>(el: &mut Element<M>, i: usize) -> Option<&mut Element<M>> {
    match &mut el.kind {
        Kind::Box { children, .. } | Kind::Overlay { children } => children.get_mut(i),
        Kind::CenterBox { start, center, end, .. } => [start, center, end].into_iter().nth(i)?.as_deref_mut(),
        Kind::Ring { child, .. } => child.as_deref_mut(),
        Kind::Scroll { child, .. } => Some(child),
        _ => None,
    }
}

/// 2 px of `line` that move nothing: inside the control, or around it with a
/// gap where they would not be seen on it.
fn ring<M>(el: &mut Element<M>, line: Color, ink: Color, under: Color) {
    // With more contrast twice as thick, in the color of the text.
    let (k, line) = if t::contrasted() { (2.0, ink) } else { (1.0, line) };
    let band = |spread: f32, color, inset| Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: spread * k, color, inset };
    let picture = el.nav == Some(Nav::Picture);
    if el.style.border_width > 0.0 || picture {
        // Its border already says which one is in use.
        let line = if picture { ink } else { line };
        let was = el.style.border_color.replace(line).filter(|c| c.a > 0 && *c != line);
        if let Some(h) = el.hover.as_mut().filter(|h| h.border_color.is_some()) {
            h.border_color = Some(line);
        }
        if el.style.border_width == 0.0 {
            el.style.shadows.insert(0, band(2.0, line, true));
        } else if let Some(was) = was {
            el.style.shadows.insert(0, band(2.0 * el.style.border_width, was, true));
        }
        return;
    }
    let bare = el.nav == Some(Nav::Step) || matches!(el.kind, Kind::Slider { .. } | Kind::Ring { .. } | Kind::Canvas { .. });
    if bare && !round(el) {
        // The corners of a stepper's buttons.
        el.style.radius = Radius::all(if t::pildora() { 16.0 } else { 10.0 });
    }
    let same = |c: Color| contrast(over(c, under), line) < 2.0;
    // What lights it goes behind it (the circle of the tabs): its ink could
    // not be read without that.
    let lit = el.style.background.is_none() && el.style.color.is_some_and(|c| contrast(c, under) < 2.0);
    // The box of a slider (`notch::pieces`) is painted over by what it has done.
    let filled = matches!(el.nav, Some(Nav::Level(_))) && el.style.background.is_some();
    let marks = if bare || lit || filled || el.style.background.is_some_and(same) {
        vec![band(2.0, under, false), band(4.0, line, false)]
    } else {
        vec![band(2.0, line, true)]
    };
    for s in [el.hover.as_mut(), el.pressed.as_mut()].into_iter().flatten().filter(|s| !s.shadows.is_empty()) {
        s.shadows.splice(0..0, marks.clone());
    }
    el.style.shadows.splice(0..0, marks);
}

/// The click rule of the menus: what hangs from the bar has nothing to click
/// under `pieces::size::LEAST` a side, at any scale.
#[cfg(test)]
pub(crate) mod clicks {
    use super::*;
    use crate::ui::scale::{viewing, Scale};
    use crate::ui::{fit, tween, App};
    use notch::pieces::size;
    use std::collections::BTreeMap;

    /// All that a click, a drag or the letters go to, whatever it is to the
    /// keyboard: where it is in the tree, and a name for it.
    fn targets(el: &Element<Msg>, path: &mut Path, out: &mut Vec<(String, Path)>) {
        if !el.visible || el.untouched || el.style.opacity <= 0.0 {
            return;
        }
        let from = out.len();
        let presses = el.on_click.as_ref().is_some_and(|m| !matches!(m, Msg::Many(l) if l.is_empty()));
        let taken = matches!(el.kind, Kind::Input { .. } | Kind::Slider { on_change: Some(_), .. }) || el.on_pointer.is_some() || el.on_drag.is_some();
        // A spacer that is clicked is what closes something.
        if (presses || taken) && !matches!(el.kind, Kind::Spacer) {
            out.push((el.key.as_ref().map_or_else(|| format!("{:?}", el.on_click), |k| k.to_string()), path.clone()));
        }
        // The engine gives it all of what is in it.
        if el.on_pointer.is_some() {
            return;
        }
        for i in 0..child_count(el) {
            let Some(child) = child_at(el, i) else { continue };
            if i > 0 && matches!(el.kind, Kind::Overlay { .. }) && covers(child) {
                out.truncate(from);
            }
            path.push(i as u32);
            targets(child, path, out);
            path.pop();
        }
    }

    /// What is under the rule in what `view` draws at `scale`, with its size.
    pub(crate) fn small(view: impl Fn() -> Element<Msg>, size: (f32, f32), scale: f32) -> Vec<(String, f32, f32)> {
        // On whole pixels: 45 are 56 at 1.25, not 56.25.
        let least = (size::LEAST * scale).round() - 0.01;
        sizes(view, size, scale).into_iter().filter(|(_, w, h)| w.min(*h) * scale < least).collect()
    }
    /// All of it, with its size.
    pub(crate) fn sizes(view: impl Fn() -> Element<Msg>, (w, h): (f32, f32), scale: f32) -> Vec<(String, f32, f32)> {
        viewing(Scale::output(scale), || {
            let (el, mut all) = (view(), Vec::new());
            targets(&el, &mut Vec::new(), &mut all);
            // A field is as tall as its letters: what counts is the box it is in.
            for (_, path) in &mut all {
                if element_at(&el, path).is_some_and(|e| matches!(e.kind, Kind::Input { .. })) {
                    *path = shown(&el, path, Does::Field);
                }
            }
            let paths: Vec<&[u32]> = all.iter().map(|t| t.1.as_slice()).collect();
            let boxes = ui::boxes(&el, w, h, &paths);
            all.iter().zip(boxes).filter(|(_, r)| r.2 > 0.0 && r.3 > 0.0).map(|((name, _), r)| (name.clone(), r.2, r.3)).collect()
        })
    }

    type Found = BTreeMap<String, BTreeMap<String, String>>;

    /// By surface, what is small in it, and where that was first seen.
    fn walk_all() -> Found {
        let mut found = Found::new();
        let mut see = |what: String, name: &str, app: &ShellApp, window: &str, (w, h): (f32, f32)| {
            let screen = Screen { width: w as u32, height: h as u32 };
            let here = found.entry(what).or_default();
            for scale in [1.0].into_iter().chain(fit::SCALES).chain([1.6]) {
                for (id, w, h) in small(|| tween::at_rest(|| App::view(app, window, screen)), (w, h), scale) {
                    here.entry(id).or_insert_with(|| format!("{w:.0}x{h:.0} at {scale:.2} in {name}"));
                }
            }
        };
        let menus = [notch::NOTCH, notch::POP, notch::OSD, notch::NOTE];
        notch::scales::each(|name, app, window, size| {
            // Without the language and the bar.
            let what = name.splitn(3, ' ').nth(2).unwrap_or(name);
            if menus.contains(&window) {
                see(format!("{window}/{what}"), name, app, window, size);
            }
        });
        notch::scales::inside(|what, app, window| see(format!("{window}/{what}"), what, app, window, (1920.0, 1200.0)));
        found
    }

    #[test]
    fn nothing_that_is_clicked_is_small() {
        let found = walk_all();
        assert!(found.len() > 30, "it opens them all: {}", found.len());
        let bad = found.iter().filter(|(_, small)| !small.is_empty());
        let bad: Vec<_> = bad.map(|(what, small)| format!("{what}:\n{}", small.iter().map(|(id, at)| format!("    {id} {at}")).collect::<Vec<_>>().join("\n"))).collect();
        assert!(bad.is_empty(), "under {} px:\n{}", size::LEAST, bad.join("\n"));
    }

    /// `scripts/dev/cargo-prueba test --profile prueba --lib what_is_small -- --ignored --nocapture`,
    /// with `NOSBAR_SURFACE=notch_pop/wifi` for one.
    #[test]
    #[ignore = "prints what a surface has under the rule"]
    fn what_is_small() {
        let only = std::env::var("NOSBAR_SURFACE").ok();
        for (what, small) in walk_all().iter().filter(|(w, s)| !s.is_empty() && only.as_ref().is_none_or(|o| o == *w)) {
            println!("{what}: {}", small.len());
            small.iter().for_each(|(id, at)| println!("    {id} {at}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{self as cfg, Settings, Val};
    use crate::theme::{ColorStyle, Theme};
    use crate::ui::App;
    use serde_json::json;
    use KeyPress::*;

    const SCREEN: Screen = Screen { width: 1600, height: 1000 };

    fn press_in(app: &mut ShellApp, window: &str, key: KeyPress, field: Option<&str>) -> bool {
        let _ = app.view(window, SCREEN);
        let chord = ui::Chord { key: &key, sym: 0, mods: 0, field, end: true };
        super::key(app, window, &chord).is_some()
    }
    fn open(window: &'static str) -> ShellApp {
        let mut app = ShellApp::new();
        app.st.screen = SCREEN;
        app.st.open.insert(window);
        app
    }
    fn at(app: &ShellApp) -> &str {
        app.focus.at.as_deref().unwrap_or("")
    }

    #[test]
    fn the_nearest_line_and_the_nearest_in_it() {
        // Two rows of a list, the second with a pair of buttons at its end.
        let r = [(0.0, 0.0, 300.0, 40.0), (200.0, 52.0, 30.0, 24.0), (240.0, 48.0, 40.0, 32.0), (0.0, 100.0, 300.0, 40.0)];
        assert_eq!(vertical(&r, r[0], true), Some(1));
        assert_eq!(vertical(&r, r[1], true), Some(3));
        assert_eq!(vertical(&r, r[3], false), Some(1));
        assert_eq!(vertical(&r, r[1], false), Some(0));
        assert_eq!((vertical(&r, r[3], true), vertical(&r, r[0], false)), (None, None));
        assert_eq!((horizontal(&r, r[1], true), horizontal(&r, r[2], false), horizontal(&r, r[1], false)), (Some(2), Some(1), None));
    }

    /// Every page of Ajustes, in every style: each control is one of a kind,
    /// Tab reaches it (or its grid), and the mark is seen and moves nothing.
    #[test]
    fn all_of_ajustes_is_reached() {
        for style in [ColorStyle::Aylur, ColorStyle::Midnight, ColorStyle::Pildora] {
            for theme in [Theme::Dark, Theme::Light] {
                crate::theme::scoped(Some((theme, style)));
                let mut s = Settings::builtin();
                s.set("notch.enabled", Val::Str("on".into())).unwrap();
                cfg::install(s);
                let mut app = open(settings::WINDOW);
                super::super::settings_p2::shots::sample(&mut app.st);
                for section in 0..settings::SECTIONS.len() {
                    app.st.ui.insert(settings::SECTION_KEY, section as i64);
                    app.focus.clear();
                    let _ = app.view(settings::WINDOW, SCREEN);
                    let seen = Seen::new(&app, settings::WINDOW, Some(settings::PAGE));
                    let n = seen.walk.stops.len();
                    let what = format!("{style:?} {theme:?} {}", settings::SECTIONS[section].id);
                    assert!(n > 0, "{what}");
                    let mut ids: Vec<_> = seen.walk.stops.iter().map(|s| s.id.as_str()).collect();
                    ids.sort_unstable();
                    ids.dedup();
                    assert_eq!(ids.len(), n, "{what}: {ids:?}");
                    let mut left: Vec<bool> = vec![true; n];
                    let mut i = seen.walk.tab(None, false).unwrap();
                    for _ in 0..n {
                        let g = seen.walk.stops[i].grid;
                        for (j, s) in seen.walk.stops.iter().enumerate() {
                            left[j] &= j != i && (g.is_none() || s.grid != g);
                        }
                        i = seen.walk.tab(Some(i), false).unwrap();
                    }
                    assert!(!left.contains(&true), "{what}: {left:?}");
                    for s in &seen.walk.stops {
                        app.focus.at = Some(s.id.clone());
                        app.focus.place = place(&app.st, settings::WINDOW);
                        let el = settings::whole(|| app.view(settings::WINDOW, SCREEN));
                        let was = element_at(&seen.el, &s.shows).unwrap();
                        let is = element_at(&el, &s.shows).unwrap();
                        assert!(is.style.shadows != was.style.shadows || is.style.border_color != was.style.border_color, "{what}: {}", s.id);
                    }
                }
                cfg::install(Settings::builtin());
            }
        }
        crate::theme::scoped(None);
    }

    #[test]
    fn from_the_categories_to_the_rows_and_back() {
        cfg::install(Settings::builtin());
        settings::set_query(String::new());
        let w = settings::WINDOW;
        let mut app = open(w);
        let search = Some(settings::SEARCH);
        // The arrows still change the category, and letters still search.
        assert!(!press_in(&mut app, w, Down, search) && !press_in(&mut app, w, Char("a".into()), search));
        assert!(!press_in(&mut app, w, Escape, search));
        assert!(press_in(&mut app, w, Tab, search));
        let first = at(&app).to_owned();
        assert!(!first.is_empty() && press_in(&mut app, w, Down, search) && at(&app) != first);
        press_in(&mut app, w, Up, search);
        assert_eq!(at(&app), first);
        // Escape leaves the row, and the next one is the window's.
        assert!(press_in(&mut app, w, Escape, search) && at(&app).is_empty());
        assert!(!press_in(&mut app, w, Escape, search));
        press_in(&mut app, w, Right, search);
        assert_eq!(at(&app), first);
        assert!(!press_in(&mut app, w, Char("a".into()), search) && at(&app).is_empty());
        // The end of a long page is in view, and the wheel goes on from there.
        press_in(&mut app, w, Tab, search);
        press_in(&mut app, w, End, search);
        let _ = app.view(w, SCREEN);
        let seen = Seen::new(&app, w, Some(settings::PAGE));
        let i = seen.walk.find(at(&app)).unwrap();
        assert_eq!(i, seen.walk.last());
        let (view, row) = (seen.rect(&seen.walk.scrolls[0]), seen.rects()[i]);
        assert!(row.1 >= view.1 && row.1 + row.3 <= view.1 + view.3 + 0.5, "{row:?} in {view:?}");
        press_in(&mut app, w, Home, search);
        let seen = Seen::new(&app, w, Some(settings::PAGE));
        let (view, list) = (seen.rect(&seen.walk.scrolls[0]), seen.rect(&[seen.walk.scrolls[0].as_slice(), &[0]].concat()));
        assert_eq!(view.1, list.1);
        // A click takes the mark away.
        assert!(!at(&app).is_empty() && app.on_press(w) && at(&app).is_empty());
    }

    #[test]
    fn a_choice_and_a_slider_turn_with_the_arrows() {
        let (set, seen) = (|v: f32| Msg::Input("x", format!("{v:.1}")), |m: Option<Msg>| m.map(|m| format!("{m:?}")));
        let option = |name: &str, on: bool| {
            let e = ui::row(vec![]).key(format!("o-{name}"));
            if on { e } else { e.on_click(Msg::Input("x", name.into())) }
        };
        let el = ui::column(vec![
            ui::row(vec![option("a", false), option("b", true), option("c", false)]).nav(Nav::Pick),
            ui::slider(0.42, ui::Direction::Row, Color::hex(0), Color::hex(0), 4.0, set).key("s"),
            ui::overlay(vec![ui::row(vec![]).on_click(Msg::Close("off")), ui::spacer().on_click(Msg::Many(vec![]))]),
        ]);
        let walk = collect(&el, None);
        let ids: Vec<_> = walk.stops.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["o-a", "s"]);
        let to = |i: usize, by| seen(turn(&el, &walk.stops[i], by));
        assert_eq!((to(0, -1), to(0, 1), to(0, 0)), (seen(Some(Msg::Input("x", "a".into()))), seen(Some(Msg::Input("x", "c".into()))), seen(Some(Msg::Input("x", "c".into())))));
        // It only stops at tenths: the next one is more than a step away.
        assert_eq!((to(1, 1), to(1, -1)), (seen(Some(set(0.5))), seen(Some(set(0.3)))));
    }

    #[test]
    fn the_clock_keeps_its_arrows_until_tab() {
        cfg::install(Settings::builtin());
        let mut app = open(notch::POP);
        app.st.notch.pop = Some(Pop::Clock);
        app.st.topics.insert("timer", json!({"mode": "focus", "left": 1500, "total": 1500, "running": false, "fresh": true}));
        let w = notch::POP;
        let month = |app: &ShellApp| {
            let seen = Seen::new(app, w, None);
            seen.walk.stops.iter().find(|s| s.id.starts_with("clock-20")).map(|s| s.id.clone())
        };
        let now = month(&app);
        assert!(press_in(&mut app, w, Right, None) && at(&app).is_empty() && month(&app) != now);
        press_in(&mut app, w, Left, None);
        assert_eq!(month(&app), now);
        // Around everything there is with Tab, the days being one stop.
        let mut stops = Vec::new();
        while press_in(&mut app, w, Tab, None) && !stops.contains(&at(&app).to_owned()) {
            stops.push(at(&app).to_owned());
        }
        assert_eq!(stops.iter().filter(|s| s.starts_with("clock-20")).count(), 1, "{stops:?}");
        assert!(stops.contains(&"timer-play".into()) && stops.iter().filter(|s| s.starts_with("timer-")).count() == 2, "{stops:?}");
        // On a day the arrows go over the days, and the page key over months.
        while !at(&app).starts_with("clock-20") {
            press_in(&mut app, w, Tab, None);
        }
        let day = at(&app).to_owned();
        press_in(&mut app, w, Left, None);
        press_in(&mut app, w, Right, None);
        press_in(&mut app, w, Down, None);
        assert_ne!(at(&app), day);
        press_in(&mut app, w, PageDown, None);
        assert!(month(&app) != now && at(&app).starts_with("clock-20"));
        assert!(!press_in(&mut app, w, Escape, None));
    }

    /// From the level of the output, and what mutes it, to its devices and the
    /// input's; Enter uses
    /// one, and the one in use of a long list is in view as it opens.
    #[test]
    fn the_sound_menu_is_walked() {
        use notch::sound_tests::{device, laptop, rows, sounds};
        let mut s = Settings::builtin();
        s.set("notch.enabled", Val::Str("on".into())).unwrap();
        cfg::install(s);
        let w = notch::POP;
        let show = |app: &mut ShellApp| {
            app.st.screen = SCREEN;
            let msgs = notch::update(&mut app.st, notch::Act::Pop(Pop::Sound));
            app.st.open.insert(w);
            app.update_all(msgs)
        };
        let mut app = sounds(0);
        show(&mut app);
        let mut tabs = Vec::new();
        while press_in(&mut app, w, Tab, None) && !tabs.contains(&at(&app).to_owned()) {
            tabs.push(at(&app).to_owned());
        }
        assert_eq!(tabs.len(), 10, "{tabs:?}");
        assert_eq!(tabs[..3], ["sound-Output-ryzen", "sound-Output-bluez_output.A1.1", "sound-Output-hdmi"]);
        assert!(tabs[3..7] == ["controls-mute-Mic", "controls-Mic", "sound-Input-mic", "sound-Input-usb"] && tabs[8..] == ["controls-mute-Volume", "controls-Volume"], "{tabs:?}");
        assert_eq!(at(&app), "sound-Output-ryzen");
        // Enter mutes on the button and on the level, and the button is what is
        // marked there.
        let level = Seen::new(&app, w, None);
        let [button, stop] = ["controls-mute-Volume", "controls-Volume"].map(|id| level.walk.stops.iter().find(|s| s.id == id).unwrap());
        for s in [button, stop] {
            assert!(matches!(turn(&level.el, s, 0), Some(Msg::Run(w)) if w == ["volume", "mute-toggle"]));
        }
        assert!(turn(&level.el, button, 1).is_none() && turn(&level.el, stop, 1).is_some());
        assert_eq!((level.rect(&button.shows).2, level.rect(&button.shows).0), (notch::pieces::size::MAIN, level.rect(&stop.shows).0));
        for next in ["bluez_output.A1.1", "hdmi"] {
            press_in(&mut app, w, Down, None);
            assert_eq!(at(&app), format!("sound-Output-{next}"));
        }
        press_in(&mut app, w, Enter, None);
        assert!(rows(&app, notch::pop_controls::Side::Output).contains(&("hdmi".into(), true)));
        press_in(&mut app, w, Down, None);
        press_in(&mut app, w, Down, None);
        assert_eq!(at(&app), "sound-Input-mic");
        assert!(!press_in(&mut app, w, Escape, None), "it closes the menu");
        // The one in use is the last of many.
        let mut app = sounds(0);
        let mut many = laptop();
        many["sinks"] = json!((0..30).map(|i| device(&format!("d{i}"), &format!("D{i}"), "speaker")).collect::<Vec<_>>());
        many["default_sink"] = json!("d29");
        app.on_topic("audio_devices", &many);
        let fx = show(&mut app);
        assert!(fx.iter().any(|e| matches!(e, Effect::Reveal { scroll, to, view, .. } if &**scroll == "notch/sound/output" && to > view)));
        cfg::install(Settings::builtin());
    }

    /// All of the dashboard, with each detail: the same checks as Ajustes.
    #[test]
    fn all_of_the_dashboard_is_reached() {
        use notch::widgets::Detail;
        cfg::install(Settings::builtin());
        let w = notch::NOTCH;
        let mut on_rows = 0;
        let details = [Detail::Wifi, Detail::Bluetooth, Detail::Night, Detail::Output, Detail::Players].map(Some);
        for detail in std::iter::once(None).chain(details) {
            let mut app = notch::widgets::shots::full(detail);
            let _ = app.view(w, SCREEN);
            let seen = Seen::new(&app, w, None);
            let mut ids: Vec<_> = seen.walk.stops.iter().map(|s| s.id.clone()).collect();
            let n = ids.len();
            ids.sort_unstable();
            let twice: Vec<_> = ids.windows(2).filter(|p| p[0] == p[1]).collect();
            assert!(twice.is_empty(), "{detail:?}: {twice:?}");
            // Tab goes over all there is and comes back; the dots are last.
            let mut tabs = Vec::new();
            while press_in(&mut app, w, Tab, None) && !tabs.contains(&at(&app).to_owned()) {
                tabs.push(at(&app).to_owned());
            }
            // From one card to the next, each from top to bottom.
            let page = if detail.is_some() { "back" } else { "notes-clear" };
            assert!(tabs[0] == page && tabs.last().unwrap() == "notch-tab-widgets", "{tabs:?}");
            let place = |id: &str| tabs.iter().position(|t| t == id).unwrap_or_else(|| panic!("{id}: {tabs:?}"));
            let order = ["widgets-Wifi", "widgets-Light", "widgets-Mic", "widgets-cover", "widgets-players", "widgets-seek", "widgets-play", "widgets-Volume"].map(place);
            assert!(order.is_sorted() && order[0] > 0, "{tabs:?}");
            // The arrows go over the rest of the row of the player.
            for id in ["widgets-cover", "widgets-players", "widgets-output"] {
                assert!(seen.walk.find(id).is_some(), "{id}");
            }
            let grids: std::collections::HashSet<_> = seen.walk.stops.iter().filter_map(|s| s.grid).collect();
            let alone = seen.walk.stops.iter().filter(|s| s.grid.is_none()).count();
            assert_eq!((tabs.len(), n > tabs.len()), (alone + grids.len(), true), "{tabs:?}");
            for s in &seen.walk.stops {
                app.focus.at = Some(s.id.clone());
                let el = App::view(&app, w, SCREEN);
                let (was, is) = (element_at(&seen.el, &s.shows).unwrap(), element_at(&el, &s.shows).unwrap());
                assert!(is.style.shadows != was.style.shadows || is.style.border_color != was.style.border_color, "{}", s.id);
                // And it's seen on a row in the accent.
                let row = element_at(&seen.el, &s.shows[..s.shows.len() - 1]).unwrap();
                if row.style.background == Some(k::accent()) {
                    assert_eq!(is.style.shadows[0].color, k::on_accent(), "{}", s.id);
                    on_rows += 1;
                }
            }
        }
        assert!(on_rows > 0);
    }

    #[test]
    fn the_dashboard_keeps_its_arrows_until_tab() {
        cfg::install(Settings::builtin());
        let w = notch::NOTCH;
        let mut app = notch::widgets::shots::full(None);
        for key in [Left, Down, Escape, Char(" ".into()), Enter] {
            assert!(!press_in(&mut app, w, key.clone(), None), "{key:?}");
        }
        // The line of the song moves with the arrows, and a level is muted
        // with Enter.
        app.focus.at = Some("widgets-seek".into());
        let sent = |app: &ShellApp| app.st.notch.widgets.sought();
        assert!(sent(&app).is_none() && press_in(&mut app, w, Right, None) && sent(&app).is_some());
        app.focus.at = Some("widgets-Mic".into());
        let seen = Seen::new(&app, w, None);
        let mic = &seen.walk.stops[seen.walk.find("widgets-Mic").unwrap()];
        let does = format!("{:?}", turn(&seen.el, mic, 0));
        assert!(does.contains("Mute(Mic)"), "{does}");
        assert!(format!("{:?}", turn(&seen.el, mic, 1)).contains("Slide(Mic"));
        // Up and down stay in the column.
        let mut app = notch::widgets::shots::full(Some(notch::widgets::Detail::Wifi));
        app.focus.at = Some("wifi-Oficina".into());
        app.focus.place = place(&app.st, w);
        press_in(&mut app, w, Down, None);
        assert_eq!(at(&app), "wifi-Biblioteca");
        for _ in 0..20 {
            if at(&app) != "vpn-v2" {
                press_in(&mut app, w, Down, None);
            }
        }
        assert_eq!(at(&app), "vpn-v2");
        // Back up, to what the list has last.
        for _ in 0..2 {
            press_in(&mut app, w, Up, None);
        }
        assert_eq!(at(&app), "wifi-Invitados-88");
        // After the last one of the page, the tabs.
        app.focus.at = Some("widgets-Volume".into());
        // Another page starts without a mark.
        press_in(&mut app, w, Tab, None);
        assert_eq!(at(&app), "notch-tab-widgets");
        // Around the circle, which is of the color of the mark.
        let seen = Seen::new(&app, w, None);
        let marks = |id: &str| element_at(&seen.el, &seen.walk.stops[seen.walk.find(id).unwrap()].shows).unwrap().style.shadows.clone();
        assert!(matches!(marks("notch-tab-widgets")[..2], [a, b] if !a.inset && !b.inset && b.color == k::accent() && b.spread > a.spread));
        press_in(&mut app, w, Right, None);
        press_in(&mut app, w, Enter, None);
        assert_eq!((at(&app), notch::page(&app.st)), ("", Some(Page::Wallpapers)));
    }

    /// The last network in view asks, or opens up: what comes under it is
    /// out of view, and the pointer brought it.
    #[test]
    fn what_a_row_opens_comes_into_view() {
        let mut s = Settings::builtin();
        s.set("notch.enabled", cfg::Val::Str("on".into())).unwrap();
        cfg::install(s);
        let mut app = notch::widgets::shots::full(Some(notch::widgets::Detail::Wifi));
        let mut wifi = app.st.topic("wifi").clone();
        let last = wifi["networks"].as_array_mut().unwrap().last_mut().unwrap();
        (last["saved"], last["uuid"]) = (json!(true), json!("last"));
        ui::App::on_topic(&mut app, "wifi", &wifi);
        let msgs = notch::widgets::show(&mut app.st, Some(notch::widgets::Detail::Wifi));
        app.update_all(msgs);
        let shown = |fx: &[Effect]| {
            fx.iter().any(|e| matches!(e, Effect::Reveal { scroll, to, view, .. } if &**scroll == "notch/nets/wifi" && to > view))
        };
        app.pending.clear();
        wifi["need_password"] = wifi["networks"].as_array().unwrap().last().unwrap()["ssid"].clone();
        ui::App::on_topic(&mut app, "wifi", &wifi);
        assert!(shown(&app.pending) && app.focus.at.is_none());
        wifi["need_password"] = json!(null);
        app.pending.clear();
        ui::App::on_topic(&mut app, "wifi", &wifi);
        assert!(!shown(&app.pending));
        let row = |app: &ShellApp| {
            let seen = Seen::new(app, notch::NOTCH, None);
            let s = seen.walk.stops.iter().rfind(|s| s.id.starts_with("wifi-")).unwrap();
            element_at(&seen.el, &s.path).unwrap().on_right_click.clone().unwrap()
        };
        let msg = row(&app);
        assert!(shown(&app.update_msg(msg.clone())));
        // Closing it moves nothing.
        assert!(!shown(&app.update_msg(msg)));
    }

    #[test]
    fn the_laptop_page_is_walked_and_its_graph_keeps_the_arrows() {
        cfg::install(Settings::builtin());
        let w = notch::NOTCH;
        let mut app = open(w);
        app.st.notch.page = Some(Page::Rog);
        app.st.topics.insert("rog", notch::rog::sample(true));
        // Nothing marked: the arrows walk the tabs, Escape is the window's.
        let page = |app: &ShellApp| app.st.notch.page.unwrap();
        assert!(!press_in(&mut app, w, Down, None));
        let msgs = notch::key(&mut app.st, w, Down);
        app.update_all(msgs);
        assert_eq!(page(&app), Page::Kanban);
        app.st.notch.page = Some(Page::Rog);
        assert!(!press_in(&mut app, w, Escape, None));
        let mut stops = Vec::new();
        while press_in(&mut app, w, Tab, None) && !stops.contains(&at(&app).to_owned()) {
            stops.push(at(&app).to_owned());
        }
        for id in ["profile-0", "rog-charge-limit", "rog-brightness", "rog-overdrive", "rog-graph", "rog-fan-CPU", "rog-reset", "rog-custom"] {
            assert!(stops.contains(&id.into()), "{id}: {stops:?}");
        }
        while at(&app) != "rog-graph" {
            press_in(&mut app, w, Tab, None);
        }
        // A point goes up, and there is something to apply; the mark stays.
        for key in [Right, Right, Up] {
            press_in(&mut app, w, key, None);
        }
        assert_eq!(at(&app), "rog-graph");
        // Once it is there.
        ui::tween::glide("notch/rog/apply", 1.0, 1.0, 0);
        let seen = Seen::new(&app, w, Some(notch::rog::PAGE));
        assert!(seen.walk.find("rog-apply").is_some());
        // With Control the tabs again.
        let _ = app.view(w, SCREEN);
        let chord = ui::Chord { key: &Tab, sym: 0, mods: 4, field: None, end: true };
        assert!(app.on_chord(w, chord).is_some() && page(&app) == Page::Kanban);
    }

    #[test]
    fn a_field_that_goes_gives_the_focus_back() {
        cfg::install(Settings::builtin());
        let w = notch::POP;
        let mut app = open(w);
        app.st.notch.pop = Some(Pop::Presets);
        app.st.topics.insert("presets", json!({"presets": crate::services::presets::factory()}));
        notch::pop_presets::topic(&mut app.st, "presets");
        press_in(&mut app, w, Tab, None);
        press_in(&mut app, w, Down, None);
        let pencil = at(&app).to_owned();
        assert!(pencil.starts_with("preset-edit-"), "{pencil}");
        press_in(&mut app, w, Enter, None);
        let field = at(&app).to_owned();
        assert_ne!(field, pencil);
        // Save, and the editor closes.
        press_in(&mut app, w, Tab, Some(&field));
        press_in(&mut app, w, Enter, Some(&field));
        assert_eq!(at(&app), pencil);
        // Delete leaves the undo in its place (the preset itself goes later).
        press_in(&mut app, w, Enter, None);
        press_in(&mut app, w, Tab, Some(&field));
        press_in(&mut app, w, Tab, Some(&field));
        let bin = at(&app).to_owned();
        press_in(&mut app, w, Enter, Some(&field));
        assert!(![bin, pencil, field].contains(&at(&app).to_owned()), "{}", at(&app));
        assert!(at(&app).contains("Undelete"), "{}", at(&app));
        // Time is up: Enter marks what is there now, and does nothing to it.
        let undo = at(&app).to_owned();
        let gone = app.st.notch.pop_presets.gone.clone();
        notch::pop_presets::timer(&mut app.st, notch::pop_presets::FORGET);
        press_in(&mut app, w, Enter, None);
        assert_ne!(at(&app), undo);
        assert!(app.st.notch.pop_presets.gone.is_none());
        // In time: the mark goes to the one that comes back.
        app.st.notch.pop_presets.gone.clone_from(&gone);
        app.focus.at = Some(undo);
        press_in(&mut app, w, Enter, None);
        assert_eq!(at(&app), format!("preset-{}", gone.unwrap().0));
    }
}
