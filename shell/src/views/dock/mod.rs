//! Our own dock, where the desktop has none (Hyprland; GNOME's is
//! Dash to Dock wearing the notch's shape, `modulos/dock.js` and
//! `estilo.css`: the measures here are the ones it has there). What it shows
//! is `services/hypr/dock.rs`'s `board`; the `dock.*` settings are the same.
//!
//! Its window is all of its edge and never changes size, so it can slide in
//! and out, change its icons and let one be carried; it takes the pointer
//! only where the dock is. The room it keeps from the windows and the push
//! that calls it are `services/hypr/dock/orilla.rs`'s.
//!
//! The shell calls these from the places every window has (`views/mod.rs`).

mod menu;
#[cfg(test)]
pub(super) mod tests;

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

use super::notch::union::{self, Part};
use super::notch::{contour, dock as place, frame, kit as k};
use super::{left_reserved, BarPos, Msg, State};
use crate::services::apps::{self, How};
use crate::services::hypr::dock::{self as service, orilla, App, Board, Win};
use crate::settings::{self as cfg, tr, Val};
use crate::theme;
use crate::ui::{self, tween, Align, Color, Cursor, Drag, DragPhase, Edge, Element, Font, KeyPress, Radius, Screen, ScrollDir, Side, Style, WindowKind, WindowSpec};

/// Its window, and the menu of an icon.
pub const WINDOW: &str = "dock";
pub const MENU: &str = "dock_menu";

/// Across its edge: room for the biggest icons, and for the name of one or one
/// that is carried beside it. A name is longer than it is tall.
const THICK: f32 = 164.0;
const THICK_SIDE: f32 = 320.0;
/// Around an icon: its tile. Over it, and under it, where its marks are.
const AROUND: f32 = 6.0;
const OVER: f32 = 10.0;
const UNDER: f32 = 14.0;
/// Between tiles, and at each side of a line.
const GAP: f32 = 4.0;
const LINE: f32 = 6.0;
/// The button that pins it: from the end, its size, to the line.
const PIN_AT: f32 = 18.0;
const PIN: f32 = 32.0;
const PIN_LINE: f32 = 10.0;
/// What of it takes the pointer on glass, as any control.
const REACH: f32 = 45.0;
/// After the last one.
const END: f32 = 10.0;
/// From the ends of its edge to the long one, and at least to the other: its
/// joints and their shadow.
const LONG_ENDS: f32 = 43.0;
/// The name of an icon is this far from it, once the pointer rests there. With
/// one in sight the next ones come at once.
const TIP: f32 = 10.0;
const TIP_AT: &str = "dock/tip";
const TIP_MS: u64 = 300;
const TIP_GONE: &str = "dock/tip-gone";
const TIP_GONE_MS: u64 = 120;
const SMALLEST: f32 = 16.0;
/// How far an app that asks for attention jumps, and for how long.
const HOP: f32 = 9.0;
const HOP_MS: u32 = 900;
const TILE_RADIUS: f32 = 15.0;

/// It slides in and out, and its things to another place.
const SLIDE_MS: u32 = 200;
const MOVE_MS: u32 = 200;
/// It comes out of another edge.
const COMES_MS: u32 = 240;
/// How it comes on glass, and how its name goes from one icon to the next.
const COMES: tween::Spring = tween::Spring { period: 0.40, damping: 0.82, after: 0 };
const NAMES: tween::Spring = tween::Spring { period: 0.26, damping: 0.9, after: 0 };
/// It stays this long after the pointer left.
const LEAVE: &str = "dock/leave";
const LEAVE_MS: u64 = 200;
/// The pointer moves this far before a press is a drag.
const SLOP: f32 = 5.0;

/// An icon in the hand.
#[derive(Clone, Debug)]
struct Carry {
    id: String,
    output: String,
    /// It is past `SLOP`.
    lifted: bool,
    pressed: (f32, f32),
    at: (f32, f32),
}

