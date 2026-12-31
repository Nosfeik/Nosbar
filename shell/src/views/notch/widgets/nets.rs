//! Networks and Bluetooth devices: the menus of their icons (pop_wifi.rs,
//! pop_bluetooth.rs), and the same lists in the place of the dashboard's
//! notifications. A click connects a row; its caret, or a right click, opens what
//! else can be done with it. The password buffer and the pairing answers are
//! the ones of Ajustes (`settings_p2`).
//!
//! There is one list on screen at a time and it belongs to a window (`enter`,
//! `leave`): its service is awake only meanwhile.

use serde_json::Value;

use super::super::pieces::{self as p, size, Is, Over};
use super::super::{frame, kit as k, outputs, Act as Notch, POP};
use super::{leaf, run, State};
use crate::settings::tr;
use crate::theme;
use crate::ui::{self, Align, Color, Edges, Element, FontWeight, KeyPress, Kind, Radius, Screen, Style, Transition};
use crate::views::{settings, settings_p2 as p2, Msg};

mod bluetooth;
mod wifi;

pub use bluetooth::{device_icon, wrong};
pub use wifi::{fan, level};

/// The arrows turn while something is on its way.
const SPIN: &str = "notch/nets/spin";
const PARTS: &str = "notch/nets/parts";
const JOINS: &str = "notch/nets/joins";
const TURN_MS: u32 = 900;
/// The same turn for both windows they can be in: only the glides of its own
/// keep one drawing.
const TURNS: [&str; 2] = ["notch/spin", "notch_pop/spin"];
pub const ROW: f32 = size::LEAST;
pub const WIDTH: f32 = 314.0;
/// The tallest a menu gets by itself: some devices with one of them open fit.
/// The rest of its rows scroll.
pub const TALL: f32 = 576.0;
/// The room of a menu with nothing to list.
pub const BLANK: f32 = 116.0;
/// The glyphs that only say something of a row, and the arrows that turn at
/// the end of one.
const MARK: f32 = 17.0;
const TURN: f32 = 14.0;
/// How near a menu gets to a corner of the screen (`union`).
const CORNER: f32 = 32.0;

/// The most what is in a menu can take of the screen.
pub fn room(screen: Screen) -> f32 {
    screen.height as f32 - 2.0 * (CORNER + size::AIR + size::LINE)
}

const TURNING: &str = "\u{e094}"; // arrows-clockwise

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    Wifi,
    Bluetooth,
}

impl List {
    /// Its topic, and the first word of its commands.
    pub fn word(self) -> &'static str {
        match self {
            Self::Wifi => "wifi",
            Self::Bluetooth => "bluetooth",
        }
    }
    fn hears(self, topic: &str) -> bool {
        match self {
            Self::Wifi => matches!(topic, "wifi" | "vpn"),
            Self::Bluetooth => matches!(topic, "bluetooth" | "audio_devices"),
        }
    }
    /// Its page of Ajustes.
    fn page(self) -> &'static str {
        match self {
            Self::Wifi => "network",
            Self::Bluetooth => "bluetooth",
        }
    }
    fn name(self, st: &State) -> &'static str {
        match self {
            Self::Wifi if st.topic("wifi")["available"] == false => tr("Red", "Network"),
            Self::Wifi => "Wi-Fi",
            Self::Bluetooth => "Bluetooth",
        }
    }
    /// The radio is on; None without one. While it changes, what it will be.
    pub fn on(self, st: &State) -> Option<bool> {
        let v = st.topic(self.word());
        let (on, busy) = match self {
            Self::Wifi => (v["enabled"] == true, v["busy"] == "radio"),
            Self::Bluetooth => (v["powered"] == true, v["busy"] == "power"),
        };
        (v["available"] != false || v["blocked"] == true).then_some(on != busy)
    }
    fn rows(self, st: &State) -> &[Value] {
        let v = st.topic(self.word());
        k::items(&v[if self == Self::Wifi { "networks" } else { "devices" }])
    }
    fn id(self, row: &Value) -> &str {
        k::vstr(row, if self == Self::Wifi { "ssid" } else { "address" })
    }
}

