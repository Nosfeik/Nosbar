//! Dashboard: the machine, in two cards. A box for each of its parts with how
//! busy it is, which a click takes in or out of the graph; and the graph over
//! time, the threads and sensors, or the processes that use the most.
//!
//! `services/metrics.rs` samples only while this page is open. With it
//! closed `services/sys.rs` still notes processor and memory now and then:
//! opening the page shows the last minutes.
//!
//! The graph is painted once per sample into a strip a bit wider than the
//! view; while a new sample slides in only that strip moves.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde_json::Value;
use tiny_skia::Pixmap;

use super::super::{Msg, State};
use super::frame;
use super::kit::{self as k, g, ic, vbool, vnum, vstr};
use super::pieces::{self as p, size, Cell, Is, Over};
use super::rog::room::{self, Room};
use super::widgets::draw;
use crate::services::metrics::{self as service, Sort, Want};
use crate::services::sys;
use crate::theme;
use crate::settings::{self as cfg, tr, Val};
use crate::ui::glass::ink;
use crate::ui::{self, tween, Align, Color, Edges, Element, FontWeight, KeyPress, PointerPhase, Radius, Screen, ScrollDir};

/// The views beside the title, all three.
const VIEWS: f32 = 365.0;
/// A part, as little as it can be.
const LEAST_PART: f32 = size::MAIN;
/// The most of one, and of what is between two: beside the bar, and under one
/// on top.
const PART: (f32, f32) = (56.0, size::BETWEEN);
const TOP_PART: (f32, f32) = (66.0, size::GAP);
/// What the title takes there.
const TOP_TITLE: f32 = 35.0;
/// The box of its icon, and the icon; its text, what its percent takes, and
/// the line under them with the air over it.
const FACE: (f32, f32) = (35.0, 22.0);
const LINE: f32 = 20.0;
const READ: f32 = 38.0;
const METER: (f32, f32) = (5.0, 6.0);
/// What the card of the view has at its sides, and over and under it.
const SIDES: f32 = 11.0;
const OVER: f32 = 10.0;
/// What the view keeps beside the bar on a low screen, before the parts give.
const LEAST: f32 = 224.0;
/// What the graph has of its own beside the views: the interval, as long as
/// the longest one, or the two orders of the processes.
const PACE: f32 = 83.0;
const ORDER: f32 = 2.0 * size::MAIN + size::BETWEEN;
/// The same beside the bar, where they have a row of their own.
const ORDERS: f32 = 150.0;

/// What the graph reaches to, over its upper line.
const TOP_H: f32 = 17.0;
const TOP_GAP: f32 = 5.0;
/// It reaches to one of the quarters: the first over all there is in view.
const QUARTER: f32 = 25.0;
/// Its lines, the one it stands on, and what they leave to its edges.
const STROKE: f32 = 3.0;
const BASE: f32 = 1.5;
const PAD: f32 = 4.0;
const END: f32 = 2.0;
/// A process: as many as fit, and no taller than this for it.
const PROC: f32 = 54.0;
/// Under a bar on top, from the views to the processes.
const TOP_LIST: f32 = 4.0;

/// Seconds of history kept, and in view at both ends of the zoom.
const FAR: f32 = 600.0;
const NEAR: f32 = 15.0;
/// No line across a hole this long (the laptop slept).
const HOLE: f32 = 25.0;
/// The interval: a step of the wheel, and what a click goes through (ms).
const STEP: i64 = 100;
const PACES: [i64; 5] = [500, 1000, 2000, 5000, 10_000];
/// A new sample glides in with 25 frames per second: nobody asked for it,
/// so it should cost little.
const STEP_MS: u32 = 40;

const EDGE: &str = "notch/metrics/edge";
const ZOOM: &str = "notch/metrics/zoom";
const TOP: &str = "notch/metrics/top";
const SAVE: &str = "notch/metrics/save";

const GRAPHICS_CARD: &str = "\u{e612}";
const HARD_DRIVE: &str = "\u{e29e}";
const CHART: &str = "\u{e154}";
const ARROW_DOWN: &str = "\u{e03e}";
const ARROW_UP: &str = "\u{e08e}";

/// Processor, memory and up to two GPUs, in this order everywhere.
const SERIES: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Graph,
    Sensors,
    Procs,
}
const TABS: [Tab; 3] = [Tab::Graph, Tab::Sensors, Tab::Procs];

/// A sample: seconds since `Model::since`, percent of each series.
#[derive(Clone, Copy, Debug)]
struct Point {
    t: f32,
    v: [f32; SERIES],
}

#[derive(Default)]
pub struct Model {
    open: bool,
    tab: Tab,
    sort: Sort,
    history: Arc<Vec<Point>>,
    since: Option<Instant>,
    /// Last tick of the service in `history`, and what the parts say: theirs.
    /// A change of view publishes in between, and new figures would melt with
    /// the ones before on the way.
    seq: u64,
    tick: Value,
    /// Series the user put in the graph or took out of it.
    turned: [bool; SERIES],
    /// Pointer over the graph, 0..=1 of its width.
    hover: Option<f32>,
    /// The pointer is over what takes the place of the graph.
    over: bool,
    /// The process about to be ended, waiting for the second click.
    ask: Option<(i64, u64)>,
    /// The rows of the list, in the order they had when the pointer came in or
    /// the question was asked: a click is for the one that was seen there.
    held: Value,
    /// Not saved yet (the wheel may go on).
    ms: Option<i64>,
    zoom: Option<f32>,
    /// The farthest zoom that what is known fills.
    least: f32,
}

#[derive(Clone, Debug)]
pub enum Act {
    Tab(Tab),
    Sort(Sort),
    Hide(usize),
    Hover(Option<f32>),
    Over(bool),
    ZoomBy(f32),
    /// So many ms more, or the next one of `PACES` after (> 0) or before.
    Interval(i64),
    Pace(i32),
    Ask(i64, u64),
    Kill,
    Keep,
}

fn act(a: Act) -> Msg {
    Msg::Notch(super::Act::Metrics(a))
}

impl Model {
    fn interval(&self) -> i64 {
        self.ms.unwrap_or_else(|| cfg::with(|s| s.get("notch.metrics_interval").as_int()).unwrap_or(2100))
    }
    /// The zoom that was asked for, and the one there is: a graph is never
    /// empty on its left for what is not known yet.
    fn asked(&self) -> f32 {
        self.zoom.unwrap_or_else(|| cfg::with(|s| s.get("notch.metrics_zoom").as_float()).unwrap_or(0.4) as f32)
    }
    fn zoom(&self) -> f32 {
        self.asked().max(self.least)
    }
    /// Series `i` has its line in the graph: at first the ones known from
    /// before the page opened.
    fn drawn(&self, i: usize) -> bool {
        (i < 2) != self.turned[i]
    }

    /// The percent the graph reaches to: with little going on a quarter or two
    /// have all its height, instead of nothing.
    fn top(&self) -> f32 {
        let from = self.history.last().map_or(0.0, |p| p.t - span(self.zoom()));
        // And the one before, where the lines come from.
        let first = self.history.partition_point(|p| p.t < from).saturating_sub(1);
        let seen = self.history[first..].iter().flat_map(|p| (0..SERIES).filter(|i| self.drawn(*i)).map(|i| p.v[i]));
        let most = seen.filter(|v| !v.is_nan()).reduce(f32::max).unwrap_or(100.0);
        (most / QUARTER).ceil().clamp(1.0, 100.0 / QUARTER) * QUARTER
    }

    fn sync(&self) {
        service::watch(self.open.then(|| Want {
            ms: self.interval() as u64,
            sensors: self.tab == Tab::Sensors,
            procs: (self.tab == Tab::Procs).then_some(self.sort),
        }));
    }

    /// What was noted while the page was closed.
    fn catch_up(&mut self, loads: Vec<sys::Load>) {
        for (at, cpu, ram) in loads {
            let newer = match (self.since, self.history.last()) {
                (Some(since), Some(last)) => at.saturating_duration_since(since).as_secs_f32() > last.t,
                _ => true,
            };
            if newer {
                self.push([cpu, ram, f32::NAN, f32::NAN], at);
            }
        }
    }

    fn push(&mut self, v: [f32; SERIES], now: Instant) {
        let since = *self.since.get_or_insert(now);
        let t = now.saturating_duration_since(since).as_secs_f32();
        let list = Arc::make_mut(&mut self.history);
        let old = list.partition_point(|p| p.t < t - FAR - HOLE);
        list.drain(..old);
        list.push(Point { t, v });
    }

    /// Takes in how much is known of what the graph shows. On its own only
    /// once it is twice as much: it doesn't shrink with every sample.
    fn fit(&mut self, now: bool) {
        let seen = |p: &&Point| (0..SERIES).any(|i| self.drawn(i) && !p.v[i].is_nan());
        let known = self.history.last().zip(self.history.iter().find(seen)).map_or(0.0, |(b, a)| b.t - a.t);
        let least = zoom_of(known);
        if now || span(least) >= 2.0 * span(self.least) {
            self.least = least;
        }
    }

    /// The rows stay where they are, with their figures of now, while the
    /// pointer is over them or one is asked about.
    fn hold(&mut self, now: &Value) {
        let id = |r: &Value| (vnum(r, "pid") as i64, r["start"].as_u64().unwrap_or(0));
        if !self.over && self.ask.is_none() {
            return self.release();
        }
        let Some(held) = self.held.as_array_mut() else {
            if let Some(rows) = now["procs"].as_array().filter(|r| !r.is_empty()) {
                service::keep(rows.iter().map(id).map(|(pid, start)| (pid as i32, start)).collect());
                self.held = rows.clone().into();
            }
            return;
        };
        for row in held {
            let me = id(row);
            // Not told of: read before it was known that it stays.
            let Some(new) = k::items(&now["kept"]).iter().chain(k::items(&now["procs"])).find(|r| id(r) == me) else { continue };
            if vbool(new, "gone") {
                row["gone"] = true.into();
                self.ask = self.ask.filter(|a| *a != me);
            } else {
                *row = new.clone();
            }
        }
    }
    fn release(&mut self) {
        if !self.held.is_null() {
            self.held = Value::Null;
            service::keep(Vec::new());
        }
    }

    fn save(&mut self) -> Vec<Msg> {
        let mut out = Vec::new();
        if let Some(ms) = self.ms.take() {
            out.push(Msg::Setting("notch.metrics_interval", Val::Int(ms)));
        }
        if let Some(z) = self.zoom.take() {
            out.push(Msg::Setting("notch.metrics_zoom", Val::Float(z.into())));
        }
        out
    }

    fn set_interval(&mut self, ms: i64) -> Vec<Msg> {
        self.ms = Some(ms.clamp(500, 10_000));
        self.sync();
        vec![Msg::Arm(SAVE, 600)]
    }
}

/// Seconds in view at a zoom, and the other way.
fn span(zoom: f32) -> f32 {
    FAR * (NEAR / FAR).powf(zoom.clamp(0.0, 1.0))
}
fn zoom_of(seconds: f32) -> f32 {
    (seconds.clamp(NEAR, FAR) / FAR).ln() / (NEAR / FAR).ln()
}

// ---------------------------------------------------------------- page

pub fn size(st: &State, screen: Screen) -> (f32, f32) {
    frame::room_of(st, screen).size
}

pub fn opened(st: &mut State) -> Vec<Msg> {
    let m = &mut st.notch.metrics;
    m.open = true;
    (m.hover, m.ask, m.over) = (None, None, false);
    m.release();
    m.catch_up(sys::loads());
    m.fit(true);
    // At once: gliding there would paint the graph anew all the way in.
    tween::glide(ZOOM, m.zoom(), m.zoom(), 0);
    sys::watch(sys::METRICS, true);
    m.sync();
    Vec::new()
}

/// Something to say the first time it opens.
pub fn prepare(st: &State) {
    if st.notch.metrics.tick.is_null() {
        service::once();
    }
}

