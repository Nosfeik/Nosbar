//! Updates waiting for the packages (services/updates.rs): what the system
//! stands on in a card of its own, then the repositories and the AUR, and the
//! button that updates it all in a terminal.

use serde_json::Value;

use super::super::{Msg, State};
use super::kit::{self as k, ic, items, vbool, vstr};
use super::list::{List, Shape};
use super::pieces::{self as p, size, Is, Over};
use super::{bar, frame, pop, Act as Notch, Pop, POP};
use crate::settings::tr;
use crate::ui::{self, Align, Color, Edges, Element, FontWeight, KeyPress, Radius, Screen, ScrollDir, Transition};

/// What the longer side of the bar keeps of it: how many there are.
pub const COUNT: &str = "count";
const DOWNLOAD: &str = "\u{e20c}";
const ARROW: &str = "\u{e06c}";
const CHECKED: &str = "\u{e184}";
const TURNING: &str = "\u{e094}";
const FAILED: &str = "\u{e4e2}";

const WIDTH: f32 = 454.0;
/// They are only read: as tall as their letters need.
const ROW: f32 = 30.0;
/// More of them scroll, and half a row says so.
const ROWS: usize = 17;
const FAILURE: f32 = 36.0;
const NOTHING: f32 = 120.0;
/// The versions: the new ones start in the same place in all of them, and the
/// old ones take what they need, up to this, so the name gets all the rest.
const OLD: f32 = 118.0;
const NEW: f32 = 118.0;
const VERSION: f32 = 13.0;
/// What fits in them, in letters: the rest is for the tooltip.
const LONG_NAME: usize = 24;
const LONG_VERSION: usize = 17;
const LONG_REASON: usize = 52;

#[derive(Default)]
pub struct Model {
    list: List,
    /// The size it had, to go from it to the next.
    size: Option<(f32, f32)>,
}

#[derive(Clone, Debug)]
pub enum Act {
    Wheel(ScrollDir),
}

/// How many the piece of the bar says. None: it is not there.
pub fn count(st: &State) -> Option<usize> {
    st.topic("updates")["count"].as_u64().map(|n| n as usize).filter(|n| *n > 0)
}
/// As short as the side bar.
pub fn count_text(n: usize) -> String {
    if n > 999 { "999+".into() } else { n.to_string() }
}

// ---------------------------------------------------------------- rows

#[derive(Clone, Copy, Debug, PartialEq)]
enum Line<'a> {
    /// One the system stands on, and whether it is the first and the last.
    Core(&'a Value, bool, bool),
    /// Where the next ones come from, and how many there are.
    Title(&'static str, usize),
    One(&'a Value),
}

fn origin(from: &str) -> &'static str {
    if from == "aur" { "AUR" } else { "Repos" }
}

/// The list comes in order: what the system stands on, and then by origin.
fn lines(topic: &Value) -> Vec<Line<'_>> {
    let list = items(&topic["list"]);
    let cores = list.iter().take_while(|u| u["core"].is_string()).count();
    let mut out: Vec<Line> = list[..cores].iter().enumerate().map(|(i, u)| Line::Core(u, i == 0, i + 1 == cores)).collect();
    for of in list[cores..].chunk_by(|a, b| a["from"] == b["from"]) {
        out.push(Line::Title(origin(vstr(&of[0], "from")), of.len()));
        out.extend(of.iter().map(Line::One));
    }
    out
}

fn core_icon(core: &str) -> &'static str {
    match core {
        "shell" => ic::CORE_DESKTOP,
        "kernel" => "\u{eb02}",
        "graphics" => "\u{e612}",
        _ => ic::CORE_BASE,
    }
}

/// The parts of the new version: what stays, what changes and what follows.
fn parts(u: &Value) -> [&str; 3] {
    let new = vstr(u, "new");
    let at = |key: &str| u[key].as_u64().and_then(|n| usize::try_from(n).ok());
    let cut = at("at").zip(at("end")).filter(|(a, b)| a <= b);
    let whole = ["", new, ""];
    cut.and_then(|(a, b)| Some([new.get(..a)?, new.get(a..b)?, new.get(b..)?])).unwrap_or(whole)
}

fn version(t: &str, color: Color, weight: FontWeight) -> Element<Msg> {
    k::label(t, VERSION, weight).valign(Align::Center).with(|s| s.color = Some(color))
}