#[derive(Default)]
pub struct Model {
    /// The list on screen and the window it is in.
    on: Option<(List, &'static str)>,
    turns: u32,
    spinning: bool,
    /// This turn is of a search.
    seeking: bool,
    /// The password shows as it is.
    eye: bool,
    /// SSIDs or addresses in the order the list shows them.
    order: Vec<String>,
    /// The device that connected when no other was: it gave its place to another row (`Row::up`),
    /// and the ones that connected after it went up beside it as they were.
    first: Option<String>,
    /// The devices that were connected the last time.
    linked: Vec<String>,
    /// One of several let go: the accent is on its way out (`PARTS`), and what is left of it goes
    /// as the rows change to what they are.
    parting: bool,
    /// The devices that connected beside another and are still where they were: they go up to their
    /// place once they have the accent (`JOINS`), that covers the rows they pass.
    joining: Vec<String>,
    /// The pointer is on the rows.
    over: bool,
    /// The row it is on, of the ones with more: its arrow is a part of it
    /// meanwhile.
    at: Option<String>,
    /// Rows and questions on screen, to move them when they change.
    shape: Option<String>,
    /// Key of the row that is open.
    more: String,
    /// It asked whether to forget it.
    sure: bool,
}

#[derive(Clone, Debug)]
pub enum Act {
    /// What else can be done with this row; closes it if it is open.
    More(String),
    /// Forget it? The question, or back.
    Sure(bool),
    Eye,
    Over(bool),
    /// The pointer comes to a row, or leaves it.
    At(String, bool),
}

fn act(a: Act) -> Msg {
    Msg::Notch(Notch::Nets(a))
}

fn model(st: &State) -> &Model {
    &st.notch.widgets.nets
}

// ---------------------------------------------------------------- what happens

/// The services a list needs.
#[cfg(not(test))]
fn watch(list: List, on: bool) {
    use crate::services as s;
    match list {
        List::Wifi => s::network::watch_menu(on),
        List::Bluetooth => {
            s::bluetooth::watch_menu(on);
            // Which output is in use.
            s::sound::watch(s::sound::Viewer::Bluetooth, on);
        }
    }
}
#[cfg(test)]
fn watch(_: List, _: bool) {}

/// The list on screen.
pub fn shown(st: &State) -> Option<List> {
    model(st).on.filter(|(_, w)| st.open.contains(w)).map(|(l, _)| l)
}

/// `list` comes to `window`, from another one if it was there.
pub fn enter(st: &mut State, list: List, window: &'static str) -> Vec<Msg> {
    let was = model(st).on;
    let same = was.is_some_and(|(l, _)| l == list);
    let mut out = if same { Vec::new() } else { let_go(st) };
    let m = &mut st.notch.widgets.nets;
    *m = Model { on: Some((list, window)), turns: m.turns, spinning: m.spinning, seeking: m.seeking, ..Model::default() };
    if !same {
        watch(list, true);
    }
    keep_order(st, list);
    // What it shows already, for the first change to be one.
    reshape(st, list);
    if list == List::Bluetooth {
        // With devices of one's own the radio is left alone: a search makes
        // the music of one stutter.
        let b = st.topic("bluetooth");
        let mine = list.rows(st).iter().any(|d| d["paired"] == true);
        if b["powered"] == true && b["request"].is_null() && !mine {
            out.push(run(&["bluetooth", "scan"]));
        }
    }
    out.extend(spin(st));
    out
}

/// `window` closes, or shows something else.
pub fn leave(st: &mut State, window: &str) -> Vec<Msg> {
    if model(st).on.is_some_and(|(_, w)| w == window) { let_go(st) } else { Vec::new() }
}

/// The list goes, and its questions too.
fn let_go(st: &mut State) -> Vec<Msg> {
    let Some((list, _)) = st.notch.widgets.nets.on.take() else { return Vec::new() };
    watch(list, false);
    match list {
        List::Wifi => {
            p2::password_draft(false);
            if st.topic("wifi")["need_password"].is_string() {
                return vec![run(&["wifi", "cancel"])];
            }
        }
        List::Bluetooth if !st.open.contains(settings::WINDOW) => p2::bt_panel_closed(st),
        List::Bluetooth => {}
    }
    Vec::new()
}

/// A change in the rows plays: they glide, and the menu grows with them. What
/// one said is gone before it says something else.
fn motion(st: &State) -> Option<Msg> {
    let (_, window) = model(st).on?;
    let t = Transition::fade().through();
    Some(Msg::Motion(window, if window == POP { t.resize(frame::POP_CARD) } else { t }))
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    let m = &mut st.notch.widgets.nets;
    let mut out = Vec::new();
    match act {
        Act::More(id) => {
            m.sure = false;
            if let Some((_, window)) = m.on {
                // Asked again another day, from the start.
                ui::tween::forget(&format!("{window}/forget-{}", m.more));
            }
            m.more = if m.more == id { String::new() } else { id };
            if let (false, Some((_, window))) = (m.more.is_empty(), m.on) {
                out.push(Msg::IntoView(window, format!("forget-{}", m.more)));
            }
        }
        Act::Sure(on) => {
            m.sure = on;
            return out;
        }
        Act::Eye => {
            m.eye = !m.eye;
            return out;
        }
        Act::Over(on) => {
            m.over = on;
            return out;
        }
        Act::At(id, on) => {
            if on {
                m.at = Some(id);
            } else if m.at.as_ref() == Some(&id) {
                m.at = None;
            }
            return out;
        }
    }
    motion(st).into_iter().chain(out).collect()
}

/// Escape goes back one step. None = there is none.
pub fn key(st: &mut State, key: &KeyPress) -> Option<Vec<Msg>> {
    let m = model(st);
    let (list, _) = m.on.filter(|_| *key == KeyPress::Escape)?;
    if list == List::Wifi && st.topic("wifi")["need_password"].is_string() {
        return Some(vec![run(&["wifi", "cancel"])]);
    }
    if m.sure {
        return Some(update(st, Act::Sure(false)));
    }
    let open = m.more.clone();
    (!open.is_empty()).then(|| update(st, Act::More(open)))
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    let Some((list, _)) = model(st).on.filter(|(l, _)| l.hears(name)) else { return Vec::new() };
    let (was, joined) = (model(st).parting, model(st).joining.len());
    keep_order(st, list);
    // Its ink has turned by then, and there is not much of the accent.
    let parts = (model(st).parting && !was).then(|| Msg::Arm(PARTS, u64::from(ui::transition::scaled_ms(220))));
    let joins = (model(st).joining.len() > joined).then(|| Msg::Arm(JOINS, u64::from(ui::transition::scaled_ms(260))));
    spin(st).into_iter().chain(reshape(st, list)).chain(parts).chain(joins).collect()
}

/// The rows as the open list shows them. A search does not move the ones
/// there are: a new one goes after the one it follows, by signal, or to the
/// end while the pointer is about to click (`over`).
fn steady<'a>(rows: &'a [Value], id: impl Fn(&Value) -> &str, order: &[String], over: bool) -> Vec<&'a Value> {
    let mut out: Vec<&Value> = order.iter().filter_map(|o| rows.iter().find(|r| id(r) == o)).collect();
    for (i, r) in rows.iter().enumerate() {
        if order.iter().any(|o| o == id(r)) {
            continue;
        }
        let before = rows[..i].iter().rev().find_map(|p| out.iter().position(|o| id(o) == id(p)));
        let at = if over { out.len() } else { before.map_or(0, |n| n + 1) };
        out.insert(at, r);
    }
    out
}

