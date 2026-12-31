//! The shape of the notch and of the popups, around whatever page they show.

use std::cell::Cell;
use std::time::{Duration, Instant};

use super::super::{BarPos, Msg, State};
use super::kit as k;
use super::pieces::{self as p, size};
use super::union::{self, Part};
use super::{bar, contour, dock, live, page, pop, Page, Pop};
use crate::services::places;
use crate::settings::tr;
use crate::theme;
use crate::ui::shape::{Home, Shape};
use crate::ui::{self, Align, Edges, Effect, Element, Font, KeyPress, Radius, Screen, ScrollDir, Shows, Side, Transition};

/// The air of what hangs from the edge without being a window (the capture bar).
pub const PAD: f32 = 16.0;
/// Radius of the corners of what hangs from an edge without being a window (the
/// dock, a notice, the controls of a recording), and of the joints there.
pub const RADIUS: f32 = 28.0;
pub const JOINT: f32 = 16.0;
/// A window: whatever opens, hung or not. Its corners and the line on its free
/// sides.
pub const WINDOW: f32 = k::RADIUS_OUT;
pub const LINE: f32 = 2.0;
/// What a window leaves around what is in it, besides the line.
const AIR: f32 = 10.0;
/// The panel of the dashboard beside a bar that stands, and under one on top. It
/// is the same for all of its pages. Where the screen is low it is as tall as
/// it may be there (`union::cap`), and the pages give what is elastic.
const TALL: (f32, f32) = (600.0, 717.0);
const WIDE: (f32, f32) = (1128.0, 436.0);
/// The tabs are its first row; under a bar on top, over the cards of the right,
/// so wide.
const TABS_W: f32 = 574.0;
const TABS_KEY: &str = "notch-tabs";
const MARK_KEY: &str = "notch-tabs-mark";
const INK_KEY: &str = "notch-tabs-ink";
const CORNER_KEY: &str = "notch-tabs-corner";
/// No screen makes it narrower under a bar on top: the cards at the left of the
/// tabs would not fit.
const LEAST_WIDE: f32 = 1054.0;
/// The page, one for the panel: going from one tab to another is a
/// transition of what is in it.
const DASH: &str = "notch-dash";
const BOX: &str = "notch-box";
/// How far a page goes on glass, on its way in or out.
const GOES: f32 = 32.0;

/// The wheel over the tabs goes one tab at a time: a turn of it (or two
/// fingers on the touchpad) says so many times in a row.
const WHEEL_REST: Duration = Duration::from_millis(k::MS as u64);

#[derive(Default)]
pub struct Model {
    /// What showed after the last change (`effects`).
    shown: (Option<Page>, Option<Pop>),
    /// When the wheel last changed the tab.
    wheeled: Option<Instant>,
    /// The page was opened with a click on its icon (`Spot::Icon`), and keeps
    /// to it until it is gone.
    pub(super) icon: bool,
}

#[derive(Clone, Debug)]
pub enum Act {
    /// The wheel over the tabs of the dashboard.
    Wheel(ScrollDir),
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    match act {
        Act::Wheel(d) => {
            let now = Instant::now();
            if st.notch.frame.wheeled.is_some_and(|t| now < t + WHEEL_REST) {
                return Vec::new();
            }
            let Some(to) = page(st).and_then(|p| wheel_tab(st, p, d)) else { return Vec::new() };
            st.notch.frame.wheeled = Some(now);
            vec![Msg::Notch(super::Act::Open(to))]
        }
    }
}

pub fn timer(_st: &mut State, _id: &'static str) -> Vec<Msg> {
    Vec::new()
}

/// What a page comes out of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    /// The closed notch, or the middle of the top edge.
    Top,
    /// The bar that stands on this side: the dashboard.
    Beside(Side),
    /// The edge across from it, this one: a column of icons.
    Across(Side),
    /// Its icon, in the bar at this edge: the same as a popup, and the icons in
    /// a row. The power menu and the tools, with a click there.
    Icon(Side),
}

pub fn spot(st: &State, p: Page) -> Spot {
    match (stands(st), across(st)) {
        (bar, _) if strip(p) && st.notch.frame.icon && joined(st) => Spot::Icon(bar.unwrap_or(Side::Top)),
        (Some(bar), _) if p.dash() => Spot::Beside(bar),
        (_, Some(edge)) if strip(p) => Spot::Across(edge),
        _ => Spot::Top,
    }
}
/// A line of icons, with one of its own in the bar.
fn strip(p: Page) -> bool {
    matches!(p, Page::Power | Page::Tools)
}
/// The page on screen hangs from its icon.
pub fn on_icon(st: &State) -> bool {
    page(st).is_some_and(|p| matches!(spot(st, p), Spot::Icon(_)))
}
/// `p` hangs from its icon, and that is nearer the end of the row than its
/// start: beside a bar at the right, and under one where the icon is past the
/// middle of it.
pub fn icon_at_end(st: &State, p: Page) -> bool {
    match spot(st, p) {
        Spot::Icon(Side::Top) => {
            let ((a, b), home) = pop_at(st, st.screen, p.name(), p.size(st, st.screen)).along();
            home.0 + home.1 > a + b + 1.0
        }
        Spot::Icon(side) => side == Side::Right,
        _ => false,
    }
}

/// The side of the bar, when it stands.
fn stands(st: &State) -> Option<Side> {
    match st.pos {
        BarPos::Left if super::aside() => Some(Side::Left),
        BarPos::Right if super::aside() => Some(Side::Right),
        _ => None,
    }
}
/// The edge across from it: where the dock, the power menu, the tools and
/// the osd are.
pub fn across(st: &State) -> Option<Side> {
    stands(st).map(|bar| if bar == Side::Left { Side::Right } else { Side::Left })
}

/// The room of a page of the dashboard, the same for all of them: what the panel
/// leaves it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    pub size: (f32, f32),
    /// What of its upper right corner is the tabs', with the gap under them:
    /// only under a bar on top.
    pub corner: (f32, f32),
    /// Beside a bar that stands: it is laid out from top to bottom.
    pub upright: bool,
}
/// The one on that screen, for a page that is on it or not.
pub fn room_of(st: &State, screen: Screen) -> Room {
    let (inside, tabs) = (Board::of(st, screen).inside(), tabs_tall());
    if stands(st).is_some() {
        Room { size: (inside.0, inside.1 - tabs), corner: (0.0, 0.0), upright: true }
    } else {
        Room { size: inside, corner: (TABS_W, tabs), upright: false }
    }
}
/// The tabs and what is between them and the page.
fn tabs_tall() -> f32 {
    ui::whole(size::MAIN) + ui::whole(size::GAP)
}

/// Under a bar on top, on a screen where all of it fits.
const ROOMY: Room = Room { size: (1104.0, 414.0), corner: (TABS_W, 56.0), upright: false };
thread_local! {
    /// The one of the page on screen, for what it does besides its view.
    static ROOM: Cell<Room> = const { Cell::new(ROOMY) };
}
pub fn room() -> Room {
    ROOM.get()
}
/// The page on screen stands beside the bar: it is laid out from top to
/// bottom.
pub fn upright() -> bool {
    room().upright
}

/// The panel of the dashboard on a screen: its size, and the air around what is
/// in it, the line in it.
#[derive(Clone, Copy, Debug)]
struct Board {
    size: (f32, f32),
    pad: Edges,
}
impl Board {
    fn of(st: &State, screen: Screen) -> Self {
        let Some(side) = stands(st) else { return Self::top(screen) };
        let pad = if joined(st) { air_from(side) } else { Edges::all(AIR + LINE) };
        // One that floats has a line more, and the same inside.
        let more = both(pad).0 - both(air_from(side)).0;
        Self { size: (ui::whole(TALL.0) + more, ui::whole(union::cap(TALL.1, screen.height as f32))), pad }
    }
    fn top(screen: Screen) -> Self {
        let wide = WIDE.0.min(union::cap(f32::INFINITY, screen.width as f32).max(LEAST_WIDE));
        Self { size: (ui::whole(wide), ui::whole(union::cap(WIDE.1, screen.height as f32))), pad: air_from(Side::Top) }
    }
    fn inside(&self) -> (f32, f32) {
        let more = both(self.pad);
        (self.size.0 - more.0, self.size.1 - more.1)
    }
}