fn new_version(u: &Value) -> Element<Msg> {
    // Only built again: nothing in it calls.
    // (On light glass the accent, so small, asked for a white glow around it.)
    let calls = if crate::theme::is_glass() && crate::theme::is_light() { k::text() } else { bar::bare_tint() };
    let (lit, weight) = if vbool(u, "rebuild") { (p::dim(), FontWeight::Normal) } else { (calls, FontWeight::Bold) };
    let [same, changes, rest] = parts(u);
    let e = if vstr(u, "new").chars().count() > LONG_VERSION {
        ui::row(vec![version(vstr(u, "new"), lit, weight).expand(true)])
    } else {
        let bit = |t: &str, c, w| (!t.is_empty()).then(|| version(t, c, w));
        let bits = [bit(same, p::dim(), FontWeight::Normal), bit(changes, lit, weight), bit(rest, p::dim(), FontWeight::Normal)];
        ui::row(bits.into_iter().flatten().collect())
    };
    e.with(|s| s.width = Some(NEW))
}

fn package(u: &Value, core: bool) -> Element<Msg> {
    let (name, old, new) = (vstr(u, "name"), vstr(u, "old"), vstr(u, "new"));
    let long = |t: &str, most: usize| t.chars().count() > most;
    let mut row = Vec::new();
    if core {
        row.push(k::glyph(core_icon(vstr(u, "core")), k::ICON).with(|s| s.color = Some(bar::bare_tint())));
    }
    let name_of = if core { k::label(name, size::NAME, FontWeight::Bold) } else { k::body(name) };
    row.push(name_of.valign(Align::Center).expand(true));
    if core && vstr(u, "from") == "aur" {
        row.push(p::dimmed(k::label(origin("aur"), k::SMALL, FontWeight::Bold)).valign(Align::Center));
    }
    row.extend([
        version(old, p::dim(), FontWeight::Normal).with(|s| {
            s.margin.left = 2.0;
            s.max_width = Some(OLD);
        }),
        k::glyph(ARROW, k::SMALL).with(|s| s.color = Some(p::dim())),
        new_version(u),
    ]);
    let e = ui::row(row).spacing(8.0).with(|s| s.padding = Edges::vh(0.0, SIDE));
    if long(name, LONG_NAME) || long(old, LONG_VERSION) || long(new, LONG_VERSION) { e.tooltip(format!("{name}  {old} → {new}")) } else { e }
}
/// From the edge to what each one says.
const SIDE: f32 = 11.0;

fn row(line: Line) -> Element<Msg> {
    match line {
        Line::Core(u, first, last) => package(u, true).with(|s| {
            let r = |on: bool| if on { size::CARD_R } else { 0.0 };
            s.radius = Radius { tl: r(first), tr: r(first), br: r(last), bl: r(last) };
            s.background = Some(k::pane());
        }),
        Line::Title(name, n) => {
            let bottom = |e: Element<Msg>| p::dimmed(e).valign(Align::End).with(|s| s.margin.bottom = 4.0);
            let name = bottom(k::label(name, size::SMALL, FontWeight::Bold));
            let n = bottom(k::label(n.to_string(), size::SMALL, FontWeight::Normal));
            ui::row(vec![name, n]).spacing(6.0).with(|s| s.padding = Edges::vh(0.0, SIDE))
        }
        Line::One(u) => package(u, false),
    }
}

// ---------------------------------------------------------------- page

/// The rows in view.
fn shape(st: &State, n: usize, screen: Screen) -> Shape {
    let failed = items(&st.topic("updates")["failed"]).len() as f32 * (FAILURE + size::BETWEEN);
    let room = screen.height as f32 - super::ZONE - 60.0 - size::MAIN - size::BETWEEN - failed;
    let most = ((room / ROW).floor().max(1.0) as usize).min(ROWS);
    let row = ui::whole(ROW);
    let view = if n > most { most as f32 - 0.5 } else { n as f32 };
    Shape { row, gap: 0.0, view: ui::whole(view * row) }
}

pub fn size(st: &State, screen: Screen) -> (f32, f32) {
    let t = st.topic("updates");
    let n = lines(t).len();
    let failed = items(&t["failed"]).len() as f32 * ui::whole(FAILURE);
    let parts = items(&t["failed"]).len() + if n > 0 { 1 } else { 0 };
    let gaps = |n: usize| n as f32 * ui::whole(size::BETWEEN);
    let body = match (n, parts) {
        (0, 0) => return (WIDTH / 2.0, NOTHING),
        (0, _) => failed + gaps(parts - 1),
        _ => ui::whole(size::MAIN) + shape(st, n, screen).view + failed + gaps(parts),
    };
    (WIDTH, body)
}