pub fn closed(st: &mut State) -> Vec<Msg> {
    let m = &mut st.notch.metrics;
    m.open = false;
    (m.hover, m.ask, m.over) = (None, None, false);
    m.release();
    sys::watch(sys::METRICS, false);
    m.sync();
    let mut out = m.save();
    out.push(Msg::Disarm(SAVE));
    out
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    let m = &mut st.notch.metrics;
    match act {
        Act::Tab(t) => {
            let at = |t| TABS.iter().position(|x| *x == t).unwrap_or(0) as i32;
            let by = at(t) - at(m.tab);
            m.tab = t;
            m.hover = None;
            m.ask = None;
            m.release();
            m.sync();
            if by == 0 {
                return Vec::new();
            }
            return vec![Msg::Motion(super::NOTCH, k::turn(MAIN_KEY, by))];
        }
        Act::Sort(s) => {
            m.sort = s;
            m.ask = None;
            m.release();
            m.sync();
        }
        Act::Hide(i) => {
            m.turned[i] = !m.turned[i];
            m.fit(true);
        }
        Act::Hover(x) => m.hover = x,
        Act::ZoomBy(by) => {
            m.fit(true);
            let to = (m.zoom() + by).clamp(0.0, 1.0);
            // Farther than what is known is still what was asked for.
            m.zoom = Some(if by < 0.0 { to.min(m.asked()) } else { to });
            return vec![Msg::Arm(SAVE, 600)];
        }
        Act::Interval(by) => {
            // To the next hundred, whatever the settings file says.
            let to = (m.interval() + by).div_euclid(STEP) * STEP;
            return m.set_interval(to);
        }
        Act::Pace(by) => {
            let now = m.interval();
            let to = if by > 0 {
                PACES.iter().find(|p| **p > now).or(PACES.first())
            } else {
                PACES.iter().rev().find(|p| **p < now).or(PACES.last())
            };
            return m.set_interval(to.copied().unwrap_or(now));
        }
        Act::Over(on) => {
            m.over = on;
            hold(st);
        }
        Act::Ask(pid, start) => {
            m.ask = Some((pid, start));
            hold(st);
        }
        Act::Kill => {
            if let Some((pid, start)) = m.ask.take() {
                service::terminate(pid as i32, start);
            }
            hold(st);
        }
        Act::Keep => {
            m.ask = None;
            hold(st);
        }
    }
    Vec::new()
}

fn hold(st: &mut State) {
    let now = st.topics.get("metrics").unwrap_or(&Value::Null);
    st.notch.metrics.hold(now);
}

/// None = not handled (Escape then closes, and past the last view the arrows
/// go on to the next tab).
pub fn key(st: &mut State, key: &KeyPress) -> Option<Vec<Msg>> {
    let m = &mut st.notch.metrics;
    let tab = |st: &mut State, step: isize| {
        let i = TABS.iter().position(|t| *t == st.notch.metrics.tab)?.checked_add_signed(step)?;
        TABS.get(i).map(|t| update(st, Act::Tab(*t)))
    };
    match key {
        KeyPress::Escape if m.ask.is_some() => Some(update(st, Act::Keep)),
        KeyPress::Enter if m.ask.is_some() => Some(update(st, Act::Kill)),
        KeyPress::Left => tab(st, -1),
        KeyPress::Right => tab(st, 1),
        KeyPress::Char(c) if c == "+" || c == "=" => Some(update(st, Act::ZoomBy(0.1))),
        KeyPress::Char(c) if c == "-" => Some(update(st, Act::ZoomBy(-0.1))),
        _ => None,
    }
}

pub fn typed(_st: &mut State, _text: String) -> Vec<Msg> {
    Vec::new()
}

pub fn submit(_st: &mut State) -> Vec<Msg> {
    Vec::new()
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    let pct = |v: &Value| v.as_f64().map_or(f32::NAN, |v| v as f32);
    if name == "metrics" {
        hold(st);
        let d = st.topic("metrics");
        let (seq, gpus) = (d["seq"].as_u64().unwrap_or(0), &d["gpus"]);
        // Nor is what a new thread tells before its first percentages.
        if (seq == st.notch.metrics.seq || seq == 0) && !st.notch.metrics.tick.is_null() {
            st.notch.metrics.seq = seq;
            return Vec::new();
        }
        let v = [pct(&d["cpu"]["pct"]), pct(&d["ram"]["pct"]), pct(&gpus[0]["pct"]), pct(&gpus[1]["pct"])];
        let tick = d.clone();
        let m = &mut st.notch.metrics;
        if seq != 0 && seq != m.seq && m.open {
            m.push(v, Instant::now());
            m.fit(false);
        }
        (m.seq, m.tick) = (seq, tick);
    }
    Vec::new()
}

pub fn timer(st: &mut State, id: &'static str) -> Vec<Msg> {
    match id {
        SAVE => st.notch.metrics.save(),
        _ => Vec::new(),
    }
}

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    page(st, frame::room())
}

fn page(st: &State, room: Room) -> Element<Msg> {
    if !room.upright {
        let (wide, (w, h)) = room.columns();
        let title = k::label(tr("Sistema", "System"), size::TITLE, FontWeight::Bold).valign(Align::Center);
        let head = ui::row(vec![title]).with(|s| (s.height, s.padding.left) = (Some(TOP_TITLE), 10.0));
        let left = ui::within(room.size.1) - 2.0 * ui::whole(size::CARD_AIR) - ui::whole(TOP_TITLE);
        let (list, takes) = parts(st, wide - 2.0 * ui::whole(size::CARD_AIR), (left - ui::whole(size::BETWEEN), 0.0), TOP_PART);
        // By itself here too: a figure that changes on the way is its own, not all
        // of the page.
        let list = list.transition(PARTS_KEY).with(|s| s.margin.top = (left - takes).min(size::GAP));
        return room.page(p::card(size::CARD_AIR, 0.0, vec![head, list]), main(st, room, (w, h)));
    }
    let (w, h) = room.size;
    let head = p::heading(tr("Sistema", "System"), None, vec![views(st).with(|s| s.width = Some(VIEWS))]).transition(HEAD_KEY);
    let (air, gap) = (ui::whole(size::CARD_AIR), ui::whole(size::GAP));
    let mut takes = 2.0 * air + ui::whole(size::MAIN);
    let mut card = vec![head];
    // The processes have the place of the parts.
    if st.notch.metrics.tab != Tab::Procs {
        let between = ui::whole(size::BETWEEN);
        let (list, tall) = parts(st, w - 2.0 * air, (ui::within(h) - takes - between - gap - LEAST, size::GAP), PART);
        card.push(list.transition(PARTS_KEY).with(|s| s.margin.top = size::BETWEEN));
        takes += between + tall;
    }
    if theme::is_glass() {
        // Two hollows, for there is no ink to part one with.
        let card = p::card(size::CARD_AIR, 0.0, card).with(|s| s.height = Some(takes));
        return ui::column(vec![card, main(st, room, (w, ui::within(h) - takes - gap))]).spacing(size::GAP);
    }
    let bare = |e: Element<Msg>| e.with(|s| s.background = None);
    let card = bare(p::card(size::CARD_AIR, 0.0, card)).with(|s| s.height = Some(takes));
    let cards = ui::column(vec![card, bare(main(st, room, (w, ui::within(h) - takes - gap)))]).spacing(size::GAP);
    // The two cards are one, and what parts them, which goes to another place
    // with the processes: a strip that moves is little to paint, and two cards
    // that change size are all of the window in every frame.
    let all = ui::row(vec![]).with(|s| (s.background, s.radius) = (Some(k::pane()), Radius::all(size::CARD_R)));
    let seam = seam().transition(SEAM_KEY).valign(Align::Start).with(|s| (s.height, s.margin.top) = (Some(size::GAP + 2.0 * size::CARD_R), takes - size::CARD_R));
    ui::overlay(vec![all, seam, cards])
}

/// What is between two cards one over the other, with the corners they have
/// there.
fn seam() -> Element<Msg> {
    let color = k::bg();
    ui::canvas(draw::gen(("seam", color)), move |w, h| {
        let mut pm = Pixmap::new(w, h)?;
        let (w, h) = (w as f32, h as f32);
        let r = (h * size::CARD_R / (size::GAP + 2.0 * size::CARD_R)).round();
        let k = r * 0.552_284_8;
        let mut b = tiny_skia::PathBuilder::new();
        b.move_to(0.0, 0.0);
        b.cubic_to(0.0, k, r - k, r, r, r);
        b.line_to(w - r, r);
        b.cubic_to(w - r + k, r, w, k, w, 0.0);
        b.line_to(w, h);
        b.cubic_to(w, h - k, w - r + k, h - r, w - r, h - r);
        b.line_to(r, h - r);
        b.cubic_to(r - k, h - r, 0.0, h - k, 0.0, h);
        b.close();
        let mut ink = tiny_skia::Paint { anti_alias: true, ..Default::default() };
        ink.set_color_rgba8(color.r, color.g, color.b, color.a);
        pm.fill_path(&b.finish()?, &ink, tiny_skia::FillRule::Winding, tiny_skia::Transform::identity(), None);
        Some(pm)
    })
}

/// What a change of view takes to another place, or brings.
const SEAM_KEY: &str = "metrics-seam";
const PARTS_KEY: &str = "metrics-parts";
const HEAD_KEY: &str = "metrics-head";
const MAIN_KEY: &str = "metrics-main";

/// The three views, one of them on screen.
fn views(st: &State) -> Element<Msg> {
    let one = |t: Tab, icon, name: &str| Cell { key: format!("metrics-tab-{t:?}"), icon: Some(icon), name: name.into(), msg: act(Act::Tab(t)) };
    let all = vec![
        one(Tab::Graph, CHART, tr("Gráfica", "Graph")),
        one(Tab::Sensors, ic::SENSORS, tr("Sensores", "Sensors")),
        one(Tab::Procs, ic::PROCESSES, tr("Procesos", "Processes")),
    ];
    room::cells("metrics-view", TABS.iter().position(|t| *t == st.notch.metrics.tab).unwrap_or(0), all)
}

/// The order of the processes.
fn orders(st: &State) -> Element<Msg> {
    let one = |s: Sort, t: &str| Cell { key: format!("metrics-by-{t}"), icon: None, name: t.into(), msg: act(Act::Sort(s)) };
    let sel = usize::from(st.notch.metrics.sort == Sort::Mem);
    p::cells(Over::Card, "notch/metrics/by", Some(sel), true, vec![one(Sort::Cpu, "CPU"), one(Sort::Mem, "RAM")])
}

/// The card of the view: what it has of its own in a row, and the graph or
/// what takes its place. Under a bar on top the views are in that row too,
/// and nothing in it moves over from one to the next.
fn main(st: &State, room: Room, (w, h): (f32, f32)) -> Element<Msg> {
    let m = &st.notch.metrics;
    // Its rows are as long as the parts, whose place they have.
    let sides = if room.upright && m.tab == Tab::Procs { size::CARD_AIR } else { SIDES };
    let (iw, ih) = (w - 2.0 * ui::whole(sides), h - 2.0 * ui::whole(OVER));
    let row = |parts: Vec<Element<Msg>>| ui::row(parts).with(|s| s.height = Some(size::MAIN));
    let own = match m.tab {
        Tab::Graph => ui::row(vec![interval(m.interval())]),
        Tab::Sensors => ui::row(vec![]),
        Tab::Procs => ui::row(vec![orders(st).with(|s| s.width = Some(if room.upright { ORDERS } else { ORDER }))]),
    };
    // Beside the bar it goes with the view; on top it is by the views, which
    // stay.
    let own = own.halign(Align::End);
    let own = if room.upright { own } else { own.transition(format!("metrics-of-{:?}", m.tab)) };
    let (head, gap) = match m.tab {
        _ if !room.upright => {
            let views = views(st).transition(HEAD_KEY).with(|s| s.width = Some(iw - ORDER - size::ENDS));
            (Some(row(vec![views, own.expand(true)])), match m.tab {
                Tab::Graph => 2.0 * size::BETWEEN,
                Tab::Sensors => size::BETWEEN,
                Tab::Procs => TOP_LIST,
            })
        }
        // They start where the row would.
        Tab::Sensors => (None, 0.0),
        Tab::Graph => (Some(row(vec![reach(m.top()).valign(Align::End).expand(true), own])), size::BETWEEN),
        Tab::Procs => (Some(row(vec![own.expand(true)])), size::BETWEEN),
    };
    let left = ih - if head.is_some() { ui::whole(size::MAIN) + ui::whole(gap) } else { 0.0 };
    let body = match m.tab {
        Tab::Graph => graph(st, (iw, left), !room.upright),
        Tab::Sensors => sensors(st, (iw, left)),
        Tab::Procs => procs(st, left, if room.upright { (size::MAIN, size::BETWEEN) } else { (size::LEAST, size::ROWS) }),
    };
    // From a view to the next it is the same place: known also to a pointer
    // that was there before the list.
    let body = ui::column(vec![body.expand(true)]).on_hover(|on| act(Act::Over(on))).with(|s| (s.width, s.height, s.margin.top) = (Some(iw), Some(left), gap));
    let head = head.unwrap_or_else(|| ui::row(vec![]));
    let all = if room.upright {
        ui::column(vec![head, body]).transition(MAIN_KEY)
    } else {
        ui::column(vec![head, body.transition(MAIN_KEY)])
    };
    p::card(0.0, 0.0, vec![all]).with(|s| {
        s.padding = Edges::vh(OVER, sides);
        s.height = Some(h);
    })
}