fn keep_order(st: &mut State, list: List) {
    let m = model(st);
    let rows = steady(list.rows(st), |r| list.id(r), &m.order, m.over);
    let order = rows.iter().map(|r| list.id(r).to_owned()).collect();
    let linked: Vec<String> = rows.iter().filter(|r| r["connected"] == true).map(|r| list.id(r).to_owned()).collect();
    let was = m.first.clone().filter(|f| linked.contains(f));
    let left = m.first.clone().filter(|_| was.is_none());
    let first = was.or(if m.linked.is_empty() { linked.first().cloned() } else { None });
    let parting = m.linked.len() > 1 && m.linked.iter().any(|d| !linked.contains(d));
    let new = |d: &&String| !m.linked.is_empty() && !m.linked.contains(d);
    let joining = linked.iter().filter(|d| linked.len() > 1 && (new(d) || m.joining.contains(d))).cloned().collect();
    let window = m.on.map_or(POP, |(_, window)| window);
    let m = &mut st.notch.widgets.nets;
    (m.order, m.first, m.linked, m.joining) = (order, first, linked, joining);
    m.parting |= parting;
    if let Some(id) = left {
        // It is another row where it goes, and has nothing of the accent there.
        ui::tween::forget(&format!("{window}/on/bt-{id}"));
    }
}

/// The rows, what they say and the questions come, go and open up.
fn reshape(st: &mut State, list: List) -> Vec<Msg> {
    let v = st.topic(list.word());
    let asks = format!("{} {}", v["need_password"], v["request"]["id"]);
    let mut shape = format!("{asks}\n{} {} {} {}", v["available"], v["enabled"], v["powered"], v["blocked"]);
    shape += &format!(" {} {} {} {}", v["busy"], v["failed"], v["error"], v["discoverable"]);
    let vpns = st.topic("vpn");
    for row in [&v["networks"], &v["devices"], &vpns["connections"]].into_iter().flat_map(k::items) {
        let known = [&row["active"], &row["saved"], &row["connected"], &row["paired"]];
        shape += &format!("\n{}{}{}{known:?}", row["ssid"], row["address"], row["name"]);
    }
    if list == List::Bluetooth {
        shape += &format!("\n{}", st.topic("audio_devices")["default_sink"]);
        shape += &format!("\n{}", k::items(&st.topic("audio_devices")["sinks"]).len());
    }
    let ask = match v["request"]["kind"].as_str() {
        Some("pin" | "passkey") => Some(p2::BT_CODE),
        _ => v["need_password"].is_string().then_some(p2::PASSWORD),
    };
    let new = model(st).shape.as_ref().is_none_or(|old| old.lines().next() != Some(&asks));
    let old = st.notch.widgets.nets.shape.replace(shape);
    let mut out = Vec::new();
    if old.is_some() && old != model(st).shape {
        // The page may still be coming in: the first scan answers at once.
        out.extend(motion(st).map(|m| match m {
            Msg::Motion(window, t) => Msg::Motion(window, t.yielding()),
            m => m,
        }));
    }
    if let (true, Some(field), Some((_, window))) = (new, ask, model(st).on) {
        out.push(Msg::IntoView(window, field.into()));
        out.push(Msg::FocusIn(window, field, false));
    }
    out
}