/// The panel of the dashboard on the screen.
#[derive(Clone, Copy, Debug)]
struct Dash {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

/// A box hanging from the top edge: `w`×`h` outside, `r` its bottom radius.
pub fn hanging(child: Element<Msg>, w: f32, h: f32, r: f32, pad: Edges) -> Element<Msg> {
    hung(child, Side::Top, w, h, r, pad).halign(Align::Center).valign(Align::Start)
}

/// The same from `edge`: the corners there are square.
fn hung(child: Element<Msg>, edge: Side, w: f32, h: f32, r: f32, pad: Edges) -> Element<Msg> {
    let round = |a: Side, b: Side| if a == edge || b == edge { 0.0 } else { r };
    ui::column(vec![child.expand(true)])
        .with(|s| {
            s.fill(k::surface());
            s.radius = Radius {
                tl: round(Side::Top, Side::Left),
                tr: round(Side::Top, Side::Right),
                br: round(Side::Bottom, Side::Right),
                bl: round(Side::Bottom, Side::Left),
            };
            s.joint = JOINT;
            s.shadows = contour::of_bar();
            s.padding = pad;
            s.width = Some(w);
            s.height = Some(h);
            s.color = Some(k::text());
            s.font = Some(Font::Condensed);
            s.font_size = Some(k::BODY);
        })
}

/// The box of a window. Out of `edge`, of the screen or of the bar, it has
/// joints there and a line on the sides that are free; floating (None), a line
/// all around. `pad` is from its ends, the line in it.
pub fn window(child: Element<Msg>, edge: Option<Side>, (w, h): (f32, f32), pad: Edges) -> Element<Msg> {
    let line = |side: Side| if Some(side) == edge { 0.0 } else { LINE };
    hung(child, edge.unwrap_or(Side::Top), w, h, WINDOW, Edges::ZERO).with(|s| {
        if edge.is_none() {
            (s.radius, s.joint, s.shadows) = (Radius::all(WINDOW), 0.0, k::shadows());
        }
        s.border_sides = Some(Edges { top: line(Side::Top), right: line(Side::Right), bottom: line(Side::Bottom), left: line(Side::Left) });
        s.border_color = Some(k::line());
        s.padding = past_line(pad, edge);
    })
}
/// What is left of `pad` past the line of a window out of `edge`. As in
/// `k::popup`: each rounds up on its own, and what is inside would lose some
/// pixels.
fn past_line(pad: Edges, edge: Option<Side>) -> Edges {
    let scale = ui::scale::global();
    let less = |pad: f32, side: Side| (scale.px(pad) - scale.px(if Some(side) == edge { 0.0 } else { LINE })).max(0.0) / scale.factor();
    Edges { top: less(pad.top, Side::Top), right: less(pad.right, Side::Right), bottom: less(pad.bottom, Side::Bottom), left: less(pad.left, Side::Left) }
}

/// A box of that size out of the middle of `edge` of the screen, with the
/// shape of the notch. Beside the dock, or what else takes `past` px of the
/// edge: then nothing joins it to it and it floats.
#[expect(clippy::too_many_arguments)]
pub fn from_edge(st: &State, screen: Screen, edge: Side, past: f32, content: Element<Msg>, (w, h): (f32, f32), page: &str, pad: Edges) -> Element<Msg> {
    let (sw, sh) = (screen.width as f32, screen.height as f32);
    let dock = dock::room(st, edge);
    let clear = dock + past + if dock > 0.0 && past > 0.0 { GAP } else { 0.0 };
    let out = if clear > 0.0 { clear + GAP } else { 0.0 };
    let y = ui::whole((sh - h) / 2.0).max(0.0);
    let x = if edge == Side::Left { out } else { sw - out - w };
    let home = Home { x: if edge == Side::Left { out } else { sw - out }, y, w: 0.0, h, radius: WINDOW, merges: true };
    let shape = Shape { home, from: edge, page: page.into(), still: None, lands: None, glides: false, on_bar: false, shelf: [0.0; 2], tips: true };
    let card = window(content, (clear <= 0.0).then_some(edge), (w, h), pad);
    placed(card.shape(shape), x, y)
}
/// The size of a strip out of `edge`, and its air. Beside the dock it floats,
/// with a line all around.
fn across_box(st: &State, screen: Screen, edge: Side, p: Page) -> ((f32, f32), Edges) {
    let pad = if dock::room(st, edge) > 0.0 { Edges::all(AIR + LINE) } else { air_from(edge) };
    let ((w, h), more) = (p.size(st, screen), both(pad));
    ((w + more.0, h + more.1), pad)
}
/// What the strip that is out of `edge` of this monitor takes of it: what else
/// comes out there goes past it (`from_edge`).
pub fn taken(st: &State, screen: Screen, edge: Side) -> f32 {
    let there = page(st).filter(|p| spot(st, *p) == Spot::Across(edge) && bar::here(&st.notch.page_out));
    there.map_or(0.0, |p| across_box(st, screen, edge, p).0 .0)
}
/// Between two boxes that float.
const GAP: f32 = 4.0;

/// The whole window with `card` at that corner.
fn placed(card: Element<Msg>, x: f32, y: f32) -> Element<Msg> {
    ui::column(vec![card.halign(Align::Start).valign(Align::Start).with(|s| s.margin = Edges { top: y, left: x, ..Edges::ZERO })])
}

/// Where the dashboard goes: under the notch, or beside the bar that stands, in
/// the middle of its side wherever the notch is.
fn dash(st: &State, screen: Screen) -> Dash {
    let (sw, sh) = (screen.width as f32, screen.height as f32);
    let (w, h) = Board::of(st, screen).size;
    let Some(side) = stands(st) else {
        let (middle, cw, _) = closed(st, screen);
        let w = w.max(cw);
        return Dash { x: hang(middle, w, sw), y: 0.0, w, h };
    };
    let out = beside_room() + if joined(st) { 0.0 } else { GAP };
    let x = if side == Side::Left { out } else { sw - out - w };
    Dash { x, y: ui::whole(union::place(sh / 2.0, h, sh)), w, h }
}

/// What the bar that stands takes of this monitor.
fn beside_room() -> f32 {
    if places::bar(&bar::output()) { super::super::left_reserved() } else { 0.0 }
}

/// The dashboard beside the bar that stands on `side`: it grows out of the
/// closed notch, and the bar is black all along it (`hangs`).
fn beside_bar(st: &State, screen: Screen, side: Side, content: Element<Msg>) -> Element<Msg> {
    let (sw, bar) = (screen.width as f32, super::super::left_reserved());
    let from = on_side(st, screen, "notch");
    let joined = joined(st);
    let Dash { x, y, w, h } = dash(st, screen);
    let home = if joined {
        Home { x: if side == Side::Left { bar } else { sw - bar }, y: from.1, w: 0.0, h: from.3, radius: WINDOW, merges: true }
    } else {
        let x = if side == Side::Left { from.0 + from.2 } else { from.0 - from.2 };
        Home { x, y: from.1, w: from.2, h: from.3, radius: from.2.min(from.3) / 2.0, merges: false }
    };
    let shape = Shape { home, from: side, page: DASH.into(), still: None, lands: None, glides: false, on_bar: joined, shelf: [0.0; 2], tips: false };
    let card = window(content, joined.then_some(side), (w, h), Edges::ZERO);
    placed(card.shape(shape), x, y)
}

/// What is in the panel of the dashboard: `page`, which goes from one edge of
/// it to the other (that is where the next one comes from), and the tabs, which
/// stay where they are. The page goes first: so does the keyboard.
fn boarded(st: &State, screen: Screen, now: Page, page: Element<Msg>) -> Element<Msg> {
    let board = Board::of(st, screen);
    let edge = match stands(st) {
        Some(side) => joined(st).then_some(side),
        None => Some(Side::Top),
    };
    let (air, room, tabs) = (past_line(board.pad, edge), room_of(st, screen), tabs_tall());
    // The page may have a name of its own.
    let page = ui::column(vec![page.expand(true)]).halign(Align::Center).valign(Align::Center).expand(true);
    let page = page.with(|s| (s.width, s.height) = (Some(room.size.0), Some(room.size.1)));
    let under = |top: f32| Edges { top, ..air };
    if room.upright {
        let page = ui::column(vec![page]).with(|s| (s.margin.top, s.padding) = (air.top + tabs, under(0.0))).transition(DASH);
        let row = tab_row(st, now, board.inside().0).valign(Align::Start).with(|s| s.margin = Edges { bottom: 0.0, ..air });
        return ui::overlay(vec![page, row]);
    }
    let page = ui::column(vec![page]).with(|s| s.padding = air).transition(DASH);
    // A page that goes by behind them doesn't show between two: covered by the ink, and on
    // glass, which covers nothing, cut there (`tab_change`).
    let row = ui::column(vec![tab_row(st, now, TABS_W)]).halign(Align::End).valign(Align::Start).with(|s| {
        s.background = (!theme::is_glass()).then(k::bg);
        s.padding = Edges { left: size::GAP, bottom: size::GAP, ..air };
    });
    ui::overlay(vec![page, row.transition(CORNER_KEY)])
}

/// The air of what hangs from `edge`, of the screen or of the bar, the line in it.
fn air_from(edge: Side) -> Edges {
    let air = |side| if side == edge { AIR } else { AIR + LINE };
    Edges { top: air(Side::Top), right: air(Side::Right), bottom: air(Side::Bottom), left: air(Side::Left) }
}
/// How much that adds, on whole pixels.
fn both(air: Edges) -> (f32, f32) {
    (ui::whole(air.left) + ui::whole(air.right), ui::whole(air.top) + ui::whole(air.bottom))
}

/// The open notch around a page of that size: it covers the closed one, `closed`
/// wide, however narrow the page. The dashboard is as big for all of its pages,
/// and its tabs stay where they are.
fn outside(p: Page, (w, h): (f32, f32), closed: f32, screen: Screen) -> (f32, f32) {
    let more = both(air_from(Side::Top));
    let (w, h) = if p.dash() { Board::top(screen).size } else { (w + more.0, h + more.1) };
    (w.max(closed), h)
}
/// Where the open notch ends: what is free of the screen starts there.
pub fn ends(st: &State, screen: Screen, p: Page) -> f32 {
    outside(p, p.size(st, screen), 0.0, screen).1
}
/// Where the page `p` starts along the top edge, and how wide it is there.
pub fn span(st: &State, screen: Screen, p: Page) -> (f32, f32) {
    let (middle, cw, _) = closed(st, screen);
    let w = outside(p, p.size(st, screen), cw, screen).0;
    (hang(middle, w, screen.width as f32), w)
}
/// Where a box `w` wide that hangs from the notch, whose middle is `at`, starts
/// on a screen of `sw`: under it, but whole and away from the corners. It has
/// the closed one over it all the same, which is never this close to them.
pub fn hang(at: f32, w: f32, sw: f32) -> f32 {
    let most = sw - w - 2.0 * JOINT;
    if most < 2.0 * JOINT { (sw - w) / 2.0 } else { (at - w / 2.0).clamp(2.0 * JOINT, most) }
}
/// That box, which was in the middle of the screen, there.
pub fn hung_at(e: Element<Msg>, at: f32, w: f32, sw: f32) -> Element<Msg> {
    let by = 2.0 * hang(at, w, sw) - (sw - w);
    e.with(|s| if by > 0.0 { s.margin.left += by } else { s.margin.right -= by })
}

/// The open notch around `content` (`w`x`h`; the dashboard has its own size): it
/// grows out of the closed one, `closed` (its middle along the edge and its
/// size), which a timer or a recording widens. Out of the edge of the screen if
/// that has no height. `shelf`: on which sides it hangs from the bar (`grown`).
pub fn open(screen: Screen, p: Page, content: Element<Msg>, (w, h): (f32, f32), closed: (f32, f32, f32), shelf: [bool; 2]) -> Element<Msg> {
    let (middle, cw, ch) = closed;
    let own = outside(p, (w, h), 0.0, screen).0;
    let cw = if ch > 0.0 { cw } else { cw.min(own) };
    let (content, pad) = if p.dash() {
        (content, Edges::ZERO)
    } else if cw > own {
        (content.halign(Align::Center).with(|s| s.width = Some(own - both(air_from(Side::Top)).0)), air_from(Side::Top))
    } else {
        (content, air_from(Side::Top))
    };
    let shape = Shape {
        home: Home { x: middle - cw / 2.0, y: 0.0, w: cw, h: ch, radius: if ch > 0.0 { ch / 2.0 } else { WINDOW }, merges: true },
        from: Side::Top,
        page: if p.dash() { DASH } else { p.name() }.into(),
        still: None,
        lands: Some(bar::CLOSED_KEY.into()),
        on_bar: shelf.contains(&true),
        shelf: shelf.map(|on| if on { super::ZONE } else { 0.0 }),
        tips: false,
        glides: false,
    };
    let (wide, tall) = outside(p, (w, h), cw, screen);
    let card = window(content, Some(Side::Top), (wide, tall), pad).halign(Align::Center).valign(Align::Start);
    let card = hung_at(card, middle, wide, screen.width as f32);
    ui::column(vec![card.shape(shape).transition(BOX)])
}

/// The tabs of the dashboard and the settings after them, `wide` px in all: a
/// box for each, and the accent on the one on screen. It goes from one to
/// another under the icons, and what it is over has its ink there
/// (`transition_lens`): nothing is viewed again on the way.
fn tab_row(st: &State, now: Page, wide: f32) -> Element<Msg> {
    let all = tabs(st);
    let on = all.iter().position(|p| *p == now).unwrap_or(0);
    let place = |p: Page| super::launcher::place(p).unwrap_or((k::ic::HOME, tr("Inicio", "Home")));
    let cells = shares(all.len() + 1, wide);
    let cell = |i: usize, parts: Vec<Element<Msg>>| {
        let before = if i == 0 { 0.0 } else { cells[i - 1].0 + cells[i - 1].1 };
        ui::row(parts).valign(Align::Center).with(|s| {
            (s.width, s.height) = (Some(cells[i].1), Some(size::MAIN));
            s.margin.left = cells[i].0 - before;
            s.radius = Radius::all(size::CELL_R);
        })
    };
    let inked = |icon: &str, lit: bool| k::glyph(icon, size::ICON).with(|s| match theme::is_glass() {
        true => (s.color, s.raw_color) = (Some(if lit { k::on_tab() } else { k::text() }), true),
        false => k::inked(s, k::text(), f32::from(u8::from(lit))),
    });
    // On glass the tabs are in one box, and Ajustes after them is a button.
    let boxes = (0..cells.len()).map(|i| cell(i, vec![]).with(|s| match theme::is_glass() {
        true if i == 0 => {
            s.width = Some(cells[all.len() - 1].0 + cells[all.len() - 1].1);
            s.fill(ui::Fill::drop(k::container(), 1.0));
        }
        true if i == all.len() => {
            s.margin.left = cells[i].0 - cells[i - 1].0 - cells[i - 1].1;
            s.fill(k::clear());
        }
        true => s.width = Some(0.0),
        false => {
            s.fill(k::well());
            k::edge(s, k::line(), 1.5);
        }
    })).filter(|e| e.style.width != Some(0.0)).collect();
    let tab = |(i, p): (usize, &Page)| {
        let (icon, name) = place(*p);
        // It has its last ink at once; the other one only until the accent is on it.
        let face = if i == on && !theme::is_glass() {
            let faces = vec![inked(icon, true).shows(Shows::AtRest), inked(icon, false).shows(Shows::Moving)];
            ui::overlay(faces).with(|s| k::inked(s, k::text(), 1.0))
        } else {
            inked(icon, false)
        };
        let e = cell(i, vec![face.expand(true)]).on_click(Msg::Notch(super::Act::Open(*p))).key(tab_key(*p)).tooltip(name);
        // The accent is all the one on screen has: nothing else shows under the pointer.
        if i == on && !theme::is_glass() { e.with(|s| s.color = Some(k::on_accent())) } else { lights(e) }
    };
    let gear = cell(all.len(), vec![inked(k::ic::SETTINGS, false).expand(true)]).on_click(Msg::Toggle(super::super::settings::WINDOW));
    let gear = lights(gear.key("notch-tabs-gear").tooltip(tr("Ajustes", "Settings")));
    let line = ui::row(all.iter().enumerate().map(tab).chain([gear]).collect());
    if theme::is_glass() {
        let lit = ui::row(all.iter().enumerate().map(|(i, p)| {
            let face = k::glyph(place(*p).0, size::ICON).with(|s| (s.color, s.raw_color) = (Some(k::on_tab()), true));
            cell(i, vec![face.expand(true)])
        }).collect());
        let way = ui::glass::lens::Way::Row { n: all.len(), of: cells.len(), gap: size::BETWEEN, radius: size::CELL_R };
        let parts = vec![ui::row(boxes).untouched(), line.nav(ui::Nav::Grid(tab_key(now).into())), lit.untouched()];
        let row = ui::overlay(parts).key(TABS_KEY).transition(TABS_KEY).with(|s| s.height = Some(size::MAIN));
        return row.lens(k::held(TABS_KEY, Some(on), way, true)).on_scroll(|d| Msg::Notch(super::Act::Frame(Act::Wheel(d))));
    }
    let mark = cell(on, vec![]).halign(Align::Start).transition(MARK_KEY).with(|s| {
        s.margin.left = cells[on].0;
        s.fill(k::marked_tab());
    });
    let lit = ui::row(all.iter().enumerate().map(|(i, p)| cell(i, vec![inked(place(*p).0, true).expand(true)])).collect());
    let lit = lit.transition_lens(INK_KEY, MARK_KEY).untouched();
    let parts = vec![ui::row(boxes).untouched(), mark.untouched(), line.nav(ui::Nav::Grid(tab_key(now).into())), lit];
    let row = ui::overlay(parts).key(TABS_KEY).transition(TABS_KEY).with(|s| s.height = Some(size::MAIN));
    row.on_scroll(|d| Msg::Notch(super::Act::Frame(Act::Wheel(d))))
}
/// Under the pointer it is as any other button on the black.
fn lights(e: Element<Msg>) -> Element<Msg> {
    if theme::is_glass() {
        return e.hover(k::over_piece()).pressed(k::over_piece());
    }
    let fill = |c| ui::Style { background: Some(c), ..ui::Style::new() };
    e.hover(fill(p::raised())).pressed(fill(k::pane()))
}
/// Where each of `n` boxes of the same width starts in a row of `wide` px, and
/// how wide it is: on whole pixels, as what goes from one to another is.
fn shares(n: usize, wide: f32) -> Vec<(f32, f32)> {
    let gap = ui::whole(size::BETWEEN);
    let own = (wide - gap * (n as f32 - 1.0)) / n as f32;
    let at = |i: usize| ui::whole(i as f32 * (own + gap));
    (0..n).map(|i| (at(i), at(i + 1) - gap - at(i))).collect()
}
fn tab_key(p: Page) -> String {
    format!("notch-tab-{}", p.name())
}
/// The pages of the dashboard this machine has.
fn tabs(st: &State) -> Vec<Page> {
    Page::DASH.iter().copied().filter(|p| *p != Page::Rog || super::rog::available(st)).collect()
}
/// The tab a key goes to: Tab and the arrows walk them around.
pub fn rail_key(st: &State, now: Page, key: &KeyPress) -> Option<Page> {
    let tabs = tabs(st);
    let i = tabs.iter().position(|p| *p == now)?;
    let by = match key {
        KeyPress::Tab | KeyPress::Down | KeyPress::Right => 1,
        KeyPress::BackTab | KeyPress::Up | KeyPress::Left => tabs.len() - 1,
        _ => return None,
    };
    tabs.get((i + by) % tabs.len()).copied()
}
/// The tab the wheel goes to: the next one down, and it stops at the ends.
fn wheel_tab(st: &State, now: Page, d: ScrollDir) -> Option<Page> {
    let tabs = tabs(st);
    let i = tabs.iter().position(|p| *p == now)?;
    match d {
        ScrollDir::Up => tabs.get(i.checked_sub(1)?).copied(),
        ScrollDir::Down => tabs.get(i + 1).copied(),
    }
}
/// With Control always the tabs, also from a page that uses Tab and the arrows.
pub fn rail_chord(st: &State, now: Page, c: &ui::Chord) -> Option<Page> {
    let key = match c.key {
        KeyPress::Tab | KeyPress::PageDown => KeyPress::Tab,
        KeyPress::BackTab | KeyPress::PageUp => KeyPress::BackTab,
        _ => return None,
    };
    // Control, with neither Alt nor Super.
    if c.mods & 0x4c == 4 { rail_key(st, now, &key) } else { None }
}

pub const GHOST: &str = "\u{e62a}";

/// The `notch` window.
pub fn view(st: &State, screen: Screen) -> Element<Msg> {
    let Some(p) = page(st) else {
        return ui::spacer();
    };
    if p.dash() {
        ROOM.set(room_of(st, screen));
    }
    let content = p.view(st, screen);
    let content = if p.dash() { boarded(st, screen, p, content) } else { content };
    match spot(st, p) {
        Spot::Beside(side) => return beside_bar(st, screen, side, content),
        Spot::Across(edge) => {
            let (size, pad) = across_box(st, screen, edge, p);
            return from_edge(st, screen, edge, 0.0, content, size, p.name(), pad);
        }
        Spot::Icon(_) => return hung_from(st, screen, p.name(), content, p.size(st, screen), false),
        Spot::Top => {}
    }
    open(screen, p, content, p.size(st, screen), closed(st, screen), grown(st, screen, p).map(|end| end.is_some()))
}
/// The closed notch on the top edge: its middle, its width and its height.
fn closed(st: &State, screen: Screen) -> (f32, f32, f32) {
    if !places::bar(&bar::output()) {
        return (screen.width as f32 / 2.0, bar::CLOSED.0, 0.0);
    }
    if super::aside() {
        let (w, h) = live::size(st);
        return (screen.width as f32 / 2.0, w, h);
    }
    let (middle, w) = bar::closed_at(st, screen);
    (middle, w, bar::CLOSED.1)
}
/// The middle of what comes out of it: the one of the monitor, unless there is
/// a top bar that has it elsewhere.
pub fn middle(st: &State, screen: Screen) -> f32 {
    if super::top() { bar::closed_at(st, screen).0 } else { screen.width as f32 / 2.0 }
}

/// The box of a popup and what is in it, for `Transition::resize` and `on`.
pub const POP_CARD: &str = "notch-pop-card";
pub const POP_PAGE: &str = "notch-pop-page";

/// The `notch_pop` window: the popup centered under its pill, or beside it.
pub fn popup(st: &State, screen: Screen) -> Element<Msg> {
    let Some(p) = pop(st) else {
        return ui::spacer();
    };
    // Before the glides are asked for: the one that ends now counts.
    let glides = ui::tween::moving(k::FOLDS);
    let seen = seen(st, screen);
    let size = p.size(st, seen);
    hung_pop(st, screen, p, p.view(st, seen), size, glides)
}
/// What opens hangs from this bar, which is black along it. The side ones of the
/// other styles have no islands: what opens from those floats beside them. So it
/// does over a full screen window, with no bar on that monitor to hang from.
fn joined(st: &State) -> bool {
    !covered(st) && if on_a_side(st) { super::side::joins(st) } else { super::top() }
}
/// A full screen window is over the bar of the monitor being drawn, or it is
/// one without a bar.
fn covered(st: &State) -> bool {
    let (told, out) = (st.topic("wm"), bar::output());
    if !places::bar(&out) {
        return true;
    }
    if out.is_empty() {
        return told["fullscreen"] == true;
    }
    told["fullscreen_on"].as_array().is_some_and(|on| on.iter().any(|o| *o == *out))
}
fn on_a_side(st: &State) -> bool {
    super::aside() && matches!(st.pos, BarPos::Left | BarPos::Right)
}
/// The screen as the popups take it for how tall they may be: they count what
/// the top bar takes of it, and beside a side one they keep off both corners.
fn seen(st: &State, screen: Screen) -> Screen {
    // (`height - ZONE - 4 * k::PAD`)
    let less = if on_a_side(st) && joined(st) { 2.0 * (union::CORNER + AIR + LINE) - super::ZONE - 4.0 * k::PAD } else { 0.0 };
    Screen { height: (screen.height as f32 - less.max(0.0)) as u32, ..screen }
}

/// Where a popup goes, its line and its air in it, and what it comes out of.
#[derive(Clone, Copy, Debug)]
struct Hung {
    from: Side,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    home: Home,
    joined: bool,
}
impl Hung {
    /// What it takes of the bar, and the piece it comes out of.
    fn along(&self) -> (Part, Part) {
        let Self { x, y, w, h, home, .. } = *self;
        if self.from == Side::Top { ((x, x + w), (home.x, home.x + home.w)) } else { ((y, y + h), (home.y, home.y + home.h)) }
    }
}
/// The place of a popup with that inside, under the piece `under` of the bar or
/// beside it. One that is longer than the bar, or deeper than what it leaves of
/// the screen, is as big as it can be.
fn pop_at(st: &State, screen: Screen, under: &str, (w, h): (f32, f32)) -> Hung {
    let (sw, sh) = (screen.width as f32, screen.height as f32);
    let joined = joined(st);
    let from = if on_a_side(st) { if st.pos == BarPos::Left { Side::Left } else { Side::Right } } else { Side::Top };
    let more = both(if joined { air_from(from) } else { Edges::all(k::PAD) });
    let (w, h) = (w + more.0, h + more.1);
    if on_a_side(st) {
        let (left, bar) = (st.pos == BarPos::Left, beside_room());
        let piece = on_side(st, screen, under);
        if !joined {
            let (x, y, home, from) = beside(left, piece, (w, h), screen, bar);
            return Hung { from, x, y, w, h, home, joined };
        }
        let (w, h) = (w.min(sw - bar - k::PAD), union::cap(h, sh));
        let home = Home { x: if left { bar } else { sw - bar }, y: piece.1, w: 0.0, h: piece.3, radius: WINDOW, merges: true };
        return Hung { from, x: if left { bar } else { sw - bar - w }, y: ui::whole(union::place(piece.1 + piece.3 / 2.0, h, sh)), w, h, home, joined };
    }
    let pill = |name: &str| bar::pill_box(st, screen, name);
    // Without its piece, from where it would be; or out of the corner.
    let piece = pill(under).or_else(|| if joined { bar::between(under, false, pill) } else { None });
    let (px, py, pw, ph) = piece.unwrap_or((sw - bar::PILL - bar::GAP, bar::GAP, bar::PILL, bar::PILL));
    if !joined {
        let home = Home { x: px, y: py + ph, w: pw, h: ph, radius: ph / 2.0, merges: false };
        // Where the bar would end; with none on this monitor, by its edge.
        let end = if places::bar(&bar::output()) { super::ZONE } else { 0.0 };
        return Hung { from: Side::Top, x: along(px, pw, w, sw), y: end + 4.0, w, h, home, joined };
    }
    let (w, h) = (union::cap(w, sw), h.min(sh - super::ZONE - k::PAD));
    let home = Home { x: px, y: super::ZONE, w: pw, h: 0.0, radius: WINDOW, merges: true };
    Hung { from: Side::Top, x: ui::whole(union::place(px + pw / 2.0, w, sw)), y: super::ZONE, w, h, home, joined }
}
/// The piece of the bar it hangs from. A tray menu, from its icon.
fn under(st: &State, p: Pop) -> String {
    super::tray_own::hung(st, p).unwrap_or_else(|| p.name().into())
}

/// `content` (`w`x`h`) as the popup of `p`; `glides`: `Shape::glides`.
pub fn hung_pop(st: &State, screen: Screen, p: Pop, content: Element<Msg>, size: (f32, f32), glides: bool) -> Element<Msg> {
    hung_from(st, screen, &under(st, p), content, size, glides)
}
/// `content` in a box that hangs from the piece `under` of the bar.
fn hung_from(st: &State, screen: Screen, under: &str, content: Element<Msg>, (w, h): (f32, f32), glides: bool) -> Element<Msg> {
    let at = pop_at(st, screen, under, (w, h));
    let pad = air_from(at.from);
    let content = content.expand(true).transition(POP_PAGE);
    // What doesn't fit scrolls.
    let cut = at.joined && at.h + 0.5 < h + both(pad).1;
    let content = if cut { ui::scroll(CAPPED, content.with(|s| s.height = Some(h))).expand(true) } else { content };
    let shape = Shape { home: at.home, from: at.from, page: under.into(), still: None, lands: None, glides, on_bar: at.joined, shelf: [0.0; 2], tips: false };
    let card = if at.joined {
        window(content, Some(at.from), (at.w, at.h), pad)
    } else {
        k::popup(vec![content], at.w).with(|s| s.height = Some(at.h))
    };
    placed(card.transition(POP_CARD).shape(shape), at.x, at.y)
}
const CAPPED: &str = "notch-pop-capped";

/// Something open that hangs from the bar being drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Hang {
    /// What it comes out of, along the bar.
    pub home: Part,
    pub takes: Takes,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Takes {
    /// Along the bar, from it: a menu, or the dashboard beside it.
    Part(Part),
    /// The notch of the top bar, grown: the bar is black up to the islands
    /// that are this near (`union::fills`).
    Fills([Option<f32>; 2]),
}
/// What hangs from the bar being drawn, once it is still: its popup and what
/// comes out of the notch. Only the bar as it moves may ask: where these are
/// depends on where its pieces rest.
pub(super) fn hangs(st: &State, screen: Screen) -> [Option<Hang>; 2] {
    let popup = || {
        let p = pop(st).filter(|_| joined(st) && bar::here(&st.notch.pop_out))?;
        let size = ui::tween::at_rest(|| p.size(st, seen(st, screen)));
        let (part, home) = pop_at(st, screen, &under(st, p), size).along();
        Some(Hang { home, takes: Takes::Part(part) })
    };
    let opened = || {
        let p = page(st).filter(|_| bar::here(&st.notch.page_out))?;
        match spot(st, p) {
            Spot::Beside(_) if joined(st) => {
                let (Dash { y, h, .. }, (_, at, _, notch)) = (dash(st, screen), on_side(st, screen, "notch"));
                Some(Hang { home: (at, at + notch), takes: Takes::Part((y, y + h)) })
            }
            Spot::Icon(_) => {
                let (part, home) = pop_at(st, screen, p.name(), p.size(st, screen)).along();
                Some(Hang { home, takes: Takes::Part(part) })
            }
            Spot::Top if joined(st) && super::top() => {
                let (middle, w, _) = closed(st, screen);
                Some(Hang { home: (middle - w / 2.0, middle + w / 2.0), takes: Takes::Fills(grown(st, screen, p)) })
            }
            _ => None,
        }
    };
    bar::once("hangs", || [popup(), opened()])
}
/// The sides of the page `p` on which the top bar is black up to it, and where
/// its islands end there.
fn grown(st: &State, screen: Screen, p: Page) -> [Option<f32>; 2] {
    if !super::top() || covered(st) {
        return [None; 2];
    }
    bar::once("grown", || {
        let (x, w) = span(st, screen, p);
        union::fills(bar::ends_beside(st, screen, bar::room_beside(screen, (x, w))), (x, x + w))
    })
}

/// Where a box of `own` size starts to be centered on `size` px from `at`,
/// whole on a screen of `room`.
fn along(at: f32, size: f32, own: f32, room: f32) -> f32 {
    ui::whole((at + size / 2.0 - own / 2.0).clamp(4.0, (room - own - 4.0).max(4.0)))
}

/// A popup next to its piece of a side bar that takes `bar` px and floats, as
/// far from it as that one from the windows: its corner, what it comes out of
/// and from which side.
fn beside(left: bool, (px, py, pw, ph): (f32, f32, f32, f32), (w, h): (f32, f32), screen: Screen, bar: f32) -> (f32, f32, Home, Side) {
    let out = bar + 4.0;
    let x = if left { out } else { (screen.width as f32 - out - w).max(4.0) };
    let home = Home { x: if left { px + pw } else { px - pw }, y: py, w: pw, h: ph, radius: pw.min(ph) / 2.0, merges: false };
    (ui::whole(x), along(py, ph, h, screen.height as f32), home, if left { Side::Left } else { Side::Right })
}

/// What a popup comes out of in the side bar: its piece, or where it would be.
/// If the bar has none like it, the controls' or the end of the bar.
fn on_side(st: &State, screen: Screen, name: &str) -> (f32, f32, f32, f32) {
    let on_bar = |name: &str| super::super::bar::item_box(st, screen, name);
    let there = on_bar(name).or_else(|| if joined(st) { bar::between(name, true, on_bar) } else { None });
    there.or_else(|| on_bar("controls")).unwrap_or_else(|| {
        let edge = super::super::left_reserved() - bar::GAP;
        let x = if st.pos == BarPos::Left { edge - bar::PILL } else { screen.width as f32 - edge };
        (x, screen.height as f32 - bar::PILL - bar::GAP, bar::PILL, bar::PILL)
    })
}

/// Transitions of the notch and its popups where the engine doesn't compose
/// their panels (`ui::shape`): the same way in and out, painted.
pub fn effects(st: &mut State) -> Vec<Effect> {
    let now = (page(st), pop(st));
    let old = std::mem::replace(&mut st.notch.frame.shown, now);
    let hung = if super::aside() { st.pos.sides() } else { BarPos::Top.sides() };
    let page = match now.0.or(old.0).map(|p| spot(st, p)) {
        Some(Spot::Beside(_) | Spot::Icon(_)) => hung,
        Some(Spot::Across(_)) => (hung.1, hung.0),
        _ => BarPos::Top.sides(),
    };
    let change = |window: &str, (toward, away): (Side, Side), was: Option<&str>, is: Option<&str>| {
        let transition = match (was, is) {
            (None, Some(_)) => Transition::nudge(toward, 24.0),
            (Some(_), None) => Transition::nudge(away, 24.0),
            (Some(a), Some(b)) if a != b => tab_change(a, b).unwrap_or_else(Transition::fade),
            _ => return None,
        };
        Some(Effect::Transition { window: window.into(), transition: transition.ms(k::MS) })
    };
    [
        change(super::NOTCH, page, old.0.map(Page::name), now.0.map(Page::name)),
        change(super::POP, hung, old.1.map(Pop::name), now.1.map(Pop::name)),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The box of its panel on the screen.
#[cfg(test)]
pub fn panel(st: &State, screen: Screen) -> (f32, f32, f32, f32) {
    let d = dash(st, screen);
    (d.x, d.y, d.w, d.h)
}

/// From a tab to another: the new page comes from where its icon is.
fn tab_change(a: &str, b: &str) -> Option<Transition> {
    let place = |name: &str| Page::DASH.iter().position(|p| p.name() == name);
    let from = if place(b)? > place(a)? { Side::Right } else { Side::Left };
    if theme::is_glass() {
        // Nothing is pushed out whole, for there is no ink to go under: one page lets go and
        // the other comes a little of the way, and the drop goes from tab to tab.
        return Some(Transition::nudge(from, GOES).on(DASH).resize(BOX).through().around(CORNER_KEY).liquid());
    }
    Some(Transition::slide(from).on(DASH).resize(BOX).through())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_walk_the_tabs_around() {
        let mut app = super::super::super::ShellApp::new();
        let (first, last) = (Page::DASH[0], *Page::DASH.last().unwrap());
        let to = |st: &State, now, key| rail_key(st, now, &key);
        assert_eq!(to(&app.st, first, KeyPress::Tab), Some(Page::DASH[1]));
        assert_eq!(to(&app.st, last, KeyPress::Down), Some(first));
        assert_eq!(to(&app.st, first, KeyPress::BackTab), Some(last));
        assert_eq!((to(&app.st, first, KeyPress::Right), to(&app.st, Page::DASH[1], KeyPress::Left)), (Some(Page::DASH[1]), Some(first)));
        assert_eq!(to(&app.st, first, KeyPress::Enter), None);
        assert_eq!(to(&app.st, Page::Launcher, KeyPress::Tab), None);
        // The one of ASUS laptops only on them.
        assert_eq!(to(&app.st, Page::Metrics, KeyPress::Down), Some(Page::Kanban));
        app.st.topics.insert("rog", serde_json::json!({"available": true}));
        assert_eq!(to(&app.st, Page::Metrics, KeyPress::Down), Some(Page::Rog));
    }

    /// The wheel goes a tab at a time and stays at the ends; a turn of it
    /// that says "down" many times is one tab.
    #[test]
    fn the_wheel_turns_one_tab() {
        let mut app = super::super::super::ShellApp::new();
        let st = &mut app.st;
        let (first, last) = (Page::DASH[0], *Page::DASH.last().unwrap());
        assert_eq!(wheel_tab(st, first, ScrollDir::Down), Some(Page::DASH[1]));
        assert_eq!((wheel_tab(st, first, ScrollDir::Up), wheel_tab(st, last, ScrollDir::Down)), (None, None));
        assert_eq!(wheel_tab(st, Page::Launcher, ScrollDir::Down), None);
        st.open.insert(super::super::NOTCH.into());
        st.notch.page = Some(first);
        let goes = |m: Vec<Msg>| matches!(m.as_slice(), [Msg::Notch(super::super::Act::Open(p))] if *p == Page::DASH[1]);
        assert!(goes(update(st, Act::Wheel(ScrollDir::Down))));
        assert!(update(st, Act::Wheel(ScrollDir::Down)).is_empty(), "the same turn of the wheel");
    }

    /// With the arrows one gets out of every tab as one got in, and with
    /// Control each press is a tab.
    #[test]
    fn no_tab_keeps_the_arrows() {
        use super::super::{self as notch, NOTCH};
        let mut app = super::super::super::ShellApp::new();
        let st = &mut app.st;
        st.open.insert(NOTCH);
        st.topics.insert("rog", notch::rog::sample(true));
        let all: Vec<Page> = tabs(st);
        assert_eq!(all.len(), Page::DASH.len());
        let n = all.len();
        fn ctrl(key: &KeyPress) -> ui::Chord<'_> {
            ui::Chord { key, sym: 0, mods: 4, field: None, end: true }
        }
        // With what they have inside, and with nothing.
        for full in [true, false] {
            let cards = if full { serde_json::json!(["a", "b"]) } else { serde_json::json!([]) };
            let pictures: Vec<_> = (0..if full { 5 } else { 0 })
                .map(|i| serde_json::json!({"index": i, "name": i.to_string(), "path": format!("/w/{i}"), "thumb": "", "color": "mono", "active": i == 2}))
                .collect();
            st.topics.insert("wallpapers", serde_json::json!({"count": pictures.len(), "rows": [pictures]}));
            st.topics.insert("kanban", serde_json::json!({"board": {"todo": cards, "doing": cards, "done": cards}, "damaged": null}));
            for (key, by) in [(KeyPress::Right, 1), (KeyPress::Left, n - 1)] {
                notch::open(st, all[0]);
                for i in 1..=n {
                    let (was, to) = (notch::page(st).unwrap(), all[i * by % n]);
                    for _ in 0..8 {
                        notch::key(st, NOTCH, key.clone());
                        if notch::page(st) != Some(was) {
                            break;
                        }
                        notch::topic(st, "kanban");
                        notch::topic(st, "wallpapers");
                    }
                    assert_eq!(notch::page(st), Some(to), "{key:?} from {was:?}, full: {full}");
                    notch::topic(st, "kanban");
                    notch::topic(st, "wallpapers");
                }
            }
            for (key, by) in [(KeyPress::Tab, 1), (KeyPress::BackTab, n - 1), (KeyPress::PageDown, 1), (KeyPress::PageUp, n - 1)] {
                notch::open(st, all[0]);
                for i in 1..=n {
                    assert!(notch::chord(st, NOTCH, ctrl(&key)).is_some());
                    assert_eq!(notch::page(st), Some(all[i * by % n]), "{key:?}");
                }
            }
        }
        // Not with Alt or Super too, and only in the dashboard.
        let more = ui::Chord { mods: 0x0c, ..ctrl(&KeyPress::Tab) };
        assert_eq!(rail_chord(st, all[0], &more), None);
        assert_eq!(rail_chord(st, Page::Launcher, &ctrl(&KeyPress::Tab)), None);
    }

    const SCREEN: Screen = Screen { width: 1600, height: 1000 };

    fn with_key<'a>(e: &'a Element<Msg>, key: &str) -> Option<&'a Element<Msg>> {
        if e.key.as_deref() == Some(key) {
            return Some(e);
        }
        (0..ui::child_count(e)).filter_map(|i| ui::child_at(e, i)).find_map(|c| with_key(c, key))
    }