fn header(t: &Value) -> Element<Msg> {
    let n = t["count"].as_u64().unwrap_or(0);
    let mut row = vec![
        k::label(tr("Actualizaciones", "Updates"), k::TITLE, FontWeight::Bold).valign(Align::Center),
        p::dimmed(k::label(n.to_string(), k::TITLE, FontWeight::Bold)).valign(Align::Center),
        ui::spacer(),
    ];
    if vbool(t, "checking") {
        row.push(p::dimmed(k::glyph(TURNING, size::ROW_ICON)).tooltip(tr("Buscando", "Checking")));
    }
    let run = Msg::Many(vec![Msg::Close(POP), Msg::Run(vec!["updates".into(), "run".into()])]);
    // An action, not a choice: it is not in the accent.
    let all = p::named(Over::Window, Is::Main, Some(DOWNLOAD), tr("Actualizar", "Update"), run);
    row.push(all.with(|s| s.padding = Edges::vh(0.0, size::ALONE)).key("updates-run"));
    ui::row(row).spacing(size::GAP).with(|s| {
        s.height = Some(size::MAIN);
        s.padding.left = SIDE;
    })
}

fn failure(f: &Value) -> Element<Msg> {
    let why = vstr(f, "why");
    let e = ui::row(vec![
        k::glyph(FAILED, k::ICON).with(|s| s.color = Some(k::red())),
        k::label(origin(vstr(f, "from")), size::NAME, FontWeight::Bold).valign(Align::Center),
        p::dimmed(k::label(why, size::SMALL, FontWeight::Normal)).valign(Align::Center).expand(true),
    ])
    .spacing(size::AIR)
    .with(|s| {
        s.height = Some(FAILURE);
        s.padding = Edges::vh(0.0, SIDE);
        s.radius = Radius::all(size::CARD_R);
        s.fill(k::well());
    });
    if why.chars().count() > LONG_REASON { e.tooltip(why) } else { e }
}

pub fn view(st: &State, screen: Screen) -> Element<Msg> {
    let t = st.topic("updates");
    let lines = lines(t);
    let mut parts = Vec::new();
    if !lines.is_empty() {
        parts.push(header(t));
    }
    parts.extend(items(&t["failed"]).iter().map(failure));
    if !lines.is_empty() {
        let (n, shape) = (lines.len(), shape(st, lines.len(), screen));
        let wheel = |d| Msg::Notch(Notch::PopUpdates(Act::Wheel(d)));
        parts.push(st.notch.pop_updates.list.view("notch_pop/updates", n, shape, Color::TRANSPARENT, wheel, |i, _| row(lines[i])));
    } else if parts.is_empty() {
        parts.push(k::empty(if vbool(t, "checking") { TURNING } else { CHECKED }, ""));
    }
    ui::column(parts).spacing(size::BETWEEN)
}

pub fn opened(st: &mut State) -> Vec<Msg> {
    st.notch.pop_updates = Model { size: Some(size(st, st.screen)), ..Model::default() };
    ui::tween::forget("notch_pop/updates");
    vec![Msg::Run(vec!["updates".into(), "opened".into()])]
}

pub fn closed(_st: &mut State) -> Vec<Msg> {
    Vec::new()
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    let Act::Wheel(dir) = act;
    scroll(st, dir, 1);
    Vec::new()
}

fn scroll(st: &mut State, dir: ScrollDir, rows: usize) {
    let n = lines(st.topic("updates")).len();
    let shape = shape(st, n, st.screen);
    for _ in 0..rows.min(n) {
        st.notch.pop_updates.list.wheel(dir, n, shape);
    }
}

/// None = not handled (Escape then closes).
pub fn key(st: &mut State, key: &KeyPress) -> Option<Vec<Msg>> {
    let n = lines(st.topic("updates")).len();
    let page = shape(st, n, st.screen).page();
    if n <= page {
        return None;
    }
    let (dir, rows) = match key {
        KeyPress::Up => (ScrollDir::Up, 1),
        KeyPress::Down => (ScrollDir::Down, 1),
        KeyPress::PageUp => (ScrollDir::Up, page),
        KeyPress::PageDown => (ScrollDir::Down, page),
        KeyPress::Home => (ScrollDir::Up, n),
        KeyPress::End => (ScrollDir::Down, n),
        _ => return None,
    };
    scroll(st, dir, rows);
    Some(Vec::new())
}

pub fn typed(_st: &mut State, _text: String) -> Vec<Msg> {
    Vec::new()
}

pub fn submit(_st: &mut State) -> Vec<Msg> {
    Vec::new()
}

/// The box goes with what it has.
pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    if name != "updates" || pop(st) != Some(Pop::Updates) {
        return Vec::new();
    }
    let now = size(st, st.screen);
    let was = st.notch.pop_updates.size.replace(now);
    if was == Some(now) { Vec::new() } else { vec![Msg::Motion(POP, Transition::fade().resize(frame::POP_CARD))] }
}

#[cfg(test)]
#[path = "pop_updates_tests.rs"]
pub mod tests;