fn seeks(v: &Value) -> bool {
    v["scanning"] == true || v["discovering"] == true
}
fn busy(v: &Value) -> bool {
    seeks(v) || !v["busy"].is_null()
}

/// Start turning if the list is at something; each turn asks again.
pub fn spin(st: &mut State) -> Vec<Msg> {
    let v = model(st).on.map(|(l, _)| st.topic(l.word()));
    // An output on its way is in the lists of the sound.
    let (on, seeking) = (v.is_some_and(busy) || outputs::coming(st), v.is_some_and(seeks));
    let m = &mut st.notch.widgets.nets;
    if !on || m.spinning {
        return Vec::new();
    }
    (m.spinning, m.seeking) = (true, seeking);
    m.turns += 1;
    let to = m.turns as f32;
    for key in TURNS {
        ui::tween::glide(key, to - 1.0, to, TURN_MS);
    }
    vec![Msg::Arm(SPIN, u64::from(TURN_MS) + 20)]
}

pub fn timer(st: &mut State, id: &str) -> Vec<Msg> {
    if id == PARTS && std::mem::take(&mut st.notch.widgets.nets.parting) {
        return motion(st).into_iter().collect();
    }
    if id == JOINS && !std::mem::take(&mut st.notch.widgets.nets.joining).is_empty() {
        return motion(st).into_iter().collect();
    }
    if id != SPIN {
        return Vec::new();
    }
    st.notch.widgets.nets.spinning = false;
    spin(st)
}

// ---------------------------------------------------------------- pieces

/// The turning arrows.
pub fn turning(st: &State, size: f32) -> Element<Msg> {
    let at = TURNS.map(|key| ui::tween::value(key, model(st).turns as f32, TURN_MS))[0];
    let a = (at.fract() * 360.0).rem_euclid(360.0);
    let mut e = k::glyph(TURNING, size);
    if let Kind::Text { angle, .. } = &mut e.kind {
        // At 90 and 270 text is laid out standing: step over them.
        *angle = if (a - 90.0).abs() < 1.0 || (a - 270.0).abs() < 1.0 { a + 2.0 } else { a };
    }
    e
}

/// What the rows are on: the black of their menu, or a card of the dashboard.
fn ground(st: &State) -> Over {
    if model(st).on.is_some_and(|(_, window)| window != POP) { Over::Card } else { Over::Window }
}

/// A button of a header: its glyph is of the accent.
pub fn tool(over: Over, icon: &str, msg: Msg) -> Element<Msg> {
    p::faced(over, Is::Plain, k::glyph(icon, size::NAMED_ICON).with(|s| s.color = Some(k::accent_glyph())), msg)
}

/// The button at the end of a heading: its page of Ajustes.
pub fn gear(page: &str) -> Element<Msg> {
    tool(Over::Card, k::ic::SETTINGS, Msg::Many(super::section(page))).tooltip(tr("Ajustes", "Settings"))
}

/// Looks for more; the arrows turn meanwhile.
fn scan(st: &State, list: List) -> Option<Element<Msg>> {
    let v = st.topic(list.word());
    // Off it keeps its place, so the switch does not move from under the
    // pointer.
    let live = list.on(st)? && v["available"] != false;
    let (word, tip) = match list {
        List::Bluetooth if v["discovering"] == true => ("scan-stop", tr("Dejar de buscar", "Stop scanning")),
        _ => ("scan", tr("Buscar", "Scan")),
    };
    let (msg, key) = (run(&[list.word(), word]), format!("{}-scan", list.word()));
    if !live {
        return Some(p::faced(ground(st), Is::Unable, k::glyph(TURNING, size::NAMED_ICON), msg).key(key));
    }
    let mut e = tool(ground(st), TURNING, msg).tooltip(tip).key(key);
    if seeks(v) || model(st).spinning && model(st).seeking {
        if let Kind::Box { children, .. } = &mut e.kind {
            *children = vec![turning(st, size::NAMED_ICON).with(|s| s.color = Some(k::accent_glyph())).expand(true)];
        }
    }
    Some(e)
}