    /// The names of what moves, as keys.
    fn name_all(e: &mut Element<Msg>) {
        if let (None, Some(name)) = (&e.key, &e.transition) {
            e.key = Some(name.to_string().into());
        }
        if let ui::Kind::Box { children, .. } | ui::Kind::Overlay { children } = &mut e.kind {
            children.iter_mut().for_each(name_all);
        }
    }

    /// A place for each tab in its order and the gear after them, as wide as one
    /// another, big enough to be pressed and each with an icon of its own; the
    /// accent is under the one on screen.
    #[test]
    fn the_icons_are_the_tabs_in_their_order() {
        for rog in [true, false] {
            let mut st = crate::views::ShellApp::new().st;
            st.topics.insert("rog", serde_json::json!({"available": rog}));
            let all = tabs(&st);
            assert_eq!(all.len(), if rog { 5 } else { 4 });
            for (now, wide) in all.iter().flat_map(|p| [(p, 578.0), (p, TABS_W)]) {
                let mut e = ui::row(vec![tab_row(&st, *now, wide)]).halign(Align::Start);
                name_all(&mut e);
                let at = |key: &str| ui::locate(&e, 600.0, 100.0, key).unwrap_or_else(|| panic!("{key}"));
                let keys = all.iter().map(|p| tab_key(*p)).chain(["notch-tabs-gear".to_owned()]);
                let cells: Vec<_> = keys.map(|key| (at(&key), with_key(&e, &key).unwrap())).collect();
                assert!(cells.iter().all(|(r, e)| r.2 >= 48.0 && r.3 >= 48.0 && e.tooltip.as_deref().is_some_and(|t| !t.is_empty())));
                assert!(cells.windows(2).all(|c| c[1].0 .0 - c[0].0 .0 - c[0].0 .2 == size::BETWEEN && (c[1].0 .2 - c[0].0 .2).abs() <= 1.0), "one after the other");
                assert_eq!((cells[0].0 .0, cells[all.len()].0 .0 + cells[all.len()].0 .2), (0.0, wide), "from end to end");
                for (p, (_, e)) in all.iter().zip(&cells) {
                    assert!(matches!(&e.on_click, Some(Msg::Notch(super::super::Act::Open(to))) if to == p), "{}", p.name());
                }
                assert!(matches!(cells[all.len()].1.on_click, Some(Msg::Toggle(super::super::super::settings::WINDOW))));
                let middle = |r: (f32, f32, f32, f32)| r.0 + r.2 / 2.0;
                let on = all.iter().position(|p| p == now).unwrap();
                assert_eq!(middle(at(MARK_KEY)), middle(cells[on].0));
                // And each icon has its last ink already: nothing views the row again.
                for (p, (_, e)) in all.iter().zip(&cells) {
                    let ui::Kind::Box { children, .. } = &e.kind else { panic!("{}", p.name()) };
                    let ink = if p == now { k::on_accent() } else { crate::theme::readable_text(k::text()) };
                    assert_eq!(children[0].style.color, Some(ink), "{} on {}", p.name(), now.name());
                }
                let mut icons: Vec<_> = ui::texts(&e, 600.0, 100.0).into_iter().map(|(icon, _)| icon).collect();
                icons.sort();
                icons.dedup();
                assert_eq!(icons.len(), all.len() + 1);
            }
        }
    }