// ---------------------------------------------------------------- the machine

/// The color of a series for a glyph of its own.
fn letter(i: usize) -> Color {
    [k::pink, k::sky, k::peach, k::violet][i]()
}
/// Name and color of each series.
fn color(i: usize) -> Color {
    k::hue(["pink", "blue", "orange", "purple"][i], letter(i))
}
fn series_name(st: &State, i: usize) -> String {
    match i {
        0 => "CPU".into(),
        1 => "RAM".into(),
        _ => vstr(&st.topic("metrics")["gpus"][i - 2], "name").trim_start_matches("GeForce ").into(),
    }
}

fn percent(v: f64) -> String {
    format!("{:.0}%", v)
}
fn gib(bytes: f64) -> String {
    let v = bytes / (1u64 << 30) as f64;
    if v >= 100.0 { format!("{v:.0} GB") } else { format!("{v:.1} GB") }
}
/// "6.6 of 15.5 GB", both as exact.
fn share(v: &Value) -> String {
    let (used, total) = (vnum(v, "used") / (1u64 << 30) as f64, vnum(v, "total"));
    let whole = gib(total);
    let used = if whole.contains('.') { format!("{used:.1}") } else { format!("{used:.0}") };
    if total > 0.0 { format!("{used} {} {whole}", tr("de", "of")) } else { String::new() }
}

/// One part of the machine: what it is, how it is and how busy.
struct Part<'a> {
    /// Its own among the parts, whatever its place.
    id: &'a str,
    icon: &'a str,
    /// Names the icon.
    tip: String,
    name: String,
    note: String,
    pct: Option<f64>,
    temp: Option<f64>,
    asleep: bool,
    /// Its line in the graph, taken out or back with a click.
    series: Option<usize>,
}

/// All of them, `wide`, in the `room` there is if it can be, each `most` tall
/// at most and `apart` from the next; and what they take: up to `give` more
/// than there is before they scroll, which is what rounding may add.
fn parts(st: &State, wide: f32, (room, give): (f32, f32), (most, apart): (f32, f32)) -> (Element<Msg>, f32) {
    let tick = &st.notch.metrics.tick;
    let d = if tick.is_null() { st.topic("metrics") } else { tick };
    let num = |v: &Value, key: &str| v[key].as_f64();
    let (cpu, ram) = (&d["cpu"], &d["ram"]);
    let name = vstr(cpu, "name");
    let mut all = vec![
        Part {
            id: "cpu",
            icon: g::CPU,
            tip: "CPU".into(),
            name: ["AMD ", "Intel "].iter().find_map(|brand| name.strip_prefix(brand)).unwrap_or(name).into(),
            note: String::new(),
            pct: num(cpu, "pct").or_else(|| num(st.topic("sys"), "cpu")),
            temp: num(cpu, "temp"),
            asleep: false,
            series: Some(0),
        },
        Part {
            id: "ram",
            icon: g::MEMORY,
            tip: "RAM".into(),
            name: share(ram),
            note: String::new(),
            pct: num(ram, "pct").or_else(|| num(st.topic("sys"), "ram")),
            temp: None,
            asleep: false,
            series: Some(1),
        },
    ];
    for (i, gpu) in k::items(&d["gpus"]).iter().enumerate().take(SERIES - 2) {
        all.push(Part {
            id: ["gpu0", "gpu1"][i],
            icon: GRAPHICS_CARD,
            tip: "GPU".into(),
            name: vstr(gpu, "name").into(),
            note: String::new(),
            pct: num(gpu, "pct"),
            temp: num(gpu, "temp"),
            asleep: vbool(gpu, "asleep"),
            series: Some(i + 2),
        });
    }
    for disk in k::items(&d["disks"]) {
        let mount = vstr(disk, "mount");
        // Empty for the one of the system.
        let name = mount.rsplit('/').next().unwrap_or(mount);
        let (name, note) = if name.is_empty() { (share(disk), String::new()) } else { (name.to_owned(), share(disk)) };
        all.push(Part {
            id: mount,
            icon: HARD_DRIVE,
            tip: Some(vstr(disk, "model")).filter(|m| !m.is_empty()).unwrap_or(tr("Disco", "Disk")).into(),
            name,
            note,
            pct: num(disk, "pct"),
            temp: num(disk, "temp"),
            asleep: false,
            series: None,
        });
    }
    let (n, gap) = (all.len() as f32, ui::whole(size::BETWEEN));
    let tall = ui::whole(ui::within((room + gap) / n - gap).clamp(LEAST_PART, most));
    let gap = ui::within((room - n * tall) / (n - 1.0).max(1.0)).clamp(gap, ui::whole(apart));
    let own = n * (tall + gap) - gap;
    let fits = own <= room + give.max(0.5);
    let takes = if fits { own } else { room };
    // The very first time they come once they are known.
    let known = k::lit("notch/metrics/known", !d["cpu"].is_null());
    let list = ui::column(all.into_iter().map(|p| part(st, tall, p)).collect()).spacing(gap).with(|s| s.opacity = known);
    if fits {
        return (list.valign(Align::Start).with(|s| (s.width, s.height) = (Some(wide), Some(takes))), takes);
    }
    // What says there is more goes in the air of the card.
    let list = k::scroll("metrics-parts", list).valign(Align::Start).with(|s| (s.width, s.height, s.margin.right) = (Some(wide + k::PAD), Some(takes), -k::PAD));
    (list, takes)
}

/// A box, `tall`, which puts its line in the graph or takes it out: with its
/// color while it is there. A disk has none, and is only read.
fn part(st: &State, tall: f32, p: Part) -> Element<Msg> {
    let on = p.series.is_some_and(|i| st.notch.metrics.drawn(i));
    let lit = k::lit(&format!("notch/metrics/on/{}", p.id), on);
    let own = p.series.map_or(p::dim(), color);
    // A step over its box, also with the pointer on it.
    let step = k::text().alpha(0.10);
    let face = ui::row(vec![k::glyph(p.icon, FACE.1).expand(true)]).tooltip(p.tip).valign(Align::Center).with(|s| {
        (s.width, s.height) = (Some(FACE.0), Some(FACE.0));
        // Its row is a capsule on glass.
        s.radius = Radius::all(if theme::is_glass() { FACE.0 / 2.0 } else { size::FACE_R });
        let ink = p.series.filter(|_| theme::is_glass()).map_or(own, letter);
        (s.color, s.raw_color) = (Some(ink.mix(p::dim_raised(), lit)), true);
        s.background = match p.series {
            Some(_) if lit > 0.0 => Some(if theme::is_glass() { own.alpha(0.20).mix(step, lit) } else { own.mix(k::common(), if theme::is_light() { 0.25 } else { 0.30 }).mix(p::raised(), lit) }),
            Some(_) => Some(step),
            None => None,
        };
    });
    let less = |e: Element<Msg>| e.with(|s| (s.color, s.raw_color) = (Some(p::dim_raised()), true));
    let note = |t: String| less(k::label(t, size::NAME, FontWeight::Normal)).valign(Align::Center);
    let name = k::label(p.name, size::SAYS, FontWeight::Bold).valign(Align::Center).expand(true);
    let mut line = vec![if p.asleep { less(name) } else { name }];
    if !p.note.is_empty() {
        line.push(note(p.note));
    }
    if let Some(t) = p.temp {
        line.push(note(format!("{t:.0}°")));
    }
    let read = if p.asleep {
        less(k::glyph(g::MOON, 18.0)).tooltip(tr("Apagada", "Powered off"))
    } else {
        k::label(p.pct.map(percent).unwrap_or_default(), 17.0, FontWeight::Bold)
    };
    line.push(ui::row(vec![read.halign(Align::End).valign(Align::Center).expand(true)]).with(|s| s.width = Some(READ)));
    let full = tween::paced(&format!("notch/metrics/part/{}", p.id), p.pct.unwrap_or(0.0).round() as f32 / 100.0, k::MS, STEP_MS);
    let empty = if p.series.is_some() { step } else { k::common() };
    let texts = ui::column(vec![
        ui::row(line).spacing(8.0).with(|s| s.height = Some(LINE)),
        meter(full, own.mix(p::dim(), lit), empty).with(|s| s.margin.top = METER.1),
    ]);
    let parts = vec![face, texts.valign(Align::Center).expand(true)];
    let e = match p.series {
        Some(i) => p::boxed(Over::Card, Is::Plain, tall, parts, act(Act::Hide(i))),
        None => ui::row(parts).spacing(size::AIR),
    };
    e.key(format!("metrics-part-{}", p.id)).with(|s| {
        s.height = Some(tall);
        s.padding = Edges { left: 8.0, right: size::ENDS, ..Edges::ZERO };
    })
}

/// How full something is.
fn meter(value: f32, done: Color, empty: Color) -> Element<Msg> {
    let steps = (value.clamp(0.0, 1.0) * 4000.0).round() as u32;
    ui::canvas(draw::gen(("part", steps, done, empty)), move |w, h| draw::meter(w, h, steps as f32 / 4000.0, ink::here(done), ink::here(empty))).with(|s| s.height = Some(METER.0))
}

// ---------------------------------------------------------------- graph

/// What the strip is painted from; two alike share the picture.
#[derive(Clone, PartialEq)]
struct Look {
    /// The last sample: a new one is a new strip.
    edge: f32,
    from: usize,
    span: f32,
    /// The percent at its top.
    top: f32,
    /// Device px: the view, and what the strip has beyond it.
    w: u32,
    h: u32,
    extra: u32,
    scale: f32,
    colors: [Option<Color>; SERIES],
    line: Color,
    /// Its place asks for the opposite inks.
    turned: bool,
}

/// Pixels of a second in a graph `w` wide, `unit` px each.
fn pace(w: f32, span: f32, unit: f32) -> f32 {
    (w - 2.0 * END * unit) / span
}

/// `says`: over its upper line, what it reaches to.
fn graph(st: &State, (w, h): (f32, f32), says: bool) -> Element<Msg> {
    let m = &st.notch.metrics;
    let head = if says { ui::whole(TOP_H) + ui::whole(TOP_GAP) } else { 0.0 };
    let h = (h - head - ui::whole(ROOF)).max(1.0);
    let scale = ui::scale::global().factor();
    let (dw, dh) = ((w * scale).round(), (h * scale).round());
    let span = span(tween::value(ZOOM, m.zoom(), k::MS));
    let (most, n) = (m.top(), m.history.len());
    let top = tween::value(TOP, most, k::MS);
    let edge = m.history.last().map_or(0.0, |p| p.t);
    // A new sample slides in; the strip holds the way it still has to go.
    let shown = tween::paced(EDGE, edge, k::MS, STEP_MS);
    let before = if n > 1 { m.history[n - 2].t } else { edge };
    let px = pace(dw, span, scale);
    let extra = ((edge - before) * px).ceil().clamp(0.0, dw);
    let shift = ((edge - shown) * px).round().clamp(0.0, extra);
    let look = Look {
        edge,
        from: n,
        span,
        top,
        w: dw as u32,
        h: dh as u32,
        extra: extra as u32,
        scale,
        colors: std::array::from_fn(|i| m.drawn(i).then(|| color(i))),
        line: p::raised(),
        turned: false,
    };
    let gen = {
        use std::hash::{Hash, Hasher};
        let mut s = std::collections::hash_map::DefaultHasher::new();
        for v in [look.edge, look.span, look.top, dw, dh, shift, extra] {
            v.to_bits().hash(&mut s);
        }
        (look.from, look.colors, look.line, "metrics").hash(&mut s);
        s.finish()
    };
    let history = m.history.clone();
    let canvas = ui::canvas(gen, move |w, h| {
        static STRIP: Mutex<Option<(Look, Pixmap)>> = Mutex::new(None);
        let mut strip = STRIP.lock().unwrap_or_else(|e| e.into_inner());
        let look = Look { turned: ink::turned_here(), ..look.clone() };
        if strip.as_ref().is_none_or(|(l, _)| *l != look) {
            *strip = Some((look.clone(), paint(&look, &history)?));
        }
        window(&strip.as_ref()?.1, w, h, shift as u32)
    });
    let mut layers = vec![canvas];
    if let Some(x) = m.hover {
        layers.extend(readout(st, x, shown, (span, top), w, h));
    }
    let area = ui::overlay(layers).key("metrics-graph").with(|s| s.height = Some(h)).on_pointer(|p| {
        act(match p.phase {
            PointerPhase::Leave => Act::Hover(None),
            PointerPhase::Scroll(d) => Act::ZoomBy(if d == ScrollDir::Up { 0.05 } else { -0.05 }),
            _ => Act::Hover(Some((p.x / p.w.max(1.0)).clamp(0.0, 1.0))),
        })
    });
    let edge = p::raised();
    let roof = ui::canvas(draw::gen(("roof", edge)), move |w, h| {
        let (mut pm, c) = (Pixmap::new(w, h)?, ink::here(edge));
        pm.fill(tiny_skia::Color::from_rgba8(c.r, c.g, c.b, c.a));
        Some(pm)
    });
    let roof = if theme::is_glass() { roof.expand(false) } else { ui::row(vec![]).with(|s| s.background = Some(edge)) };
    let roof = roof.with(|s| s.height = Some(ROOF));
    let mut all = vec![roof, area];
    if says {
        all.insert(0, reach(most).with(|s| s.margin.bottom = TOP_GAP));
    }
    ui::column(all)
}
/// The line it reaches to.
const ROOF: f32 = 1.5;

