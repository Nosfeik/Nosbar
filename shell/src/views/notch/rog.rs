//! Dashboard: the ASUS laptop, through asusd. A card for the profile, one for
//! the fan curves, edited on the graph, or the power limits, one for the charge
//! limit and the keyboard's light with what the GPU does, and under them what is
//! on or off. What says which curve, and what is done to it, is in its card.
//!
//! The page is only there with asusd (`available`). Every write goes through
//! `services/rog.rs`, which checks it again and has the guard of the tests.

use std::collections::HashMap;

use serde_json::Value;
use tiny_skia::{FillRule, LineCap, LineJoin, PathBuilder, Pixmap, Rect, Stroke, StrokeDash, Transform};

use super::super::rog::snap;
use super::super::{Msg, State};
use super::kit::{self as k, g, ic};
use super::pieces::{self as p, size, Cell, Is, Level, Over, Track};
use super::widgets::draw;
use super::{frame, pop_battery};
use crate::services::metrics::{self, Want};
use crate::services::rog::least_pwm;
use crate::settings::{self as cfg, tr};
use crate::theme::{self, tone};
use crate::ui::glass::ink::{here, turned_here};
use crate::ui::transition::{self, Motion};
use crate::ui::{
    self, tween, Align, Color, Edges, Element, FontWeight, KeyPress, Nav, Pointer, PointerPhase, Radius, Screen, ScrollDir,
};
use room::Room;

pub(super) mod room;

/// A profile beside the bar, and the most and the least under one on top, where
/// it takes what is left; from this tall its icon is over its name.
const PROFILE: f32 = 54.0;
const TOP_PROFILE: f32 = 101.0;
const STACKED: f32 = 72.0;
/// What is only read of the GPU, and the same with room.
const FACTS: (f32, f32) = (24.0, 40.0);
/// A fan of the heading, and the limits after them: with room, and with what
/// there is to apply in the longest language, which takes so much.
const FAN: f32 = 58.0;
const SAYS: f32 = 268.0;
/// What brings the factory's curves back, with its name.
const FACTORY: f32 = 121.0;
/// What went wrong, over the graph.
const ERROR: f32 = 24.0;

/// The part of the page the keyboard walks (`views::focus`).
pub const PAGE: &str = "rog-page";
const MAIN_KEY: &str = "rog-main";
/// The graph, one stop of the keyboard.
const GRAPH: &str = "rog-graph";
const COLORS_KEY: &str = "rog-colors";

/// The last value of a slider goes to the firmware, not the ones on the way.
const SEND: &str = "notch/rog/send";
const SEND_MS: u64 = 250;
/// Some time after, what asusd says counts even if it said nothing new.
const SETTLE: &str = "notch/rog/settle";
const SETTLE_MS: u64 = 2000;

pub const LIMIT: &str = "charge-limit";
const LIGHT: &str = "brightness";

/// The levels, as they are parted: in the page the battery is a button. A
/// limit has its name before its line.
const CHARGE: Track = Track::button().reads(p::READS);
const LIT: Track = Track::new().reads(54.0);
const POWER: Track = Track::new().head(86.0).reads(44.0);

/// To catch up with a press far from the value, and to turn the eyes.
const CATCH_MS: u32 = 120;
const LOOK_MS: u32 = 160;

const GRAPHICS_CARD: &str = "\u{e612}";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Fans,
    Limits,
}

/// Eight points of a fan: °C and 0..=255 of its power.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Curve {
    temp: [u8; 8],
    pwm: [u8; 8],
}

/// A curve being edited, while asusd still has the one it started from.
struct Draft {
    profile: u64,
    base: Curve,
    now: Curve,
}

/// The point held with the pointer.
#[derive(Clone, Copy)]
struct Grab {
    point: usize,
    /// From the pointer to its center, logical px.
    off: (f32, f32),
    /// The curve then: what the point pushed comes back with it.
    from: Curve,
}

/// A value just set, until asusd says it.
struct Pick {
    key: &'static str,
    value: i64,
    sent: bool,
}

/// A level somewhere: what it sets, how it is parted and where its glide is,
/// which says the window that is painted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    key: &'static str,
    track: Track,
    glide: &'static str,
}
impl Bar {
    const fn page(key: &'static str, track: Track) -> Self {
        Self { key, track, glide: "notch/rog/level" }
    }
    const fn popup(key: &'static str, track: Track) -> Self {
        Self { key, track, glide: "notch_pop/rog" }
    }
    fn glide(self) -> String {
        format!("{}/{}", self.glide, self.key)
    }
}

/// The level under the pointer.
#[derive(Clone, Copy)]
struct Hold {
    key: &'static str,
    /// Where its ghost is, 0..=1, and from the pointer to there.
    at: f32,
    off: f32,
    /// The way it goes: 1 up, -1 down.
    way: f32,
}

#[derive(Default)]
pub struct Model {
    tab: Tab,
    /// Its place in the list of asusd.
    fan: usize,
    drafts: HashMap<usize, Draft>,
    grab: Option<Grab>,
    /// Under the pointer, or the keyboard's.
    point: Option<usize>,
    picks: Vec<Pick>,
    hold: Option<Hold>,
    /// The pointer is on the battery, which offers a full charge.
    full: bool,
    /// The colors of the keyboard are in the place of its light.
    colors: bool,
}