    #[test]
    fn a_popup_floats_beside_the_bar_of_another_style() {
        // In the middle of a bar of 44 px: 8 px from the pill and out of its edge.
        let (x, y, home, from) = beside(true, (4.0, 500.0, 36.0, 36.0), (300.0, 200.0), SCREEN, 44.0);
        assert_eq!((x, y, from), (48.0, 418.0, Side::Left));
        assert_eq!((home.x, home.y, home.w, home.h), (40.0, 500.0, 36.0, 36.0));
        let (x, y, home, from) = beside(false, (1560.0, 500.0, 36.0, 36.0), (300.0, 200.0), SCREEN, 44.0);
        assert_eq!((x, y, from), (1252.0, 418.0, Side::Right));
        assert_eq!((home.x, home.y), (1524.0, 500.0));
        // At the ends it stays on the screen.
        let y = |at, h| beside(true, (4.0, at, 36.0, 36.0), (300.0, h), SCREEN, 44.0).1;
        assert_eq!((y(4.0, 200.0), y(960.0, 200.0), y(500.0, 1200.0)), (4.0, 796.0, 4.0));
    }

    fn done() {
        crate::theme::scoped(None);
        crate::settings::install(crate::settings::Settings::builtin());
    }
    fn at(pos: &str) -> State {
        use crate::settings::{self as cfg, Settings, Val};
        crate::theme::scoped(Some((crate::theme::Theme::Dark, crate::theme::ColorStyle::Nosbar)));
        let mut s = Settings::builtin();
        s.set("notch.enabled", Val::Str("on".into())).unwrap();
        s.set("bar.position", Val::Str(pos.into())).unwrap();
        cfg::install(s);
        let mut st = crate::views::ShellApp::new().st;
        st.pos = BarPos::parse(pos).unwrap();
        st
    }
    fn hung(st: &State) -> (Edges, Shape) {
        let e = hung_pop(st, SCREEN, Pop::Battery, ui::spacer(), (300.0, 200.0), false);
        let ui::Kind::Box { children, .. } = e.kind else { panic!() };
        (children[0].style.margin, *children[0].shape.clone().unwrap())
    }