#[derive(Clone, Debug, Default)]
pub struct Model {
    /// The edge it was on for the two below: a dock that goes to another one
    /// is not told that the pointer left it.
    edge: Option<Side>,
    /// Outputs where it came out because it was called.
    out: BTreeSet<String>,
    /// The output whose dock has the pointer, and the tile.
    hover: Option<String>,
    over: Option<String>,
    /// The one with its name in sight.
    tip: Option<String>,
    carry: Option<Carry>,
    /// The press did it already (it brought the app, or it was a drag): the
    /// click that comes with its release is nothing.
    spent: bool,
    menu: Option<menu::Menu>,
    /// How it hid before it was pinned.
    before: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Act {
    /// `Msg::Arm("dock/…", ms)` went off.
    Timer(&'static str),
    /// The pointer came to the dock of an output, or left it.
    Hover(String, bool),
    /// And to a tile.
    Over(String, bool),
    /// The button that pins it.
    Pin,
    Click(String),
    /// Another window of it, whatever there is.
    New(String),
    Wheel(String, ScrollDir),
    Workspace(ScrollDir),
    Drag(String, String, Drag),
    Launcher,
    /// Its page in Ajustes.
    Settings,
    /// Its menu: the tile, the output, the middle of it along the edge.
    Menu(String, String, f32),
    Pick(menu::Pick),
    /// The pointer came to the menu, or left it.
    Inside(bool),
}

fn act(a: Act) -> Msg {
    Msg::Dock(a)
}

// ---------------------------------------------------------------- where and whether

fn on() -> bool {
    crate::services::dock::own() && cfg::with(|s| s.b("dock.enabled"))
}

pub fn side(st: &State) -> Side {
    place::side(st.pos, &cfg::with(|s| s.s("dock.position")))
}

fn thick(side: Side) -> f32 {
    if flat(side) { THICK } else { THICK_SIDE }
}

fn flat(side: Side) -> bool {
    matches!(side, Side::Top | Side::Bottom)
}

/// The outputs with a dock.
fn outputs(b: &Board) -> Vec<String> {
    if cfg::with(|s| s.b("dock.outputs")) {
        b.monitors.iter().map(|m| m.name.clone()).collect()
    } else {
        // The board may still have the one from before.
        let main = crate::services::places::main();
        vec![if b.monitors.iter().any(|m| m.name == main) { main } else { b.primary.clone() }]
    }
}

/// The pointer is on the dock of that output.
fn hovers(st: &State, output: &str) -> bool {
    let m = &st.notch.own_dock;
    m.edge == Some(side(st)) && m.hover.as_deref() == Some(output)
}

/// It came out there because it was called.
fn called(st: &State, output: &str) -> bool {
    let m = &st.notch.own_dock;
    m.edge == Some(side(st)) && m.out.contains(output)
}

/// It is called there now.
fn call(st: &mut State, output: &str) {
    let edge = Some(side(st));
    let m = &mut st.notch.own_dock;
    if m.edge != edge {
        (m.edge, m.hover, m.over, m.tip) = (edge, None, None, None);
        m.out.clear();
    }
    m.out.insert(output.to_owned());
}

fn hides() -> String {
    cfg::with(|s| s.s("dock.hide"))
}

/// It is on screen in that output, or on its way in.
fn shown(st: &State, b: &Board, output: &str) -> bool {
    let m = &st.notch.own_dock;
    let hide = hides();
    if hide == "never" {
        return true;
    }
    // Something of the bar comes out of the same edge.
    if place::quiet(st) {
        return false;
    }
    let held = m.menu.as_ref().is_some_and(|x| x.output == output) || m.carry.as_ref().is_some_and(|c| c.output == output);
    held || called(st, output) || hovers(st, output) || hide == "covered" && !covered(st, b, output)
}

/// The monitor called that, as the views get it.
fn screen_of(b: &Board, output: &str) -> Option<Screen> {
    let unit = unit(b, output);
    b.monitors.iter().find(|m| m.name == output).map(|m| Screen { width: (m.size.0 / unit) as u32, height: (m.size.1 / unit) as u32 })
}

/// How many pixels of the compositor is one of the views there: more with
/// bigger text.
fn unit(b: &Board, output: &str) -> f32 {
    b.monitors.iter().find(|m| m.name == output).map_or(1.0, |m| ui::scale::text_in(m.size))
}

/// How deep the dock of an output is: with too many icons, less than what was
/// asked for.
fn depth(st: &State, b: &Board, output: &str) -> f32 {
    screen_of(b, output).map_or_else(|| deep(size()), |s| plan(st, b, s, None).deep)
}

/// A window is where it goes.
fn covered(st: &State, b: &Board, output: &str) -> bool {
    let Some((mon, screen)) = b.monitors.iter().find(|m| m.name == output).zip(screen_of(b, output)) else { return false };
    let p = plan(st, b, screen, None);
    let side = side(st);
    let (w, h) = mon.size;
    let [start, len, deep] = [p.start, p.len, p.deep].map(|v| v * unit(b, output));
    let own = match side {
        Side::Bottom => (start, h - deep, len, deep),
        Side::Top => (start, 0.0, len, deep),
        Side::Left => (0.0, start, deep, len),
        Side::Right => (w - deep, start, deep, len),
    };
    mon.windows.iter().any(|r| r[0] < own.0 + own.2 && r[0] + r[2] > own.0 && r[1] < own.1 + own.3 && r[1] + r[3] > own.1)
}

/// What it takes of `at` on an output (`notch::dock::room`): what comes out
/// there keeps clear of it.
pub fn room(st: &State, at: Side, output: &str) -> f32 {
    if !on() || side(st) != at {
        return 0.0;
    }
    let b = service::board();
    // Without a name (the tests): wherever there is one.
    let there = outputs(&b).into_iter().find(|o| output.is_empty() || o == output);
    there.filter(|o| shown(st, &b, o)).map_or(0.0, |o| depth(st, &b, &o))
}

/// What the compositor does for it: the room it keeps, and where it feels a
/// push.
fn tell_edge(st: &State, there: bool) {
    let mut want = orilla::Want { edge: side(st), push: cfg::with(|s| s.b("dock.push")), ..Default::default() };
    if there {
        let b = service::board();
        let (fixed, quiet) = (hides() == "never", place::quiet(st));
        for o in outputs(&b) {
            if fixed {
                let deep = (depth(st, &b, &o) * unit(&b, &o)) as u32;
                want.room.insert(o, deep);
            } else if !quiet && !shown(st, &b, &o) {
                if service::beyond(&b.monitors, &o, want.edge) {
                    want.open.insert(o.clone());
                }
                want.feel.insert(o);
            }
        }
    }
    orilla::set(want);
}

/// The windows of it that are up. `bar`: so is the bar.
pub fn windows(st: &State, bar: bool) -> Vec<WindowSpec> {
    let there = bar && on();
    if crate::services::dock::own() {
        service::follow();
        tell_edge(st, there);
    }
    if !there {
        return Vec::new();
    }
    let edge = match side(st) {
        Side::Left => Edge::Left,
        Side::Right => Edge::Right,
        Side::Top => Edge::Top,
        Side::Bottom => Edge::Bottom,
    };
    let mut all = vec![WindowSpec { name: WINDOW.into(), kind: WindowKind::Dock { edge, thickness: thick(side(st)) as u32, zone: 0, start: 0 } }];
    if st.notch.own_dock.menu.is_some() {
        all.push(WindowSpec { name: MENU.into(), kind: WindowKind::Overlay { rect: None, close_on_outside: true, click_through: false } });
    }
    all
}

// ---------------------------------------------------------------- what is in it

/// An app of the dock: pinned, open or both.
#[derive(Clone, Debug, Default)]
struct Item {
    id: String,
    name: String,
    icon: Option<String>,
    pinned: bool,
    app: Option<App>,
}

/// The pinned ones in order and the others that are open. While one is
/// carried, as they would be if it were let go there.
fn items(b: &Board, pins: &[String]) -> Vec<Item> {
    let index = apps::index();
    let find = |id: &str| index.as_ref()?.apps.iter().find(|a| a.entry.id == *id).map(|a| (a.entry.name.clone(), a.icon.clone()));
    let open = |id: &str| b.apps.iter().find(|a| a.id == id).cloned();
    let mut all: Vec<Item> = pins
        .iter()
        .filter_map(|id| {
            let app = open(id);
            let (name, icon) = match (&app, find(id)) {
                (_, Some(known)) => known,
                (Some(a), None) => (a.name.clone(), a.icon.clone()),
                // It is not installed any more.
                _ => return None,
            };
            Some(Item { id: id.clone(), name, icon, pinned: true, app })
        })
        .collect();
    if cfg::with(|s| s.b("dock.running")) {
        let more = b.apps.iter().filter(|a| !pins.contains(&a.id));
        all.extend(more.map(|a| Item { id: a.id.clone(), name: a.name.clone(), icon: a.icon.clone(), pinned: false, app: Some(a.clone()) }));
    }
    all
}

#[derive(Clone, Debug)]
enum What {
    Pin,
    Line,
    App(Item),
    Drive(service::Drive),
    Trash(service::Trash),
    Launcher,
}

#[derive(Clone, Debug)]
struct Cell {
    /// Its name: what glides keeps it.
    key: String,
    what: What,
    /// Where it starts along the dock, and how long it is.
    at: f32,
    long: f32,
}

/// The dock laid out along its edge (logical px).
#[derive(Clone, Debug)]
struct Plan {
    cells: Vec<Cell>,
    icon: f32,
    /// Where its box starts along the edge, how long and how deep it is.
    start: f32,
    len: f32,
    deep: f32,
}

fn size() -> f32 {
    cfg::with(|s| s.get("dock.icon_size").as_float().unwrap_or(40.0)) as f32
}
/// Icon, tile and marks.
fn deep(icon: f32) -> f32 {
    OVER + tile(icon) + UNDER
}
fn tile(icon: f32) -> f32 {
    icon + 2.0 * AROUND
}

/// What the bar leaves of the edge: from, how long.
fn span(st: &State, side: Side, screen: Screen) -> (f32, f32) {
    let (w, h) = (screen.width as f32, screen.height as f32);
    match (flat(side), st.pos) {
        (true, BarPos::Left) => (left_reserved(), w - left_reserved()),
        (true, BarPos::Right) => (0.0, w - left_reserved()),
        (true, _) => (0.0, w),
        (false, BarPos::Top) => (super::notch::ZONE, h - super::notch::ZONE),
        (false, _) => (0.0, h),
    }
}

/// `order`: the pinned ones, if not `dock.pinned`.
fn plan(st: &State, b: &Board, screen: Screen, order: Option<&[String]>) -> Plan {
    let pins = order.map_or_else(service::pins, <[String]>::to_vec);
    let all = items(b, &pins);
    let (long, launcher) = cfg::with(|s| (s.s("dock.length") == "edge", s.b("dock.launcher")));
    let (from, whole) = span(st, side(st), screen);
    let room = whole - 2.0 * LONG_ENDS;
    // As big as they fit, by the slider's steps.
    let mut icon = size();
    loop {
        let p = lay(&all, b, icon, launcher, long.then_some(room));
        if p.len <= room && (!long || !tight(&p)) || icon <= SMALLEST {
            let start = ui::whole(from + (whole - p.len) / 2.0);
            return Plan { start, ..p };
        }
        icon = (icon - 4.0).max(SMALLEST);
    }
}

/// In the long one: the middle ran into an end.
fn tight(p: &Plan) -> bool {
    p.cells.windows(2).any(|w| w[1].at < w[0].at + w[0].long)
}

fn lay(all: &[Item], b: &Board, icon: f32, launcher: bool, long: Option<f32>) -> Plan {
    let t = tile(icon);
    let mut cells = vec![
        Cell { key: "pin".into(), what: What::Pin, at: PIN_AT, long: PIN },
        Cell { key: "line-pin".into(), what: What::Line, at: PIN_AT + PIN + PIN_LINE, long: 1.0 },
    ];
    let head = PIN_AT + PIN + PIN_LINE + 1.0 + LINE;
    // The run in the middle, from 0.
    let mut run: Vec<Cell> = Vec::new();
    let end = |run: &[Cell]| run.last().map_or(0.0, |c| c.at + c.long);
    let line = |run: &mut Vec<Cell>, key: &str| {
        if !run.is_empty() {
            let at = end(run) + LINE;
            run.push(Cell { key: key.into(), what: What::Line, at, long: 1.0 });
        }
    };
    let put = |run: &mut Vec<Cell>, key: String, what: What| {
        let gap = match run.last() {
            None => 0.0,
            Some(Cell { what: What::Line, .. }) => LINE,
            Some(_) => GAP,
        };
        let at = end(run) + gap;
        run.push(Cell { key, what, at, long: t });
    };
    for i in all.iter().filter(|i| i.pinned) {
        put(&mut run, i.id.clone(), What::App(i.clone()));
    }
    let more = all.iter().any(|i| !i.pinned) || !b.drives.is_empty() || b.trash.is_some();
    if more {
        line(&mut run, "line-open");
    }
    for i in all.iter().filter(|i| !i.pinned) {
        put(&mut run, i.id.clone(), What::App(i.clone()));
    }
    for d in &b.drives {
        put(&mut run, d.path.clone(), What::Drive(d.clone()));
    }
    if let Some(tr) = &b.trash {
        put(&mut run, "trash".into(), What::Trash(tr.clone()));
    }
    let run_len = end(&run);
    let tail = if launcher { GAP + t } else { 0.0 };
    let (at, len) = match long {
        Some(len) => {
            let last = len - END - tail;
            (ui::whole(head + (last - head - run_len) / 2.0), len)
        }
        None => (head, head + run_len + tail + END),
    };
    cells.extend(run.into_iter().map(|c| Cell { at: at + c.at, ..c }));
    if launcher {
        cells.push(Cell { key: "launcher".into(), what: What::Launcher, at: len - END - t, long: t });
    }
    Plan { cells, icon, start: 0.0, len, deep: deep(icon) }
}

/// The pinned ones if what is carried were let go now. None: as they are.
fn landing(st: &State, b: &Board, screen: Screen) -> Option<Vec<String>> {
    let c = st.notch.own_dock.carry.as_ref().filter(|c| c.lifted)?;
    let side = side(st);
    let (along, across) = split(side, c.at);
    let still = plan(st, b, screen, None);
    // Far from it, it goes back.
    let out = match side {
        Side::Bottom | Side::Right => thick(side) - across,
        _ => across,
    };
    let near = still.deep + 40.0;
    if out > near || along < still.start - 40.0 || along > still.start + still.len + 40.0 {
        return None;
    }
    let pins = service::pins();
    let shown: Vec<&Cell> = still.cells.iter().filter(|x| matches!(&x.what, What::App(i) if i.pinned && i.id != c.id)).collect();
    let middle = |x: &Cell| still.start + x.at + x.long / 2.0;
    let at = shown.iter().filter(|x| middle(x) < along).count();
    let pinned = pins.contains(&c.id);
    // One that is only open and stays among the open ones.
    let past = shown.last().map_or(still.start, |x| still.start + x.at + x.long + LINE);
    if !pinned && along > past {
        return None;
    }
    // Among all of them, also the ones that are not installed.
    let to = match shown.get(at) {
        Some(x) => pins.iter().filter(|p| **p != c.id).position(|p| *p == x.key).unwrap_or(usize::MAX),
        None => usize::MAX,
    };
    Some(service::placed(pins, &c.id, Some(to)))
}

/// Along the edge and across it, from the corner of its window.
fn split(side: Side, (x, y): (f32, f32)) -> (f32, f32) {
    if flat(side) { (x, y) } else { (y, x) }
}

// ---------------------------------------------------------------- drawing

/// None: not a window of the dock.
pub fn view(st: &State, window: &str, screen: Screen) -> Option<Element<Msg>> {
    match window {
        WINDOW => Some(draw(st, screen)),
        MENU => Some(menu::view(st, screen)),
        _ => None,
    }
}

/// `e` at that place of the edge: `along` it and `across`, from the corner
/// of the window or the box.
fn at(side: Side, e: Element<Msg>, along: f32, across: f32) -> Element<Msg> {
    let (x, y) = split(side, (along, across));
    e.halign(Align::Start).valign(Align::Start).with(|s| (s.margin.left, s.margin.top) = (x, y))
}

/// A box that long and that deep.
fn boxed(side: Side, s: &mut Style, long: f32, deep: f32) {
    let (w, h) = split(side, (long, deep));
    (s.width, s.height) = (Some(w), Some(h));
}

fn draw(st: &State, screen: Screen) -> Element<Msg> {
    let output = super::notch::bar::output();
    let b = service::board();
    tell_edge(st, true);
    let nothing = || ui::overlay(vec![]);
    if !output.is_empty() && !outputs(&b).contains(&output) {
        return nothing();
    }
    let side = side(st);
    // The screen it is on; its window is only as deep as `THICK`.
    let order = landing(st, &b, screen);
    let p = plan(st, &b, screen, order.as_deref());
    let glide = |what: &str, to: f32, ms: u32| tween::value(&format!("{WINDOW}/{what}@{output}"), to, ms);
    let there = shown(st, &b, &output);
    if there && moved(&output, side) {
        tween::glide(&format!("{WINDOW}/out@{output}"), 0.0, 1.0, COMES_MS);
    }
    // On glass it comes as something with weight, and is gone as before.
    let out = if theme::is_glass() && there { tween::spring(&format!("{WINDOW}/out@{output}"), 1.0, COMES, 0.004) } else { glide("out", f32::from(u8::from(there)), SLIDE_MS) };
    if out <= 0.0 {
        return nothing();
    }
    let hidden = (1.0 - out) * (p.deep + SHADOW);
    let (start, len) = (glide("start", p.start, MOVE_MS), glide("len", p.len, MOVE_MS));
    // Black as far as its menu needs, which comes out of it: ahead of it on its
    // way out, and until it is gone.
    let edge = if flat(side) { screen.width } else { screen.height } as f32;
    let past = menu::part(st, screen, &output).map(|m| beyond(span(st, side, screen), edge, (p.start, p.start + p.len), m));
    let (to, ms) = past.map_or(([0.0; 2], k::MS), |past| (past, k::MS / 2));
    let [before, after] = [glide("before", to[0], ms), glide("after", to[1], ms)];
    // It grows by whole pixels to that side, or its icons would tremble as it does: they stand
    // where they were, from a box that starts somewhere else in each frame.
    let before = if theme::is_glass() { ui::scale::whole(start) - ui::scale::whole(start - before) } else { before };
    let m = &st.notch.own_dock;
    let carried = m.carry.as_ref().filter(|c| c.lifted && c.output == output);

    let mut parts: Vec<Element<Msg>> = Vec::new();
    for c in &p.cells {
        let along = before + glide(&format!("at/{}", c.key), c.at, MOVE_MS);
        let face = cell(st, &p, c, side, &output, carried);
        // As far from the inner side whichever it is.
        let across = |own: f32, from: f32| if matches!(side, Side::Left | Side::Top) { p.deep - from - own } else { from };
        let e = match &c.what {
            What::Pin if theme::is_glass() => at(side, face, along - (REACH - PIN) / 2.0, across(REACH, (p.deep - REACH) / 2.0)),
            What::Pin => at(side, face, along, across(PIN, (p.deep - PIN) / 2.0)),
            What::Line => at(side, face, along, across(p.icon, OVER + AROUND)),
            // All of the dock across is its own.
            _ => at(side, face, along, 0.0),
        };
        let there = comes(&output, &c.key);
        parts.push(if there < 1.0 { e.with(|s| s.opacity = there) } else { e }.key(format!("dock/{}", c.key)));
    }
    seen(&output, &p);
    let key = output.clone();
    let shadows = contour::of_dock(WINDOW, &output, side, own(&p, side, screen), screen);
    let mut card = ui::overlay(parts)
        .with(|s| {
            boxed(side, s, before + len + after, p.deep);
            s.fill(k::surface());
            let round = |a: Side, b: Side| if a == side || b == side { 0.0 } else { frame::RADIUS.min(p.deep - frame::JOINT) };
            s.radius = Radius {
                tl: round(Side::Top, Side::Left),
                tr: round(Side::Top, Side::Right),
                br: round(Side::Bottom, Side::Right),
                bl: round(Side::Bottom, Side::Left),
            };
            s.joint = frame::JOINT;
            s.shadows = shadows;
            s.color = Some(k::text());
            s.font = Some(Font::Condensed);
            s.font_size = Some(k::BODY);
        })
        .key("dock/box")
        .on_hover(move |on| act(Act::Hover(key.clone(), on)));
    if cfg::with(|s| s.s("dock.wheel") == "workspaces") {
        card = card.on_scroll(|d| act(Act::Workspace(d)));
    }
    let across = match side {
        Side::Bottom | Side::Right => thick(side) - p.deep + hidden,
        _ => -hidden,
    };
    // Out of the window as big as it is: squeezed into what is left of it, its
    // icons would be drawn again at each size on the way.
    let card = at(side, card, start - before, across).with(|s| match side {
        Side::Bottom => s.margin.bottom = -hidden,
        Side::Right => s.margin.right = -hidden,
        _ => {}
    });
    let mut all = vec![card];
    if let Some(c) = carried {
        all.push(in_hand(&p, c, side, &b));
    } else if let Some(e) = hovers(st, &output).then(|| tip(m, &p, side, &output, screen)).flatten() {
        all.push(e);
    }
    ui::overlay(all)
}

/// Its box on the screen, where it goes.
fn own(p: &Plan, side: Side, screen: Screen) -> [f32; 4] {
    match side {
        Side::Bottom => [p.start, screen.height as f32 - p.deep, p.len, p.deep],
        Side::Top => [p.start, 0.0, p.len, p.deep],
        Side::Left => [0.0, p.start, p.deep, p.len],
        Side::Right => [screen.width as f32 - p.deep, p.start, p.deep, p.len],
    }
}

/// How much longer the dock is at each end for a `menu` that comes out of it:
/// it is the only island of what the bar leaves of its edge, which is `long`.
/// Up to a corner of the screen its round one is out of sight; the bar is not
/// covered.
fn beyond((from, room): (f32, f32), long: f32, dock: Part, menu: Part) -> [f32; 2] {
    let on = |p: Part| (p.0 - from, p.1 - from);
    let (dock, black) = (on(dock), union::black(&[on(dock)], on(menu), room));
    let hidden = |bar: bool| if bar { 0.0 } else { frame::RADIUS + frame::JOINT };
    let start = if black.0 <= 0.0 { -hidden(from > 0.0) } else { black.0 };
    let end = if black.1 >= room { room + hidden(from + room < long) } else { black.1 };
    [(dock.0 - start).max(0.0), (end - dock.1).max(0.0)]
}

/// The name of the icon under the pointer, out of the dock over it.
fn tip(m: &Model, p: &Plan, side: Side, output: &str, screen: Screen) -> Option<Element<Msg>> {
    let on = m.tip.as_ref().filter(|_| m.menu.is_none())?;
    let c = p.cells.iter().find(|c| c.key == *on)?;
    let name = match &c.what {
        What::Pin => {
            if hides() == "never" { tr("Soltar", "Unpin") } else { tr("Fijar", "Pin") }.to_owned()
        }
        What::Line => return None,
        What::App(i) => i.name.clone(),
        What::Drive(d) => d.name.clone(),
        What::Trash(_) => tr("Papelera", "Trash").to_owned(),
        What::Launcher => tr("Apps", "Apps").to_owned(),
    };
    let e = ui::text_with(name, ui::Ellipsize::End, false, None).with(|s| {
        s.font = Some(Font::Condensed);
        s.font_size = Some(13.0);
        s.font_weight = Some(ui::FontWeight::Bold);
        s.color = Some(k::text());
        s.fill(k::surface_thin());
        s.border_width = 1.0;
        s.border_color = Some(k::line());
        s.radius = Radius::all(11.0);
        s.padding = ui::Edges::vh(6.0, 10.0);
        s.max_width = Some(if flat(side) { 320.0 } else { thick(side) - p.deep - TIP });
        s.opacity = tween::value(&format!("{WINDOW}/tip@{output}"), 1.0, 120);
    });
    let (w, h) = ui::size_of(&e, screen.width as f32, screen.height as f32);
    let (long, short) = split(side, (w, h));
    let most = if flat(side) { screen.width } else { screen.height } as f32;
    let middle = p.start + c.at + c.long / 2.0;
    // On glass it is one that slides. It has just come: it is there.
    let slides = format!("{WINDOW}/tip-at@{output}");
    let middle = match theme::is_glass() {
        true if tween::shown(&format!("{WINDOW}/tip@{output}")).is_some_and(|t| t <= 0.0) => tween::value(&slides, middle, 0),
        true => tween::spring(&slides, middle, NAMES, 0.75),
        false => middle,
    };
    let along = ui::whole((middle - long / 2.0).clamp(0.0, (most - long).max(0.0)));
    let across = match side {
        Side::Bottom | Side::Right => thick(side) - p.deep - TIP - short,
        _ => p.deep + TIP,
    };
    Some(at(side, e, along, across).key("dock/name").untouched())
}
thread_local! {
    /// The edge each dock was last drawn on.
    static EDGES: RefCell<HashMap<String, Side>> = RefCell::new(HashMap::new());
    /// What each dock has on it: something new fades in.
    static SEEN: RefCell<HashMap<String, BTreeSet<String>>> = RefCell::new(HashMap::new());
}
/// It was on another edge until now.
fn moved(output: &str, side: Side) -> bool {
    EDGES.with_borrow_mut(|e| e.insert(output.to_owned(), side)).is_some_and(|was| was != side)
}
/// How much of it shows.
fn comes(output: &str, key: &str) -> f32 {
    let name = format!("{WINDOW}/in/{key}@{output}");
    if SEEN.with_borrow(|s| s.get(output).is_some_and(|s| !s.contains(key))) {
        tween::glide(&name, 0.0, 1.0, MOVE_MS);
    }
    tween::value(&name, 1.0, MOVE_MS)
}
fn seen(output: &str, p: &Plan) {
    SEEN.with_borrow_mut(|s| s.insert(output.to_owned(), p.cells.iter().map(|c| c.key.clone()).collect()));
}
/// Past it, its shadow.
const SHADOW: f32 = 10.0;

fn picture(icon: Option<&str>, size: f32) -> Element<Msg> {
    let e = match icon {
        Some(file) => ui::image(file, false),
        None => k::glyph(k::g::APP_WINDOW, size * 0.8),
    };
    e.halign(Align::Center).valign(Align::Center).with(|s| (s.width, s.height) = (Some(size), Some(size)))
}

/// The icon under the pointer, where the pointer is but never out of the
/// window.
fn in_hand(p: &Plan, c: &Carry, side: Side, b: &Board) -> Element<Msg> {
    let icon = items(b, &service::pins()).into_iter().find(|i| i.id == c.id).and_then(|i| i.icon);
    let (along, across) = split(side, c.at);
    let half = p.icon / 2.0;
    let across = across.clamp(half, thick(side) - half);
    at(side, picture(icon.as_deref(), p.icon), along - half, across - half).untouched()
}

fn cell(st: &State, p: &Plan, c: &Cell, side: Side, output: &str, carried: Option<&Carry>) -> Element<Msg> {
    let (m, near) = (&st.notch.own_dock, hovers(st, output));
    match &c.what {
        What::Line => ui::row(vec![]).with(|s| {
            boxed(side, s, 1.0, p.icon);
            s.background = Some(k::line());
            if c.key == "line-pin" {
                s.opacity = pin_seen(st, output);
            }
        }),
        What::Pin => pin(st, output),
        What::Launcher => {
            reach(m, near, p, c, side, dots(p.icon), None, 0.0).on_click(act(Act::Launcher)).on_right_click(act(Act::Settings))
        }
        What::Drive(d) => {
            let path = d.path.clone();
            let e = reach(m, near, p, c, side, picture(d.icon.as_deref(), p.icon), None, 0.0);
            menued(e.on_click(act(Act::Click(path.clone()))), path, output, p, c)
        }
        What::Trash(t) => {
            let e = reach(m, near, p, c, side, picture(t.icon.as_deref(), p.icon), None, 0.0);
            menued(e.on_click(act(Act::Click(c.key.clone()))), c.key.clone(), output, p, c)
        }
        What::App(i) => {
            if carried.is_some_and(|x| x.id == i.id) {
                // Its place, while the pointer has it.
                return reach(m, near, p, c, side, ui::row(vec![]), None, 0.0);
            }
            let marks = i.app.as_ref().filter(|a| !a.windows.is_empty()).map(|a| indicator(a, p.icon, side));
            let mut face = picture(i.icon.as_deref(), p.icon);
            if let Some(n) = badge(waiting(st, &i.id), p.icon) {
                face = ui::overlay(vec![face, n]).with(|s| (s.width, s.height) = (Some(tile(p.icon)), Some(tile(p.icon))));
            }
            let mut e = reach(m, near, p, c, side, face, marks, hop(i, output));
            let id = i.id.clone();
            if cfg::with(|s| s.s("dock.wheel") == "windows") {
                let id = id.clone();
                e = e.on_scroll(move |d| act(Act::Wheel(id.clone(), d)));
            }
            let (grip, out) = (id.clone(), output.to_owned());
            let e = e
                .on_click(act(Act::Click(id.clone())))
                .on_middle_click(act(Act::New(id.clone())))
                .on_drag(move |d| act(Act::Drag(grip.clone(), out.clone(), d)));
            let e = if carried.is_some() { e.cursor(Cursor::Grabbing) } else { e };
            menued(e, id, output, p, c)
        }
    }
}

fn menued(e: Element<Msg>, id: String, output: &str, p: &Plan, c: &Cell) -> Element<Msg> {
    let middle = p.start + c.at + c.long / 2.0;
    e.on_right_click(act(Act::Menu(id, output.to_owned(), middle)))
}

/// What reacts of a tile: all of the dock across it, to the edge of the
/// screen, and half of the way to the next ones. `marks` are on its outer side.
/// `hop`: how far from its place it is, into the screen.
#[allow(clippy::too_many_arguments)]
fn reach(m: &Model, near: bool, p: &Plan, c: &Cell, side: Side, face: Element<Msg>, marks: Option<Element<Msg>>, hop: f32) -> Element<Msg> {
    let lit = near && m.over.as_deref() == Some(&*c.key) && m.carry.as_ref().is_none_or(|x| !x.lifted) || m.menu.as_ref().is_some_and(|x| x.id == c.key);
    let t = c.long;
    let mut inside = vec![face.halign(Align::Center).valign(Align::Center)];
    inside.extend(marks);
    let tile = ui::overlay(inside).with(|s| {
        (s.width, s.height) = (Some(t), Some(t));
        s.radius = Radius::all(TILE_RADIUS.min(t / 2.0));
        s.background = Some(if lit { lights() } else { Color::TRANSPARENT });
    });
    let inner = if matches!(side, Side::Left | Side::Top) { p.deep - OVER - t + hop } else { OVER - hop };
    let key = c.key.clone();
    ui::overlay(vec![at(side, tile, 0.0, inner)]).with(|s| boxed(side, s, t, p.deep)).on_hover(move |on| act(Act::Over(key.clone(), on)))
}

/// Under an icon that has the pointer.
fn lights() -> Color {
    if theme::is_glass() { k::common() } else { k::pane() }
}

/// The notices of an app that are still in the list.
fn waiting(st: &State, id: &str) -> usize {
    let all = st.topic("notifications")["notifications"].as_array();
    all.into_iter().flatten().filter(|n| n["app_id"] == id).count()
}

/// How many, on the corner of its icon.
fn badge(n: usize, icon: f32) -> Option<Element<Msg>> {
    let high = (icon * 0.42).clamp(14.0, 20.0);
    let text = if n > 9 { "9+".to_owned() } else { n.to_string() };
    let e = ui::text(text).halign(Align::End).valign(Align::Start).with(|s| {
        (s.height, s.min_width) = (Some(high), Some(high));
        s.radius = Radius::all(high / 2.0);
        s.padding = ui::Edges::vh(0.0, high * 0.22);
        s.background = Some(k::alarm());
        s.color = Some(k::bg());
        s.font_size = Some(high * 0.68);
        s.font_weight = Some(ui::FontWeight::Bold);
    });
    (n > 0).then_some(e)
}

/// An app that asks for attention jumps twice as it does, into the screen.
fn hop(i: &Item, output: &str) -> f32 {
    let calls: u64 = i.app.iter().flat_map(|a| &a.windows).filter(|w| w.calls).fold(0, |all, w| all ^ w.address);
    let t = tween::anew(&format!("{WINDOW}/hop/{}@{output}", i.id), calls, HOP_MS);
    if calls == 0 { 0.0 } else { hopped(t) }
}
fn hopped(t: f32) -> f32 {
    HOP * (1.0 - 0.45 * t) * (t * std::f32::consts::TAU).sin().abs()
}

/// A mark of that ink, `r` round.
fn inked(ink: Color, r: f32) -> Element<Msg> {
    if theme::is_glass() { return super::notch::rec::mark_of(ink, r) }
    ui::row(vec![]).with(|s| (s.radius, s.background) = (Radius::all(r), Some(ink)))
}

/// The marks of an open app, one for each window: on the outer side of its
/// tile. The app in use has them in the accent, the one that asked for
/// attention in red until it is looked at.
fn indicator(a: &App, icon: f32, side: Side) -> Element<Msg> {
    let color = match () {
        _ if a.focused() => if theme::is_glass() { k::accent_ink() } else { k::accent() },
        _ if a.calls() => k::alarm(),
        _ => if theme::is_glass() { k::text() } else { k::text3() },
    };
    let n = a.windows.len().clamp(1, 4);
    let bit = |long: f32, thick: f32| {
        // (One that calls is seen and not read: as an ink on glass that red asked for a shade around it.)
        let e = if color == k::alarm() { ui::row(vec![]).with(|s| (s.radius, s.background) = (Radius::all(thick / 2.0), Some(color))) } else { inked(color, thick / 2.0) };
        e.with(|s| boxed(side, s, long, thick))
    };
    let (bits, gap): (Vec<Element<Msg>>, f32) = match cfg::with(|s| s.s("dock.indicator")).as_str() {
        "dots" => ((0..n).map(|_| bit(4.0, 4.0)).collect(), 2.0),
        "line" => (vec![bit(tile(icon), 2.0)], 0.0),
        _ => {
            let long = if n == 1 { 14.0 } else { ((22.0 - 3.0 * (n - 1) as f32) / n as f32).max(4.0) };
            ((0..n).map(|_| bit(long, 4.0)).collect(), 3.0)
        }
    };
    let e = if flat(side) { ui::row(bits) } else { ui::column(bits) }.spacing(gap);
    match side {
        Side::Bottom => e.halign(Align::Center).valign(Align::End),
        Side::Top => e.halign(Align::Center).valign(Align::Start),
        Side::Left => e.halign(Align::Start).valign(Align::Center),
        Side::Right => e.halign(Align::End).valign(Align::Center),
    }
}

/// The nine dots of the launcher, as big as GNOME's in an icon that size.
fn dots(icon: f32) -> Element<Msg> {
    let (dot, gap) = (icon * 0.133, icon * 0.122);
    let one = || inked(k::text(), dot / 2.0).with(|s| (s.width, s.height) = (Some(dot), Some(dot)));
    ui::column((0..3).map(|_| ui::row((0..3).map(|_| one()).collect()).spacing(gap)).collect()).spacing(gap)
}

/// How much of the button that pins it shows: a dock that is there by itself
/// has it with the pointer on it.
fn pin_seen(st: &State, output: &str) -> f32 {
    let near = hides() == "never" || called(st, output) || hovers(st, output) || output.is_empty();
    tween::value(&format!("{WINDOW}/pin-seen@{output}"), f32::from(u8::from(near)), 160)
}

/// The button that keeps it there. Loose it lies on its side.
fn pin(st: &State, output: &str) -> Element<Msg> {
    let fixed = hides() == "never";
    let turn = tween::value(&format!("{WINDOW}/pin"), if fixed { 0.0 } else { 45.0 }, 200);
    let glyph = ui::rotated_text(k::g::PUSH_PIN, turn).halign(Align::Center).valign(Align::Center).with(|s| {
        s.font = Some(Font::Phosphor);
        s.font_size = Some(16.0);
    });
    let fill = |c| Style { background: Some(c), ..Style::new() };
    let e = ui::overlay(vec![glyph]).with(|s| {
        (s.width, s.height) = (Some(PIN), Some(PIN));
        s.radius = Radius::all(12.0);
        s.fill(if fixed { k::gel() } else { Color::TRANSPARENT.into() });
        s.color = Some(if fixed { k::on_accent() } else { k::text() });
        s.opacity = pin_seen(st, output);
    });
    let e = if fixed { e } else { e.hover(fill(lights())).pressed(fill(k::common())) };
    let does = |e: Element<Msg>| e.on_click(act(Act::Pin)).on_hover(|on| act(Act::Over("pin".into(), on)));
    if !theme::is_glass() {
        return does(e);
    }
    does(ui::overlay(vec![e.halign(Align::Center).valign(Align::Center)]).with(|s| (s.width, s.height) = (Some(REACH), Some(REACH))))
}

// ---------------------------------------------------------------- what happens

pub fn update(st: &mut State, a: Act) -> Vec<Msg> {
    // The dock takes its clicks with the menu open too: another one ends it.
    if matches!(a, Act::Pin | Act::New(_) | Act::Launcher | Act::Settings) {
        st.notch.own_dock.menu = None;
    }
    match a {
        Act::Timer(LEAVE) => leave(st),
        Act::Timer(TIP_AT | TIP_GONE) => {
            let m = &mut st.notch.own_dock;
            if m.tip.is_none() && m.over.is_some() {
                tween::glide(&format!("{WINDOW}/tip@{}", m.hover.as_deref().unwrap_or_default()), 0.0, 1.0, 120);
            }
            m.tip.clone_from(&m.over);
            Vec::new()
        }
        Act::Timer(_) => Vec::new(),
        Act::Hover(o, true) => {
            call(st, &o);
            st.notch.own_dock.hover = Some(o);
            vec![Msg::Disarm(LEAVE)]
        }
        Act::Hover(o, false) => {
            let m = &mut st.notch.own_dock;
            if m.hover.as_ref() == Some(&o) {
                (m.hover, m.over, m.tip) = (None, None, None);
            }
            vec![Msg::Arm(LEAVE, LEAVE_MS), Msg::Disarm(TIP_AT)]
        }
        Act::Over(id, on) => {
            let m = &mut st.notch.own_dock;
            if on {
                m.over = Some(id);
                if m.tip.is_some() {
                    m.tip.clone_from(&m.over);
                    return vec![Msg::Disarm(TIP_GONE)];
                }
                return vec![Msg::Arm(TIP_AT, TIP_MS)];
            }
            if m.over.as_ref() == Some(&id) {
                m.over = None;
            }
            // Between two of them there is nothing.
            vec![Msg::Disarm(TIP_AT), Msg::Arm(TIP_GONE, TIP_GONE_MS)]
        }
        Act::Inside(on) => vec![if on { Msg::Disarm(LEAVE) } else { Msg::Arm(LEAVE, LEAVE_MS) }],
        Act::Pin => pin_it(st, hides() != "never"),
        Act::Click(id) => {
            let m = &mut st.notch.own_dock;
            m.menu = None;
            if std::mem::take(&mut m.spent) {
                return Vec::new();
            }
            click(st, &id)
        }
        Act::New(id) => launch(id, How::NewWindow),
        Act::Wheel(id, d) => {
            wheel(&id, d);
            Vec::new()
        }
        Act::Workspace(d) => {
            let to = if d == ScrollDir::Up { "prev" } else { "next" };
            service::go(move || crate::services::workspace::command_args(&[to]));
            Vec::new()
        }
        Act::Drag(id, output, d) => drag(st, id, output, d),
        Act::Launcher => {
            st.notch.own_dock.tip = None;
            vec![Msg::Disarm(TIP_AT), Msg::Toggle("app_launcher")]
        }
        Act::Settings => {
            service::go(|| service::tell(&["settings", "open", "dock"]));
            Vec::new()
        }
        Act::Menu(id, output, middle) => {
            let m = &mut st.notch.own_dock;
            let again = m.menu.as_ref().is_some_and(|x| x.id == id && x.output == output);
            m.menu = (!again).then_some(menu::Menu { id, output, middle, windows: false });
            m.tip = None;
            vec![Msg::Disarm(TIP_AT)]
        }
        Act::Pick(p) => menu::pick(st, p),
    }
}

/// The pointer is nowhere on it: it goes.
fn leave(st: &mut State) -> Vec<Msg> {
    let m = &mut st.notch.own_dock;
    let held = m.hover.clone().or_else(|| m.menu.as_ref().map(|x| x.output.clone())).or_else(|| m.carry.as_ref().map(|c| c.output.clone()));
    m.out.retain(|o| held.as_ref() == Some(o));
    Vec::new()
}

/// It was turned off or on: whatever the pointer was at is over.
pub fn forget(st: &mut State) {
    let before = st.notch.own_dock.before.take();
    st.notch.own_dock = Model { before, ..Model::default() };
}

/// Nothing is on the dock of a monitor that is not there any more.
pub fn gone(st: &mut State, there: impl Fn(&str) -> bool) {
    let m = &mut st.notch.own_dock;
    m.out.retain(|o| there(o));
    if m.hover.as_ref().is_some_and(|o| !there(o)) {
        (m.hover, m.over, m.tip) = (None, None, None);
    }
    if m.carry.as_ref().is_some_and(|c| !there(&c.output)) {
        m.carry = None;
    }
    if m.menu.as_ref().is_some_and(|x| !there(&x.output)) {
        m.menu = None;
    }
}

/// `nosbar dock …`.
pub fn command(st: &mut State, args: &[&str]) -> Result<Vec<Msg>, String> {
    if !crate::services::dock::own() {
        return Err("dock: not here".into());
    }
    match args {
        // Of the edge (`orilla`): it was pushed, and the pointer left it.
        ["push", _] if place::quiet(st) => Ok(vec![]),
        ["push", output] => {
            call(st, output);
            // It may never get to the dock.
            service::wait_leave((*output).to_owned(), side(st), depth(st, &service::board(), output) * unit(&service::board(), output));
            Ok(vec![])
        }
        ["leave", output] => {
            if !hovers(st, output) {
                st.notch.own_dock.out.remove(*output);
            }
            Ok(vec![])
        }
        // The menu of its first app, as with the right button (`scripts/dev/fluidez`).
        ["menu", output] => Ok(first_menu(st, output)),
        ["pin"] => Ok(pin_it(st, hides() != "never")),
        ["pin", "on"] => Ok(pin_it(st, true)),
        ["pin", "off"] => Ok(pin_it(st, false)),
        _ => Err("dock: expected pin [on|off] | push OUTPUT | leave OUTPUT | menu OUTPUT".into()),
    }
}

fn first_menu(st: &mut State, output: &str) -> Vec<Msg> {
    let b = service::board();
    let Some(screen) = screen_of(&b, output) else { return Vec::new() };
    let p = plan(st, &b, screen, None);
    let Some(c) = p.cells.iter().find(|c| matches!(c.what, What::App(_))) else { return Vec::new() };
    let middle = p.start + c.at + c.long / 2.0;
    update(st, Act::Menu(c.key.clone(), output.to_owned(), middle))
}

fn pin_it(st: &mut State, on: bool) -> Vec<Msg> {
    let now = hides();
    if (now == "never") == on {
        return Vec::new();
    }
    let m = &mut st.notch.own_dock;
    let to = if on { "never".to_owned() } else { m.before.take().unwrap_or_else(|| "always".into()) };
    if on {
        m.before = Some(now);
    }
    vec![Msg::Setting("dock.hide", Val::Str(to))]
}

fn launch(id: String, how: How) -> Vec<Msg> {
    service::go(move || apps::open(&id, &how));
    Vec::new()
}

/// The one it had last, before the ones put away.
fn latest(a: &App) -> Option<&Win> {
    a.windows.iter().min_by_key(|w| (w.away, w.recent))
}

fn bring(w: &Win) {
    let w = w.clone();
    service::go(move || service::focus(&w));
}

/// The window after the one in use, in the order they were opened.
fn next(a: &App, back: bool) -> Option<&Win> {
    let n = a.windows.len();
    let now = a.windows.iter().position(|w| w.focused)?;
    (n > 1).then(|| &a.windows[(now + if back { n - 1 } else { 1 }) % n])
}

fn open_app(id: &str) -> Option<App> {
    service::board().apps.iter().find(|a| a.id == id && !a.windows.is_empty()).cloned()
}

fn click(st: &mut State, id: &str) -> Vec<Msg> {
    let b = service::board();
    if id == "trash" {
        service::go(|| apps::browse("trash:///"));
        return Vec::new();
    }
    if let Some(d) = b.drives.iter().find(|d| d.path == id) {
        let path = d.path.clone();
        service::go(move || crate::services::util::spawn("xdg-open", &[&path]));
        return Vec::new();
    }
    let Some(a) = open_app(id) else { return launch(id.to_owned(), How::Open) };
    if !a.focused() {
        pressed(&a, latest(&a).cloned());
        return Vec::new();
    }
    match cfg::with(|s| s.s("dock.click")).as_str() {
        "minimize" => pressed(&a, None),
        "previews" if a.windows.len() > 1 => {
            let output = st.notch.own_dock.hover.clone().unwrap_or_else(|| b.primary.clone());
            if let Some(screen) = screen_of(&b, &output) {
                let p = plan(st, &b, screen, None);
                let middle = p.cells.iter().find(|c| c.key == id).map_or(0.0, |c| p.start + c.at + c.long / 2.0);
                st.notch.own_dock.menu = Some(menu::Menu { id: id.to_owned(), output, middle, windows: true });
            }
        }
        _ => pressed(&a, next(&a, false).cloned().or_else(|| a.windows.first().cloned())),
    }
    Vec::new()
}

/// A click on an app that is open: to that window, or all of them put away
/// without one. With Shift they always are, and with Control there is
/// another one, as with Dash to Dock.
fn pressed(a: &App, to: Option<Win>) {
    let id = a.id.clone();
    let all: Vec<u64> = a.windows.iter().filter(|w| !w.away).map(|w| w.address).collect();
    service::go(move || match (service::held(), to) {
        ((_, true), _) => apps::open(&id, &How::NewWindow),
        ((false, _), Some(w)) => service::focus(&w),
        _ => service::minimize(&all),
    });
}

fn wheel(id: &str, d: ScrollDir) {
    let Some(a) = open_app(id) else { return };
    let to = if a.focused() { next(&a, d == ScrollDir::Up) } else { latest(&a) };
    if let Some(w) = to {
        bring(w);
    }
}

/// An app that is open and not in use comes as the button goes down, like
/// on GNOME: with a tap on a touchpad the release is late. If it was to
/// carry it, it is only in front.
fn drag(st: &mut State, id: String, output: String, d: Drag) -> Vec<Msg> {
    let m = &mut st.notch.own_dock;
    match d.phase {
        DragPhase::Start => {
            // What it is called is known by now.
            (m.spent, m.tip) = (false, None);
            m.carry = Some(Carry { id: id.clone(), output, lifted: false, pressed: d.at, at: d.at });
            if m.menu.take().is_some_and(|x| x.id == id) {
                m.spent = true;
                return vec![Msg::Disarm(TIP_AT)];
            }
            if let Some(a) = open_app(&id).filter(|a| !a.focused()) {
                pressed(&a, latest(&a).cloned());
                m.spent = true;
            }
            vec![Msg::Disarm(TIP_AT)]
        }
        DragPhase::Move => {
            if let Some(c) = &mut m.carry {
                c.at = d.at;
                c.lifted |= (d.at.0 - c.pressed.0).hypot(d.at.1 - c.pressed.1) > SLOP;
            }
            if m.carry.as_ref().is_some_and(|c| c.lifted) {
                m.tip = None;
            }
            Vec::new()
        }
        DragPhase::End => {
            let b = service::board();
            let screen = m.carry.as_ref().and_then(|c| screen_of(&b, &c.output));
            let to = screen.and_then(|s| landing(st, &b, s));
            let m = &mut st.notch.own_dock;
            let was = m.carry.take();
            let mut out = vec![Msg::Arm(LEAVE, LEAVE_MS)];
            if was.is_some_and(|c| c.lifted) {
                m.spent = true;
                if let Some(to) = to.filter(|to| *to != service::pins()) {
                    out.push(Msg::Setting("dock.pinned", Val::Str(service::said(&to))));
                }
            }
            out
        }
    }
}

/// A key on one of its windows. None: Escape, or a click out of it.
pub fn key(st: &mut State, window: &str, key: Option<KeyPress>) -> Vec<Msg> {
    if window == MENU && key.is_none_or(|k| k == KeyPress::Escape) {
        st.notch.own_dock.menu = None;
        return vec![Msg::Arm(LEAVE, LEAVE_MS)];
    }
    Vec::new()
}