/// The header of a menu: its name with the switch of the radio, the search
/// and its page of Ajustes.
fn top(st: &State, list: List) -> Element<Msg> {
    let card = match list.on(st) {
        Some(on) => {
            let msg = run(&[list.word(), if on { "off" } else { "on" }]);
            p::switched(Over::Window, size::MAIN, &format!("{POP}/{}-on", list.word()), list.name(st), on, true, msg)
                .key(format!("{}-on", list.word()))
                .tooltip(if on { tr("Apagar", "Turn off") } else { tr("Encender", "Turn on") })
        }
        // Without a radio there is only its name.
        None => title(list.name(st)),
    };
    let gear = tool(Over::Window, k::ic::SETTINGS, Msg::Many(super::section(list.page()))).tooltip(tr("Ajustes", "Settings"));
    let buttons = scan(st, list).into_iter().chain([gear]).map(loose);
    ui::row(std::iter::once(card.expand(true)).chain(buttons).collect()).spacing(size::BETWEEN)
}
/// Something by itself on the black: with the corners of a card.
pub fn loose(e: Element<Msg>) -> Element<Msg> {
    e.with(|s| s.radius = Radius::all(size::CARD_R))
}

/// The name of a menu: it is only read.
pub fn title(name: &str) -> Element<Msg> {
    ui::row(vec![p::row_name(name)]).with(|s| {
        s.height = Some(size::MAIN);
        s.radius = Radius::all(size::CARD_R);
        s.padding = Edges::vh(0.0, size::ENDS + 1.0);
        s.fill(k::well());
        bare(s);
    })
}
/// The name of a menu has no box on glass: there a box is a card, or something to press.
pub fn bare(s: &mut Style) {
    if theme::is_glass() {
        s.fill(Color::TRANSPARENT);
    }
}

/// A glyph that says something of a row.
fn small(icon: &str) -> Element<Msg> {
    k::glyph(icon, MARK)
}