    #[test]
    fn a_popup_without_a_piece_comes_out_of_the_end_of_the_bar() {
        for (pos, from) in [("left", Side::Left), ("right", Side::Right)] {
            // No bar has this piece.
            let (x, y, w, h) = on_side(&at(pos), SCREEN, "nothing");
            let edge = super::super::super::left_reserved();
            assert!(y + h <= 1000.0 && y > 500.0 && if from == Side::Left { x + w < edge } else { x > 1600.0 - edge }, "{pos} {x} {y} {w} {h}");
            assert_eq!(hung(&at(pos)).1.from, from);
        }
        // The top one too, away from the corner.
        let (margin, shape) = hung(&at("top"));
        assert_eq!((margin.top, margin.left, shape.from), (super::super::ZONE, 1600.0 - union::CORNER - 324.0, Side::Top));
        // From where it would be: there is no battery in this bar.
        let at_top = |name| bar::pill_box(&at("top"), SCREEN, name).unwrap();
        let (before, after) = (at_top("controls"), at_top("clock"));
        assert_eq!((shape.home.x, shape.home.w), (before.0 + before.2, after.0 - before.0 - before.2));
        assert_eq!((shape.home.y, shape.home.h), (super::super::ZONE, 0.0));
        // Beside the bar the same; with only one next to it, at its end.
        let st = at("left");
        let on = |name: &str| super::super::super::bar::item_box(&st, SCREEN, name);
        let (_, y, _, h) = on_side(&st, SCREEN, "battery");
        let (before, after) = (on("controls").unwrap(), on("clock").unwrap());
        assert_eq!((y, y + h), (before.1 + before.3, after.1));
        let only = |name: &str| (name == "clock").then(|| on("clock").unwrap());
        let (_, y, _, h) = bar::between("battery", true, only).unwrap();
        assert_eq!((y, h), (after.1, 0.0));
        assert!(bar::between("battery", true, |_| None).is_none() && bar::between("nothing", true, on).is_none());
        done();
    }