#[derive(Clone, Debug)]
pub enum Act {
    Tab(Tab),
    Fan(usize),
    Graph(Pointer),
    Apply,
    Discard,
    Reset,
    /// A slider: what it sets and its value.
    Set(&'static str, i64),
    /// The pointer on a level.
    Slide(Bar, Pointer),
    Full(bool),
    /// The colors of the keyboard come, or go.
    Colors,
}

fn act(a: Act) -> Msg {
    Msg::Notch(super::Act::Rog(a))
}
fn run(words: &[&str]) -> Msg {
    Msg::Run(std::iter::once("rog").chain(words.iter().copied()).map(str::to_owned).collect())
}

// ---------------------------------------------------------------- data

pub fn available(st: &State) -> bool {
    k::vbool(st.topic("rog"), "available")
}

struct Fan {
    name: String,
    saved: Curve,
    on: bool,
}

fn fans(st: &State) -> Vec<Fan> {
    let eight = |v: &Value| -> Option<[u8; 8]> {
        let list: Vec<u8> = v.as_array()?.iter().map(|n| n.as_u64().unwrap_or(0).min(255) as u8).collect();
        list.try_into().ok()
    };
    k::items(&st.topic("rog")["fans"])
        .iter()
        .filter_map(|f| {
            let saved = Curve { temp: eight(&f["temp"])?, pwm: eight(&f["pwm"])? };
            Some(Fan { name: k::vstr(f, "name").into(), saved, on: k::vbool(f, "enabled") })
        })
        .collect()
}

fn profile(st: &State) -> u64 {
    st.topic("rog")["profile"].as_u64().unwrap_or(0)
}

/// The curve of a fan as it is on screen, and if asusd has another one.
fn shown(st: &State, i: usize, f: &Fan) -> (Curve, bool) {
    let draft = st.notch.rog.drafts.get(&i).filter(|d| d.base == f.saved && d.profile == profile(st));
    draft.map_or((f.saved, false), |d| (d.now, d.now != f.saved))
}

/// Point `i` goes to `temp` and `pwm`: between its neighbours in
/// temperature, and no fan slows down, or stays too slow, as it gets hotter.
fn moved(mut c: Curve, i: usize, temp: i64, pwm: i64) -> Curve {
    let low = if i == 0 { 0 } else { i64::from(c.temp[i - 1]) + 1 };
    let high = c.temp.get(i + 1).map_or(100, |t| i64::from(*t) - 1);
    // asusd's own points may leave no room: `clamp` would panic.
    c.temp[i] = temp.min(high).max(low).clamp(0, 255) as u8;
    c.pwm[i] = pwm.clamp(0, 255) as u8;
    for j in 0..8 {
        c.pwm[j] = if j < i { c.pwm[j].min(c.pwm[i]) } else { c.pwm[j].max(c.pwm[i]) };
    }
    for j in 0..8 {
        c.pwm[j] = c.pwm[j].max(least_pwm(j, c.temp[j]));
    }
    c
}

/// Power at a temperature: straight between points, flat past the ends.
fn power_at(c: &Curve, t: f32) -> f32 {
    let at = |i: usize| (f32::from(c.temp[i]), f32::from(c.pwm[i]));
    match (0..8).find(|&i| at(i).0 >= t) {
        None => at(7).1,
        Some(0) => at(0).1,
        Some(i) => {
            let ((a, p), (b, q)) = (at(i - 1), at(i));
            p + (q - p) * (t - a) / (b - a).max(0.01)
        }
    }
}

/// `min..=max` in `step`s of a slider and where it is, None: nothing to set.
fn range(st: &State, key: &'static str) -> Option<(i64, i64, i64, i64)> {
    let d = st.topic("rog");
    let (value, min, max, step) = match key {
        // `services::rog::CHARGE_LIMITS`.
        LIMIT => (d["charge_limit"].as_i64()?, 60, 100, 20),
        LIGHT => {
            let light = &d["keyboard"];
            let top = k::items(&light["levels"]).iter().filter_map(Value::as_i64).max()?;
            (light["brightness"].as_i64()?, 0, top, 1)
        }
        _ => {
            let a = &d["attrs"][key];
            let min = a["min"].as_i64().filter(|n| *n >= 0)?;
            (a["value"].as_i64()?, min, a["max"].as_i64()?, a["step"].as_i64().unwrap_or(1).max(1))
        }
    };
    let pick = st.notch.rog.picks.iter().find(|p| p.key == key).map(|p| p.value);
    (max > min).then_some((pick.unwrap_or(value), min, max, step))
}

// ---------------------------------------------------------------- page

pub fn size(st: &State, screen: Screen) -> (f32, f32) {
    frame::room_of(st, screen).size
}

fn watch(on: bool) {
    metrics::watch(on.then_some(Want { ms: 2000, sensors: true, procs: None }));
}

pub fn opened(st: &mut State) -> Vec<Msg> {
    let m = &mut st.notch.rog;
    (m.grab, m.point, m.hold, m.full, m.colors) = (None, None, None, false, false);
    // Nothing glides from what there was the last time.
    tween::forget("notch/rog");
    watch(true);
    // asusd does not announce everything it changes.
    if cfg::live() {
        std::thread::spawn(crate::services::rog::refresh);
    }
    Vec::new()
}

pub fn closed(st: &mut State) -> Vec<Msg> {
    let m = &mut st.notch.rog;
    (m.grab, m.point, m.hold, m.full, m.colors) = (None, None, None, false, false);
    m.drafts.clear();
    watch(false);
    Vec::new()
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    let m = &mut st.notch.rog;
    match act {
        Act::Tab(t) => {
            if m.tab == t {
                return Vec::new();
            }
            (m.tab, m.grab, m.point) = (t, None, None);
            return vec![Msg::Motion(super::NOTCH, k::turn(MAIN_KEY, if t == Tab::Limits { 1 } else { -1 }))];
        }
        Act::Fan(i) => {
            (m.fan, m.grab, m.point) = (i, None, None);
            // From the limits, back to the curves.
            return update(st, Act::Tab(Tab::Fans));
        }
        Act::Graph(p) => pointer(st, p),
        Act::Apply => return apply(st),
        Act::Discard => m.drafts.clear(),
        Act::Reset => {
            m.drafts.clear();
            return vec![run(&["fan-defaults", &profile(st).to_string()])];
        }
        Act::Set(key, value) => {
            m.picks.retain(|p| p.key != key);
            m.picks.push(Pick { key, value, sent: false });
            return vec![Msg::Arm(SEND, SEND_MS)];
        }
        Act::Slide(bar, p) => return slide(st, bar, p),
        Act::Full(on) => m.full = on,
        Act::Colors => m.colors = !m.colors,
    }
    Vec::new()
}

/// The pointer on a level: what is under it is what it sets, in its steps.
fn slide(st: &mut State, bar: Bar, p: Pointer) -> Vec<Msg> {
    let key = bar.key;
    let Some(r @ (value, min, max, step)) = range(st, key) else { return Vec::new() };
    let held = st.notch.rog.hold.filter(|h| h.key == key);
    let (hold, moves) = match (p.phase, held) {
        (PointerPhase::Scroll(dir), _) => return update(st, Act::Set(key, stepped(value, min, max, step, dir))),
        (PointerPhase::Down, _) if p.button == 1 => {
            let seen = tween::shown(&bar.glide()).unwrap_or_else(|| seat(key, r));
            let at = bar.track.at(&p);
            let (at, taken) = (at.value, at.on_head || at.on_ghost(seen));
            // By its ghost it is taken without moving it.
            (Hold { key, at: seen, off: if taken { seen - at } else { 0.0 }, way: 0.0 }, !taken)
        }
        (PointerPhase::Move, Some(h)) => (h, true),
        (PointerPhase::Up, _) => {
            st.notch.rog.hold = None;
            return Vec::new();
        }
        _ => return Vec::new(),
    };
    let to = if moves { (bar.track.at(&p).value + hold.off).clamp(seat(key, (min, min, max, step)), 1.0) } else { hold.at };
    let way = if (to - hold.at).abs() > 1e-4 { (to - hold.at).signum() } else { hold.way };
    st.notch.rog.hold = Some(Hold { at: to, way, ..hold });
    let next = if key == LIMIT { snap(min, max, step, (to * 100.0 - min as f32) / (max - min) as f32) } else { snap(min, max, step, to) };
    if !moves || next == value { Vec::new() } else { update(st, Act::Set(key, next)) }
}

/// Where a value is on its level, 0..=1: a percent is a percent of it.
fn seat(key: &str, (value, min, max, _): (i64, i64, i64, i64)) -> f32 {
    let at = if key == LIMIT { value as f32 / 100.0 } else { (value - min) as f32 / (max - min) as f32 };
    at.clamp(0.0, 1.0)
}

fn edit(st: &mut State, i: usize, f: &Fan, now: Curve) {
    let profile = profile(st);
    st.notch.rog.drafts.insert(i, Draft { profile, base: f.saved, now });
}

fn pointer(st: &mut State, p: Pointer) {
    let list = fans(st);
    let i = st.notch.rog.fan;
    let Some(f) = list.get(i) else { return };
    let curve = shown(st, i, f).0;
    let (w, h) = plot::size();
    let at = (p.x / p.w.max(1.0) * w, p.y / p.h.max(1.0) * h);
    let m = &mut st.notch.rog;
    match p.phase {
        PointerPhase::Down if p.button == 1 => match near(&curve, at) {
            Some(n) => {
                let (x, y) = plot::point(&curve, n);
                m.point = Some(n);
                m.grab = Some(Grab { point: n, off: (x - at.0, y - at.1), from: curve });
            }
            // Another fan's line: that one.
            None => {
                let far = |j: &usize| {
                    let c = shown(st, *j, &list[*j]).0;
                    (plot::y(power_at(&c, plot::temp(at.0))) - at.1).abs()
                };
                let to = (0..list.len()).filter(|j| *j != i && far(j) < 10.0).min_by(|a, b| far(a).total_cmp(&far(b)));
                if let Some(j) = to {
                    st.notch.rog.fan = j;
                }
            }
        },
        PointerPhase::Move => match m.grab {
            Some(Grab { point, off, from }) => {
                let was = from.temp[point];
                let temp = plot::temp(at.0 + off.0).round() as i64;
                // Drawn on the left edge, however cold.
                let temp = if temp <= plot::COLD as i64 && i64::from(was) < temp { was.into() } else { temp };
                let next = moved(from, point, temp, plot::pwm(at.1 + off.1).round() as i64);
                touch(&f.name);
                edit(st, i, f, next);
            }
            None => m.point = near(&curve, at),
        },
        PointerPhase::Up => m.grab = None,
        PointerPhase::Leave => (m.grab, m.point) = (None, None),
        _ => {}
    }
}

/// The point a press takes.
fn near(c: &Curve, at: (f32, f32)) -> Option<usize> {
    let far = |i: usize| {
        let (x, y) = plot::point(c, i);
        (x - at.0).hypot(y - at.1)
    };
    (0..8).min_by(|&a, &b| far(a).total_cmp(&far(b))).filter(|&i| far(i) < 20.0)
}

/// Every edited curve, which starts to count: that is what they are for.
fn apply(st: &mut State) -> Vec<Msg> {
    let (list, profile) = (fans(st), profile(st).to_string());
    let mut out = Vec::new();
    for (i, f) in list.iter().enumerate() {
        let (now, dirty) = shown(st, i, f);
        if dirty {
            let curve = serde_json::json!({"name": f.name, "temp": now.temp, "pwm": now.pwm, "enabled": true});
            out.push(run(&["fan-curve", &profile, &curve.to_string()]));
        }
    }
    if !out.is_empty() && !list.iter().all(|f| f.on) {
        out.push(run(&["fans", "true"]));
    }
    out
}

pub fn timer(st: &mut State, id: &'static str) -> Vec<Msg> {
    let picks = &mut st.notch.rog.picks;
    if id == SETTLE {
        picks.retain(|p| !p.sent);
        return Vec::new();
    }
    let unsent = picks.iter_mut().filter(|p| !p.sent);
    let mut out: Vec<_> = unsent
        .map(|p| {
            p.sent = true;
            let n = p.value.to_string();
            if matches!(p.key, LIMIT | LIGHT) { run(&[p.key, &n]) } else { run(&["attr", p.key, &n]) }
        })
        .collect();
    out.push(Msg::Arm(SETTLE, SETTLE_MS));
    out
}

/// None = not handled (Escape then closes, and past the curves or the limits
/// the arrows go on to the next tab).
pub fn key(st: &mut State, key: &KeyPress) -> Option<Vec<Msg>> {
    match key {
        KeyPress::Escape if st.notch.rog.colors => Some(update(st, Act::Colors)),
        KeyPress::Left if st.notch.rog.tab == Tab::Limits => Some(update(st, Act::Tab(Tab::Fans))),
        KeyPress::Right if st.notch.rog.tab == Tab::Fans => Some(update(st, Act::Tab(Tab::Limits))),
        // Tab goes into the page (`views::focus`).
        KeyPress::Up | KeyPress::Down => frame::rail_key(st, super::Page::Rog, key).map(|p| vec![Msg::Notch(super::Act::Open(p))]),
        _ => None,
    }
}

/// A key with the keyboard's mark on `id`: the graph's arrows.
pub fn marked(st: &mut State, id: &str, key: &KeyPress, shift: bool) -> Option<Vec<Msg>> {
    if id != GRAPH {
        return None;
    }
    let list = fans(st);
    let i = st.notch.rog.fan;
    let f = list.get(i)?;
    let curve = shown(st, i, f).0;
    let n = st.notch.rog.point.unwrap_or(0);
    let (temp, pwm) = (i64::from(curve.temp[n]), i64::from(curve.pwm[n]));
    let next = match key {
        KeyPress::Left if shift => moved(curve, n, temp - 1, pwm),
        KeyPress::Right if shift => moved(curve, n, temp + 1, pwm),
        KeyPress::Up => moved(curve, n, temp, pwm + 5),
        KeyPress::Down => moved(curve, n, temp, pwm - 5),
        KeyPress::Left | KeyPress::Right => {
            let by = if *key == KeyPress::Left { -1 } else { 1 };
            st.notch.rog.point = Some(st.notch.rog.point.map_or(0, |n| n.saturating_add_signed(by).min(7)));
            return Some(Vec::new());
        }
        _ => return None,
    };
    st.notch.rog.point = Some(n);
    edit(st, i, f, next);
    Some(Vec::new())
}

pub fn typed(_st: &mut State, _text: String) -> Vec<Msg> {
    Vec::new()
}

pub fn submit(_st: &mut State) -> Vec<Msg> {
    Vec::new()
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    if name == "rog" {
        let n = fans(st).len();
        let m = &mut st.notch.rog;
        m.picks.retain(|p| !p.sent);
        if m.fan >= n {
            (m.fan, m.grab, m.point) = (0, None, None);
        }
    }
    Vec::new()
}

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    if !available(st) {
        return k::empty(g::FAN, tr("asusd no está disponible", "asusd isn't available"));
    }
    page(st, frame::room()).transition(PAGE)
}

fn page(st: &State, room: Room) -> Element<Msg> {
    let gap = ui::whole(size::GAP);
    let air = 2.0 * ui::whole(size::CARD_AIR);
    let turns = ui::whole(size::TILE);
    if room.upright {
        // The curve takes what the rest leaves.
        let (w, h) = room.size;
        let (levels, tall) = levels(st, FACTS.0);
        let profiles = profiles(st, PROFILE);
        let top = if profiles.is_some() { ui::whole(PROFILE) + air + gap } else { 0.0 };
        let left = ui::within(h) - top - tall - turns - 2.0 * gap;
        let mut all: Vec<_> = profiles.map(|e| p::card(size::CARD_AIR, 0.0, vec![e])).into_iter().collect();
        all.extend([curves(st, (w, left)), levels, turned(st, false)]);
        return ui::column(all).spacing(size::GAP);
    }
    let (_, right) = room.columns();
    // The profiles take what the rest leaves, up to a point. In a low room what
    // is on or off goes in one row.
    let h = ui::within(room.size.1);
    let rest = |facts: f32, rows: f32| h - levels(st, facts).1 - rows * (turns + gap) - air - gap;
    let roomy = rest(FACTS.1, 2.0) >= ui::whole(PROFILE);
    let (facts, rows) = if roomy { (FACTS.1, 2.0) } else { (FACTS.0, 1.0) };
    let own = ui::whole(ui::within(rest(facts, rows)).clamp(size::MAIN, TOP_PROFILE));
    let mut left: Vec<_> = profiles(st, own).map(|e| p::card(size::CARD_AIR, 0.0, vec![e])).into_iter().collect();
    left.push(levels(st, facts).0.expand(true));
    if roomy {
        left.push(overdrive(st));
    }
    left.push(turned(st, roomy));
    room.page(ui::column(left).spacing(size::GAP), curves(st, right))
}

/// The card of the curves, or of the limits in their place.
fn curves(st: &State, (w, h): (f32, f32)) -> Element<Msg> {
    let air = 2.0 * ui::whole(size::CARD_AIR);
    let wrong = st.topic("rog")["error"].as_str().map(|e| {
        // (On dark glass `danger` is the ink of a red box: white.)
        let ink = if theme::is_glass() { k::red() } else { p::danger() };
        let says = k::label(e, size::NAME, FontWeight::Bold).tooltip(e).valign(Align::Center).with(|s| (s.color, s.raw_color) = (Some(ink), true));
        ui::row(vec![says]).with(|s| (s.height, s.padding.left) = (Some(ERROR), 10.0))
    });
    let left = h - air - ui::whole(size::MAIN) - if wrong.is_some() { ui::whole(ERROR) } else { 0.0 };
    let mut all = vec![heading(st, w - air)];
    all.extend(wrong);
    all.push(main(st, (w - air, left)));
    p::card(size::CARD_AIR, 0.0, all).with(|s| s.height = Some(h))
}

/// The curves, or the limits in their place.
fn main(st: &State, (w, h): (f32, f32)) -> Element<Msg> {
    let main = match st.notch.rog.tab {
        Tab::Fans => graph(st, (w, h)),
        Tab::Limits => limits(st, h),
    };
    ui::column(vec![main.expand(true)]).transition(MAIN_KEY).with(|s| (s.width, s.height) = (Some(w), Some(h)))
}

// ---------------------------------------------------------------- the heading