/// The percent the upper line is.
fn reach(top: f32) -> Element<Msg> {
    let says = p::dimmed(k::label(percent(top.into()), size::SMALL, FontWeight::Normal)).valign(Align::End);
    ui::row(vec![says]).key("metrics-top").with(|s| s.height = Some(TOP_H))
}

/// How often there is a sample.
fn interval(ms: i64) -> Element<Msg> {
    let every = if ms % 1000 == 0 { format!("{} s", ms / 1000) } else { format!("{:.1} s", ms as f32 / 1000.0) };
    room::noted(Over::Card, g::CLOCK, &every, act(Act::Pace(1)))
        .with(|s| s.width = Some(PACE))
        .key("metrics-interval")
        .tooltip(tr("Intervalo", "Interval"))
        .on_right_click(act(Act::Pace(-1)))
        .on_scroll(|d| act(Act::Interval(if d == ScrollDir::Up { STEP } else { -STEP })))
}

/// Height of a value in a graph `h` high that reaches to `most`, `unit` px
/// each: the line is whole at both ends, and over the one the graph stands on.
fn level(v: f32, most: f32, h: f32, unit: f32) -> f32 {
    let (top, bottom) = (PAD * unit, h - (BASE + PAD) * unit);
    bottom - (v / most).clamp(0.0, 1.0) * (bottom - top)
}

/// Runs of consecutive samples of a series that are in view, as (x, y).
fn runs(l: &Look, points: &[Point], i: usize) -> Vec<Vec<(f32, f32)>> {
    let (end, h) = ((l.w + l.extra) as f32 - END * l.scale, l.h as f32);
    let px = pace(l.w as f32, l.span, l.scale);
    let x = |t: f32| end - (l.edge - t) * px;
    // From one before the left edge, so the line enters from outside.
    let first = points.partition_point(|p| x(p.t) < 0.0).saturating_sub(1);
    let mut out: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut last: Option<f32> = None;
    for p in &points[first..] {
        if p.v[i].is_nan() {
            last = None;
            continue;
        }
        let xy = (x(p.t), level(p.v[i], l.top, h, l.scale));
        match (last, out.last_mut()) {
            (Some(t), Some(run)) if p.t - t < HOLE => run.push(xy),
            _ => out.push(vec![xy]),
        }
        last = Some(p.t);
    }
    out.retain(|r| r.len() > 1);
    out
}

/// Slopes for a smooth line that never goes past its samples (monotone
/// cubic, Fritsch and Carlson).
fn slopes(p: &[(f32, f32)]) -> Vec<f32> {
    let d: Vec<f32> = p.windows(2).map(|w| (w[1].1 - w[0].1) / (w[1].0 - w[0].0).max(0.001)).collect();
    let mut m = vec![0.0; p.len()];
    m[0] = d[0];
    m[p.len() - 1] = d[d.len() - 1];
    for i in 1..d.len() {
        if d[i - 1] * d[i] > 0.0 {
            m[i] = 2.0 * d[i - 1] * d[i] / (d[i - 1] + d[i]);
        }
    }
    m
}

fn paint(l: &Look, points: &[Point]) -> Option<Pixmap> {
    use tiny_skia::{LineCap, LineJoin, Paint, PathBuilder, Rect, Stroke, Transform};
    let (w, h) = (l.w + l.extra, l.h);
    let mut pm = Pixmap::new(w, h)?;
    let ink = |c: Color, anti_alias| {
        let c = if l.turned { ink::turned(c, 1.0) } else { c };
        let mut ink = Paint { anti_alias, ..Default::default() };
        ink.set_color_rgba8(c.r, c.g, c.b, c.a);
        ink
    };
    let base = (BASE * l.scale).round().max(1.0);
    pm.fill_rect(Rect::from_xywh(0.0, h as f32 - base, w as f32, base)?, &ink(l.line, false), Transform::identity(), None);
    let stroke = Stroke { width: STROKE * l.scale, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
    // The first series goes last: over the others.
    for i in (0..SERIES).rev() {
        let Some(color) = l.colors[i] else { continue };
        for run in runs(l, points, i) {
            let m = slopes(&run);
            let mut b = PathBuilder::new();
            b.move_to(run[0].0, run[0].1);
            for (j, p) in run.windows(2).enumerate() {
                let third = (p[1].0 - p[0].0) / 3.0;
                b.cubic_to(p[0].0 + third, p[0].1 + m[j] * third, p[1].0 - third, p[1].1 - m[j + 1] * third, p[1].0, p[1].1);
            }
            pm.stroke_path(&b.finish()?, &ink(color, true), &stroke, Transform::identity(), None);
        }
    }
    Some(pm)
}

/// The part of the strip in view.
fn window(strip: &Pixmap, w: u32, h: u32, shift: u32) -> Option<Pixmap> {
    let mut out = Pixmap::new(w, h)?;
    let (sw, w4) = (strip.width() as usize * 4, w as usize * 4);
    let x0 = strip.width().saturating_sub(w + shift) as usize * 4;
    let len = w4.min(sw - x0);
    for y in 0..strip.height().min(h) as usize {
        out.data_mut()[y * w4..y * w4 + len].copy_from_slice(&strip.data()[y * sw + x0..y * sw + x0 + len]);
    }
    Some(out)
}

/// The sample under the pointer: a line across, a dot on each series and
/// its values.
fn readout(st: &State, x: f32, shown: f32, (span, top): (f32, f32), w: f32, h: f32) -> Vec<Element<Msg>> {
    let m = &st.notch.metrics;
    let at = |p: &Point| w - END - (shown - p.t) * pace(w, span, 1.0);
    let Some(p) = m
        .history
        .iter()
        .filter(|p| (0.0..=w).contains(&at(p)))
        .min_by(|a, b| (at(a) - x * w).abs().total_cmp(&(at(b) - x * w).abs()))
        .filter(|p| (at(p) - x * w).abs() < 48.0)
    else {
        return Vec::new();
    };
    let px = at(p);
    let place = |e: Element<Msg>, x: f32, y: f32| {
        e.halign(Align::Start).valign(Align::Start).with(|s| {
            s.margin.left = x.round();
            s.margin.top = y.round();
        })
    };
    let round = |c: Color, size: f32| {
        ui::row(vec![]).with(|s| {
            (s.width, s.height) = (Some(size), Some(size));
            s.radius = Radius::all(size / 2.0);
            s.background = Some(c);
        })
    };
    let mut out = vec![place(k::vline(), px.min(w - 1.0), 0.0).with(|s| {
        s.height = Some(h - BASE);
        s.background = Some(p::dots());
    })];
    let mut rows = Vec::new();
    for i in (0..SERIES).filter(|i| m.drawn(*i) && !p.v[*i].is_nan()) {
        const DOT: f32 = 12.0;
        let dot = round(color(i), DOT).with(|s| {
            if !theme::is_glass() {
                s.border_width = 2.0;
                s.border_color = Some(k::pane());
            }
        });
        out.push(place(dot, (px - DOT / 2.0).clamp(0.0, w - DOT), level(p.v[i], top, h, 1.0) - DOT / 2.0));
        rows.push(
            ui::row(vec![
                round(color(i), 8.0).valign(Align::Center),
                k::label(series_name(st, i), k::BODY, FontWeight::Medium).valign(Align::Center).expand(true).with(|s| (s.color, s.raw_color) = (Some(p::dim_raised()), true)),
                k::bold(percent(p.v[i].into())).valign(Align::Center),
            ])
            .spacing(k::GAP),
        );
    }
    let ago = (m.history.last().map_or(p.t, |l| l.t) - p.t).round() as i64;
    let when = match ago {
        ..=0 => tr("ahora", "now").to_owned(),
        1..=59 => format!("−{ago} s"),
        _ => format!("−{}:{:02}", ago / 60, ago % 60),
    };
    rows.insert(0, k::bold(when));
    const BOX: f32 = 164.0;
    let left = if px + 12.0 + BOX > w { px - 12.0 - BOX } else { px + 12.0 };
    let card = ui::column(rows).spacing(4.0).with(|s| {
        s.width = Some(BOX);
        s.padding = Edges::vh(10.0, 14.0);
        s.radius = Radius::all(size::BOX_R);
        s.fill(k::over(p::raised()));
        s.shadows = k::over_shadow();
    });
    out.push(place(card, left.max(0.0), 0.0));
    out
}

// ---------------------------------------------------------------- threads and sensors

fn rate(v: &Value) -> String {
    match v.as_f64() {
        Some(b) if b >= 1e6 => format!("{:.1} MB/s", b / 1e6),
        Some(b) => format!("{:.0} KB/s", b / 1e3),
        None => "–".into(),
    }
}

/// Nothing here is pressed: no boxes.
fn sensors(st: &State, (w, h): (f32, f32)) -> Element<Msg> {
    /// The title of some figures and each of them, and the most there are.
    const TITLE: f32 = 24.0;
    const FIGURE: f32 = 24.0;
    const MOST: f32 = 4.0;
    /// The number under a thread, and the air over it.
    const NUMBER: (f32, f32) = (24.0, 16.0);
    const OVER_NUMBER: f32 = 5.0;
    const BAR: f32 = 6.0;
    const APART: f32 = 24.0;
    /// Over and under all of it, and at the sides of the figures.
    const AIR: f32 = 4.0;
    const EDGE: f32 = 5.0;
    let d = st.topic("metrics");
    let value = |icon: Option<&str>, name: &str, v: String| {
        let mut row: Vec<_> = icon.map(|i| p::dimmed(k::glyph(i, k::BODY))).into_iter().collect();
        row.push(p::dimmed(k::label(name, size::SMALL, FontWeight::Normal)).valign(Align::Center).expand(true));
        row.push(k::label(v, size::SMALL, FontWeight::Bold).valign(Align::Center));
        ui::row(row).spacing(6.0).with(|s| s.height = Some(FIGURE))
    };
    let group = |icon: &str, title: &str, rows: Vec<Element<Msg>>| {
        let title = k::label(title, size::NAME, FontWeight::Bold).valign(Align::Center).expand(true);
        let icon = k::glyph(icon, 18.0).with(|s| (s.color, s.raw_color) = (Some(p::dim_raised()), true));
        let head = ui::row(vec![icon, title]).spacing(8.0).with(|s| s.height = Some(TITLE));
        ui::column(std::iter::once(head).chain(rows).collect()).valign(Align::Start)
    };

    let net = &d["net"];
    let link = &st.topic("sys")["network"];
    let name = Some(vstr(link, "ssid")).filter(|s| !s.is_empty()).unwrap_or(vstr(net, "iface"));
    let wifi = vstr(link, "type") == "wifi";
    let mut groups = vec![group(
        if wifi { g::WIFI } else { g::ETHERNET },
        if name.is_empty() { tr("Red", "Network") } else { name },
        vec![
            value(Some(ARROW_DOWN), tr("Bajada", "Down"), rate(&net["rx"])),
            value(Some(ARROW_UP), tr("Subida", "Up"), rate(&net["tx"])),
        ],
    )];

    let fan_name = |n: &str| match n {
        "" => tr("Ventilador", "Fan").to_owned(),
        "mid" => tr("Centro", "Middle").to_owned(),
        n => n.to_uppercase(),
    };
    let fans: Vec<Element<Msg>> = k::items(&d["fans"])
        .iter()
        .map(|f| value(None, &fan_name(vstr(f, "name")), format!("{:.0} rpm", vnum(f, "rpm"))))
        .collect();

    let mut power = Vec::new();
    for (i, gpu) in k::items(&d["gpus"]).iter().enumerate() {
        if let Some(w) = gpu["watts"].as_f64() {
            // An AMD GPU inside the processor reports the whole chip.
            let name = if i == 0 && !vstr(gpu, "name").contains("RTX") { "CPU + iGPU".into() } else { series_name(st, i + 2) };
            power.push(value(None, &name, format!("{w:.1} W")));
        }
    }
    let bat = &d["battery"];
    if let Some(p) = bat["pct"].as_f64() {
        let w = vnum(bat, "watts");
        let sign = match vstr(bat, "status") {
            "Discharging" => "−",
            "Charging" => "+",
            _ => "",
        };
        let v = if sign.is_empty() || w <= 0.0 { percent(p) } else { format!("{}  {sign}{w:.1} W", percent(p)) };
        power.push(value(None, tr("Batería", "Battery"), v));
    }
    let up = vstr(st.topic("sys"), "uptime");
    if !up.is_empty() {
        power.push(value(None, tr("Encendida", "Uptime"), up.into()));
    }
    // They are measured only here: they come in a moment later, each in the
    // place it will have.
    let known = !d["fans"].is_null();
    let come = k::lit("notch/metrics/sensed", known) * f32::from(u8::from(known));
    for (icon, title, rows) in [(g::FAN, tr("Ventiladores", "Fans"), fans), (g::LIGHTNING, tr("Energía", "Power"), power)] {
        if !rows.is_empty() || !known {
            groups.push(group(icon, title, rows).with(|s| s.opacity = come));
        }
    }
    let groups = ui::row(groups).spacing(APART).homogeneous(true).valign(Align::End).expand(true).with(|s| s.padding = Edges::vh(0.0, EDGE));

    let threads = k::items(&d["cpu"]["threads"]);
    let n = threads.len().max(1) as f32;
    // Its number under each, if they fit.
    let numbers = w / n >= NUMBER.0;
    let figures = ui::whole(TITLE) + MOST * ui::whole(FIGURE);
    let top = ui::within(h - 2.0 * AIR - figures - 2.0 * size::BETWEEN);
    let tall = ui::within(top - if numbers { NUMBER.1 + OVER_NUMBER } else { 0.0 }).max(8.0);
    let wide = (w / n * 0.5).floor().clamp(2.0, BAR);
    // Each in the middle of its part, all of them alike.
    let bars = threads
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let v = v.as_f64().unwrap_or(0.0);
            let f = tween::paced(&format!("notch/metrics/thread/{i}"), v as f32 / 100.0, k::MS, STEP_MS).clamp(0.0, 1.0);
            let fill = ui::row(vec![]).with(|s| {
                s.height = Some((tall * f).round().max(if v > 0.0 { wide } else { 0.0 }));
                s.radius = Radius::all(wide / 2.0);
                s.background = Some(color(0));
            });
            let track = ui::column(vec![ui::spacer(), fill]).halign(Align::Center).with(|s| {
                (s.width, s.height) = (Some(wide), Some(tall));
                s.radius = Radius::all(wide / 2.0);
                s.background = Some(p::raised());
            });
            let mut col = vec![track];
            if numbers {
                let read = p::dimmed(k::label(format!("{v:.0}"), 13.0, FontWeight::Normal)).halign(Align::Center).valign(Align::Center);
                col.push(ui::row(vec![read.expand(true)]).with(|s| (s.height, s.margin.top) = (Some(NUMBER.1), OVER_NUMBER)));
            }
            ui::column(col)
        })
        .collect();
    let bars = ui::row(bars).homogeneous(true).with(|s| s.height = Some(top));
    ui::column(vec![bars, groups]).with(|s| s.padding = Edges::vh(AIR, 0.0))
}