    /// Over a full screen window there is no bar: what opens floats, or comes
    /// out of the edge of the screen. The other monitor has its own.
    #[test]
    fn without_a_bar_in_sight_nothing_hangs_from_it() {
        for pos in ["left", "top"] {
            let mut st = at(pos);
            st.topics.insert("wm", serde_json::json!({"fullscreen": true, "fullscreen_on": ["eDP-1"]}));
            st.notch.pop = Some(Pop::Clock);
            st.open.insert(super::super::POP);
            let size = (300.0, 200.0);
            let on = |out: &str| bar::on_output(out, || (pop_at(&st, SCREEN, "clock", size).joined, hangs(&st, SCREEN)[0].is_some(), spot(&st, Page::Power)));
            let far = if pos == "left" { Spot::Across(Side::Right) } else { Spot::Top };
            assert_eq!((on("eDP-1"), on("HDMI-1")), ((false, false, far), (true, true, far)), "{pos}");
            st.notch.page = Some(Page::Widgets);
            assert_eq!(bar::on_output("eDP-1", || grown(&st, SCREEN, Page::Widgets)), [None; 2]);
        }
        done();
    }

    /// The same on a monitor that is without a bar by the settings, and there
    /// nothing keeps clear of one.
    #[test]
    fn a_monitor_without_a_bar_has_menus_of_its_own() {
        places::tell(vec!["eDP-1".into(), "HDMI-1".into()], "eDP-1");
        for pos in ["left", "right", "top"] {
            let mut st = at(pos);
            let mut s = crate::settings::current();
            s.set_cli("bar.outputs", "main").unwrap();
            crate::settings::install(s);
            st.notch.pop = Some(Pop::Clock);
            st.open.insert(super::super::POP);
            let on = |out: &str| bar::on_output(out, || (pop_at(&st, SCREEN, "clock", (300.0, 200.0)), dash(&st, SCREEN), closed(&st, SCREEN).2));
            let ((pop, dash, _), (far, far_dash, far_closed)) = (on("eDP-1"), on("HDMI-1"));
            assert!(pop.joined && !far.joined, "{pos}");
            assert_eq!(far_closed, 0.0, "{pos}: out of the edge of the screen");
            // As near its edge as it can be.
            let (gap, near) = match pos {
                "left" => (far.x, far_dash.x),
                "right" => (SCREEN.width as f32 - far.x - far.w, SCREEN.width as f32 - far_dash.x - far_dash.w),
                _ => (far.y, far_dash.y),
            };
            assert!((0.0..=16.0).contains(&gap) && (0.0..=16.0).contains(&near), "{pos}: {gap} {near}");
            assert!(far.x >= 0.0 && far.x + far.w <= SCREEN.width as f32 && dash.w > 0.0, "{pos}");
        }
        places::tell(Vec::new(), "");
        done();
    }