/// What the graph is of. With something to apply, that takes the place of what
/// is read there and nothing else moves.
fn heading(st: &State, wide: f32) -> Element<Msg> {
    let m = &st.notch.rog;
    let list = fans(st);
    let curves = m.tab == Tab::Fans;
    let dirty = curves && list.iter().enumerate().any(|(i, f)| shown(st, i, f).1);
    let mut all: Vec<_> = list
        .iter()
        .enumerate()
        .map(|(i, f)| Cell { key: format!("rog-fan-{}", f.name), icon: None, name: fan_name(&f.name).into(), msg: act(Act::Fan(i)) })
        .collect();
    all.push(Cell {
        key: "rog-tab-Limits".into(),
        icon: Some(ic::POWER_LIMITS),
        name: tr("Límites de energía", "Power limits").into(),
        msg: act(Act::Tab(if curves { Tab::Limits } else { Tab::Fans })),
    });
    let n = all.len();
    // A profile without curves has none on screen.
    let sel = if curves { (m.fan < list.len()).then_some(m.fan) } else { Some(n - 1) };
    let which = p::cells(Over::Card, "notch/rog/which", sel, false, all).with(|s| s.width = Some((n as f32 * (FAN + size::BETWEEN) - size::BETWEEN).min(wide - SAYS)));

    // Each always has its place in the tree, there or not: the pointer, still
    // where it was, would be on another thing.
    let gone = || ui::row(vec![]).untouched();
    let t = k::open("notch/rog/apply", dirty);
    let reading = reading(st).filter(|_| t < 1.0).map_or_else(gone, |e| e.with(|s| s.opacity = (1.0 - 2.0 * t).max(0.0)));
    let does = if dirty || t > 0.0 {
        let cross = k::glyph(g::X, 18.0).with(|s| (s.color, s.raw_color) = (Some(p::dim_raised()), true));
        let drop = p::faced(Over::Card, Is::Plain, cross, act(Act::Discard)).on_release().tooltip(tr("Descartar", "Discard")).key("rog-discard");
        let apply = p::named(Over::Card, Is::Main, None, tr("Aplicar", "Apply"), act(Act::Apply)).key("rog-apply").with(|s| s.padding = Edges::vh(0.0, size::ALONE));
        let both = [drop, apply].map(|mut e| {
            if !dirty {
                // On its way out nobody presses it.
                (e.on_click, e.hover, e.pressed, e.key) = (None, None, None, None);
            }
            e
        });
        ui::row(both.into()).spacing(size::BETWEEN).with(|s| (s.opacity, s.margin.left) = ((2.0 * t - 1.0).max(0.0), 6.0))
    } else {
        gone()
    };
    let middle = ui::overlay(vec![reading.halign(Align::Start), does.halign(Align::Start)]).expand(true).with(|s| s.margin.left = 12.0);
    let title = k::label(tr("Ventiladores", "Fans"), size::TITLE, FontWeight::Bold).valign(Align::Center);
    // By itself: what changes with the limits, and all of the page does not.
    ui::row(vec![title, middle, which]).transition("rog-head").with(|s| (s.height, s.padding.left) = (Some(size::MAIN), 10.0))
}

fn fan_name(name: &str) -> &str {
    if name == "MID" { tr("Centro", "Middle") } else { name }
}

/// How hot it is and how fast the fan on screen turns now.
fn reading(st: &State) -> Option<Element<Msg>> {
    const SIZE: f32 = 17.0;
    let list = fans(st);
    let (temp, rpm) = live(st, &list.get(st.notch.rog.fan)?.name);
    let mut parts = Vec::new();
    parts.extend(temp.map(|t| k::label(format!("{t:.0}°"), SIZE, FontWeight::Bold).valign(Align::Center)));
    parts.extend(rpm.map(|r| p::dimmed(k::label(format!("{r:.0} rpm"), SIZE, FontWeight::Normal)).valign(Align::Center)));
    (!parts.is_empty()).then(|| ui::row(parts).spacing(size::GAP))
}

// ---------------------------------------------------------------- the laptop

/// The profiles, `tall`: the chosen one has the accent.
fn profiles(st: &State, tall: f32) -> Option<Element<Msg>> {
    let (list, now) = pop_battery::profiles(st);
    let sel = list.iter().position(|p| p.id == now);
    let one = |p: pop_battery::Profile| {
        let (key, stacked) = (format!("profile-{}", p.id), tall >= STACKED);
        let name = k::label(p.name.clone(), size::NAME, FontWeight::Bold).halign(Align::Center).valign(Align::Center);
        let icon = k::glyph(p.icon, if stacked { 26.0 } else { size::ICON });
        let face = if stacked { ui::column(vec![icon, name]).valign(Align::Center) } else { ui::row(vec![icon, name]) };
        ui::row(vec![face.spacing(8.0).halign(Align::Center).expand(true)]).key(key).on_click(pop_battery::pick(p))
    };
    (!list.is_empty()).then(|| p::segments(Over::Card, "notch/rog/profile", sel, (tall, size::BETWEEN), list.into_iter().map(one).collect()))
}

/// The level of `bar` on screen, and the way its ghost looks.
fn level_now(st: &State, bar: Bar, r: (i64, i64, i64, i64)) -> (f32, f32) {
    let glide = bar.glide();
    let hold = st.notch.rog.hold.filter(|h| h.key == bar.key);
    let to = hold.map_or_else(|| seat(bar.key, r), |h| h.at);
    let v = if hold.is_some() { tween::follow(&glide, to, CATCH_MS) } else { tween::value(&glide, to, k::MS) };
    let way = match hold {
        _ if transition::motion() != Motion::Full => 0.0,
        Some(h) => h.way,
        None if (to - v).abs() > 0.004 => (to - v).signum(),
        None => 0.0,
    };
    (v, tween::value(&format!("{glide}-look"), way, LOOK_MS))
}

/// The level of `bar` with the face of `like`, if there is one.
fn level(st: &State, bar: Bar, say: impl Fn(i64) -> String, like: Level) -> Option<Element<Msg>> {
    let r = range(st, bar.key)?;
    let (v, look) = level_now(st, bar, r);
    let (says, id) = (say(r.0), bar.glide());
    let e = p::level(Level { track: bar.track, value: Some(v), look, says: &says, id: &id, ..like });
    Some(e.key(format!("rog-{}", bar.key)).on_pointer(move |p| act(Act::Slide(bar, p))))
}

/// The card of the charge limit, the light of the keyboard with its colors, and
/// what the GPU does in `facts` px; and how tall it is.
fn levels(st: &State, facts: f32) -> (Element<Msg>, f32) {
    let limit = level(st, Bar::page(LIMIT, CHARGE), |n| format!("{n}%"), Level::new(CHARGE)).map(|e| {
        // The battery is a button: a full charge, this time.
        let icon = k::either("notch/rog/full", st.notch.rog.full, (ic::CHARGE_FULL, ic::CHARGE_LIMIT), size::ICON);
        let icon = icon.with(|s| (s.color, s.raw_color) = (Some(p::dim_raised()), true));
        let full = p::faced(Over::Card, Is::Plain, icon, run(&["full-charge"]))
            .tooltip(tr("Carga completa una vez", "Charge to full once"))
            .key("rog-full-charge")
            .on_hover(|on| act(Act::Full(on)))
            .halign(Align::Start)
            .with(|s| s.radius = Radius { tl: size::BOX_R, tr: size::SEAM_R, br: size::SEAM_R, bl: size::BOX_R });
        let full = if theme::is_glass() {
            // The slider has it already, round: here is only what the pointer does to it.
            full.hover(k::film()).pressed(k::film()).with(|s| {
                s.radius = Radius::all(size::BOX_R);
                s.fill(Color::TRANSPARENT);
            })
        } else {
            full
        };
        ui::overlay(vec![e, full])
    });
    let light = light(st);
    let mut rows: Vec<_> = limit.into_iter().chain(light).collect();
    let tall = rows.len() as f32 * (ui::whole(size::MAIN) + ui::whole(size::BETWEEN)) + ui::whole(facts) + 2.0 * ui::whole(size::CARD_AIR);
    rows.push(gpu(st).with(|s| s.height = Some(facts)));
    (p::card(size::CARD_AIR, size::BETWEEN, rows), tall)
}

/// The light of the keyboard and its color, which brings the others in the
/// place of the light. Only a keyboard that has them shows them.
fn light(st: &State) -> Option<Element<Msg>> {
    let icon = p::level_icon(ic::KEY_LIGHT).tooltip(tr("Luz del teclado", "Keyboard light"));
    let level = level(st, Bar::page(LIGHT, LIT), |n| light_name(n).into(), Level { icon: Some(icon), ..Level::new(LIT) });
    let Some((now, list)) = colors(st) else { return level };
    let open = st.notch.rog.colors;
    let t = k::open("notch/rog/colors", open);
    // One is gone before the other comes, each in its place in the tree.
    let gone = || ui::row(vec![]).untouched();
    let level = level.filter(|_| t < 0.5).map_or_else(gone, |e| e.with(|s| s.opacity = 1.0 - 2.0 * t));
    let list = if t >= 0.5 { list.with(|s| s.opacity = 2.0 * t - 1.0) } else { gone() };
    let place = ui::overlay(vec![level, list]).expand(true).with(|s| s.height = Some(size::MAIN));
    let [r, g, b] = now;
    let which = rimmed(p::swatch(Color::rgb(r, g, b), open, None, act(Act::Colors))).key(COLORS_KEY).tooltip(tr("Color del teclado", "Keyboard color"));
    let which = which.with(|s| (s.width, s.min_width, s.radius) = (Some(size::MAIN), None, Radius::all(size::BOX_R)));
    Some(ui::row(vec![place, which]).spacing(size::BETWEEN).with(|s| s.height = Some(size::MAIN)))
}

/// The color the keyboard has, and the ones to choose.
fn colors(st: &State) -> Option<([u8; 3], Element<Msg>)> {
    let d = &st.topic("rog")["keyboard"];
    if !k::vbool(d, "static_colour") {
        return None;
    }
    let now: Vec<u8> = k::items(&d["colour"]).iter().map(|n| n.as_u64().unwrap_or(0) as u8).collect();
    let now = <[u8; 3]>::try_from(now).unwrap_or_default();
    let mut list = COLORS.to_vec();
    // The one the keyboard has now, if it is of another program.
    if !list.contains(&now) {
        list.insert(0, now);
    }
    let nav = Nav::Grid(format!("rog-color-{now:?}").into());
    let one = |c: [u8; 3]| {
        let [r, g, b] = c;
        let words = ["colour".to_owned(), r.to_string(), g.to_string(), b.to_string()];
        rimmed(p::swatch(Color::rgb(r, g, b), c == now, None, run(&words.each_ref().map(String::as_str)))).key(format!("rog-color-{c:?}"))
    };
    Some((now, ui::row(list.into_iter().map(one).collect()).spacing(size::BETWEEN).homogeneous(true).nav(nav)))
}
/// A `pieces::swatch` with a line around its disc, or the white one is lost on
/// its box in light.
fn rimmed(mut e: Element<Msg>) -> Element<Msg> {
    fn disc(e: &mut Element<Msg>) {
        if let ui::Kind::Box { children, .. } = &mut e.kind {
            if let Some(c) = children.first_mut() {
                return disc(c);
            }
        }
        (e.style.border_width, e.style.border_color) = (1.0, Some(k::text().alpha(0.22)));
    }
    disc(&mut e);
    e
}
const COLORS: [[u8; 3]; 6] = [[230, 112, 144], [81, 164, 231], [67, 195, 131], [144, 119, 231], [238, 238, 238], [166, 0, 0]];

/// How the GPU is wired only changes with a restart: it is only read.
fn gpu(st: &State) -> Element<Msg> {
    let attr = |name: &str| st.topic("rog")["attrs"][name]["value"].as_i64();
    let mux = match attr("gpu_mux_mode") {
        Some(0) => "dGPU",
        Some(1) => tr("Híbrido", "Hybrid"),
        _ => "–",
    };
    let dgpu = match attr("dgpu_disable") {
        Some(0) => tr("Activa", "On"),
        Some(1) => tr("Apagada", "Off"),
        _ => "–",
    };
    let all = [("MUX", mux), ("dGPU", dgpu)].map(|(what, says)| k::of(&format!("notch/rog/fact/{what}"), says, p::fact(what, says)));
    ui::row(all.into()).spacing(p::FACTS).with(|s| s.padding.left = size::ALONE)
}