/// What a row says under its name.
enum Says {
    Doing(&'static str),
    /// In a few words, and all of it.
    Wrong(&'static str, String),
}

struct Row {
    /// Unique in the window: its key and its name when it moves.
    id: String,
    icon: Element<Msg>,
    name: String,
    says: Option<Says>,
    end: Vec<Element<Msg>>,
    /// The one in use (`IN_USE`), something that is on (`ON`), or neither.
    is: Is,
    /// It has gone up among the ones in use, that are before the rest. One that is in the same place
    /// on and off is not: it goes from one to the other there, and its words stay.
    up: bool,
    /// Whoever goes to another place passes over it, also as it moves itself.
    under: bool,
    /// As it is on it comes from being the one in use, or goes to that (`p::shares`).
    from: bool,
    click: Option<Msg>,
    /// What else can be done with it. Empty: nothing.
    more: Vec<Element<Msg>>,
}
const IN_USE: Is = Is::Chosen(1.0);
const ON: Is = Is::On(1.0);

/// How much there is of the accent of a row that is on and stays where it is. `motion` goes from a
/// picture of what the row was to this one: on glass, where its ink turns with the accent, it
/// turns once there is nothing left of the other, or half of each would be read on neither.
/// `filled`: it had a fill before the accent, in a theme of ink too (`p::shares`).
fn turns_on(st: &State, id: &str, on: bool, filled: bool) -> Is {
    const GOES: ui::tween::Spring = ui::tween::Spring { period: 0.36, damping: 1.0, after: 50 };
    let key = format!("{}/on/{id}", model(st).on.map_or(POP, |(_, window)| window));
    if !theme::is_glass() && !filled {
        return Is::on(&key, on);
    }
    Is::On(ui::tween::spring(&key, f32::from(u8::from(on)), GOES, 0.004).clamp(0.0, 1.0))
}
fn if_so(so: bool, is: Is) -> Is {
    if so { is } else { Is::Plain }
}

/// A row with its arrow, and what it opens under it.
fn entry(st: &State, mut r: Row) -> Element<Msg> {
    let open = !r.more.is_empty() && model(st).more == r.id;
    // Open, it is a card with what it has.
    let over = if open { Over::Card } else { ground(st) };
    // Named by its place: the one that connects gives its own to the other
    // instead of going over it. And its words by what they say.
    let named = if r.up { format!("{} on", r.id) } else { r.id.clone() };
    let goes = |e: Element<Msg>, name: String| if r.under { e.transition_under(name) } else { e.transition(name) };
    let mut words = vec![goes(k::label(r.name, size::NAME, FontWeight::Bold), format!("{named}/name"))];
    let mut end = r.end;
    let mut tip = None;
    let line = |text: &str| goes(k::label(text, size::SMALL, FontWeight::Normal), format!("{named}/{text}"));
    match r.says {
        Some(Says::Doing(text)) => {
            words.push(line(text).with(|s| s.opacity = if theme::is_glass() { 0.93 } else { 0.7 }));
            // Where its arrow was, or will be: one that is new gets it meanwhile.
            let turning = turning(st, TURN);
            end = vec![turning.with(|s| s.margin.right = if open { 0.0 } else { (ROW - TURN) / 2.0 - size::ENDS })];
            if !open {
                r.more.clear();
            }
        }
        Some(Says::Wrong(text, all)) => {
            let ink = if r.is == IN_USE { k::on_row() } else { k::red() };
            words.push(line(text).with(|s| s.color = Some(ink)));
            tip = Some(all);
        }
        None => {}
    }
    let mut cells = vec![r.icon, ui::column(words).valign(Align::Center).expand(true)];
    cells.extend(end);
    let live = r.click.is_some();
    let shares = |e| if r.from { p::shares(e, over, r.is) } else { e };
    let mut row = shares(p::row(over, r.is, ROW, cells, r.click.unwrap_or_else(|| super::act(super::Act::Nothing)))).key(r.id.clone());
    if !live {
        (row.on_click, row.hover, row.pressed) = (None, None, None);
    }
    if let Some(tip) = tip {
        row = row.tooltip(tip);
    }
    if r.more.is_empty() {
        return goes(row, named);
    }
    // One box with its arrow while it has one: it is the one in use, or the
    // pointer is on it. Without it the arrow is a button by itself.
    let lit = model(st).at.as_ref() == Some(&r.id);
    let (id, more) = (r.id.clone(), act(Act::More(r.id.clone())));
    // Also with the Menu key, which asks the row that is marked.
    row = row.on_right_click(more.clone()).on_hover(move |on| act(Act::At(id.clone(), on)));
    let mut arrow = shares(p::arrow(over, r.is, ROW, f32::from(u8::from(open)), more.clone()))
        .on_right_click(more)
        .key(format!("more-{}", r.id))
        .tooltip(if open { tr("Cerrar", "Close") } else { tr("Más", "More") });
    if lit && over == Over::Card && !r.is.filled() {
        arrow.style.background = Some(p::row_over());
    }
    let head = p::joined(lit || r.is.filled(), vec![row, arrow]);
    // In a column shut too: the pointer is still on the arrow when it opens.
    let more = open.then(|| ui::column(r.more).spacing(size::ROWS).with(|s| s.padding = Edges::trbl(0.0, INSET, INSET, INSET)));
    goes(ui::column(std::iter::once(head).chain(more).collect()).spacing(size::SEAM), named).with(|s| {
        if open {
            (s.radius, s.background) = (Radius::all(size::BOX_R), Some(k::pane()));
        }
    })
}
/// Around what an open row has.
const INSET: f32 = 4.0;

/// The corners of what is in an open row.
fn nested(e: Element<Msg>) -> Element<Msg> {
    e.with(|s| s.radius = Radius::all(size::BOX_R - INSET))
}

/// One of the things to do with an open row.
fn choice(key: String, icon: &str, text: &str, end: Vec<Element<Msg>>, msg: Msg) -> Element<Msg> {
    let name = k::label(text, size::NAME, FontWeight::Medium).valign(Align::Center).expand(true);
    let mut cells = vec![p::row_icon(icon).with(|s| s.color = Some(p::dim_raised())), name];
    cells.extend(end);
    nested(p::boxed(Over::Card, Is::Plain, ROW, cells, msg)).key(key).with(|s| s.padding = Edges::vh(0.0, size::ENDS - INSET))
}

/// Whether it connects by itself.
fn auto(id: &str, on: bool, msg: Msg) -> Element<Msg> {
    let switch = p::switch(&format!("notch/auto/{id}"), on, true);
    choice(format!("auto-{id}"), AUTO, tr("Conexión automática", "Auto-connect"), vec![switch], msg)
}
const AUTO: &str = "\u{e3f6}"; // repeat

/// Forget it, asking first: in the same box, no and yes.
fn forget(st: &State, id: &str, words: &[&str]) -> Element<Msg> {
    let (key, sure) = (format!("forget-{id}"), model(st).sure);
    let window = model(st).on.map_or(POP, |(_, window)| window);
    let asks = format!("{window}/{key}");
    // The question once the name of the button is gone.
    let t = k::lit(&format!("{asks}/text"), sure);
    let (text, seen) = if t >= 0.5 { (tr("¿Olvidar?", "Forget?"), 2.0 * t - 1.0) } else { (tr("Olvidar", "Forget"), 1.0 - 2.0 * t) };
    let e = choice(key.clone(), k::g::TRASH, text, Vec::new(), act(Act::Sure(true)));
    let mut e = p::ending(e).expand(true);
    if let Kind::Box { children, .. } = &mut e.kind {
        children[0].style.color = Some(p::danger());
        children[1].style.opacity = seen;
    }
    let cut = |l: bool, r: bool| {
        let of = |cut: bool| if cut { size::SEAM_R } else { size::BOX_R - INSET };
        Radius { tl: of(l), tr: of(r), br: of(r), bl: of(l) }
    };
    let cell = |icon: &str, msg: Msg, tip: &str, radius: Radius| p::cell(Over::Card, Is::Plain, ROW, icon, msg).tooltip(tip).with(|s| s.radius = radius);
    let no = k::comes(&format!("{asks}/no"), sure, size::MAIN, size::SEAM, || cell(k::g::X, act(Act::Sure(false)), tr("Cancelar", "Cancel"), cut(true, true)));
    let yes = k::comes(&format!("{asks}/yes"), sure, size::MAIN, size::SEAM, || {
        let yes = Msg::Many(vec![run(words), act(Act::More(id.to_owned()))]);
        let fill = |c: Color| Style { background: Some(c), ..Style::new() };
        let check = k::glyph(k::g::CHECK, size::ROW_ICON).with(|s| (s.color, s.raw_color) = (Some(k::bg()), true));
        let e = p::faced(Over::Card, Is::Plain, check, yes).tooltip(tr("Olvidar", "Forget")).on_release();
        let e = e.with(|s| {
            (s.height, s.radius) = (Some(ROW), cut(true, false));
            s.fill(k::geled(k::alarm()));
        });
        let e = if theme::is_glass() {
            let own = k::under_pointer(k::geled(k::alarm()));
            e.hover(own.clone()).pressed(own)
        } else {
            e.hover(fill(k::red().mix(k::text(), 0.9))).pressed(fill(k::red().mix(k::bg(), 0.86)))
        };
        if sure { e.key(key.clone()) } else { e }
    });
    if sure {
        (e.on_click, e.hover, e.pressed, e.key) = (None, None, None, None);
        e.style.radius = cut(false, true);
    }
    ui::row(std::iter::once(e).chain(no).chain(yes).collect()).spacing(size::SEAM)
}

/// A field with its buttons, all of one box.
fn field(st: &State, input: Element<Msg>, end: Vec<Element<Msg>>) -> Element<Msg> {
    let input = input
        .with(|s| {
            s.font = Some(ui::Font::Condensed);
            s.font_size = Some(size::NAME);
            s.color = Some(k::text());
        })
        .valign(Align::Center)
        .expand(true);
    let input = ui::row(vec![input]).with(|s| {
        s.height = Some(size::MAIN);
        s.fill(k::groove(ground(st).base()));
        s.padding = Edges::vh(0.0, size::ENDS);
    });
    p::joined(true, std::iter::once(input).chain(end).collect())
}

/// The button that answers no, or does something else, in a question.
fn other(st: &State, icon: &str, msg: Msg, tip: &str) -> Element<Msg> {
    p::button(ground(st), Is::Plain, icon, msg).tooltip(tip)
}
/// The one that answers yes: the main one, and only its outline when it can't.
fn go(st: &State, icon: &str, msg: Option<Msg>, tip: &str) -> Element<Msg> {
    let (is, msg) = msg.map_or((Is::Unable, Msg::Many(Vec::new())), |m| (Is::Main, m));
    p::button(ground(st), is, icon, msg).tooltip(tip)
}

/// The name of a part of the list.
fn part(name: &str) -> Element<Msg> {
    const APART: f32 = size::BETWEEN - size::ROWS;
    p::section(name).transition(format!("part-{name}")).with(|s| {
        // Its air is out of it: what moves is only the name.
        let air = std::mem::replace(&mut s.padding, Edges::ZERO);
        s.margin = Edges { top: air.top + APART, bottom: air.bottom + APART, ..air };
    })
}

// ---------------------------------------------------------------- the list

enum Rows {
    List(Vec<Element<Msg>>),
    /// Nothing to list: an icon and why.
    Blank(&'static str, &'static str),
    /// What goes over them is all there is.
    Nothing,
}

/// A list: what stays over its rows, them, and what stays under.
struct Parts {
    over: Option<Element<Msg>>,
    rows: Rows,
    under: Option<Element<Msg>>,
}

fn parts(st: &State, list: List) -> Parts {
    match list {
        List::Wifi => wifi::parts(st),
        List::Bluetooth => bluetooth::parts(st),
    }
}

fn scroll_key(list: List) -> &'static str {
    match list {
        List::Wifi => "notch/nets/wifi",
        List::Bluetooth => "notch/nets/bluetooth",
    }
}

/// `scroll` is what the rows go in, if they may not fit; `room`, what there is
/// for all of it, if the last one in view has to be whole.
fn column(st: &State, list: List, scroll: Option<fn(&'static str, Element<Msg>) -> Element<Msg>>, room: Option<(f32, f32)>) -> Element<Msg> {
    let p = parts(st, list);
    let mut out: Vec<Element<Msg>> = p.over.into_iter().collect();
    match p.rows {
        Rows::List(rows) => {
            let tall = room.and_then(|room| whole_rows(&rows, out.iter().chain(&p.under), room));
            let rows = ui::column(rows).rows().spacing(size::ROWS).on_hover(|on| act(Act::Over(on)));
            out.push(match (scroll, tall) {
                (Some(scroll), Some(tall)) => scroll(scroll_key(list), rows).with(|s| s.height = Some(tall)),
                (Some(scroll), None) => scroll(scroll_key(list), rows).expand(true),
                (None, _) => rows,
            });
        }
        Rows::Blank(icon, text) => {
            let e = k::empty(icon, text).transition("nets-blank");
            out.push(e.with(|s| s.min_height = Some(BLANK)).expand(true));
        }
        Rows::Nothing => out.push(ui::spacer().expand(true)),
    }
    out.extend(p.under);
    ui::column(out).spacing(size::ROWS)
}

/// How tall as many whole `rows` as fit are, with `others` over and under them.
/// None: all of them do.
fn whole_rows<'a>(rows: &[Element<Msg>], others: impl Iterator<Item = &'a Element<Msg>>, (wide, tall): (f32, f32)) -> Option<f32> {
    let gap = ui::whole(size::ROWS);
    let high = |e: &Element<Msg>| ui::size_of(e, wide, 8192.0).1 + gap;
    let left = tall + gap - others.map(high).sum::<f32>();
    let mut end = 0.0;
    for row in rows {
        let next = end + high(row);
        if next > left + 0.5 {
            return (end > 0.0).then_some(end - gap);
        }
        end = next;
    }
    None
}

/// In the place of the dashboard's notifications.
pub fn detail(st: &State, list: List) -> Element<Msg> {
    let mut buttons: Vec<_> = scan(st, list).into_iter().collect();
    buttons.push(gear(list.page()));
    let (wide, tall) = super::page_size(st);
    leaf(super::back(list.name(st), buttons), column(st, list, Some(super::rolls), Some((wide, tall - ui::whole(size::MAIN) - ui::whole(size::BETWEEN)))))
}

/// Its menu.
pub fn menu(st: &State, list: List) -> Element<Msg> {
    let scroll = |key: &'static str, rows| ui::scroll_bar(key, rows, Color::TRANSPARENT, k::line());
    ui::column(vec![top(st, list), column(st, list, Some(scroll), None).expand(true)]).spacing(size::BETWEEN)
}

pub fn menu_size(st: &State, list: List, screen: Screen) -> (f32, f32) {
    let rows = column(st, list, None, None).with(|s| s.font = Some(ui::Font::Condensed));
    let tall = ui::whole(size::MAIN) + ui::whole(size::BETWEEN) + ui::measure(rows, WIDTH).1.ceil();
    (WIDTH, tall.min(room(screen)).min(TALL))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_answer_that_forgets_can_be_slid_off() {
        let mut st = crate::views::ShellApp::new().st;
        let words = ["wifi", "forget", "a"];
        assert_eq!(ui::acts_on(&forget(&st, "a", &words), "forget-a", 1), ui::Acts::Press);
        st.notch.widgets.nets.sure = true;
        assert_eq!(ui::acts_on(&forget(&st, "a", &words), "forget-a", 1), ui::Acts::Release);
    }

    /// The last row in view is whole, with what goes over and under the list, and
    /// a list that fits is left as it is.
    #[test]
    fn the_list_ends_on_a_whole_row() {
        let row = |tall: f32| ui::row(vec![]).with(|s| s.height = Some(tall));
        let rows: Vec<_> = [ROW, ROW, 30.0, ROW, ROW].into_iter().map(row).collect();
        let tall = |room: f32, others: &[f32]| {
            let others: Vec<_> = others.iter().map(|t| row(*t)).collect();
            whole_rows(&rows, others.iter(), (558.0, room))
        };
        let all = 4.0 * ROW + 30.0 + 4.0 * size::ROWS;
        assert_eq!((tall(all, &[]), tall(500.0, &[60.0])), (None, None));
        assert_eq!(tall(all - 1.0, &[]), Some(all - ROW - size::ROWS));
        assert_eq!(tall(130.0, &[]), Some(2.0 * ROW + 2.0 * size::ROWS + 30.0));
        assert_eq!(tall(130.0, &[20.0, 10.0]), Some(2.0 * ROW + size::ROWS));
        // There is not even one: it scrolls in what there is.
        assert_eq!(tall(30.0, &[]), None);
    }

    #[test]
    fn a_search_does_not_move_the_rows_under_the_pointer() {
        let nets = |names: &[&str]| names.iter().map(|n| json!({"ssid": n})).collect::<Vec<Value>>();
        let mut st = crate::views::ShellApp::new().st;
        let mut see = |names: &[&str], over: bool| {
            st.topics.insert("wifi", json!({"networks": nets(names)}));
            st.notch.widgets.nets.over = over;
            keep_order(&mut st, List::Wifi);
            st.notch.widgets.nets.order.clone()
        };
        assert_eq!(see(&["a", "b", "c"], false), ["a", "b", "c"]);
        // The ones there are stay as they were; one that is gone, goes.
        assert_eq!(see(&["new", "c", "a"], true), ["a", "c", "new"]);
        // With the pointer away a new one takes the place of its signal.
        assert_eq!(see(&["top", "new", "c", "after c", "a"], false), ["top", "a", "c", "after c", "new"]);
    }
}