    /// The power menu and the tools hang from their icon with a click on it,
    /// and with the keyboard they are where they were.
    #[test]
    fn a_strip_hangs_from_its_icon_with_a_click() {
        for (pos, from, keys) in [("left", Side::Left, Spot::Across(Side::Right)), ("right", Side::Right, Spot::Across(Side::Left)), ("top", Side::Top, Spot::Top)] {
            let mut st = at(pos);
            for p in [Page::Power, Page::Tools] {
                super::super::update(&mut st, super::super::Act::Toggle(p));
                st.open.insert(super::super::NOTCH);
                assert_eq!(spot(&st, p), keys, "{pos}");
                assert!(!on_icon(&st) && !icon_at_end(&st, p));
                st.open.clear();
                super::super::update(&mut st, super::super::Act::Icon(p));
                st.open.insert(super::super::NOTCH);
                assert_eq!(spot(&st, p), Spot::Icon(from), "{pos}");
                let e = view(&st, SCREEN);
                let ui::Kind::Box { children, .. } = &e.kind else { panic!() };
                let shape = children[0].shape.as_ref().unwrap();
                assert!(shape.on_bar && shape.from == from && &*shape.page == p.name());
                let bar = if pos == "top" { super::super::BAR } else { st.pos.window() };
                let [_, hang] = bar::standing(bar, || hangs(&st, SCREEN));
                assert!(matches!(hang, Some(Hang { takes: Takes::Part(_), .. })), "{pos}");
                // Again closes it; on its way out it is the same one.
                assert!(matches!(super::super::update(&mut st, super::super::Act::Icon(p)).as_slice(), [Msg::Close(_)]));
                st.open.clear();
                assert_eq!(spot(&st, p), Spot::Icon(from), "{pos}");
            }
            assert_eq!(icon_at_end(&st, Page::Power), pos != "left", "{pos}");
            assert_ne!(spot(&st, Page::Widgets), Spot::Icon(from));
        }
        done();
    }

    /// On the bar itself, with its middle at its piece and no line there; and no
    /// closer to a corner than the joints and the round corner of an island
    /// need. One that is too tall is as tall as it may be, and scrolls.
    #[test]
    fn a_popup_hangs_from_the_bar() {
        for (pos, from) in [("left", Side::Left), ("right", Side::Right), ("top", Side::Top)] {
            let mut st = at(pos);
            st.topics.insert("sys", serde_json::json!({"battery": {"percent": 60, "status": "Discharging"}}));
            let bar = super::super::super::left_reserved();
            for (name, inside) in [("launcher", (300.0, 200.0)), ("battery", (300.0, 200.0)), ("power", (300.0, 200.0)), ("battery", (3000.0, 3000.0))] {
                let is = pop_at(&st, SCREEN, name, inside);
                let ((a, b), home) = is.along();
                let room = if pos == "top" { 1600.0 } else { 1000.0 };
                let case = format!("{pos} {name}: {is:?}");
                assert!(is.joined && is.from == from, "{case}");
                match from {
                    Side::Top => assert_eq!((is.y, is.home.y, is.home.h), (super::super::ZONE, super::super::ZONE, 0.0), "{case}"),
                    Side::Left => assert_eq!((is.x, is.home.x, is.home.w), (bar, bar, 0.0), "{case}"),
                    _ => assert_eq!((is.x + is.w, is.home.x, is.home.w), (1600.0 - bar, 1600.0 - bar, 0.0), "{case}"),
                }
                assert!(a >= union::CORNER && b <= room - union::CORNER, "{case}");
                let off = (a + b - home.0 - home.1) / 2.0;
                assert!(off.abs() <= 0.5 || a == union::CORNER || b == room - union::CORNER, "{case}: {off}");
                assert!(is.x >= 0.0 && is.y >= 0.0 && is.x + is.w <= 1600.0 && is.y + is.h <= 1000.0, "{case}");
            }
            let e = hung_pop(&st, SCREEN, Pop::Battery, ui::spacer(), (300.0, 200.0), false);
            let ui::Kind::Box { children, .. } = &e.kind else { panic!() };
            let s = &children[0].style;
            let lines = s.borders();
            assert_eq!((s.joint, s.radius.most()), (JOINT, WINDOW), "{pos}");
            let own = |side| match side {
                Side::Top => lines.top,
                Side::Left => lines.left,
                Side::Right => lines.right,
                Side::Bottom => lines.bottom,
            };
            assert_eq!(own(from), 0.0, "{pos}");
            assert_eq!(lines.top + lines.right + lines.bottom + lines.left, 3.0 * LINE, "{pos}");
            assert!(children[0].shape.as_ref().unwrap().on_bar);
            // Taller than there is room for.
            let e = hung_pop(&st, SCREEN, Pop::Battery, ui::spacer(), (300.0, 2000.0), false);
            let ui::Kind::Box { children, .. } = &e.kind else { panic!() };
            let ui::Kind::Box { children, .. } = &children[0].kind else { panic!() };
            assert!(matches!(children[0].kind, ui::Kind::Scroll { .. }), "{pos}");
        }
        done();
    }

    /// The tallest one there is, the clock on a day full of events: whole on a
    /// usual monitor, and on a low one it is as tall as it may be and scrolls.
    #[test]
    fn a_clock_full_of_events_scrolls_on_a_low_screen() {
        let day = chrono::Local::now().date_naive().and_hms_opt(12, 0, 0).unwrap().and_local_timezone(chrono::Local).earliest().unwrap().timestamp();
        let events: Vec<_> = (0..4).map(|i| serde_json::json!({"title": format!("{i}"), "from": day + 600 * i, "to": day + 600 * i + 300})).collect();
        for (pos, height, scrolls) in [("left", 1280, false), ("left", 900, false), ("left", 768, true), ("left", 720, true), ("top", 900, false), ("top", 768, true), ("top", 720, true)] {
            let mut st = at(pos);
            st.topics.insert("agenda", serde_json::json!(events));
            st.notch.pop = Some(Pop::Clock);
            st.open.insert(super::super::POP);
            let screen = Screen { width: 1366, height };
            let e = popup(&st, screen);
            let ui::Kind::Box { children, .. } = &e.kind else { panic!() };
            let (card, own) = (&children[0], Pop::Clock.size(&st, screen).1);
            let (y, h) = (card.style.margin.top, card.style.height.unwrap());
            let what = format!("{pos} on {height}: {own} in {y} {h}");
            assert!(own > 720.0, "{what}");
            let least = if pos == "top" { super::super::ZONE } else { union::CORNER };
            assert!(y >= least && y + h <= height as f32 - if pos == "top" { k::PAD } else { union::CORNER }, "{what}");
            let ui::Kind::Box { children, .. } = &card.kind else { panic!() };
            assert_eq!(matches!(children[0].kind, ui::Kind::Scroll { .. }), scrolls, "{what}");
            if let ui::Kind::Scroll { child, .. } = &children[0].kind {
                assert_eq!(child.style.height, Some(own), "all of it is there");
            }
        }
        done();
    }