/// The screen goes faster than it should, or not.
fn overdrive(st: &State) -> Element<Msg> {
    let on = st.topic("rog")["attrs"]["panel_overdrive"]["value"].as_i64().map(|n| n != 0);
    turn("overdrive", "Overdrive", on, |on| run(&["attr", "panel_overdrive", if on { "0" } else { "1" }]))
}
/// Whose curves the fans follow, and the factory's back; `alone`: Overdrive has
/// a row of its own.
fn turned(st: &State, alone: bool) -> Element<Msg> {
    let list = fans(st);
    let own = (!list.is_empty()).then(|| list.iter().all(|f| f.on));
    let mut row = vec![turn("custom", tr("Curva propia", "Custom curve"), own, |on| run(&["fans", if on { "false" } else { "true" }])).expand(true)];
    if !alone {
        row.insert(0, overdrive(st).expand(true));
    }
    let both = ui::row(row).spacing(size::BETWEEN).homogeneous(true).expand(true);
    let back = own.map(|_| {
        let tip = tr("Curvas de fábrica", "Default curves");
        let e = if alone {
            room::noted(Over::Window, ic::CURVES_FACTORY, tr("De fábrica", "Default"), act(Act::Reset)).with(|s| s.width = Some(FACTORY))
        } else {
            p::lesser(Over::Window, ic::CURVES_FACTORY, act(Act::Reset)).with(|s| s.width = Some(size::TILE))
        };
        e.on_release().tooltip(tip).key("rog-reset").with(|s| (s.height, s.radius) = (Some(size::TILE), Radius::all(size::CARD_R)))
    });
    ui::row(std::iter::once(both).chain(back).collect()).spacing(size::BETWEEN).with(|s| s.height = Some(size::TILE))
}
/// Something that is on or off, all of its row; None: nobody knows.
fn turn(what: &str, name: &str, on: Option<bool>, does: impl FnOnce(bool) -> Msg) -> Element<Msg> {
    let now = on.unwrap_or(false);
    p::switched(Over::Window, size::TILE, &format!("notch/rog/{what}"), name, now, on.is_some(), does(now)).key(format!("rog-{what}"))
}

// ---------------------------------------------------------------- in the popups

/// One step of the wheel, onto the steps from a value between two of them;
/// asusd's bounds must not panic.
fn stepped(value: i64, min: i64, max: i64, step: i64, d: ScrollDir) -> i64 {
    let at = value - min;
    let to = if d == ScrollDir::Up { at.div_euclid(step) + 1 } else { -(-at).div_euclid(step) - 1 };
    (min + to * step).min(max).max(min)
}

/// The light of the keys, in the controls' popup: the box of a level, alone.
pub fn keyboard_light(st: &State) -> Option<Element<Msg>> {
    let icon = p::level_icon(ic::KEY_LIGHT).tooltip(tr("Luz del teclado", "Keyboard light"));
    level(st, Bar::popup(LIGHT, LIT), |n| light_name(n).into(), Level { icon: Some(icon), inside: true, ..Level::new(LIT) })
}
fn light_name(n: i64) -> &'static str {
    match n {
        0 => tr("Apagada", "Off"),
        1 => tr("Baja", "Low"),
        2 => tr("Media", "Medium"),
        _ => tr("Alta", "High"),
    }
}

// ---------------------------------------------------------------- the graph

/// Where the temperatures and the power fall in the graph, logical px.
mod plot {
    use super::Curve;
    use std::cell::Cell;
    thread_local! {
        /// The size of the graph on screen.
        static SIZE: Cell<(f32, f32)> = const { Cell::new((558.0, 268.0)) };
    }
    pub fn size() -> (f32, f32) {
        SIZE.get()
    }
    pub fn fit(size: (f32, f32)) {
        SIZE.set(size);
    }
    /// At the sides, room for the last points; on top, for the ghost over a
    /// fan at 100 %; and under the line, for the temperatures.
    const LEFT: f32 = 11.0;
    const RIGHT: f32 = 11.0;
    const TOP: f32 = 41.0;
    const BOTTOM: f32 = 35.0;
    pub const COLD: f32 = 30.0;
    pub const HOT: f32 = 100.0;

    pub fn x(temp: f32) -> f32 {
        LEFT + (temp.clamp(COLD, HOT) - COLD) / (HOT - COLD) * (size().0 - LEFT - RIGHT)
    }
    pub fn y(pwm: f32) -> f32 {
        TOP + (1.0 - pwm / 255.0) * (size().1 - TOP - BOTTOM)
    }
    pub fn temp(x: f32) -> f32 {
        COLD + ((x - LEFT) / (size().0 - LEFT - RIGHT)).clamp(0.0, 1.0) * (HOT - COLD)
    }
    pub fn pwm(y: f32) -> f32 {
        (1.0 - (y - TOP) / (size().1 - TOP - BOTTOM)).clamp(0.0, 1.0) * 255.0
    }
    pub fn point(c: &Curve, i: usize) -> (f32, f32) {
        (x(c.temp[i].into()), y(c.pwm[i].into()))
    }
    /// Top of the line under everything: a point at 0 % is clear of it.
    pub fn base() -> f32 {
        y(0.0) + 11.0
    }
}

/// The user moves this fan's points: they don't glide.
fn touch(fan: &str) {
    for i in 0..8 {
        for axis in ["x", "y"] {
            tween::touch(&format!("notch/rog/{fan}/{i}/{axis}"));
        }
    }
}

/// Its temperature and speed, when they are known.
fn live(st: &State, fan: &str) -> (Option<f32>, Option<f32>) {
    let d = st.topic("metrics");
    let temp = match fan {
        "CPU" => d["cpu"]["temp"].as_f64(),
        // The one inside the processor has no fan.
        "GPU" => k::items(&d["gpus"]).last().and_then(|g| g["temp"].as_f64()),
        _ => None,
    };
    let rpm = k::items(&d["fans"]).iter().find(|f| k::vstr(f, "name").eq_ignore_ascii_case(fan)).and_then(|f| f["rpm"].as_f64());
    (temp.map(|t| t as f32), rpm.map(|r| r as f32))
}

/// The points of a curve on screen.
type Points = [(f32, f32); 8];

/// The curve of a fan on its way to `c`. In degrees and power: it stays on
/// the graph when its size changes.
fn gliding(fan: &str, c: &Curve) -> Points {
    std::array::from_fn(|n| {
        let glide = |axis: &str, v: f32| tween::value(&format!("notch/rog/{fan}/{n}/{axis}"), v, k::MS);
        (plot::x(glide("x", f32::from(c.temp[n]).clamp(plot::COLD, plot::HOT))), plot::y(glide("y", c.pwm[n].into())))
    })
}

/// Where a drawn curve is at `x`: flat past its ends.
fn height(line: &Points, x: f32) -> f32 {
    match line.iter().position(|p| p.0 >= x) {
        None => line[7].1,
        Some(0) => line[0].1,
        Some(i) => {
            let ((a, p), (b, q)) = (line[i - 1], line[i]);
            p + (q - p) * (x - a) / (b - a).max(0.01)
        }
    }
}

/// The ghost over the curve, as it is seen: from its middle to its feet, to its
/// sides and to its top, and what it leaves under them (the points are 10).
const GHOST: f32 = 30.0;
const FEET: f32 = 13.4;
const BODY: f32 = 14.2;
const CROWN: f32 = 14.5;
const AFOOT: f32 = 12.0;
/// A point, and the ring around it, which parts it from the line.
const DOT: f32 = 6.4;
const RING: f32 = 9.6;

/// Where its feet are at `x`: over all of the curve that is under it.
fn feet(line: &Points, x: f32) -> f32 {
    let ends = [x - BODY, x + BODY].map(|x| height(line, x));
    let under = line.iter().filter(|p| (p.0 - x).abs() <= BODY).map(|p| p.1);
    ends.into_iter().chain(under).fold(f32::INFINITY, f32::min) - AFOOT
}
/// Its middle never goes out of the graph.
fn inside(x: f32) -> f32 {
    x.clamp(BODY + 1.0, (plot::size().0 - BODY - 1.0).max(BODY + 1.0))
}

fn graph(st: &State, room: (f32, f32)) -> Element<Msg> {
    plot::fit(room);
    let list = fans(st);
    let m = &st.notch.rog;
    let Some(f) = list.get(m.fan) else {
        return k::empty(g::FAN, tr("Este perfil no tiene curvas", "No curves for this profile"));
    };
    let curve = shown(st, m.fan, f).0;
    let line = |i: usize| {
        let f = &list[i];
        let c = shown(st, i, f).0;
        (k::lit(&format!("notch/rog/line/{}", f.name), i == m.fan), gliding(&f.name, &c))
    };
    // The one on screen goes last, over the others.
    let lines: Vec<_> = (0..list.len()).filter(|i| *i != m.fan).chain([m.fan]).map(line).collect();
    let ghost = ghost(st, &f.name, &lines);
    let look = Look {
        size: room,
        lines,
        point: m.point,
        ink: k::accent(),
        pale: if theme::is_glass() { k::text().alpha(PALE) } else { tone(|t| t.track) },
        line: p::raised(),
        held: k::text(),
        bg: k::pane(),
        clear: ghost.as_ref().filter(|_| theme::is_glass()).map(|(x, feet, _)| (*x, feet - FEET)),
    };
    let mut layers = vec![ui::canvas(look.gen(), move |w, h| look.paint(w, h))];
    let mut busy = None;
    if let Some((x, y, e)) = ghost {
        busy = Some((x, y));
        layers.push(e);
    }
    let axis = |t: f32| {
        const W: f32 = 48.0;
        let (at, side) = match t {
            plot::COLD => (0.0, Align::Start),
            plot::HOT => (room.0 - W, Align::End),
            _ => (plot::x(t) - W / 2.0, Align::Center),
        };
        let text = p::dimmed(k::label(format!("{t:.0}°"), size::SMALL, FontWeight::Normal)).halign(side).valign(Align::Center);
        place(ui::row(vec![text.expand(true)]), at, plot::base() + 6.0).with(|s| (s.width, s.height) = (Some(W), Some(18.0)))
    };
    layers.extend([plot::COLD, 50.0, 70.0, plot::HOT].map(axis));
    layers.extend(m.point.map(|n| bubble(&curve, n, busy)));
    // A press goes to the pointer's handler; the click is what Enter does.
    ui::overlay(layers)
        .key(GRAPH)
        .on_click(act(Act::Apply))
        .on_pointer(|p| act(Act::Graph(p)))
        .with(|s| s.radius = Radius::all(size::BOX_R))
}

fn place(e: Element<Msg>, x: f32, y: f32) -> Element<Msg> {
    e.halign(Align::Start).valign(Align::Start).with(|s| {
        s.margin.left = x.round();
        s.margin.top = y.round();
    })
}

/// The temperature now: a dotted line, and the ghost on the curve there. Its
/// middle, its feet and both of them; None if it isn't known.
fn ghost(st: &State, fan: &str, lines: &[(f32, Points)]) -> Option<(f32, f32, Element<Msg>)> {
    const KEY: &str = "notch/rog/now";
    let temp = live(st, fan).0;
    let seen = k::lit("notch/rog/seen", temp.is_some());
    // On its way out it stays where it was.
    let to = temp.or_else(|| tween::shown(KEY)).filter(|_| seen > 0.0)?;
    let t = tween::value(KEY, to, k::MS);
    let x = plot::x(t);
    // From the curve of a fan to the one of the next.
    let all: f32 = lines.iter().map(|l| l.0).sum();
    let on = |f: &dyn Fn(&Points) -> f32| {
        if all > 0.0 { lines.iter().map(|(lit, line)| lit * f(line)).sum::<f32>() / all } else { f(&lines[lines.len() - 1].1) }
    };
    let (feet, curve) = (on(&|l| feet(l, x)), on(&|l| height(l, x)));
    let way = if (to - t).abs() > 0.05 && transition::motion() == Motion::Full { (to - t).signum() } else { 0.0 };
    let look = (tween::value("notch/rog/now-look", way, LOOK_MS) * 8.0).round() as i32;
    // Only the strip it is in is painted again. On whole pixels: it moves
    // evenly in it.
    const WIDE: f32 = 40.0;
    let (unit, tall) = (ui::scale::viewed(), plot::base());
    let left = ((x - WIDE / 2.0).clamp(0.0, plot::size().0 - WIDE) * unit).floor() / unit;
    let now = Now { x: x - left, ghost: (inside(x) - left, feet), curve, top: plot::y(255.0) - 24.0, tall, look, ink: k::accent_ink(), dots: p::dots(), bg: k::pane() };
    let e = ui::canvas(now.gen(), move |w, h| now.paint(w, h)).untouched().halign(Align::Start).valign(Align::Start).with(|s| {
        (s.width, s.height) = (Some(WIDE), Some(tall));
        s.margin.left = left;
        s.opacity = seen;
    });
    Some((inside(x), feet, e))
}