// ---------------------------------------------------------------- processes

/// As many as fit in `h`, whole, and the rest under them: at least so tall and
/// so far apart. Under a bar on top they are closer, and one more is in sight.
fn procs(st: &State, h: f32, (least, between): (f32, f32)) -> Element<Msg> {
    let m = &st.notch.metrics;
    let list = k::items(if m.held.is_null() { &st.topic("metrics")["procs"] } else { &m.held });
    // They are read only here: they come in a moment later.
    let come = k::lit("notch/metrics/listed", !list.is_empty());
    let gap = ui::whole(between);
    let seen = ((h + gap) / (ui::whole(least) + gap)).floor().max(1.0);
    let tall = ui::within((h + gap) / seen - gap).clamp(ui::whole(least), ui::whole(PROC));
    let rows = ui::column(list.iter().map(|r| proc(m, r, tall)).collect()).spacing(between).with(|s| s.opacity = come);
    if list.len() as f32 <= seen {
        return rows.valign(Align::Start);
    }
    // What says there is more goes in the air of the card.
    k::scroll("metrics-procs", rows).valign(Align::Start).with(|s| (s.height, s.margin.right) = (Some(seen * (tall + gap) - gap), -k::PAD))
}

/// A process: a click asks if it is to end, in its own row. One of somebody
/// else is only read.
fn proc(m: &Model, r: &Value, tall: f32) -> Element<Msg> {
    let (pid, start) = (vnum(r, "pid") as i64, r["start"].as_u64().unwrap_or(0));
    let (own, gone) = (vbool(r, "own"), vbool(r, "gone"));
    let asked = m.ask == Some((pid, start));
    let inked = |e: Element<Msg>, c: Color| e.with(|s| (s.color, s.raw_color) = (Some(c), true));
    let cell = |t: String, on: bool| {
        let e = k::label(t, size::SAYS, if on { FontWeight::Bold } else { FontWeight::Normal });
        let e = inked(e, if on && own { k::text() } else { p::dim_words() });
        ui::row(vec![ui::spacer(), e.valign(Align::Center)]).with(|s| s.width = Some(69.0))
    };
    let name = inked(k::label(vstr(r, "name"), size::SAYS, FontWeight::Bold), if own { k::text() } else { p::dim_words() });
    let mut row = vec![
        name.valign(Align::Center),
        k::label(pid.to_string(), size::SMALL, FontWeight::Normal).valign(Align::Center).expand(true),
    ];
    if asked {
        // On glass the row is under them, a veil too: one step is enough, and it is read.
        let is = if theme::is_glass() { Is::Plain } else { Is::Main };
        let end = p::ending(p::named(Over::Card, is, None, tr("Terminar", "End"), act(Act::Kill))).on_release().key("metrics-end");
        let keep = inked(k::glyph(g::X, 16.0), p::dim_raised());
        let keep = p::faced(Over::Card, is, keep, act(Act::Keep)).tooltip(tr("Cancelar", "Cancel")).key("metrics-keep");
        let both = [end.with(|s| s.padding = Edges::vh(0.0, 18.0)), keep].map(|e| e.with(|s| s.height = Some(tall)));
        row.push(ui::row(both.into()).spacing(size::BETWEEN));
    } else {
        row.push(cell(format!("{:.1}%", vnum(r, "cpu")), m.sort == Sort::Cpu));
        row.push(cell(
            match vnum(r, "mem") {
                b if b >= 1e9 => gib(b),
                b => format!("{:.0} MB", b / (1u64 << 20) as f64),
            },
            m.sort == Sort::Mem,
        ));
    }
    // Coming from another page the pointer may be taken for being in `main`
    // already: a row says it too.
    let hover = |on| if on { act(Act::Over(true)) } else { Msg::Many(Vec::new()) };
    let mut e = p::boxed(Over::Card, Is::Plain, tall, row, act(Act::Ask(pid, start))).key(format!("metrics-proc-{pid}")).on_hover(hover);
    e = e.with(|s| {
        s.padding = Edges { left: size::ALONE, right: if asked { 0.0 } else { size::ALONE }, ..Edges::ZERO };
        let less = if theme::is_glass() { p::dim_words() } else { p::dim() };
        (s.color, s.raw_color) = (Some(less), true);
    });
    if let Some(s) = &mut e.hover {
        (s.color, s.raw_color) = (Some(p::dim_words()), true);
    }
    if asked || !own || gone {
        (e.on_click, e.hover, e.pressed) = (None, None, None);
    }
    if !own {
        e.style.background = None;
    }
    if gone { k::faint(e) } else { e }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::super::{BarPos, ShellApp};
    use super::super::rog::room::tests::{design, framed, TALL};
    use super::super::{Page, NOTCH};
    use super::*;
    use crate::ui::{fit, App, Kind, Pointer};
    use std::time::Duration;

    fn look(edge: f32, extra: u32) -> Look {
        Look {
            edge,
            from: 0,
            span: 100.0,
            top: 100.0,
            w: 200,
            h: 100,
            extra,
            scale: 1.0,
            colors: [Some(k::pink()), None, None, None],
            line: k::line(),
            turned: false,
        }
    }
    fn at(t: f32, v: f32) -> Point {
        Point { t, v: [v, f32::NAN, f32::NAN, f32::NAN] }
    }

    #[test]
    fn samples_sit_by_their_time_and_holes_break_the_line() {
        let p = [at(0.0, 0.0), at(150.0, 50.0), at(160.0, 100.0), at(190.0, 10.0), at(200.0, 20.0)];
        let r = runs(&look(200.0, 0), &p, 0);
        // 30 s without samples: two lines, the first enters from outside.
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].iter().map(|p| p.0.round()).collect::<Vec<_>>(), [100.0, 120.0]);
        // Whole at the edges: its round end is inside.
        assert_eq!(r[1].last().unwrap().0, 200.0 - END);
        assert_eq!(r[0][1].1, PAD, "100 % stays inside the graph");
        assert_eq!(level(0.0, 50.0, 100.0, 1.0), 100.0 - BASE - PAD, "and 0 % over the line it stands on");
        // With room for the slide the newest sample is still at the end.
        assert_eq!(runs(&look(200.0, 40), &p, 0)[1].last().unwrap().0, 240.0 - END);
        assert!(runs(&look(200.0, 0), &p, 1).is_empty());
    }

    /// The graph reaches to the first quarter over what is in view, and says
    /// which: at 100 % it is the whole scale.
    #[test]
    fn the_graph_reaches_as_high_as_its_lines() {
        let mut m = Model { zoom: Some(zoom_of(60.0)), ..Model::default() };
        assert_eq!(m.top(), 100.0, "nothing is known yet");
        let t0 = Instant::now();
        let then = |m: &mut Model, t: u64, cpu: f32, ram: f32| {
            m.push([cpu, ram, 99.0, f32::NAN], t0 + Duration::from_secs(t));
            m.top()
        };
        assert_eq!(then(&mut m, 0, 3.0, 20.0), 25.0, "the cards are not drawn");
        assert_eq!(then(&mut m, 2, 3.0, 25.0), 25.0);
        assert_eq!(then(&mut m, 4, 26.0, 25.0), 50.0);
        assert_eq!(then(&mut m, 6, 100.0, 25.0), 100.0);
        // It stays there until the peak has left, with the line that comes from it.
        assert_eq!(then(&mut m, 65, 51.0, 25.0), 100.0);
        assert_eq!(then(&mut m, 67, 10.0, 25.0), 100.0);
        assert_eq!(then(&mut m, 126, 10.0, 25.0), 75.0);
        assert_eq!(then(&mut m, 200, 10.0, 25.0), 25.0);
        m.turned[2] = true;
        assert_eq!(m.top(), 100.0);
        // The highest of the lines is always whole, and in the upper half but
        // under the first quarter.
        for v in 1..=100 {
            let most = (v as f32 / QUARTER).ceil() * QUARTER;
            let y = level(v as f32, most, 200.0, 1.0);
            assert!(y >= PAD && (v <= 12 || y <= 100.0), "{v} at {y}");
        }
        let app = machine("left", "en", 2, 1, 16);
        let e = page(&app.st, design(true, 1280.0));
        let says = find(&e, "metrics-top").unwrap();
        let mut all = Vec::new();
        words(says, &mut Vec::new(), &mut all);
        assert_eq!(all[0].1, "75%", "memory is a bit over the half");
        cfg::install(cfg::Settings::builtin());
    }

    #[test]
    fn the_curve_never_passes_its_samples() {
        let p = [(0.0, 10.0), (10.0, 10.0), (20.0, 90.0), (30.0, 40.0), (40.0, 40.0)];
        assert_eq!(slopes(&p), [0.0; 5]);
        let up = slopes(&[(0.0, 0.0), (10.0, 10.0), (20.0, 40.0)]);
        assert!(up[1] > 1.0 && up[1] < 3.0, "{up:?}");
    }

    #[test]
    fn closed_the_history_comes_from_the_bar_and_open_from_the_service() {
        let mut app = ShellApp::new();
        let st = &mut app.st;
        let at = Instant::now();
        let loads = vec![(at, 7.0, 21.0), (at + Duration::from_secs(5), 8.0, 21.0)];
        st.notch.metrics.catch_up(loads.clone());
        assert_eq!(st.notch.metrics.history[0].v[..2], [7.0, 21.0]);
        // Only what is new since then.
        st.notch.metrics.catch_up(loads);
        assert_eq!(st.notch.metrics.history.len(), 2);
        opened(st);
        let tick = |seq: u64| serde_json::json!({"seq": seq, "cpu": {"pct": 3.0}, "ram": {"pct": 20.0}, "gpus": [{"pct": 9.0}, {"pct": null}]});
        for seq in [0, 1, 1, 2] {
            st.topics.insert("metrics", tick(seq));
            topic(st, "metrics");
        }
        let h = &st.notch.metrics.history;
        assert_eq!(h.len(), 4, "a view change repeats the tick");
        assert!(h[3].v[2] == 9.0 && h[3].v[3].is_nan());
        // And its figures don't change those of the parts.
        for (seq, says) in [(2, "3%"), (3, "64%")] {
            let mut d = tick(seq);
            d["cpu"]["pct"] = 64.0.into();
            st.topics.insert("metrics", d);
            topic(st, "metrics");
            let mut all = Vec::new();
            words(&parts(st, 340.0, (300.0, 0.0), PART).0, &mut Vec::new(), &mut all);
            assert!(all.iter().any(|(_, t, _)| t == says), "{says}: {all:?}");
        }
        // Open again, what it tells before its first percentages changes
        // nothing, and the first ones do, whatever their number.
        closed(st);
        opened(st);
        let mut d = tick(0);
        d["cpu"]["pct"] = Value::Null;
        for (d, says) in [(d, 64.0), (tick(3), 3.0)] {
            st.topics.insert("metrics", d);
            topic(st, "metrics");
            assert_eq!(st.notch.metrics.tick["cpu"]["pct"], says);
        }
        closed(st);
    }

    /// Opened a minute after the bar, the graph is of that minute, from one
    /// edge to the other, and grows with what is known up to what was asked.
    #[test]
    fn the_graph_is_never_empty_on_its_left() {
        let mut m = Model { zoom: Some(0.4), ..Model::default() };
        let t0 = Instant::now();
        let upto = |m: &mut Model, s: u64| {
            let from = m.history.last().map_or(0, |p| p.t as u64 + 5);
            for s in (from..=s).step_by(5) {
                m.push([10.0, 20.0, f32::NAN, f32::NAN], t0 + Duration::from_secs(s));
                m.fit(false);
            }
        };
        upto(&mut m, 60);
        m.fit(true);
        let view = |m: &Model| span(m.zoom());
        assert!((view(&m) - 60.0).abs() < 0.1, "{}", view(&m));
        let l = Look { span: view(&m), ..look(60.0, 0) };
        assert!((runs(&l, &m.history, 0)[0][0].0 - END).abs() < 0.1, "from the left edge");
        // Not with every sample.
        upto(&mut m, 100);
        assert!((view(&m) - 60.0).abs() < 0.1);
        upto(&mut m, 120);
        assert!((view(&m) - 120.0).abs() < 0.1, "{}", view(&m));
        upto(&mut m, 500);
        assert!((view(&m) - span(0.4)).abs() < 0.1, "never past what was asked for");
        // Only what is drawn counts: this one is known for less.
        m.turned = [true, true, true, false];
        m.push([10.0, 20.0, 5.0, f32::NAN], t0 + Duration::from_secs(500));
        m.push([10.0, 20.0, 5.0, f32::NAN], t0 + Duration::from_secs(530));
        m.fit(true);
        assert!((view(&m) - 30.0).abs() < 0.1, "{}", view(&m));
    }

    #[test]
    fn interval_and_zoom_are_saved_after_the_last_change() {
        let mut app = ShellApp::new();
        let st = &mut app.st;
        assert!(matches!(update(st, Act::Interval(STEP))[..], [Msg::Arm(SAVE, _)]));
        update(st, Act::Interval(STEP));
        update(st, Act::ZoomBy(9.0));
        let saved = timer(st, SAVE);
        assert!(matches!(&saved[..], [Msg::Setting(_, Val::Int(2300)), Msg::Setting(_, Val::Float(z))] if *z == 1.0), "{saved:?}");
        assert!(timer(st, SAVE).is_empty());
        for _ in 0..200 {
            update(st, Act::Interval(-STEP));
        }
        assert_eq!(st.notch.metrics.interval(), 500);
        assert_eq!((span(0.0), span(1.0).round()), (FAR, NEAR));
        assert!((zoom_of(span(0.4)) - 0.4).abs() < 1e-5);
        // Clicks go through a few, around; the right button, back.
        let mut pace = |by| {
            update(st, Act::Pace(by));
            st.notch.metrics.interval()
        };
        assert_eq!([1, 1, 1, 1, 1].map(&mut pace), [1000, 2000, 5000, 10_000, 500]);
        assert_eq!([-1, -1].map(&mut pace), [10_000, 5000]);
        // Out of what is known the wheel changes nothing on screen, and what
        // was asked for before is not forgotten.
        let m = &mut st.notch.metrics;
        (m.zoom, m.history) = (Some(0.2), Arc::default());
        update(st, Act::ZoomBy(-0.05));
        assert_eq!((st.notch.metrics.asked(), st.notch.metrics.zoom()), (0.2, 1.0));
        update(st, Act::ZoomBy(0.05));
        assert_eq!(st.notch.metrics.asked(), 1.0);
    }

    #[test]
    fn a_process_needs_a_second_click() {
        let mut app = ShellApp::new();
        let st = &mut app.st;
        assert_eq!(key(st, &KeyPress::Escape).map(|v| v.len()), None);
        update(st, Act::Ask(1, 2));
        assert!(key(st, &KeyPress::Escape).is_some());
        assert_eq!(st.notch.metrics.ask, None);
    }

    /// The arrows go from a view to the next, and past the last one they are
    /// left to the dots.
    #[test]
    fn the_arrows_walk_the_views() {
        let mut app = ShellApp::new();
        let st = &mut app.st;
        assert!(key(st, &KeyPress::Left).is_none());
        for t in [Tab::Sensors, Tab::Procs] {
            assert!(key(st, &KeyPress::Right).is_some());
            assert_eq!(st.notch.metrics.tab, t);
        }
        assert!(key(st, &KeyPress::Right).is_none());
        assert!(key(st, &KeyPress::Left).is_some());
    }

    /// The page open on a machine with everything, or as little as it can be.
    fn machine(pos: &str, language: &str, gpus: usize, disks: usize, threads: usize) -> ShellApp {
        let mut s = cfg::Settings::builtin();
        for (k, v) in [("notch.enabled", "on"), ("bar.position", pos), ("general.language", language)] {
            s.set_cli(k, v).unwrap();
        }
        cfg::install(s);
        let mut app = ShellApp::new();
        let st = &mut app.st;
        st.pos = BarPos::parse(pos).unwrap();
        st.notch.page = Some(Page::Metrics);
        st.open.insert(NOTCH);
        let from = Instant::now() - Duration::from_secs(400);
        let wave = |i: f32, a: f32, b: f32| (a + b * ((i * 0.37).sin() * 0.6 + (i * 0.11).cos() * 0.4 + (i * 1.7).sin() * 0.25)).clamp(0.5, 99.0);
        for i in 0..190 {
            let f = i as f32;
            let v = [wave(f, 24.0, 22.0), 51.0 + (f * 0.02).sin() * 4.0, wave(f * 0.6, 62.0, 26.0), wave(f * 0.4, 9.0, 8.0)];
            st.notch.metrics.push(v, from + Duration::from_millis(2100 * i));
        }
        st.notch.metrics.fit(true);
        const GB: f64 = 1.0737e9;
        let procs: Vec<Value> = [
            ("firefox", 41231, 14.2, 2.1e9, true),
            ("gnome-shell", 2011, 6.0, 4.4e8, true),
            ("editor", 5512, 3.1, 7.7e8, true),
            ("kworker/u64:3", 811, 1.0, 0.0, false),
            ("blender", 9921, 0.8, 5.0e8, true),
            ("xterm", 7331, 0.4, 1.2e8, true),
            ("nosbar", 7001, 0.2, 9.0e7, true),
            ("pipewire", 1204, 0.2, 2.2e7, true),
            ("Isolated Web Content", 41532, 0.2, 3.1e8, true),
            ("systemd", 1, 0.1, 1.4e7, false),
            ("thunderbird", 2291, 0.1, 1.9e8, true),
            ("NetworkManager", 902, 0.0, 2.4e7, false),
        ]
        .iter()
        .map(|p| serde_json::json!({"pid": p.1, "start": 1, "name": p.0, "cpu": p.2, "mem": p.3, "own": p.4}))
        .collect();
        let gpu = [
            serde_json::json!({"name": "Radeon 780M", "asleep": false, "pct": 76.0, "temp": 61.0, "watts": 25.2}),
            serde_json::json!({"name": "GeForce RTX 4060", "asleep": gpus == 1, "pct": 0.0, "temp": 48.0, "watts": 11.4}),
        ];
        let disk = |mount: &str, used: f64, total: f64| serde_json::json!({"mount": mount, "model": "NVMe SSD 1 TB", "used": used * GB, "total": total * GB, "pct": used * 100.0 / total, "temp": 30.0});
        let disk = [disk("/", 386.0, 500.0), disk("/home", 1210.4, 1863.0), disk("/run/media/me/My USB", 12.0, 57.6)];
        let load = [62.0, 14.0, 33.0, 8.0, 5.0, 100.0, 21.0, 2.0, 0.0, 44.0, 12.0, 7.0, 9.0, 16.0, 3.0, 27.0];
        st.topics.insert("sys", serde_json::json!({"uptime": "12d 14:12", "network": {"type": "wifi", "ssid": "HomeNetwork5G"}}));
        st.topics.insert("metrics", serde_json::json!({
            "seq": 1,
            "cpu": {"name": "AMD Ryzen 7 7840HS", "pct": 12.4, "temp": 52.0, "threads": load.iter().cycle().take(threads).collect::<Vec<_>>()},
            "ram": {"used": 6.6 * GB, "total": 15.5 * GB, "pct": 43.0},
            "gpus": gpu[..gpus],
            "disks": disk[..disks],
            "net": {"iface": "wlan0", "rx": 1_840_000.0, "tx": 62_000.0},
            "fans": [{"name": "cpu", "rpm": 3700}, {"name": "gpu", "rpm": 3500}, {"name": "mid", "rpm": 6700}],
            "battery": {"pct": 100, "status": "Discharging", "watts": 18.4},
            "procs": procs,
        }));
        topic(st, "metrics");
        app
    }

    fn kids(e: &Element<Msg>) -> impl Iterator<Item = &Element<Msg>> {
        (0..ui::child_count(e)).filter_map(|i| ui::child_at(e, i))
    }
    fn find<'a>(e: &'a Element<Msg>, key: &str) -> Option<&'a Element<Msg>> {
        if e.key.as_deref() == Some(key) { Some(e) } else { kids(e).find_map(|c| find(c, key)) }
    }
    /// The words of a tree, with what each would take whole.
    fn words(e: &Element<Msg>, path: &mut Vec<u32>, out: &mut Vec<(Vec<u32>, String, f32)>) {
        // What only shows on the way from one view to the next is not read.
        if e.transition_lens.is_some() || e.shows == ui::Shows::Moving {
            return;
        }
        if let Kind::Text { text, .. } = &e.kind {
            if e.style.font != Some(ui::Font::Phosphor) && !text.is_empty() {
                let e = k::label(text, e.style.font_size.unwrap(), e.style.font_weight.unwrap());
                out.push((path.clone(), text.clone(), ui::measure(e, 2000.0).0));
            }
        }
        for (i, c) in kids(e).enumerate() {
            path.push(i as u32);
            words(c, path, out);
            path.pop();
        }
    }
    fn within(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
        a.0 >= b.0 - 0.5 && a.1 >= b.1 - 0.5 && a.0 + a.2 <= b.0 + b.2 + 0.5 && a.1 + a.3 <= b.1 + b.3 + 0.5
    }
    /// The room of the design under a bar on top.
    fn top() -> Room {
        design(false, 1280.0)
    }
    /// The rooms there are, on every monitor.
    fn rooms() -> Vec<Room> {
        TALL.iter().flat_map(|h| [design(true, *h), design(false, *h)]).collect()
    }

    /// In every room, in both languages, with few parts and with all there can
    /// be: everything in its place, whole, and nothing over something else.
    #[test]
    fn every_view_fits_and_is_read_whole() {
        for (language, gpus, disks, threads) in [("es", 2, 1, 16), ("en", 2, 3, 24), ("es", 1, 2, 64), ("en", 0, 0, 4)] {
            let mut app = machine("top", language, gpus, disks, threads);
            for room in rooms() {
                for tab in TABS {
                    app.st.notch.metrics.tab = tab;
                    let (w, h) = room.size;
                    let what = format!("{room:?} {language} {gpus} {disks} {tab:?}");
                    let (own, high) = ui::measure(page(&app.st, room), w);
                    assert!(own <= w + 0.5 && high <= h + 0.5, "{what}: {own}x{high}");
                    let e = page(&app.st, room).with(|s| (s.width, s.height) = (Some(w), Some(h)));
                    // The tabs have their corner, with a gap around it.
                    let tabs = (w - room.corner.0, 0.0, room.corner.0, room.corner.1);
                    let over = |r: &(f32, f32, f32, f32), q: &(f32, f32, f32, f32)| r.0 < q.0 + q.2 && q.0 < r.0 + r.2 && r.1 + 2.0 < q.1 + q.3 && q.1 + 2.0 < r.1 + r.3;
                    let mut all = Vec::new();
                    words(&e, &mut Vec::new(), &mut all);
                    let paths: Vec<&[u32]> = all.iter().map(|w| w.0.as_slice()).collect();
                    let boxes = ui::boxes(&e, w, h, &paths);
                    assert!(boxes.len() > 12 || gpus == 0, "{what}: {}", boxes.len());
                    // What scrolls may have more under its end.
                    let seen: Vec<String> = ui::texts(&e, w, h).into_iter().map(|t| t.0).collect();
                    let read: Vec<_> = all.iter().zip(&boxes).filter(|((_, word, _), _)| seen.contains(word)).collect();
                    for (i, ((_, word, whole), r)) in read.iter().enumerate() {
                        let rolled = r.1 + r.3 > h - size::CARD_AIR || disks == 3 && r.0 < room.columns().0;
                        assert!(rolled || within(**r, (size::CARD_AIR, 6.0, w - 2.0 * size::CARD_AIR, h - 6.0 - size::CARD_AIR)), "{what}: {word} at {r:?}");
                        assert!(!over(r, &tabs), "{what}: {word} under the tabs");
                        assert!(r.2 >= whole - 1.0, "{what}: {word} is cut, {} of {whole}", r.2);
                        for ((_, other, _), q) in &read[..i] {
                            assert!(rolled || !over(r, q), "{what}: {word} over {other}");
                        }
                    }
                }
            }
        }
        cfg::install(cfg::Settings::builtin());
    }

    /// The same at the scales of a panel: what is whole at 1x still is.
    #[test]
    fn every_view_is_as_good_at_any_scale() {
        let mut found = Vec::new();
        ui::transition::set_motion(ui::transition::Motion::Off);
        for (language, disks) in [("es", 1), ("en", 2)] {
            let mut app = machine("top", language, 2, disks, 16);
            for room in rooms() {
                for tab in TABS {
                    app.st.notch.metrics.tab = tab;
                    for scale in fit::SCALES.into_iter().chain([1.6]) {
                        let all = fit::worse(|| tween::at_rest(|| page(&app.st, room)), room.size, scale);
                        found.extend(all.into_iter().map(|w| format!("{scale:.2} {language} {disks} {room:?} {tab:?}: {w}")));
                    }
                }
            }
        }
        cfg::install(cfg::Settings::builtin());
        assert!(found.is_empty(), "{}:\n{}", found.len(), found[..found.len().min(40)].join("\n"));
    }

    /// The measures of the design (drawn at 1.25), within what
    /// its rounding leaves.
    #[test]
    fn the_page_is_the_one_of_the_design() {
        let mut app = machine("top", "es", 2, 1, 16);
        let near = |st: &State, room: Room, key: &str, (w, h): (f32, f32)| {
            let r = ui::locate(&page(st, room), room.size.0, room.size.1, key).unwrap_or_else(|| panic!("{key}"));
            assert!((r.2 - w / 1.25).abs() <= 2.0 && (r.3 - h / 1.25).abs() <= 1.5, "{key}: {r:?}, drawn {w}x{h}");
            r
        };
        let side = design(true, 1280.0);
        // The three views are of one size: drawn 137.5, 151.3 and 151.3.
        for t in TABS {
            near(&app.st, side, &format!("metrics-tab-{t:?}"), (146.7, 60.0));
        }
        let ids = ["cpu", "ram", "gpu0", "gpu1", "/"].map(|id| format!("metrics-part-{id}"));
        let rows = ids.each_ref().map(|id| near(&app.st, side, id, (699.0, 70.0)));
        assert!(rows.windows(2).all(|r| (r[1].1 - r[0].1 - r[0].3 - size::BETWEEN).abs() < 0.6), "{rows:?}");
        near(&app.st, side, "metrics-interval", (103.7, 60.0));
        near(&app.st, side, "metrics-graph", (695.0, 220.0));
        let rows = ids.each_ref().map(|id| near(&app.st, top(), id, (628.0, 82.0)));
        assert!((rows[4].1 + rows[4].3 - (top().size.1 - size::CARD_AIR)).abs() < 4.0, "down to the end of the card: {rows:?}");
        // The orders of the processes have their place: drawn 184.8.
        for t in TABS {
            near(&app.st, top(), &format!("metrics-tab-{t:?}"), (177.0, 60.0));
        }
        let every = near(&app.st, top(), "metrics-interval", (103.7, 60.0));
        assert!((every.0 + every.2 - (top().size.0 - SIDES)).abs() < 0.6 && (every.1 - 56.0 - OVER).abs() < 0.6, "{every:?}");
        near(&app.st, top(), "metrics-graph", (690.0, 318.0));

        app.st.notch.metrics.tab = Tab::Procs;
        for id in ["CPU", "RAM"] {
            near(&app.st, side, &format!("metrics-by-{id}"), (90.0, 60.0));
        }
        near(&app.st, side, "metrics-proc-41231", (699.0, 60.0));
        app.st.notch.metrics.ask = Some((41231, 1));
        near(&app.st, side, "metrics-end", (112.3, 60.0));
        near(&app.st, side, "metrics-keep", (60.0, 60.0));
        cfg::install(cfg::Settings::builtin());
    }

    /// A click changes the view under a pointer that is still: the button it
    /// is on is known by its place in the tree, and stays under it.
    #[test]
    fn the_buttons_keep_their_place_from_a_view_to_the_next() {
        fn place(e: &Element<Msg>, key: &str) -> Option<Vec<usize>> {
            if e.key.as_deref() == Some(key) {
                return Some(Vec::new());
            }
            kids(e).enumerate().find_map(|(i, c)| place(c, key).map(|p| [vec![i], p].concat()))
        }
        let mut app = machine("top", "en", 2, 1, 16);
        for room in rooms() {
            let all = TABS.map(|t| {
                app.st.notch.metrics.tab = t;
                let e = page(&app.st, room);
                ["Graph", "Procs"].map(|t| {
                    let key = format!("metrics-tab-{t}");
                    (place(&e, &key).unwrap(), ui::locate(&e, room.size.0, room.size.1, &key).unwrap())
                })
            });
            assert!(all[0] == all[1] && all[1] == all[2], "{all:?}");
        }
        cfg::install(cfg::Settings::builtin());
    }

    /// Everything that is pressed or turned says what it always said.
    #[test]
    fn each_control_does_what_it_did() {
        let mut app = machine("top", "en", 2, 1, 16);
        let says = |m: Option<&Msg>| format!("{:?}", m.expect("a click"));
        let is = |a: Act| format!("{:?}", act(a));
        let e = page(&app.st, top());
        for (i, id) in ["cpu", "ram", "gpu0", "gpu1"].iter().enumerate() {
            assert_eq!(says(find(&e, &format!("metrics-part-{id}")).unwrap().on_click.as_ref()), is(Act::Hide(i)));
        }
        let disk = find(&e, "metrics-part-/").unwrap();
        assert!(disk.on_click.is_none() && disk.style.background.is_none(), "a disk has no line");
        for t in TABS {
            assert_eq!(says(find(&e, &format!("metrics-tab-{t:?}")).unwrap().on_click.as_ref()), is(Act::Tab(t)));
        }
        let graph = find(&e, "metrics-graph").unwrap().on_pointer.clone().unwrap();
        let on = |phase| format!("{:?}", graph(Pointer { phase, x: 150.0, y: 9.0, w: 600.0, h: 238.0, button: 0, mods: 0 }));
        assert_eq!(on(PointerPhase::Move), is(Act::Hover(Some(0.25))));
        assert_eq!(on(PointerPhase::Leave), is(Act::Hover(None)));
        assert_eq!(on(PointerPhase::Scroll(ScrollDir::Up)), is(Act::ZoomBy(0.05)));
        assert_eq!(on(PointerPhase::Scroll(ScrollDir::Down)), is(Act::ZoomBy(-0.05)));
        let every = find(&e, "metrics-interval").unwrap();
        assert_eq!((says(every.on_click.as_ref()), says(every.on_right_click.as_ref())), (is(Act::Pace(1)), is(Act::Pace(-1))));
        let turn = every.on_scroll.clone().unwrap();
        assert_eq!((format!("{:?}", turn(ScrollDir::Up)), format!("{:?}", turn(ScrollDir::Down))), (is(Act::Interval(100)), is(Act::Interval(-100))));

        for room in [top(), design(true, 1280.0)] {
            update(&mut app.st, Act::Keep);
            update(&mut app.st, Act::Tab(Tab::Procs));
            let e = page(&app.st, room);
            assert_eq!(says(find(&e, "metrics-by-CPU").unwrap().on_click.as_ref()), is(Act::Sort(Sort::Cpu)));
            assert_eq!(says(find(&e, "metrics-by-RAM").unwrap().on_click.as_ref()), is(Act::Sort(Sort::Mem)));
            assert!(find(&e, "metrics-end").is_none());
            // The parts give their place only beside the bar.
            assert_eq!(find(&e, "metrics-part-cpu").is_none(), room.upright);
            // The one asked about, and not one that is not the user's.
            update(&mut app.st, Act::Ask(5512, 1));
            let e = page(&app.st, room);
            assert_eq!(says(find(&e, "metrics-end").unwrap().on_click.as_ref()), is(Act::Kill));
            assert_eq!(says(find(&e, "metrics-keep").unwrap().on_click.as_ref()), is(Act::Keep));
            let mut asks = Vec::new();
            fn clicks(e: &Element<Msg>, out: &mut Vec<String>) {
                out.extend(e.on_click.as_ref().map(|m| format!("{m:?}")).filter(|m| m.contains("Ask")));
                kids(e).for_each(|c| clicks(c, out));
            }
            clicks(&e, &mut asks);
            assert_eq!(asks.len(), 8, "all of the user's but that one: {asks:?}");
        }
        cfg::install(cfg::Settings::builtin());
    }

    /// How long the machine is on is with the rest of what is read.
    #[test]
    fn the_sensors_say_how_long_it_is_on() {
        let mut app = machine("top", "es", 2, 1, 16);
        update(&mut app.st, Act::Tab(Tab::Sensors));
        for room in [top(), design(true, 1280.0)] {
            let mut all = Vec::new();
            words(&page(&app.st, room), &mut Vec::new(), &mut all);
            let at = all.iter().position(|w| w.1 == "Encendida").expect("its name");
            assert_eq!(all[at + 1].1, "12d 14:12");
        }
        cfg::install(cfg::Settings::builtin());
    }

    /// What is under a point of the page, from it to the innermost: the hit
    /// test of a window.
    fn under(e: &Element<Msg>, (x, y): (f32, f32)) -> Vec<&Element<Msg>> {
        let (mut path, mut out) = (Vec::new(), vec![e]);
        loop {
            let last = *out.last().unwrap();
            let next = (0..ui::child_count(last)).rev().find(|i| {
                let at = [&path[..], &[*i as u32]].concat();
                let r = ui::boxes(e, top().size.0, top().size.1, &[&at])[0];
                x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3
            });
            let Some(i) = next else { return out };
            path.push(i as u32);
            out.push(ui::child_at(last, i).unwrap());
        }
    }
    fn pointer(app: &mut ShellApp, at: (f32, f32), on: bool) {
        let e = page(&app.st, top());
        let told: Vec<Msg> = under(&e, at).iter().filter_map(|e| Some(e.on_hover.as_ref()?(on))).collect();
        assert!(!told.is_empty());
        told.into_iter().for_each(|m| drop(app.update(m)));
    }
    /// What a click there would do, and what the row there says.
    fn row(app: &ShellApp, at: (f32, f32)) -> (Option<Msg>, Vec<String>) {
        let e = page(&app.st, top());
        let chain = under(&e, at);
        let click = chain.iter().rev().find_map(|e| e.on_click.clone());
        let row = chain.iter().rev().find(|e| e.key.as_deref().is_some_and(|k| k.starts_with("metrics-proc-"))).expect("a row");
        let mut all = Vec::new();
        words(row, &mut Vec::new(), &mut all);
        (click, all.into_iter().map(|w| w.1).collect())
    }
    /// A reading in which the rows are these, and with what else is told of.
    fn reading(app: &mut ShellApp, rows: Vec<Value>, kept: Vec<Value>) {
        let mut d = app.st.topic("metrics").clone();
        d["seq"] = (d["seq"].as_u64().unwrap() + 1).into();
        (d["procs"], d["kept"]) = (rows.into(), kept.into());
        app.st.topics.insert("metrics", d);
        topic(&mut app.st, "metrics");
    }
    /// The middle of a row: there are six whole ones in sight.
    fn place(i: usize) -> (f32, f32) {
        let (left, (_, h)) = top().columns();
        let body = 56.0 + OVER + size::MAIN + TOP_LIST;
        let room = h - 2.0 * OVER - size::MAIN - TOP_LIST;
        let tall = ((room + size::ROWS) / 6.0 - size::ROWS).floor();
        assert!(tall >= size::LEAST);
        (left + size::GAP + 150.0, body + (tall + size::ROWS) * i as f32 + tall / 2.0)
    }

    /// The order changes with the pointer over the list: the rows stay, with
    /// the figures of now, and a click asks about the one that was seen there.
    #[test]
    fn the_rows_stay_under_the_pointer() {
        let mut app = machine("top", "en", 2, 1, 16);
        update(&mut app.st, Act::Tab(Tab::Procs));
        let first = k::items(&app.st.topic("metrics")["procs"]).to_vec();
        let ask = |pid: i64| format!("{:?}", Some(act(Act::Ask(pid, 1))));
        let asks = |app: &ShellApp, i: usize| format!("{:?}", row(app, place(i)).0);
        let names = |app: &ShellApp| (0..5).map(|i| row(app, place(i)).1[0].clone()).collect::<Vec<_>>();
        let seen = names(&app);
        assert_eq!((seen[2].as_str(), asks(&app, 2)), ("editor", ask(5512)));

        // With the pointer elsewhere they go where they belong.
        let other: Vec<Value> = first.iter().rev().cloned().collect();
        reading(&mut app, other.clone(), Vec::new());
        assert_eq!((names(&app)[2].as_str(), asks(&app, 1)), ("systemd", ask(2291)));
        reading(&mut app, first.clone(), Vec::new());

        pointer(&mut app, place(2), true);
        // Now the editor is not among the first any more, firefox is no more, and
        // the place of the editor would be of another one.
        let mut busy = first[2].clone();
        (busy["cpu"], busy["mem"]) = (0.7.into(), 5.0e8.into());
        let rest: Vec<Value> = other.iter().filter(|r| !matches!(r["pid"].as_i64(), Some(5512 | 41231))).cloned().collect();
        let gone = serde_json::json!({"pid": 41231, "start": 1, "gone": true});
        reading(&mut app, rest.clone(), vec![gone.clone(), busy.clone()]);
        assert_eq!(names(&app), seen);
        assert_eq!((asks(&app, 2), row(&app, place(2)).1), (ask(5512), ["editor", "5512", "0.7%", "477 MB"].map(String::from).to_vec()));
        // The one that ended is pale, with what it last used, and not pressed.
        let faint = |app: &ShellApp, i: usize| under(&page(&app.st, top()), place(i)).iter().any(|e| e.style.opacity < 0.5);
        assert!(faint(&app, 0) && !faint(&app, 1));
        let ended = row(&app, place(0));
        assert!(ended.0.is_none() && ended.1[2] == "14.2%", "{ended:?}");
        // A reading from before they were kept says nothing of the editor.
        reading(&mut app, rest.clone(), Vec::new());
        assert_eq!((names(&app), asks(&app, 2)), (seen.clone(), ask(5512)));

        // The question stays on that row, also with the pointer out.
        let click = row(&app, place(2)).0.unwrap();
        app.update(click);
        assert_eq!(app.st.notch.metrics.ask, Some((5512, 1)));
        pointer(&mut app, place(2), false);
        reading(&mut app, rest.clone(), vec![gone.clone(), busy]);
        assert_eq!(names(&app), seen);
        assert!(row(&app, place(2)).1.contains(&"End".to_string()));
        // Answered and out: each in its place.
        update(&mut app.st, Act::Keep);
        assert!(app.st.notch.metrics.held.is_null());
        assert_eq!(asks(&app, 0), format!("{:?}", None::<Msg>), "NetworkManager is not the user's");
        assert_eq!(asks(&app, 1), ask(2291));

        // One that ends while it is asked about is not asked about any more.
        update(&mut app.st, Act::Ask(2291, 1));
        reading(&mut app, first, vec![serde_json::json!({"pid": 2291, "start": 1, "gone": true})]);
        assert_eq!(app.st.notch.metrics.ask, None);
        cfg::install(cfg::Settings::builtin());
    }

    /// The pointer may be there before the list: over the graph, or, for all
    /// the window knows, over the same place of another page.
    #[test]
    fn a_pointer_that_was_there_keeps_the_rows_too() {
        let mut app = machine("top", "en", 2, 1, 16);
        let first = k::items(&app.st.topic("metrics")["procs"]).to_vec();
        let other: Vec<Value> = first.iter().rev().cloned().collect();
        reading(&mut app, Vec::new(), Vec::new());
        pointer(&mut app, place(2), true);
        update(&mut app.st, Act::Tab(Tab::Procs));
        reading(&mut app, first.clone(), Vec::new());
        let seen = row(&app, place(2)).1;
        reading(&mut app, other.clone(), Vec::new());
        assert_eq!(row(&app, place(2)).1, seen);
        // Leaving the view or closing the page lets go of them.
        update(&mut app.st, Act::Tab(Tab::Graph));
        assert!(app.st.notch.metrics.held.is_null());
        update(&mut app.st, Act::Tab(Tab::Procs));
        reading(&mut app, first.clone(), Vec::new());
        assert!(!app.st.notch.metrics.held.is_null());
        closed(&mut app.st);
        assert!(app.st.notch.metrics.held.is_null() && !app.st.notch.metrics.over);

        let e = page(&app.st, top());
        let inner = under(&e, place(2)).into_iter().rev().find_map(|e| e.on_hover.clone()).unwrap();
        app.update(inner(true));
        assert!(app.st.notch.metrics.over);
        app.update(inner(false));
        assert!(app.st.notch.metrics.over, "from a row to the next it is still in");
        pointer(&mut app, place(2), false);
        assert!(!app.st.notch.metrics.over);
        cfg::install(cfg::Settings::builtin());
    }

    /// What the pointer reads stays in the graph wherever it is, and the
    /// lines rest once a sample is in.
    #[test]
    fn the_values_stay_in_the_graph_and_the_graph_rests() {
        let mut app = machine("top", "en", 2, 1, 16);
        app.st.notch.metrics.turned = [false, false, true, true];
        let (w, h) = top().size;
        let graph = ui::locate(&page(&app.st, top()), w, h, "metrics-graph").unwrap();
        for i in 0..=40 {
            app.st.notch.metrics.hover = Some(i as f32 / 40.0);
            let e = page(&app.st, top());
            let over = find(&e, "metrics-graph").unwrap();
            assert_eq!(ui::child_count(over), 1 + 1 + 4 + 1, "the line, a dot for each and the card");
            let mut all = Vec::new();
            words(&e, &mut Vec::new(), &mut all);
            let paths: Vec<&[u32]> = all.iter().map(|w| w.0.as_slice()).collect();
            let boxes = ui::boxes(&e, w, h, &paths);
            for ((_, word, whole), r) in all.iter().zip(boxes).filter(|(_, r)| r.0 >= graph.0 && r.1 >= graph.1) {
                assert!(within(r, graph) && r.2 >= whole - 1.0, "{i}: {word} {r:?}");
            }
        }
        app.st.notch.metrics.hover = None;
        tween::forget(NOTCH);
        let t0 = Instant::now();
        ui::transition::set_now(Some(t0));
        page(&app.st, top());
        assert!(!tween::moving(NOTCH));
        app.st.notch.metrics.push([90.0, 50.0, 10.0, 10.0], t0 + Duration::from_secs(3));
        page(&app.st, top());
        assert!(tween::moving(NOTCH) || ui::transition::motion() != ui::transition::Motion::Full);
        ui::transition::set_now(Some(t0 + Duration::from_secs(1)));
        page(&app.st, top());
        assert!(!tween::moving(NOTCH));
        ui::transition::set_now(None);
        tween::forget(NOTCH);
        cfg::install(cfg::Settings::builtin());
    }

    /// In the panel of the design, to be put beside its drawings:
    /// `NOSBAR_SHOTS=/folder scripts/dev/cargo-prueba test --profile prueba --lib notch::metrics::tests::shots -- --ignored --test-threads 1`
    #[test]
    #[ignore = "changes the global theme; writes PNGs to $NOSBAR_SHOTS"]
    fn shots() {
        use crate::theme::{self, Theme};
        let dir = std::path::PathBuf::from(std::env::var("NOSBAR_SHOTS").unwrap());
        let scale = ui::scale::Scale::output(std::env::var("NOSBAR_SCALE").map_or(1.25, |s| s.parse().unwrap()));
        for (theme, name) in [(Theme::Dark, "oscuro"), (Theme::Light, "claro")] {
            theme::set(theme);
            for (gpus, disks, tab, hover, ask, file) in [
                (2, 1, Tab::Graph, None, None, "grafica"),
                (2, 1, Tab::Graph, Some(0.62), None, "puntero"),
                (1, 1, Tab::Sensors, None, None, "sensores"),
                (2, 1, Tab::Procs, None, None, "procesos"),
                (2, 1, Tab::Procs, None, Some((9921, 1)), "pregunta"),
                (2, 3, Tab::Graph, None, None, "llena"),
                (0, 0, Tab::Sensors, None, None, "poco"),
            ] {
                let mut app = machine("top", "es", gpus, disks, 16);
                let st = &mut app.st;
                let held = st.topic("metrics")["procs"].clone();
                let m = &mut st.notch.metrics;
                (m.tab, m.hover, m.ask, m.held) = (tab, hover, ask, held);
                m.turned[2] = hover.is_some();
                for room in [design(true, 1280.0), top()] {
                    tween::forget(NOTCH);
                    let (el, size) = ui::scale::viewing(scale, || framed(room, 2, page(st, room)));
                    let at = if room.upright { "lado" } else { "arriba" };
                    let file = dir.join(format!("sistema-{file}-{at}-{name}.png"));
                    ui::render_to_png_scaled(el, size.0.ceil() as u32, size.1.ceil() as u32, scale, None, &file).unwrap();
                }
            }
        }
        theme::set(Theme::Dark);
        cfg::install(cfg::Settings::builtin());
    }

    /// Its states for `pages_glass`.
    pub fn in_glass() -> Vec<(String, ShellApp)> {
        type Of = (usize, usize, Tab, Option<f32>, Option<(i64, u64)>, &'static str);
        let all: [Of; 6] = [
            (2, 1, Tab::Graph, None, None, "graph"),
            (2, 1, Tab::Graph, Some(0.62), None, "pointer"),
            (1, 1, Tab::Sensors, None, None, "sensors"),
            (2, 1, Tab::Procs, None, None, "processes"),
            (2, 1, Tab::Procs, None, Some((9921, 1)), "asking"),
            (2, 3, Tab::Graph, None, None, "all"),
        ];
        let pos = cfg::with(|s| s.get("notch.bar_position").as_str().map(str::to_owned)).unwrap_or_else(|| "top".into());
        let of = |(gpus, disks, tab, hover, ask, name): Of| {
            let mut app = machine(if pos == "left" { "left" } else { "top" }, "en", gpus, disks, 16);
            let st = &mut app.st;
            let held = st.topic("metrics")["procs"].clone();
            let m = &mut st.notch.metrics;
            (m.tab, m.hover, m.ask, m.held) = (tab, hover, ask, held);
            m.turned[2] = hover.is_some();
            (format!("metrics-{name}"), app)
        };
        all.map(of).into()
    }
}