    #[test]
    fn every_page_of_the_dashboard_fits_beside_the_bar() {
        // 16:10 at 125 %, 1080p at 100 and 125 %, and two small ones: the last
        // has less than what they like.
        for (width, height) in [(2048, 1280), (1920, 1080), (1536, 864), (1366, 768), (1280, 720)] {
            let screen = Screen { width, height };
            for pos in ["left", "right"] {
                let mut st = at(pos);
                st.topics.insert("rog", super::super::rog::sample(true));
                st.topics.insert("metrics", serde_json::json!({"disks": [{"mount": "/", "pct": 40.0}, {"mount": "/a", "pct": 40.0}],
                    "gpus": [{"name": "Radeon"}, {"name": "RTX"}], "fans": [{"name": "cpu"}, {"name": "gpu"}, {"name": "mid"}]}));
                for p in Page::DASH {
                    let room = room_of(&st, screen);
                    ROOM.set(room);
                    let (w, h) = room.size;
                    assert!(room.upright);
                    let (own, high) = ui::measure(p.view(&st, screen), w);
                    assert!(own <= w + 0.5 && high <= h + 0.5, "{} at {width}x{height}: {own}x{high} in {w}x{h}", p.name());
                }
                ROOM.set(ROOMY);
                let e = beside_bar(&st, screen, stands(&st).unwrap(), ui::spacer());
                let ui::Kind::Box { children, .. } = e.kind else { panic!() };
                let (m, s) = (children[0].style.margin, children[0].shape.clone().unwrap());
                let (x0, x1) = (m.left, m.left + children[0].style.width.unwrap());
                let bar = super::super::super::left_reserved();
                let from = if pos == "left" { x0 } else { width as f32 - x1 };
                assert_eq!(from, if super::super::side::joins(&st) { bar } else { bar + GAP });
                assert!(m.top >= 0.0 && m.top + children[0].style.height.unwrap() <= height as f32);
                assert_eq!(s.from, stands(&st).unwrap(), "and comes out of it");
            }
        }
        assert_eq!(room_of(&at("top"), Screen { width: 2048, height: 1280 }), ROOMY);
    }

    /// The tabs are the first row of the panel, whole on every screen and where
    /// they were whatever the page; the page has the rest, under them or, under a
    /// bar on top, at their left too. The panel is no closer to a corner than the
    /// joints of the bar need, and away from the dock.
    #[test]
    fn the_tabs_are_the_first_row_of_the_panel() {
        let screens = [(3840, 2160), (2560, 1600), (2048, 1280), (1920, 1080), (1600, 900), (1536, 864), (1440, 900), (1366, 768), (1280, 720)];
        for (width, height) in screens {
            let screen = Screen { width, height };
            let (sw, sh) = (width as f32, height as f32);
            for (pos, rog) in ["top", "left", "right"].into_iter().flat_map(|p| [(p, true), (p, false)]) {
                let mut st = at(pos);
                st.open.insert(super::super::NOTCH);
                st.topics.insert("rog", serde_json::json!({"available": rog}));
                let mut places = Vec::new();
                for p in tabs(&st) {
                    st.notch.page = Some(p);
                    let e = view(&st, screen);
                    let what = format!("{} {pos} on {width}x{height}", p.name());
                    let (x, y, w, h) = panel(&st, screen);
                    let ui::Kind::Box { children, .. } = &e.kind else { panic!() };
                    assert_eq!((children[0].style.width, children[0].style.height), (Some(w), Some(h)), "{what}");
                    if pos == "top" {
                        assert_eq!((y, h), (0.0, WIDE.1), "{what}");
                        assert!(x >= union::CORNER && x + w <= sw - union::CORNER, "{what}: {x} {w}");
                    } else {
                        assert!(y >= union::CORNER && y + h <= sh - union::CORNER, "{what}: {y} {h}");
                        assert!((y + h / 2.0 - sh / 2.0).abs() <= 0.5 && h == TALL.1.min(sh - 2.0 * union::CORNER), "{what}: {y} {h}");
                    }
                    let dock = 96.0;
                    assert!(match pos {
                        "top" => y + h <= sh - dock,
                        "left" => x + w <= sw - dock,
                        _ => x >= dock,
                    }, "{what}: {x} {y}");
                    let row = ui::locate(&e, sw, sh, TABS_KEY).unwrap();
                    let cells: Vec<_> = tabs(&st).into_iter().map(tab_key).chain(["notch-tabs-gear".to_owned()]).map(|c| ui::locate(&e, sw, sh, &c).unwrap()).collect();
                    for cell in &cells {
                        assert!(cell.2 >= size::MAIN && cell.3 == size::MAIN, "{what}: {cell:?}");
                        assert!(cell.0 >= row.0 && cell.1 == row.1 && cell.0 + cell.2 <= row.0 + row.2 + 0.01, "{what}: {cell:?} in {row:?}");
                    }
                    // Inside of the line and the air of the panel.
                    let (at, room) = (row.1 - y, room_of(&st, screen));
                    assert_eq!(at, if pos == "top" { AIR } else { AIR + LINE }, "{what}");
                    assert_eq!(row.0 + row.2, x + w - if pos == "right" { AIR } else { AIR + LINE }, "{what}");
                    assert_eq!((room.upright, room.corner.0 > 0.0), (pos != "top", pos == "top"), "{what}");
                    assert_eq!(row.2, if pos == "top" { TABS_W } else { 578.0 }, "{what}");
                    assert_eq!(room, super::room(), "{what}");
                    assert_eq!(room.size, if pos == "top" { ROOMY.size } else { (578.0, (sh - 144.0).min(637.0)) }, "{what}");
                    places.push(cells);
                }
                assert!(places.windows(2).all(|w| w[0] == w[1]), "{pos} on {width}x{height}: {places:?}");
            }
        }
        ROOM.set(ROOMY);
        done();
    }

    /// Between two tabs the page goes by and the tabs stay; from the launcher to
    /// the dashboard there is no window more.
    #[test]
    fn a_tab_is_a_change_of_the_page_alone() {
        let mut st = at("top");
        st.open.insert(super::super::NOTCH);
        let mut go = |p| {
            st.notch.page = p;
            let fx = effects(&mut st);
            assert!(!fx.iter().any(|e| matches!(e, Effect::WindowsChanged)));
            let mut all: Vec<_> = fx.into_iter().filter_map(|e| match e {
                Effect::Transition { window, transition } => Some((window.to_string(), transition)),
                _ => None,
            }).collect();
            assert!(all.len() == 1 && all[0].0 == super::super::NOTCH, "{all:?}");
            all.remove(0).1
        };
        go(Some(Page::Launcher));
        assert_eq!(go(Some(Page::Widgets)).group, None);
        let slide = go(Some(Page::Kanban));
        assert!(slide.group.as_deref() == Some(DASH) && slide.through && slide.label().starts_with("slide-from-right"), "{slide:?}");
        assert_eq!(go(Some(Page::Launcher)).group, None);
        done();
    }

    #[test]
    fn small_pages_come_out_across_from_a_side_bar() {
        for (pos, edge) in [("left", Side::Right), ("right", Side::Left)] {
            let st = at(pos);
            assert_eq!((spot(&st, Page::Power), spot(&st, Page::Tools)), (Spot::Across(edge), Spot::Across(edge)));
            assert_eq!(spot(&st, Page::Launcher), Spot::Top);
            let place = |past| {
                let e = from_edge(&st, SCREEN, edge, past, ui::spacer(), (80.0, 400.0), "power", Edges::ZERO);
                let ui::Kind::Box { children, .. } = e.kind else { panic!() };
                (children[0].style.margin.left, children[0].style.margin.top, children[0].style.joint)
            };
            // On the edge it has the joints of the notch; past something it floats.
            let (x, y, joint) = place(0.0);
            assert_eq!((x, y, joint), (if edge == Side::Right { 1520.0 } else { 0.0 }, 300.0, JOINT));
            let (x, _, joint) = place(72.0);
            assert_eq!((x, joint), (if edge == Side::Right { 1444.0 } else { 76.0 }, 0.0));
        }
        assert_eq!(spot(&at("top"), Page::Power), Spot::Top);
        assert_eq!(spot(&at("top"), Page::Widgets), Spot::Top);
    }

    #[test]
    fn the_notch_opens_from_the_edge_without_a_closed_one() {
        let home = |closed| {
            let e = open(SCREEN, Page::Launcher, ui::spacer(), (500.0, 300.0), closed, [false; 2]);
            let ui::Kind::Box { children, .. } = e.kind else { panic!() };
            children[0].shape.clone().unwrap().home
        };
        let none = home((800.0, bar::CLOSED.0, 0.0));
        assert_eq!((none.y, none.h, none.x + none.w / 2.0), (0.0, 0.0, 800.0));
        let there = home((700.0, bar::CLOSED.0, bar::CLOSED.1));
        assert_eq!((there.x + there.w / 2.0, there.w, there.h), (700.0, bar::CLOSED.0, bar::CLOSED.1));
    }
}