/// The box of what a point says.
const SAID: (f32, f32) = (80.0, 28.0);
/// The values of a point, over it; beside the ghost if it is there, or under
/// it if there is no room.
fn bubble(c: &Curve, n: usize, ghost: Option<(f32, f32)>) -> Element<Msg> {
    const BOX: (f32, f32) = SAID;
    const FAR: f32 = 14.0;
    let (x, y) = plot::point(c, n);
    let most = plot::size().0 - BOX.0;
    let (mut at, mut top) = ((x - BOX.0 / 2.0).clamp(0.0, most), y - BOX.1 - FAR);
    if top < 0.0 {
        top = y + FAR;
    }
    if let Some((gx, feet)) = ghost {
        let (left, right) = (gx - BODY - 6.0, gx + BODY + 6.0);
        let meets = |at: f32, top: f32| at < right && at + BOX.0 > left && top < feet + 4.0 && top + BOX.1 > feet - GHOST;
        let sides = if x < gx { [left - BOX.0, right] } else { [right, left - BOX.0] };
        if meets(at, top) {
            match sides.into_iter().find(|at| (0.0..=most).contains(at)) {
                Some(side) => at = side,
                None => top = y + FAR,
            }
        }
    }
    let top = top.min(plot::size().1 - BOX.1);
    let text = format!("{}°  {:.0}%", c.temp[n], f32::from(c.pwm[n]) / 2.55);
    let text = k::label(text, size::NAME, FontWeight::Bold).halign(Align::Center).valign(Align::Center);
    let e = ui::row(vec![text.expand(true)]).untouched().with(|s| {
        (s.width, s.height) = (Some(BOX.0), Some(BOX.1));
        s.radius = Radius::all(size::FACE_R);
        s.fill(k::over(p::raised()));
        s.shadows = k::over_shadow();
    });
    place(e, at, top)
}

/// How much of the ink of its place a curve that is not on screen has, on glass.
const PALE: f32 = 0.36;

/// What the curves are painted from, logical px.
struct Look {
    size: (f32, f32),
    /// How much each one is the one on screen, which goes last.
    lines: Vec<(f32, Points)>,
    point: Option<usize>,
    ink: Color,
    pale: Color,
    line: Color,
    /// Around the point in hand.
    held: Color,
    bg: Color,
    /// On glass, where the ghost is: nothing covers the curves there, so they are cut.
    clear: Option<(f32, f32)>,
}

fn bits(v: impl IntoIterator<Item = f32>) -> Vec<u32> {
    v.into_iter().map(f32::to_bits).collect()
}
fn ink(c: Color) -> tiny_skia::Paint<'static> {
    let mut p = tiny_skia::Paint { anti_alias: true, ..Default::default() };
    p.set_color_rgba8(c.r, c.g, c.b, c.a);
    p
}

impl Look {
    fn gen(&self) -> u64 {
        let lines = self.lines.iter().flat_map(|(lit, line)| std::iter::once(*lit).chain(line.iter().flat_map(|p| [p.0, p.1])));
        let clear = self.clear.map(|(x, y)| (x.to_bits(), y.to_bits()));
        draw::gen(("rog", clear, bits([self.size.0, self.size.1].into_iter().chain(lines)), self.point, [self.ink, self.pale, self.line, self.held, self.bg]))
    }

    fn paint(&self, w: u32, h: u32) -> Option<Pixmap> {
        let mut pm = Pixmap::new(w, h)?;
        plot::fit(self.size);
        // Of the ink that reads there: over something light in the dark, the dark one. And the
        // ones that are not on screen, less of it.
        let there = |c: Color| ink(here(c));
        let pale = if turned_here() { here(self.held).alpha(PALE) } else { self.pale };
        let at = Transform::from_scale(w as f32 / self.size.0, h as f32 / self.size.1);
        // On whole pixels.
        let y0 = (plot::base() * at.sy).round();
        pm.fill_rect(Rect::from_xywh(0.0, y0, w as f32, (1.5 * at.sy).round())?, &there(self.line), Transform::identity(), None);
        for (lit, points) in &self.lines {
            let mut b = PathBuilder::new();
            b.move_to(plot::x(plot::COLD), points[0].1);
            for (x, y) in points {
                b.line_to(*x, *y);
            }
            b.line_to(plot::x(plot::HOT), points[7].1);
            let stroke = Stroke { width: 2.5 + 0.5 * lit, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
            let color = ink(here(self.ink).mix(pale, *lit));
            pm.stroke_path(&b.finish()?, &color, &stroke, at, None);
            // The one in hand over its neighbours.
            for n in (0..8).filter(|n| Some(*n) != self.point).chain(self.point).filter(|_| *lit > 0.0) {
                let (x, y) = points[n];
                let around = if self.point == Some(n) { self.held } else { self.bg };
                // On glass the ring is what is behind: nothing.
                let mut ring = there(around);
                if around.a < 255 {
                    ring.set_color_rgba8(0, 0, 0, 255);
                    ring.blend_mode = tiny_skia::BlendMode::DestinationOut;
                }
                for (r, c) in [(RING, &ring), (DOT, &color)] {
                    pm.fill_path(&PathBuilder::from_circle(x, y, r * lit)?, c, FillRule::Winding, at, None);
                }
            }
        }
        if let Some((x, middle)) = self.clear {
            let mut none = ink(self.held);
            none.set_color_rgba8(0, 0, 0, 255);
            none.blend_mode = tiny_skia::BlendMode::DestinationOut;
            for path in body(x, middle) {
                pm.fill_path(&path?, &none, FillRule::Winding, at, None);
            }
        }
        Some(pm)
    }
}

/// The body of the ghost, a little bigger: no curve is seen through it.
fn body(x: f32, middle: f32) -> [Option<tiny_skia::Path>; 2] {
    [PathBuilder::from_circle(x, middle, BODY + 1.0), Rect::from_xywh(x - BODY - 1.0, middle, 2.0 * BODY + 2.0, FEET + 1.0).map(PathBuilder::from_rect)]
}

/// What the temperature now is painted from, logical px in its strip.
struct Now {
    x: f32,
    /// The middle of the ghost and its feet.
    ghost: (f32, f32),
    curve: f32,
    top: f32,
    tall: f32,
    look: i32,
    ink: Color,
    dots: Color,
    bg: Color,
}

impl Now {
    fn gen(&self) -> u64 {
        let all = bits([self.x, self.ghost.0, self.ghost.1, self.curve, self.top, self.tall]);
        draw::gen(("rog-now", all, self.look, self.ink, self.dots, self.bg))
    }

    fn paint(&self, w: u32, h: u32) -> Option<Pixmap> {
        let mut pm = Pixmap::new(w, h)?;
        let (dots, own) = (here(self.dots), here(self.ink));
        let unit = h as f32 / self.tall;
        let at = Transform::from_scale(unit, unit);
        let (x, feet) = self.ghost;
        let middle = feet - FEET;
        // Out of its body no other curve is seen.
        for path in body(x, middle).into_iter().filter(|_| self.bg.a == 255) {
            pm.fill_path(&path?, &ink(self.bg), FillRule::Winding, at, None);
        }
        // From its ends, so that the dots stay where they are as it moves,
        // and never over the ghost nor the curve.
        for (from, to, way) in [(self.top, middle - CROWN - 5.0, 1.0), (self.tall - 6.0, self.curve + 10.0, -1.0)] {
            // One dot alone is a stain.
            if (to - from) * way > 10.0 {
                let mut b = PathBuilder::new();
                b.move_to(self.x, from);
                b.line_to(self.x, to);
                let dash = Stroke { width: 2.4, line_cap: LineCap::Round, dash: StrokeDash::new(vec![0.8, 8.0], 0.0), ..Default::default() };
                pm.stroke_path(&b.finish()?, &ink(dots), &dash, at, None);
            }
        }
        draw::ghost(&mut pm, (x * unit, middle * unit), draw::grid(GHOST) * unit, (self.look as f32 / 8.0, 0.0), own);
        Some(pm)
    }
}

// ---------------------------------------------------------------- the limits

/// The limits and what puts them in use, which goes with them: without it none
/// has a value. In a low room they scroll.
fn limits(st: &State, h: f32) -> Element<Msg> {
    const HEAD: f32 = 27.0;
    let on = k::vbool(st.topic("rog"), "ppt_enabled");
    let ppt = p::switched(Over::Card, size::TILE, "notch/rog/ppt", "PPT", on, true, run(&["ppt", if on { "false" } else { "true" }])).key("rog-ppt");
    let least = ui::whole(size::TILE) + ui::whole(HEAD) + 3.0 * ui::whole(size::MAIN) + 4.0 * ui::whole(size::BETWEEN);
    // What is left is over them, and past some between them too.
    let spare = ui::within(((h - least - 21.0) / 4.0).clamp(0.0, 6.0));
    let gap = size::BETWEEN + spare;
    let part = |icon: &str, name: &str, list: [(&'static str, &str, &str, &str); 3]| {
        let icon = k::glyph(icon, 19.0).with(|s| (s.color, s.raw_color) = (Some(p::dim_raised()), true));
        let mut head = vec![icon, k::label(name, size::SAYS, FontWeight::Bold).valign(Align::Center).expand(true)];
        head.extend(live(st, name).0.map(|t| p::dimmed(k::label(format!("{t:.0}°"), size::NAME, FontWeight::Normal)).valign(Align::Center)));
        let head = ui::row(head).spacing(8.0).with(|s| (s.height, s.padding) = (Some(HEAD), Edges::vh(0.0, 5.0)));
        ui::column(std::iter::once(head).chain(list.into_iter().map(|(key, name, tip, unit)| limit(st, key, name, tip, unit))).collect()).spacing(gap)
    };
    let both = ui::row(vec![
        part(g::CPU, "CPU", [
            ("ppt_pl1_spl", tr("Sostenida", "Sustained"), "PL1", " W"),
            ("ppt_pl2_sppt", tr("Corta", "Short"), "PL2", " W"),
            ("ppt_pl3_fppt", tr("Pico", "Peak"), "PL3", " W"),
        ]),
        part(GRAPHICS_CARD, "GPU", [
            ("nv_dynamic_boost", "Boost", "Dynamic Boost", " W"),
            ("nv_tgp", "TGP", "Total Graphics Power", " W"),
            ("nv_temp_target", "Temp", tr("Temperatura objetivo", "Target temperature"), "°"),
        ]),
    ])
    .spacing(size::ENDS)
    .homogeneous(true);
    let all = ui::column(vec![ppt, both]).spacing(gap);
    if least > h {
        return k::scroll("rog-limits", all).with(|s| (s.margin.top, s.margin.right) = (size::BETWEEN, -k::PAD));
    }
    all.valign(Align::End)
}

/// Its name, and its value beside the ghost; only its dots while there is
/// nothing to move.
fn limit(st: &State, key: &'static str, name: &str, tip: &str, unit: &str) -> Element<Msg> {
    let e = level(st, Bar::page(key, POWER), |n| format!("{n}{unit}"), Level { name, inside: true, ..Level::new(POWER) });
    e.unwrap_or_else(|| p::level(Level { name, says: "–", ..Level::new(POWER) })).tooltip(tip)
}

/// A laptop with everything, for the tests and their pictures.
#[cfg(test)]
pub fn sample(ppt: bool) -> Value {
    use serde_json::json;
    let fan = |name: &str, temp: [u8; 8], pwm: [u8; 8]| json!({"name": name, "temp": temp, "pwm": pwm, "enabled": true});
    let attr = |value: i64, min: i64, max: i64| {
        if ppt { json!({"value": value, "min": min, "max": max, "step": 1, "possible": [], "writable": true}) }
        else { json!({"value": null, "min": -1, "max": -1, "step": 1, "possible": [], "writable": false}) }
    };
    json!({"available": true, "model": "ROG Zephyrus G14 GA402XV", "profile": 0, "profiles": [{"id": 2}, {"id": 0}, {"id": 1}],
        "charge_limit": 80, "ppt_enabled": ppt, "error": null,
        "keyboard": {"brightness": 2, "levels": [0, 1, 2, 3], "static_colour": true, "colour": [144, 119, 231]},
        "attrs": {"panel_overdrive": {"value": 1}, "gpu_mux_mode": {"value": 1}, "dgpu_disable": {"value": 0},
            "nv_dynamic_boost": attr(15, 5, 20), "nv_temp_target": attr(82, 75, 87), "nv_tgp": attr(85, 55, 100),
            "ppt_pl1_spl": attr(45, 15, 80), "ppt_pl2_sppt": attr(65, 35, 80), "ppt_pl3_fppt": attr(80, 35, 95)},
        "fans": [fan("CPU", [38, 48, 56, 63, 69, 75, 82, 90], [2, 28, 48, 74, 102, 140, 190, 235]),
            fan("GPU", [0, 54, 58, 62, 65, 68, 71, 74], [0, 2, 7, 25, 45, 66, 92, 130]),
            fan("MID", [0, 52, 56, 60, 64, 68, 72, 76], [0, 12, 20, 40, 60, 89, 120, 165])]})
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::{Page, NOTCH};
    use super::room::tests::{design, framed, TALL};
    use super::*;
    use crate::ui::fit;
    use crate::views::ShellApp;
    use serde_json::json;

    fn app() -> ShellApp {
        let mut app = ShellApp::new();
        app.st.topics.insert("rog", sample(true));
        app.st.notch.page = Some(Page::Rog);
        app.st.open.insert(NOTCH);
        app
    }
    fn metrics(cpu: f64) -> Value {
        json!({"cpu": {"temp": cpu}, "gpus": [{"temp": 50.0}, {"temp": 47.0}],
            "fans": [{"name": "cpu", "rpm": 2700}, {"name": "gpu", "rpm": 2400}, {"name": "mid", "rpm": 3900}]})
    }
    fn runs(msgs: &[Msg]) -> Vec<String> {
        msgs.iter().filter_map(|m| if let Msg::Run(w) = m { Some(w.join(" ")) } else { None }).collect()
    }
    fn send(st: &mut State, phase: PointerPhase, (x, y): (f32, f32)) {
        let button = u8::from(phase == PointerPhase::Down);
        // At 125 %, as the engine gives them.
        let p = Pointer { phase, x: x * 1.25, y: y * 1.25, w: plot::size().0 * 1.25, h: plot::size().1 * 1.25, button, mods: 0 };
        update(st, Act::Graph(p));
    }
    fn now(st: &State) -> (Curve, bool) {
        let i = st.notch.rog.fan;
        shown(st, i, &fans(st)[i])
    }

    #[test]
    fn a_point_stays_between_its_neighbours_and_pushes_their_power() {
        let c = Curve { temp: [30, 40, 50, 60, 70, 80, 90, 100], pwm: [0, 10, 20, 30, 40, 50, 80, 120] };
        let up = moved(c, 3, 200, 45);
        assert_eq!((up.temp[3], up.pwm), (69, [0, 10, 20, 45, 45, 50, 80, 120]));
        let down = moved(c, 3, -5, 5);
        assert_eq!((down.temp[3], down.pwm), (51, [0, 5, 5, 5, 40, 50, 80, 120]));
        assert_eq!(moved(c, 7, 400, 999).pwm[7], 255);
        // However low it is dragged, the fan turns when it is hot.
        assert_eq!(moved(c, 7, 100, 0).pwm, [0, 0, 0, 0, 0, 34, 68, 102]);
        // Points of the firmware with no room between them.
        let odd = Curve { temp: [255, 255, 0, 0, 90, 90, 90, 90], pwm: [9; 8] };
        for i in 0..8 {
            moved(odd, i, 50, 100);
        }
        assert_eq!((power_at(&c, 45.0), power_at(&c, 0.0), power_at(&c, 120.0)), (15.0, 0.0, 120.0));
    }

    #[test]
    fn dragging_a_point_edits_and_only_apply_writes() {
        let mut app = app();
        let st = &mut app.st;
        let start = now(st).0;
        let at = plot::point(&start, 3);
        // Taken by its edge: it does not jump under the pointer.
        send(st, PointerPhase::Down, (at.0 + 6.0, at.1 + 4.0));
        send(st, PointerPhase::Move, (at.0 + 6.0, at.1 + 4.0));
        assert_eq!(now(st), (start, false));
        send(st, PointerPhase::Move, (at.0 + 6.0, 0.0));
        assert_eq!(now(st).0.pwm[3..], [255; 5]);
        // What it pushed comes back with it.
        send(st, PointerPhase::Move, (at.0 + 14.0, at.1 + 4.0));
        send(st, PointerPhase::Up, (at.0 + 14.0, at.1 + 4.0));
        let (c, dirty) = now(st);
        assert!(dirty && c.temp[3] == start.temp[3] + 1 && c.pwm == start.pwm, "{c:?}");
        let out = runs(&update(st, Act::Apply));
        assert!(matches!(&out[..], [one] if one.starts_with("rog fan-curve 0 ") && one.contains("\"enabled\":true")), "{out:?}");
        // A profile change, or a new curve of asusd, drops the edit.
        st.topics.get_mut("rog").unwrap()["profile"] = json!(1);
        assert_eq!(now(st), (start, false));
        assert!(update(st, Act::Apply).is_empty());
    }

    #[test]
    fn the_cold_end_keeps_its_temperature_and_another_line_is_chosen() {
        let mut app = app();
        let st = &mut app.st;
        st.notch.rog.fan = 1;
        let c = now(st).0;
        let at = plot::point(&c, 0);
        send(st, PointerPhase::Down, at);
        send(st, PointerPhase::Move, (at.0, at.1 - 30.0));
        send(st, PointerPhase::Up, at);
        assert!(now(st).0.temp[0] == 0 && now(st).0.pwm[0] > 0);
        update(st, Act::Discard);
        assert_eq!(now(st), (c, false));
        let cpu = fans(st)[0].saved;
        send(st, PointerPhase::Down, (plot::x(86.0), plot::y(power_at(&cpu, 86.0))));
        assert_eq!(st.notch.rog.fan, 0);
    }

    #[test]
    fn a_slider_writes_its_last_value_once() {
        let mut app = app();
        let st = &mut app.st;
        for n in [60, 80, 100] {
            assert!(matches!(update(st, Act::Set(LIMIT, n))[..], [Msg::Arm(SEND, _)]));
        }
        update(st, Act::Set("ppt_pl1_spl", 50));
        assert_eq!(range(st, LIMIT).unwrap().0, 100);
        assert_eq!(runs(&timer(st, SEND)), ["rog charge-limit 100", "rog attr ppt_pl1_spl 50"]);
        assert!(runs(&timer(st, SEND)).is_empty());
        // asusd has the last word.
        topic(st, "rog");
        assert_eq!(range(st, LIMIT).unwrap().0, 80);
        update(st, Act::Set(LIMIT, 60));
        timer(st, SEND);
        timer(st, SETTLE);
        assert_eq!(range(st, LIMIT).unwrap().0, 80);
    }

    #[test]
    fn the_wheel_lands_on_the_steps() {
        use ScrollDir::{Down, Up};
        // 90 is from before, when any limit could be set.
        let limit = |n, d| stepped(n, 60, 100, 20, d);
        assert_eq!([limit(90, Up), limit(90, Down), limit(80, Up), limit(80, Down), limit(100, Up), limit(60, Down)], [100, 80, 100, 60, 100, 60]);
    }

    #[test]
    fn odd_data_never_panics() {
        let mut app = app();
        let screen = Screen { width: 1200, height: 700 };
        for odd in [
            json!({"available": true}),
            json!({"available": false}),
            json!({"available": true, "fans": [{"name": "CPU", "temp": [1, 2], "pwm": []}], "keyboard": null, "charge_limit": 0}),
            json!({"available": true, "attrs": {"nv_tgp": {"value": 5, "min": 90, "max": 10, "step": 0}, "ppt_pl1_spl": {"value": 900, "min": 1, "max": 2, "step": 50}}}),
            json!({"available": true, "fans": [{"name": "X", "temp": [0, 0, 0, 0, 0, 0, 0, 0], "pwm": [9, 8, 7, 6, 5, 4, 3, 999]}]}),
        ] {
            app.st.topics.insert("rog", odd);
            topic(&mut app.st, "rog");
            for tab in [Tab::Fans, Tab::Limits] {
                app.st.notch.rog.tab = tab;
                ui::measure(view(&app.st, screen), 1104.0);
                for room in rooms() {
                    ui::measure(super::page(&app.st, room), room.size.0);
                }
            }
        }
    }

    /// Every element of `e` and where it is, the ones to see only.
    fn all(e: &Element<Msg>, path: &mut Vec<u32>, out: &mut Vec<Vec<u32>>) {
        if !e.visible || e.style.opacity <= 0.0 {
            return;
        }
        out.push(path.clone());
        for i in 0..ui::child_count(e) {
            path.push(i as u32);
            all(ui::child_at(e, i).unwrap(), path, out);
            path.pop();
        }
    }
    fn keyed<'a>(e: &'a Element<Msg>, key: &str) -> Option<&'a Element<Msg>> {
        if e.key.as_deref() == Some(key) {
            return Some(e);
        }
        (0..ui::child_count(e)).find_map(|i| keyed(ui::child_at(e, i)?, key))
    }
    /// Beside the bar.
    fn page(st: &State) -> Element<Msg> {
        super::page(st, design(true, 1280.0)).transition(PAGE)
    }
    /// The rooms there are, on every monitor.
    fn rooms() -> Vec<Room> {
        TALL.iter().flat_map(|h| [design(true, *h), design(false, *h)]).collect()
    }
    /// What pressing `key` runs.
    fn press(st: &State, key: &str) -> Vec<String> {
        let e = page(st);
        let msg = keyed(&e, key).unwrap_or_else(|| panic!("no {key}")).on_click.clone().unwrap_or_else(|| panic!("{key} does nothing"));
        if let Msg::Many(l) = &msg { runs(l) } else { runs(&[msg]) }
    }
    fn language(lang: &str) {
        let mut s = cfg::Settings::builtin();
        for (k, v) in [("general.language", lang), ("notch.enabled", "on")] {
            s.set_cli(k, v).unwrap();
        }
        cfg::install(s);
    }

    type Rect = (f32, f32, f32, f32);
    fn over(r: &Rect, q: &Rect) -> bool {
        (r.0 + r.2).min(q.0 + q.2) - r.0.max(q.0) > 0.5 && (r.1 + r.3).min(q.1 + q.3) - r.1.max(q.1) > 0.5
    }

    /// In `room`: all of it fits, no word is cut and nothing to read is over
    /// something else, or under the tabs.
    fn sound(st: &State, room: Room, what: &str) {
        let (w, h) = room.size;
        let own = ui::measure(super::page(st, room), w);
        assert!(own.0 <= w + 0.5 && own.1 <= h + 0.5, "{what}: {own:?} in {w}x{h}");
        let e = super::page(st, room).with(|s| (s.width, s.height) = (Some(w), Some(h)));
        let mut paths = Vec::new();
        all(&e, &mut Vec::new(), &mut paths);
        let of: Vec<&[u32]> = paths.iter().map(Vec::as_slice).collect();
        let boxes = ui::boxes(&e, w, h, &of);
        // The limits scroll in a low room.
        let rolls = paths.iter().any(|p| matches!(&ui::element_at(&e, p).unwrap().kind, ui::Kind::Scroll { .. }));
        let mut seen: Vec<(String, Rect)> = Vec::new();
        for (path, r) in of.iter().zip(boxes) {
            let e = ui::element_at(&e, path).unwrap();
            let ui::Kind::Text { text, .. } = &e.kind else { continue };
            let alone = ui::text(text.clone()).with(|s| (s.font, s.font_size, s.font_weight) = (e.style.font, e.style.font_size, e.style.font_weight));
            let long = ui::width_of::<Msg>(&alone, 2000.0, 100.0);
            assert!(r.2 + 0.5 >= long, "{what}: {text} is cut: {} of {long}", r.2);
            assert!(r.0 >= 8.0 && r.0 + r.2 <= w - 8.0 && r.1 >= 4.0 && (rolls || r.1 + r.3 <= h - 4.0), "{what}: {text} is out: {r:?}");
            assert!(!over(&r, &(w - room.corner.0, 0.0, room.corner.0, room.corner.1)), "{what}: {text} is under the tabs");
            seen.push((text.clone(), r));
        }
        assert!(seen.len() > 8, "{what}");
        for (i, (a, r)) in seen.iter().enumerate() {
            for (b, q) in &seen[i + 1..] {
                assert!(rolls || !over(r, q), "{what}: {a} over {b}: {r:?} {q:?}");
            }
        }
    }

    /// `see` with everything there is, a laptop with less, no curves, an edited
    /// one, what went wrong, the colors open, and the limits.
    fn each(st: &mut State, mut see: impl FnMut(&State, &str)) {
        for case in ["all", "white", "bare", "empty", "edit", "wrong", "off", "colors"] {
            for tab in [Tab::Fans, Tab::Limits] {
                let mut data = sample(case != "off");
                data["keyboard"]["static_colour"] = json!(case != "white");
                match case {
                    "bare" => (data["keyboard"], data["charge_limit"], data["attrs"]) = (json!(null), json!(null), json!({})),
                    "empty" => data["fans"] = json!([]),
                    "wrong" => data["error"] = json!("El perfil cambió"),
                    _ => {}
                }
                st.topics.insert("rog", data);
                st.topics.insert("metrics", metrics(61.0));
                st.notch.rog = Model { tab, colors: case == "colors", ..Model::default() };
                tween::forget(NOTCH);
                if case == "edit" {
                    page(st);
                    update(st, Act::Fan(2));
                    let c = moved(now(st).0, 7, 90, 255);
                    let f = fans(st).remove(2);
                    edit(st, 2, &f, c);
                    st.notch.rog.tab = tab;
                    tween::forget(NOTCH);
                }
                see(st, &format!("{case} {tab:?}"));
            }
        }
    }

    #[test]
    fn everything_fits_and_nothing_is_over_something_else() {
        for lang in ["en", "es"] {
            language(lang);
            each(&mut app().st, |st, what| {
                for room in rooms() {
                    sound(st, room, &format!("{lang} {what} {room:?}"));
                }
            });
        }
        cfg::install(cfg::Settings::builtin());
    }

    /// What is whole at 1x still is at the scales of a panel.
    #[test]
    fn it_is_as_good_at_any_scale() {
        let mut found = Vec::new();
        for lang in ["en", "es"] {
            language(lang);
            each(&mut app().st, |st, what| {
                for room in rooms() {
                    for scale in fit::SCALES.into_iter().chain([1.6]) {
                        let all = fit::worse(|| tween::at_rest(|| super::page(st, room)), room.size, scale);
                        found.extend(all.into_iter().map(|w| format!("{scale:.2} {lang} {what} {room:?}: {w}")));
                    }
                }
            });
        }
        cfg::install(cfg::Settings::builtin());
        assert!(found.is_empty(), "{}:\n{}", found.len(), found[..found.len().min(40)].join("\n"));
    }

    /// The measures of the design (drawn at 1.25), within what
    /// its rounding leaves.
    #[test]
    fn it_measures_what_was_drawn() {
        language("es");
        let mut app = app();
        let st = &mut app.st;
        st.topics.insert("metrics", metrics(40.0));
        page(st);
        let near = |st: &State, room: Room, key: &str, (w, h): (f32, f32)| {
            let r = ui::locate(&super::page(st, room), room.size.0, room.size.1, key).unwrap_or_else(|| panic!("{key}"));
            assert!((r.2 - w / 1.25).abs() <= 2.0 && (r.3 - h / 1.25).abs() <= 1.5, "{key}: {r:?}, drawn {w}x{h}");
            r
        };
        let (side, top) = (design(true, 1280.0), design(false, 1280.0));
        for (key, size) in [
            ("profile-2", (227.7, 68.0)), ("profile-0", (227.7, 68.0)), ("profile-1", (227.7, 68.0)),
            // The four are of one size: drawn 70, 70, 88 and 60.
            ("rog-fan-CPU", (72.5, 60.0)), ("rog-fan-GPU", (72.5, 60.0)), ("rog-fan-MID", (72.5, 60.0)), ("rog-tab-Limits", (72.5, 60.0)),
            ("rog-full-charge", (60.0, 60.0)), ("rog-charge-limit", (699.0, 60.0)), ("rog-brightness", (631.0, 60.0)), ("rog-colors", (60.0, 60.0)),
            ("rog-overdrive", (321.5, 64.0)), ("rog-custom", (321.5, 64.0)), ("rog-reset", (64.0, 64.0)),
        ] {
            near(st, side, key, size);
        }
        for (key, size) in [
            ("profile-2", (204.0, 126.0)), ("profile-1", (204.0, 126.0)), ("rog-fan-CPU", (72.5, 60.0)), ("rog-tab-Limits", (72.5, 60.0)),
            ("rog-charge-limit", (628.0, 60.0)), ("rog-brightness", (560.0, 60.0)), ("rog-colors", (60.0, 60.0)), ("rog-overdrive", (652.0, 64.0)),
            ("rog-custom", (492.4, 64.0)), ("rog-reset", (151.6, 64.0)),
        ] {
            near(st, top, key, size);
        }
        // The graph is all that the heading leaves in its card.
        near(st, side, GRAPH, (699.0, 336.0));
        near(st, top, GRAPH, (694.0, 364.0));
        st.notch.rog.tab = Tab::Limits;
        near(st, side, "rog-ppt", (699.0, 64.0));
        for key in ["ppt_pl1_spl", "ppt_pl3_fppt", "nv_dynamic_boost", "nv_temp_target"] {
            near(st, side, &format!("rog-{key}"), (341.0, 60.0));
        }
        cfg::install(cfg::Settings::builtin());
    }

    /// Without curves nothing is chosen while the limits are not on screen.
    #[test]
    fn without_curves_the_limits_are_not_the_chosen_ones() {
        let mut app = app();
        app.st.topics.get_mut("rog").unwrap()["fans"] = json!([]);
        topic(&mut app.st, "rog");
        let lit = |st: &State| keyed(&page(st), "rog-tab-Limits").unwrap().style.color;
        let plain = lit(&app.st);
        update(&mut app.st, Act::Tab(Tab::Limits));
        tween::forget(NOTCH);
        assert_ne!(lit(&app.st), plain);
    }

    /// With something to apply nothing moves but what it takes the place of,
    /// and it waits for the card of the limits as it did.
    #[test]
    fn what_is_edited_is_applied_where_it_is_read() {
        let mut app = app();
        let st = &mut app.st;
        st.topics.insert("metrics", metrics(61.0));
        let places = |st: &State| {
            let (room, e) = (design(true, 1280.0), page(st));
            ["rog-fan-CPU", "rog-tab-Limits", GRAPH, "rog-custom"].map(|k| ui::locate(&e, room.size.0, room.size.1, k).unwrap())
        };
        let (was, says) = (places(st), |st: &State| ui::texts(&page(st), 578.0, 637.0).into_iter().any(|t| t.0 == "2700 rpm"));
        assert!(keyed(&page(st), "rog-apply").is_none() && says(st));
        let c = moved(now(st).0, 6, 82, 250);
        let f = fans(st).remove(0);
        edit(st, 0, &f, c);
        tween::forget(NOTCH);
        assert!(keyed(&page(st), "rog-apply").is_some() && keyed(&page(st), "rog-discard").is_some() && !says(st));
        assert_eq!(places(st), was);
        assert_eq!(press(st, "rog-apply"), Vec::<String>::new(), "it goes through `update`");
        assert_eq!(runs(&update(st, Act::Apply)).len(), 1);
        update(st, Act::Tab(Tab::Limits));
        tween::forget(NOTCH);
        assert!(keyed(&page(st), "rog-apply").is_none());
    }

    #[test]
    fn every_control_sends_what_it_sent() {
        let mut app = app();
        let st = &mut app.st;
        for (key, sent) in [
            ("profile-2", "rog profile 2"),
            ("rog-full-charge", "rog full-charge"),
            ("rog-overdrive", "rog attr panel_overdrive 0"),
            ("rog-custom", "rog fans false"),
            ("rog-reset", "rog fan-defaults 0"),
        ] {
            let e = page(st);
            let msg = keyed(&e, key).unwrap_or_else(|| panic!("no {key}")).on_click.clone().unwrap();
            let msgs = match msg {
                Msg::Notch(super::super::Act::Rog(a)) => update(st, a),
                Msg::Many(l) => l,
                m => vec![m],
            };
            assert_eq!(runs(&msgs), [sent], "{key}");
        }
        // Its colors come in the place of its light.
        update(st, Act::Colors);
        tween::forget(NOTCH);
        assert_eq!(press(st, "rog-color-[166, 0, 0]"), ["rog colour 166 0 0"]);
        assert!(keyed(&page(st), "rog-brightness").is_none());
        assert!(key(st, &KeyPress::Escape).is_some() && key(st, &KeyPress::Escape).is_none());
        // How the GPU is wired needs a restart: it is only read.
        assert!(keyed(&page(st), "rog-mux").is_none() && keyed(&page(st), "rog-dgpu").is_none());
        assert!(keyed(&page(st), "rog-ppt").is_none());
        update(st, Act::Tab(Tab::Limits));
        assert_eq!(press(st, "rog-ppt"), ["rog ppt false"]);
        assert!(keyed(&page(st), "rog-reset").is_some() && keyed(&page(st), GRAPH).is_none());
        // A fan brings its curve back.
        assert!(!update(st, Act::Fan(1)).is_empty());
        assert!(st.notch.rog.tab == Tab::Fans && st.notch.rog.fan == 1 && keyed(&page(st), GRAPH).is_some());
        let rog = st.topics.get_mut("rog").unwrap();
        (rog["ppt_enabled"], rog["fans"][1]["enabled"]) = (json!(false), json!(false));
        assert_eq!(press(st, "rog-custom"), ["rog fans true"]);
        update(st, Act::Tab(Tab::Limits));
        assert_eq!(press(st, "rog-ppt"), ["rog ppt true"]);
    }

    /// asusd says that every keyboard has a color: `services::rog` knows.
    #[test]
    fn only_a_keyboard_with_colors_shows_them() {
        let mut app = app();
        let st = &mut app.st;
        let count = |st: &State| {
            let (e, mut paths) = (page(st), Vec::new());
            all(&e, &mut Vec::new(), &mut paths);
            paths.iter().filter(|p| ui::element_at(&e, p).unwrap().key.as_deref().is_some_and(|k| k.starts_with("rog-color-"))).count()
        };
        assert_eq!(count(st), 0);
        assert!(keyed(&page(st), COLORS_KEY).is_some());
        st.notch.rog.colors = true;
        tween::forget(NOTCH);
        assert_eq!(count(st), COLORS.len());
        st.topics.get_mut("rog").unwrap()["keyboard"]["static_colour"] = json!(false);
        assert_eq!(count(st), 0);
        assert!(keyed(&page(st), COLORS_KEY).is_none());
        assert!(keyed(&page(st), "rog-brightness").is_some(), "it still has a light");
    }

    #[test]
    fn a_level_follows_the_pointer_and_stops_at_its_steps() {
        let mut app = app();
        let st = &mut app.st;
        // Where a value is on it, whatever the face of the sliders.
        let on = |bar: Bar, wide: f32, phase, at: f32| {
            let p = |x: f32| Pointer { phase, x, y: 22.0, w: wide, h: size::MAIN, button: 1, mods: 0 };
            let (a, b) = (bar.track.at(&p(100.0)).value, bar.track.at(&p(200.0)).value);
            (bar, p(100.0 + (at - a) / (b - a) * 100.0))
        };
        let (limit, light) = (Bar::page(LIMIT, CHARGE), Bar::page(LIGHT, LIT));
        let value = |st: &State, key| range(st, key).unwrap().0;
        page(st);
        let send = |st: &mut State, (bar, p): (Bar, Pointer)| update(st, Act::Slide(bar, p));
        // Taken by its ghost, at 80 %: nothing moves, and nothing is sent.
        assert!(send(st, on(limit, 558.0, PointerPhase::Down, 0.82)).is_empty());
        assert_eq!((value(st, LIMIT), st.notch.rog.hold.unwrap().at), (80, 0.8));
        assert!(send(st, on(limit, 558.0, PointerPhase::Move, 0.85)).is_empty(), "between two steps");
        assert!((st.notch.rog.hold.unwrap().at - 0.83).abs() < 0.01);
        assert!(matches!(send(st, on(limit, 558.0, PointerPhase::Move, 1.5))[..], [Msg::Arm(SEND, _)]));
        assert_eq!((value(st, LIMIT), st.notch.rog.hold.unwrap().at), (100, 1.0));
        // Never under the least one.
        send(st, on(limit, 558.0, PointerPhase::Move, 0.1));
        assert_eq!((value(st, LIMIT), st.notch.rog.hold.unwrap().at), (60, 0.6));
        send(st, on(limit, 558.0, PointerPhase::Up, 0.1));
        assert!(st.notch.rog.hold.is_none());
        assert_eq!(runs(&timer(st, SEND)), ["rog charge-limit 60"]);
        // Pressed far from it, it goes there; the wheel, a step.
        send(st, on(light, 504.0, PointerPhase::Down, 0.0));
        send(st, on(light, 504.0, PointerPhase::Up, 0.0));
        assert_eq!(value(st, LIGHT), 0);
        send(st, on(light, 504.0, PointerPhase::Scroll(ScrollDir::Up), 0.0));
        assert_eq!(runs(&timer(st, SEND)), ["rog brightness 1"]);
        // In the popups it is another one, and the same value.
        let small = Bar::popup(LIGHT, LIT);
        send(st, on(small, 290.0, PointerPhase::Down, 0.99));
        send(st, on(small, 290.0, PointerPhase::Up, 0.99));
        assert_eq!(runs(&timer(st, SEND)), ["rog brightness 3"]);
        // A limit, all of its row.
        update(st, Act::Tab(Tab::Limits));
        page(st);
        let spl = Bar::page("ppt_pl1_spl", POWER);
        send(st, on(spl, 272.0, PointerPhase::Down, 1.0));
        send(st, on(spl, 272.0, PointerPhase::Up, 1.0));
        assert_eq!(runs(&timer(st, SEND)), ["rog attr ppt_pl1_spl 80"]);
        // Nothing to move without the group.
        st.topics.insert("rog", sample(false));
        st.notch.rog.picks.clear();
        assert!(send(st, on(Bar::page("nv_tgp", POWER), 272.0, PointerPhase::Down, 0.5)).is_empty() && st.notch.rog.hold.is_none());
    }

    /// The ghost stands on the curve, clear of it and in the graph, at any
    /// temperature and on any slope.
    #[test]
    fn the_ghost_stands_on_the_curve() {
        plot::fit((558.0, 268.0));
        let flat = |p: u8| Curve { temp: [30, 40, 50, 60, 70, 80, 90, 100], pwm: [p; 8] };
        let steep = Curve { temp: [30, 54, 57, 60, 61, 66, 69, 72], pwm: [0, 0, 20, 30, 220, 230, 240, 255] };
        for c in [flat(0), flat(255), steep] {
            let line: Points = std::array::from_fn(|i| plot::point(&c, i));
            for t in 0..=120 {
                let x = inside(plot::x(t as f32));
                let feet = feet(&line, x);
                assert!(feet - FEET - CROWN >= 0.0, "{t}°: its head is out");
                for dx in -14..=14 {
                    assert!(height(&line, x + dx as f32) - feet >= AFOOT - 0.01, "{t}° {dx}: on the line");
                }
            }
        }
    }

    /// It goes to a new temperature little by little, and then nothing moves.
    #[test]
    fn the_ghost_walks_to_a_new_temperature_and_rests() {
        use crate::ui::transition::set_now;
        use std::time::{Duration, Instant};
        if transition::motion() != Motion::Full {
            return;
        }
        let mut app = app();
        let t0 = Instant::now();
        let at = |ms: u64| set_now(Some(t0 + Duration::from_millis(ms)));
        at(0);
        app.st.topics.insert("metrics", metrics(50.0));
        let place = |st: &State| {
            let list = fans(st);
            let lines: Vec<(f32, Points)> = (0..1).map(|_| (1.0, std::array::from_fn(|n| plot::point(&list[0].saved, n)))).collect();
            let (x, y, _) = ghost(st, "CPU", &lines).unwrap();
            (x, y)
        };
        page(&app.st);
        assert!(!tween::moving(NOTCH));
        app.st.topics.insert("metrics", metrics(70.0));
        let mut last = place(&app.st);
        for ms in (0..600).step_by(4) {
            at(ms);
            page(&app.st);
            let now = place(&app.st);
            assert!(now.0 >= last.0 && now.0 - last.0 < 12.0 && (now.1 - last.1).abs() < 14.0, "{ms} ms: {last:?} -> {now:?}");
            last = now;
        }
        assert!((last.0 - plot::x(70.0)).abs() < 0.01 && !tween::moving(NOTCH));
        // The middle fan has no temperature: it goes, and doesn't come back.
        update(&mut app.st, Act::Fan(2));
        page(&app.st);
        assert!(tween::moving(NOTCH));
        at(900);
        page(&app.st);
        assert!(!tween::moving(NOTCH) && ghost(&app.st, "MID", &[]).is_none());
        set_now(None);
        tween::forget(NOTCH);
    }

    /// A bar that turns, or colors that appear: the curve is of its graph.
    #[test]
    fn the_curve_stays_on_its_graph_when_it_changes_size() {
        let app = app();
        let c = fans(&app.st)[0].saved;
        tween::forget(NOTCH);
        for size in [(558.0, 268.0), (554.0, 290.0), (516.0, 200.0)] {
            plot::fit(size);
            for (n, p) in gliding("CPU", &c).into_iter().enumerate() {
                let q = plot::point(&c, n);
                assert!((p.0 - q.0).abs() < 0.01 && (p.1 - q.1).abs() < 0.01, "{size:?} {n}: {p:?} {q:?}");
            }
        }
        plot::fit((558.0, 268.0));
        tween::forget(NOTCH);
    }

    /// The values of a point are never over the ghost.
    #[test]
    fn the_bubble_leaves_the_ghost_alone() {
        plot::fit((558.0, 268.0));
        let c = Curve { temp: [38, 48, 56, 63, 69, 75, 82, 90], pwm: [2, 28, 48, 74, 102, 140, 190, 235] };
        let line: Points = std::array::from_fn(|i| plot::point(&c, i));
        for t in 30..=100 {
            let x = inside(plot::x(t as f32));
            let feet = feet(&line, x);
            for n in 0..8 {
                let m = bubble(&c, n, Some((x, feet))).style.margin;
                let clear = m.left + SAID.0 <= x - BODY || m.left >= x + BODY || m.top + SAID.1 <= feet - GHOST || m.top >= feet;
                assert!(clear && m.left >= 0.0 && m.top >= 0.0 && m.left + SAID.0 <= plot::size().0 && m.top + SAID.1 <= plot::size().1, "{t}° {n}: {m:?} over {x} {feet}");
            }
        }
    }

    /// The pointer on something changes how it looks, not where anything is.
    #[test]
    fn nothing_moves_under_the_pointer() {
        let mut app = app();
        for tab in [Tab::Fans, Tab::Limits] {
            app.st.notch.rog.tab = tab;
            let moved = ui::probe::Probe::new().interaction_shifts(&page(&app.st), 578.0, 637.0);
            assert!(moved.is_empty(), "{moved:?}");
        }
    }

    /// In the panel of the design, to be put beside its drawings:
    /// `NOSBAR_SHOTS=/folder scripts/dev/cargo-prueba test --profile prueba --lib notch::rog::tests::shots -- --ignored --test-threads 1`
    #[test]
    #[ignore = "changes the global theme; writes PNGs to $NOSBAR_SHOTS"]
    fn shots() {
        use crate::theme::{self, Theme};
        let dir = std::path::PathBuf::from(std::env::var("NOSBAR_SHOTS").unwrap());
        let scale = ui::scale::Scale::output(std::env::var("NOSBAR_SCALE").map_or(1.25, |s| s.parse().unwrap()));
        language("es");
        let mut app = app();
        for (theme, name) in [(Theme::Dark, "oscuro"), (Theme::Light, "claro")] {
            theme::set(theme);
            for file in ["ventiladores", "curva", "gpu", "limites", "ppt", "colores", "error"] {
                let st = &mut app.st;
                st.topics.insert("metrics", metrics(40.0));
                st.topics.insert("rog", sample(file != "ppt"));
                let rog = st.topics.get_mut("rog").unwrap();
                if file == "error" {
                    rog["error"] = json!("El perfil cambió; edita la curva otra vez");
                }
                let tab = if matches!(file, "limites" | "ppt") { Tab::Limits } else { Tab::Fans };
                st.notch.rog = Model { tab, fan: usize::from(file == "gpu"), colors: file == "colores", ..Model::default() };
                tween::forget(NOTCH);
                if file == "curva" {
                    page(st);
                    let at = plot::point(&now(st).0, 5);
                    send(st, PointerPhase::Down, at);
                    send(st, PointerPhase::Move, (at.0 + 8.0, at.1 - 30.0));
                    tween::forget(NOTCH);
                }
                if file == "gpu" {
                    for f in st.topics.get_mut("rog").unwrap()["fans"].as_array_mut().unwrap() {
                        f["enabled"] = json!(false);
                    }
                }
                for room in [design(true, 1280.0), design(false, 1280.0)] {
                    let (el, size) = ui::scale::viewing(scale, || framed(room, 3, super::page(&app.st, room)));
                    let at = if room.upright { "lado" } else { "arriba" };
                    let to = dir.join(format!("rog-{file}-{at}-{name}.png"));
                    ui::render_to_png_scaled(el, size.0.ceil() as u32, size.1.ceil() as u32, scale, None, &to).unwrap();
                }
            }
        }
        theme::set(Theme::Dark);
        cfg::install(cfg::Settings::builtin());
    }

    /// Its states for `pages_glass`.
    pub fn in_glass() -> Vec<(String, ShellApp)> {
        let of = |what: &str| {
            let mut app = app();
            let st = &mut app.st;
            st.topics.insert("metrics", metrics(40.0));
            st.topics.insert("rog", sample(true));
            if what == "error" {
                st.topics.get_mut("rog").unwrap()["error"] = json!("The profile changed; edit the curve again");
            }
            st.notch.rog = Model { tab: if what == "limits" { Tab::Limits } else { Tab::Fans }, colors: what == "colors", ..Model::default() };
            if what == "curve" {
                super::super::frame::view(st, ui::Screen { width: 2048, height: 1280 });
                page(st);
                let at = plot::point(&now(st).0, 5);
                send(st, PointerPhase::Down, at);
                send(st, PointerPhase::Move, (at.0 + 8.0, at.1 - 30.0));
            }
            tween::forget(NOTCH);
            (format!("rog-{what}"), app)
        };
        ["fans", "curve", "limits", "colors", "error"].map(of).into()
    }
}
