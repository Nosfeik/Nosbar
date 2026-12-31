//! Volume, microphone, brightness, the devices they use and every app that
//! is playing (`mixer`). The screen and the keyboard have a page each behind their row.

use serde_json::Value;

use super::super::{Msg, State};
use super::hold::{percent as whole_percent, Hold};
use super::kit::{self as k, g};
use super::outputs::{self, Choice, Is as Way};
use super::pieces::{self as p, size, Is, Over, Track};
use super::pour::{self, Mouth};
use super::widgets::nets::{self, loose};
use super::{mixer, pop, Act as Notch, Pop, POP};
use crate::settings as cfg;
use crate::settings::tr;
use crate::ui::{self, tween, Align, Edges, Element, FontWeight, KeyPress, Pointer, PointerPhase, Screen, ScrollDir, Side as From, Transition};

mod display;
mod keyboard;

const WIDTH: f32 = 298.0;
const LEVEL: f32 = size::MAIN;
pub(super) const DEVICE: f32 = size::LEAST;
const APP: f32 = size::LEAST;
/// Of each card, around its rows, and between them.
const INSET: f32 = size::BETWEEN;
const GAP: f32 = size::BETWEEN;
/// What a card has inside.
const INSIDE: f32 = WIDTH - 2.0 * INSET;
pub(super) const GEAR: &str = k::ic::SETTINGS;

/// While a slider moves, its value goes out at this pace.
const SEND: &str = "notch/pop_controls/send";
const SEND_MS: u64 = 40;
/// After the last change the service's own value counts again.
const SETTLE: &str = "notch/pop_controls/settle";
const SETTLE_MS: u64 = 700;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Volume,
    Mic,
    Brightness,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Output,
    Input,
}

/// A page of this popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
    Display,
    Keyboard,
}

impl Level {
    const ALL: [Self; 3] = [Self::Volume, Self::Mic, Self::Brightness];
    /// The glyph of a sound mutes it; the light's goes along with it.
    pub(super) fn track(self) -> Track {
        let track = if self == Self::Brightness { Track::new() } else { Track::button() };
        track.reads(p::READS)
    }
    fn glide(self) -> String {
        format!("{POP}/controls/{self:?}")
    }
}

#[derive(Default)]
pub struct Model {
    /// Each `Level` while it is changed here; they are told percents.
    holds: [Hold; 3],
    sending: bool,
    /// The list of devices unfolded.
    picking: Option<Side>,
    detail: Option<Detail>,
    /// It opened on the detail (a shortcut): Escape closes it.
    direct: bool,
    /// The monitor chosen in the display's page.
    output: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Act {
    Slide(Level, Pointer),
    Pick(Side),
    /// The device of a side, by its name: it is the one in use at once.
    Use(Side, String),
    /// The page of a row, or back to them all.
    Detail(Option<Detail>),
    /// Straight to a page, opening the popup; closes it if it is there.
    Toggle(Detail),
    Output(String),
}

fn act(a: Act) -> Msg {
    Msg::Notch(Notch::PopControls(a))
}

/// The page on screen.
pub fn detail(st: &State) -> Option<Detail> {
    st.notch.pop_controls.detail.filter(|_| pop(st) == Some(Pop::Controls))
}

// ---------------------------------------------------------------- data

pub(super) fn devices(st: &State, side: Side) -> (&[Value], &str) {
    let a = st.topic("audio_devices");
    match side {
        Side::Output => (k::items(&a["sinks"]), k::vstr(a, "default_sink")),
        Side::Input => (k::items(&a["sources"]), k::vstr(a, "default_source")),
    }
}

/// What a side can use, and which one it does: an output may be a paired
/// device that is not connected.
pub(super) fn offered(st: &State, side: Side) -> (Vec<Choice>, Option<usize>) {
    if side == Side::Output {
        return outputs::all(st);
    }
    let (list, now) = devices(st, side);
    let icon = |d: &Value| if k::vbool(d, "bluetooth") { g::HEADPHONES } else { g::MICROPHONE };
    let one = |d: &Value| Choice { to: k::vstr(d, "name").into(), icon: icon(d), name: k::vstr(d, "description").into(), is: Way::Here };
    (list.iter().map(one).collect(), list.iter().position(|d| d["name"] == now))
}

/// What a click on the choice `i` does.
pub(super) fn picks(side: Side, c: &Choice, on: bool) -> Msg {
    if on || c.is == Way::Coming { Msg::Many(Vec::new()) } else { act(Act::Use(side, c.to.clone())) }
}

/// Percent of a level: what the user is setting, else what is there.
pub(super) fn percent(st: &State, level: Level) -> Option<f64> {
    if let Some(v) = st.notch.pop_controls.holds[level as usize].held {
        return Some(whole_percent(v) as f64);
    }
    match level {
        Level::Volume => st.topic("volume")["level"].as_f64(),
        Level::Brightness => st.topic("brightness")["level"].as_f64(),
        Level::Mic => {
            let (list, now) = devices(st, Side::Input);
            list.iter().find(|d| d["name"] == now)?["volume"].as_f64()
        }
    }
}

fn muted(st: &State, level: Level) -> bool {
    match level {
        Level::Volume => k::vbool(st.topic("volume"), "muted"),
        Level::Mic => st.topic("volume")["mute"]["state"] == "on",
        Level::Brightness => false,
    }
}

fn words(level: Level, percent: i64) -> Vec<String> {
    let n = percent.to_string();
    let list: &[&str] = match level {
        Level::Volume => &["volume", "set", &n],
        Level::Mic => &["sound", "input-volume", &n],
        Level::Brightness => &["brightness", "set-quiet", &n],
    };
    list.iter().map(|w| (*w).to_owned()).collect()
}

fn mute(level: Level) -> Option<Vec<String>> {
    Some(match level {
        Level::Volume => vec!["volume".into(), "mute-toggle".into()],
        Level::Mic => vec!["volume".into(), "mic-toggle".into()],
        Level::Brightness => return None,
    })
}

// ---------------------------------------------------------------- view

/// How open the list of devices of a card is.
fn unfolded(st: &State, side: Side) -> f32 {
    pour::open(&format!("{}/{side:?}", k::FOLDS), st.notch.pop_controls.picking == Some(side))
}

/// Height of the devices of a card, folded and what the list adds. Where it
/// sounds shows with a single one too.
fn device_room(st: &State, side: Side) -> (f32, f32) {
    match (side, offered(st, side).0.len()) {
        (_, 0) | (Side::Input, 1) => (0.0, 0.0),
        (_, n) => (gap() + ui::whole(DEVICE), unfolded(st, side) * n as f32 * step()),
    }
}
/// From an option that is unfolded to the next.
pub(super) fn step() -> f32 {
    ui::whole(DEVICE) + ui::whole(size::ROWS)
}
fn gap() -> f32 {
    ui::whole(GAP)
}
/// How tall `n` rows of `tall` are, one under the other.
fn stack(n: usize, tall: f32) -> f32 {
    n as f32 * (ui::whole(tall) + gap()) - if n > 0 { gap() } else { 0.0 }
}

/// A place of a page: its card and how tall it is. With nothing to show it
/// takes no room, and it opens and closes to get there.
struct Slot {
    name: &'static str,
    tall: f32,
    /// The part of it that already glides: a list that unfolds.
    fold: f32,
    card: Option<Card>,
}

/// Height of a card of `rows`, as it is drawn.
fn holds(rows: f32) -> f32 {
    2.0 * ui::whole(INSET) + rows
}

fn slot(name: &'static str, card: Option<(f32, Card)>) -> Slot {
    let (tall, card) = card.map_or((0.0, None), |(h, c)| (h, Some(c)));
    Slot { name, tall, fold: 0.0, card }
}

impl Slot {
    /// What it takes now, with the gap under it.
    fn room(&self, st: &State) -> f32 {
        let to = if self.card.is_some() { ui::whole(self.tall - self.fold) + gap() } else { 0.0 };
        let key = format!("{}/{:?}/{}", k::FOLDS, st.notch.pop_controls.detail, self.name);
        tween::value(&key, to, k::MS) + self.fold
    }
}

/// The places of the page on screen, in order.
fn slots(st: &State) -> Vec<Slot> {
    let keep = display::keep(st);
    if let Some(d) = st.notch.pop_controls.detail {
        let own = match d {
            Detail::Display => display::slots(st),
            Detail::Keyboard => keyboard::slots(st),
        };
        return [slot("head", Some((size::MAIN, Card::Head(d)))), keep].into_iter().chain(own).collect();
    }
    let mut out = vec![keep];
    for (name, level, side) in [("volume", Level::Volume, Side::Output), ("mic", Level::Mic, Side::Input)] {
        let (row, list) = device_room(st, side);
        let card = percent(st, level).map(|_| (holds(ui::whole(LEVEL) + row + list), Card::Sound(level, side)));
        out.push(Slot { fold: if card.is_some() { list } else { 0.0 }, ..slot(name, card) });
    }
    let light = percent(st, Level::Brightness).map(|_| (holds(ui::whole(LEVEL)), Card::Brightness));
    let (apps, routes) = mixer::tall(st);
    let own = (apps > 0.0).then_some((apps, Card::Apps(apps)));
    let links = links(st);
    out.extend([
        slot("brightness", light),
        Slot { fold: routes, ..slot("apps", own) },
        slot("links", (!links.is_empty()).then(|| (holds(stack(links.len(), APP)), Card::Links(links)))),
        slot("settings", Some((size::MAIN, Card::Settings))),
    ]);
    out
}

/// The rows that lead to a page, with what is in use.
fn links(st: &State) -> Vec<(Detail, String)> {
    let all = [(Detail::Display, display::summary(st)), (Detail::Keyboard, keyboard::summary(st))];
    all.into_iter().filter_map(|(d, s)| Some((d, s?))).collect()
}

enum Card {
    Head(Detail),
    /// Made by its page.
    Own(Box<Element<Msg>>),
    Links(Vec<(Detail, String)>),
    Sound(Level, Side),
    Brightness,
    Apps(f32),
    Settings,
}

pub fn size(st: &State, screen: Screen) -> (f32, f32) {
    let all = slots(st).iter().map(|s| s.room(st)).sum::<f32>() - gap();
    (WIDTH, all.min(nets::room(screen)))
}

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    let list = slots(st).into_iter().filter_map(|slot| {
        let room = slot.room(st);
        let shown = (room - gap()).max(0.0);
        let e = placed(slot.card.map(|c| draw(st, c)), slot.tall, shown);
        (room > 0.0).then(|| e.with(|s| s.margin.bottom = room - shown))
    });
    // The gap of the last one.
    let list = ui::column(list.collect()).with(|s| s.margin.bottom = -GAP);
    // The card grows to its new height with this inside, cut at the edge.
    ui::scroll(format!("controls-{:?}", st.notch.pop_controls.detail), list)
}

/// A card of `tall`, or what is left of the one that was there, `shown` px
/// of it on the way.
fn placed(card: Option<Element<Msg>>, tall: f32, shown: f32) -> Element<Msg> {
    let Some(mut e) = card else {
        return k::card(ui::row(vec![]), 0.0).with(|s| s.height = Some(shown));
    };
    if tall - shown < 0.5 {
        return e.with(|s| s.height = Some(shown.max(tall)));
    }
    let (back, radius) = (e.style.background.take(), e.style.radius);
    let e = e.valign(Align::Start).with(|s| (s.height, s.margin.bottom) = (Some(tall), shown - tall));
    ui::overlay(vec![e]).clipped().with(|s| (s.height, s.background, s.radius) = (Some(shown), back, radius))
}

fn draw(st: &State, card: Card) -> Element<Msg> {
    match card {
        Card::Head(d) => head(d),
        Card::Own(e) => *e,
        Card::Links(list) => boxes(list.into_iter().map(|(d, now)| link(d, now)).collect()),
        Card::Sound(level, side) => {
            let level = level_row(st, level, Over::Card);
            boxes(std::iter::once(level).chain(device_list(st, side)).collect())
        }
        Card::Brightness => boxes(vec![level_row(st, Level::Brightness, Over::Card)]),
        Card::Apps(tall) => mixer::card(st, tall, WIDTH),
        Card::Settings => loose(p::named(Over::Window, Is::Plain, Some(GEAR), tr("Ajustes", "Settings"), section("sound"))),
    }
}

/// A card of what is clicked.
fn boxes(rows: Vec<Element<Msg>>) -> Element<Msg> {
    p::card(INSET, GAP, rows)
}

fn section(id: &str) -> Msg {
    Msg::Many(super::widgets::section(id))
}

fn name(d: Detail) -> (&'static str, &'static str) {
    match d {
        Detail::Display => (g::MONITOR, tr("Pantalla", "Display")),
        Detail::Keyboard => (g::KEYBOARD, tr("Teclado", "Keyboard")),
    }
}

/// The header of a page: back, its name and its page of Ajustes.
fn head(d: Detail) -> Element<Msg> {
    let button = |icon: &str, tip: &str, msg: Msg| loose(nets::tool(Over::Window, icon, msg)).tooltip(tip);
    let title = k::label(name(d).1, size::NAME, FontWeight::Bold).halign(Align::Center).valign(Align::Center);
    ui::row(vec![
        button(g::ARROW_LEFT, tr("Volver", "Back"), act(Act::Detail(None))),
        k::card(title, 0.0).expand(true).with(nets::bare),
        button(GEAR, tr("Ajustes", "Settings"), section(if d == Detail::Display { "display" } else { "keyboard" })),
    ])
    .spacing(GAP)
}

/// What a row of a card has: a glyph, a name and what is at its end. `lit`: it
/// is on the accent, in its ink.
fn says(icon: &str, text: &str, end: Vec<Element<Msg>>, lit: bool) -> Vec<Element<Msg>> {
    let weight = if lit { FontWeight::Bold } else { FontWeight::Medium };
    let icon = k::glyph(icon, size::ROW_ICON).with(|s| s.color = (!lit).then(p::dim_raised));
    let mut parts = vec![icon, k::label(text, size::NAME, weight).valign(Align::Center).expand(true)];
    parts.extend(end);
    parts
}

fn link(d: Detail, now: String) -> Element<Msg> {
    let (icon, text) = name(d);
    let end = vec![p::dimmed(k::label(now, size::SMALL, FontWeight::Medium)).valign(Align::Center), k::glyph(g::CARET_RIGHT, 17.0).with(|s| s.color = Some(p::dim_raised()))];
    p::boxed(Over::Card, Is::Plain, APP, says(icon, text, end, false), act(Act::Detail(Some(d)))).key(format!("controls-{d:?}"))
}

fn icon(st: &State, level: Level, percent: f64) -> &'static str {
    let off = muted(st, level);
    match level {
        Level::Mic if off => g::MIC_SLASH,
        Level::Mic => g::MIC,
        Level::Brightness => g::SUN,
        Level::Volume => speaker(off, percent),
    }
}

/// How loud, in a glance.
pub(super) fn speaker(off: bool, percent: f64) -> &'static str {
    match percent {
        _ if off => g::SPEAKER_X,
        p if p < 1.0 => g::SPEAKER_NONE,
        p if p < 50.0 => g::SPEAKER_LOW,
        _ => g::SPEAKER,
    }
}

/// A level on the black of the sound's menu, or in a card of the controls,
/// where the number is always beside the ghost.
pub(super) fn level_row(st: &State, level: Level, over: Over) -> Element<Msg> {
    let percent = percent(st, level).unwrap_or(0.0);
    let (hold, glide, off) = (st.notch.pop_controls.holds[level as usize], level.glide(), muted(st, level));
    let to = hold.aim((percent / 100.0) as f32, false).clamp(0.0, 1.0);
    let v = hold.shown(&glide, to);
    let glyph = p::level_icon(icon(st, level, percent)).tells(format!("off/{level:?}"), off);
    let glyph = match mute(level) {
        Some(_) if off => glyph.tooltip(tr("Activar", "Unmute")),
        Some(_) => glyph.tooltip(tr("Silenciar", "Mute")),
        None => glyph,
    };
    let e = p::level(p::Level {
        over,
        icon: Some(glyph),
        value: Some(v),
        look: hold.eyes(&glide, to - v),
        says: &format!("{percent:.0}%"),
        inside: over == Over::Card,
        silent: off,
        id: &glide,
        ..p::Level::new(level.track())
    });
    let e = e.key(format!("controls-{level:?}")).on_pointer(move |p| act(Act::Slide(level, p)));
    match mute(level) {
        Some(words) => p::stops(format!("controls-mute-{level:?}"), e).on_click(Msg::Run(words)),
        None => e,
    }
}

/// `n` options in a column of `wide` px, `DEVICE` tall each, and the box of the
/// accent, which slides from the one in use (`at`) to the next: it goes over
/// them. `face`: what one says, on the accent or not. `does`: its key and what
/// a click does.
pub(super) fn options(
    glide: &str,
    (n, at): (usize, Option<usize>),
    over: Over,
    wide: f32,
    face: impl Fn(usize, bool) -> Vec<Element<Msg>>,
    does: impl Fn(usize) -> (String, Msg),
) -> (Vec<Element<Msg>>, Option<Element<Msg>>) {
    let mark = k::mark(glide, at);
    let still = at.is_none_or(|i| mark == i as f32);
    let row = |i: usize| {
        let lit = still && at == Some(i);
        let (is, (key, msg)) = (if lit { Is::Chosen(1.0) } else { Is::Plain }, does(i));
        let one = if over == Over::Window { p::row } else { p::boxed };
        one(over, is, DEVICE, face(i, lit), msg).key(key)
    };
    let passing = (!still).then(|| {
        let lit = (0..n).map(|i| {
            ui::row(face(i, true)).spacing(size::AIR).with(|s| (s.height, s.padding) = (Some(DEVICE), Edges::vh(0.0, size::ENDS)))
        });
        let all = (wide, n as f32 * step() - ui::whole(size::ROWS));
        k::passing((0.0, mark * step()), (wide, DEVICE), all, size::BOX_R, k::here(), ui::column(lit.collect()).spacing(size::ROWS))
    });
    ((0..n).map(row).collect(), passing)
}
/// `options` one under the other.
fn listed((rows, passing): (Vec<Element<Msg>>, Option<Element<Msg>>)) -> Element<Msg> {
    let rows = ui::column(rows).rows().spacing(size::ROWS);
    ui::overlay(std::iter::once(rows).chain(passing).collect())
}
/// What says that an option is the one in use, at its end.
pub(super) fn check() -> Element<Msg> {
    k::glyph(g::CHECK, 18.0)
}

/// The outputs, or the inputs, to choose from, `open` of them: under the row
/// that unfolds them. `glide`: where the accent is; `keys`: how the key of each
/// one starts.
/// `mouth`: the button they come out of.
#[allow(clippy::too_many_arguments)]
pub(super) fn unfold(st: &State, (glide, keys): (&str, &str), open: f32, mouth: Mouth, wide: f32, list: &[Choice], at: Option<usize>, to: impl Fn(&Choice) -> Msg) -> Element<Msg> {
    let face = |i: usize, lit: bool| {
        let c = &list[i];
        let end = c.end(st).or_else(|| (at == Some(i)).then(check));
        device(c, end.into_iter().collect(), lit)
    };
    let does = |i: usize| {
        let c = &list[i];
        (format!("{keys}{}", c.to), if c.is == Way::Coming { Msg::Many(Vec::new()) } else { to(c) })
    };
    let (rows, passing) = options(glide, (list.len(), at), Over::Card, wide, face, does);
    let seam = ui::whole(size::ROWS);
    let rows = rows.into_iter().map(|e| ui::column(vec![e]).with(|s| s.padding.top = seam)).collect();
    let passing = passing.map(|e| e.with(|s| s.margin.top += seam));
    let rows = pour::pour(open, step(), seam, mouth, rows);
    ui::overlay(std::iter::once(rows).chain(passing.filter(|_| open >= 1.0)).collect())
}

/// What the row of a device says. One that is not here yet is dim.
pub(super) fn device(c: &Choice, end: Vec<Element<Msg>>, lit: bool) -> Vec<Element<Msg>> {
    let mut parts = says(c.icon, &c.name, end, lit);
    if c.pale() < 1.0 {
        parts[..2].iter_mut().for_each(|e| e.style.color = Some(p::dim()));
        // On glass that ink is nearly the first one, so that it reads over anything.
        if crate::theme::is_glass() {
            let end = parts.split_off(2);
            parts = parts.into_iter().map(k::faint).chain(end).collect();
        }
    }
    parts
}

/// The device in use, and under it all of them while it is unfolded.
fn device_list(st: &State, side: Side) -> Option<Element<Msg>> {
    if device_room(st, side).0 == 0.0 {
        return None;
    }
    let (list, at) = offered(st, side);
    let open = unfolded(st, side);
    let any = || {
        let (icon, name) = if side == Side::Output { (g::SPEAKER_HIFI, tr("Salida", "Output")) } else { (g::MICROPHONE, tr("Entrada", "Input")) };
        Choice { to: String::new(), icon, name: name.into(), is: Way::Here }
    };
    let now = at.map_or_else(any, |i| list[i].clone());
    let caret = k::caret(open).with(|s| s.color = Some(p::dim_raised()));
    let first = p::boxed(Over::Card, Is::Plain, DEVICE, device(&now, vec![caret], false), act(Act::Pick(side))).key(format!("controls-{side:?}"));
    let unfolded = (open > 0.0).then(|| {
        let glide = format!("{POP}/mark/{side:?}");
        unfold(st, (&glide, &format!("controls-{side:?}-")), open, Mouth::WHOLE, INSIDE, &list, at, |c| picks(side, c, at.is_some_and(|i| list[i].to == c.to)))
    });
    Some(ui::column(std::iter::once(first).chain(unfolded).collect()))
}

// ---------------------------------------------------------------- update

#[cfg(not(test))]
fn watch(on: bool) {
    crate::services::sound::watch(crate::services::sound::Viewer::Controls, on);
}
#[cfg(test)]
fn watch(_on: bool) {}

/// The pointer is on what opens it, or the menu of the sound: they open with
/// what there is now, and not with what there was the last time.
pub fn near() {
    #[cfg(not(test))]
    crate::services::sound::warm();
}

pub fn opened(st: &mut State) -> Vec<Msg> {
    st.notch.pop_controls = Model::default();
    // Its own height from the first frame, not growing from the last page's.
    tween::forget(POP);
    watch(true);
    mixer::opened(st);
    outputs::look(st).into_iter().chain(nets::spin(st)).collect()
}

pub fn closed(st: &mut State) -> Vec<Msg> {
    watch(false);
    let mut unsent = flush(&mut st.notch.pop_controls);
    unsent.extend(mixer::closed(st));
    st.notch.pop_controls = Model::default();
    unsent
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    match act {
        Act::Slide(level, p) => slide(st, level, p),
        Act::Pick(side) => {
            let picking = &mut st.notch.pop_controls.picking;
            *picking = if *picking == Some(side) { None } else { Some(side) };
            pour::fades(POP)
        }
        Act::Use(side, to) => {
            let (list, now) = offered(st, side);
            if now.is_some_and(|i| list[i].to == to) {
                return Vec::new();
            }
            vec![outputs::prefer(st, &to, side == Side::Input)]
        }
        Act::Detail(d) => {
            let m = &mut st.notch.pop_controls;
            (m.detail, m.direct) = (d, false);
            let from = if d.is_some() { From::Right } else { From::Left };
            let t = Transition::slide(from).on(super::frame::POP_PAGE).resize(super::frame::POP_CARD).through();
            vec![Msg::Motion(POP, t.ms(k::MS))]
        }
        Act::Toggle(d) if detail(st) == Some(d) => vec![Msg::Close(POP)],
        Act::Toggle(d) if pop(st) == Some(Pop::Controls) => update(st, Act::Detail(Some(d))),
        Act::Toggle(d) => {
            let out = super::update(st, Notch::Pop(Pop::Controls));
            let m = &mut st.notch.pop_controls;
            (m.detail, m.direct) = (Some(d), true);
            out
        }
        Act::Output(name) => {
            display::turn(st, &name);
            st.notch.pop_controls.output = Some(name);
            Vec::new()
        }
    }
}

/// The pointer on a level, all of it: its glyph mutes it.
fn slide(st: &mut State, level: Level, p: Pointer) -> Vec<Msg> {
    let Some(now) = percent(st, level) else { return Vec::new() };
    let at = level.track().at(&p);
    let hold = &mut st.notch.pop_controls.holds[level as usize];
    let to = match (p.phase, hold.grab) {
        (PointerPhase::Down, _) if p.button == 1 => {
            if let Some(words) = mute(level).filter(|_| at.on_head) {
                return vec![Msg::Run(words)];
            }
            let aim = (now / 100.0).clamp(0.0, 1.0) as f32;
            let seen = tween::shown(&level.glide()).unwrap_or(aim);
            // On its ghost, or on the sun, it is taken where it is.
            hold.down(at.value, (seen, aim), at.on_head || at.on_ghost(seen))
        }
        (PointerPhase::Move, true) => hold.moved(at.value),
        (PointerPhase::Up | PointerPhase::Leave, true) => {
            hold.up();
            return vec![Msg::Arm(SETTLE, SETTLE_MS)];
        }
        (PointerPhase::Scroll(dir), _) => {
            let step = cfg::with(|s| s.get("sound.volume_step").as_float()).unwrap_or(5.0);
            Some((now + if dir == ScrollDir::Up { step } else { -step }) as f32 / 100.0)
        }
        _ => None,
    };
    to.map(|v| set(st, level, v)).unwrap_or_default()
}

/// Raising what is muted unmutes it, like the dashboard's sliders.
fn unmute(st: &State, level: Level, value: f64) -> Option<Msg> {
    if !muted(st, level) || value <= percent(st, level).unwrap_or(0.0) {
        return None;
    }
    Some(Msg::Run(match level {
        Level::Volume => vec!["volume".into(), "unmute".into()],
        Level::Mic => vec!["volume".into(), "mic-unmute".into()],
        Level::Brightness => return None,
    }))
}

/// `v` (0..=1) is the value on screen, and the service is told in turns.
fn set(st: &mut State, level: Level, v: f32) -> Vec<Msg> {
    let v = v.clamp(0.0, 1.0);
    let mut out: Vec<Msg> = unmute(st, level, f64::from(v) * 100.0).into_iter().collect();
    let from = percent(st, level).map_or(v, |p| p as f32 / 100.0);
    let m = &mut st.notch.pop_controls;
    for other in Level::ALL.into_iter().filter(|l| *l != level) {
        m.holds[other as usize].calm();
    }
    m.holds[level as usize].put(v, from);
    if m.sending {
        return out;
    }
    m.sending = true;
    out.extend(flush(m));
    out.push(Msg::Arm(SEND, SEND_MS));
    out
}

/// The changes not sent yet.
fn flush(m: &mut Model) -> Vec<Msg> {
    let unsent = Level::ALL.into_iter().filter_map(|l| {
        let hold = &mut m.holds[l as usize];
        let due = hold.held.map(whole_percent);
        Some(Msg::Run(words(l, hold.tell(due)?)))
    });
    unsent.collect()
}

pub fn timer(st: &mut State, id: &'static str) -> Vec<Msg> {
    let m = &mut st.notch.pop_controls;
    match id {
        SEND => {
            let mut out = flush(m);
            m.sending = !out.is_empty();
            out.push(if m.sending { Msg::Arm(SEND, SEND_MS) } else { Msg::Arm(SETTLE, SETTLE_MS) });
            out
        }
        SETTLE if !m.sending => {
            m.holds.iter_mut().for_each(Hold::settle);
            Vec::new()
        }
        _ => Vec::new(),
    }
}

/// None = not handled (Escape then closes).
pub fn key(st: &mut State, key: &KeyPress) -> Option<Vec<Msg>> {
    if let Some(out) = mixer::key(st, key) {
        return Some(out);
    }
    let m = &mut st.notch.pop_controls;
    match key {
        KeyPress::Escape if m.picking.is_some() => {
            m.picking = None;
            Some(Vec::new())
        }
        KeyPress::Escape if m.detail.is_some() && !m.direct => Some(update(st, Act::Detail(None))),
        _ => None,
    }
}

pub fn typed(_st: &mut State, _text: String) -> Vec<Msg> {
    Vec::new()
}

pub fn submit(_st: &mut State) -> Vec<Msg> {
    Vec::new()
}

pub fn topic(_st: &mut State, _name: &str) -> Vec<Msg> {
    Vec::new()
}

/// The pointer on a slider parted as `track`, where it says `v`.
#[cfg(test)]
pub(super) fn hand(track: Track, phase: PointerPhase, v: f32) -> Pointer {
    let at = |x: f32| Pointer { phase, x, y: 9.0, w: 260.0, h: size::MAIN, button: u8::from(phase != PointerPhase::Move), mods: 0 };
    // It is a line: from what it says at two places.
    let (a, b) = (track.at(&at(0.0)).value, track.at(&at(100.0)).value);
    at((v - a) / (b - a) * 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn act(level: Level, phase: PointerPhase, v: f32) -> Act {
        Act::Slide(level, hand(level.track(), phase, v))
    }
    const DOWN: PointerPhase = PointerPhase::Down;
    const MOVE: PointerPhase = PointerPhase::Move;
    const WHEEL: PointerPhase = PointerPhase::Scroll(ScrollDir::Up);

    /// Settled.
    fn height(st: &State) -> f32 {
        tween::forget(POP);
        size(st, Screen { width: 1280, height: 1600 }).1
    }

    fn runs(msgs: &[Msg]) -> Vec<String> {
        msgs.iter().filter_map(|m| if let Msg::Run(w) = m { Some(w.join(" ")) } else { None }).collect()
    }

    #[test]
    fn a_drag_goes_out_paced_and_ends_on_its_last_value() {
        let mut app = super::super::super::ShellApp::new();
        let st = &mut app.st;
        st.topics.insert("volume", json!({"level": 40, "muted": false}));
        tween::forget(POP);
        assert_eq!(runs(&update(st, act(Level::Volume, DOWN, 0.7))), ["volume set 70"]);
        assert!(update(st, act(Level::Volume, MOVE, 0.6)).is_empty());
        assert!(update(st, act(Level::Volume, MOVE, 0.7)).is_empty());
        assert!(update(st, act(Level::Volume, MOVE, 0.65)).is_empty());
        assert_eq!(percent(st, Level::Volume), Some(65.0));
        assert_eq!(runs(&timer(st, SEND)), ["volume set 65"]);
        assert!(runs(&timer(st, SEND)).is_empty());
        // Held still, it stays where it is held; let go, the service counts.
        timer(st, SETTLE);
        assert_eq!(percent(st, Level::Volume), Some(65.0));
        assert!(matches!(update(st, act(Level::Volume, PointerPhase::Up, 0.65))[..], [Msg::Arm(SETTLE, _)]));
        timer(st, SETTLE);
        assert_eq!(percent(st, Level::Volume), Some(40.0));
        // The wheel takes the step of Ajustes; closing sends what is left.
        assert_eq!(runs(&update(st, act(Level::Volume, WHEEL, 0.0))), ["volume set 45"]);
        update(st, act(Level::Volume, WHEEL, 0.0));
        assert_eq!(runs(&closed(st)), ["volume set 50"]);
    }

    /// By its ghost a level is taken without moving it, and by the sun, which
    /// is a part of its box; the glyph of a sound is a button that mutes.
    #[test]
    fn what_each_part_of_a_level_does() {
        let mut app = super::super::super::ShellApp::new();
        let st = &mut app.st;
        st.topics.insert("volume", json!({"level": 40, "muted": false}));
        st.topics.insert("brightness", json!({"level": 80}));
        tween::forget(POP);
        assert!(update(st, act(Level::Volume, DOWN, 0.42)).is_empty());
        assert_eq!(runs(&update(st, act(Level::Volume, MOVE, 0.52))), ["volume set 50"]);
        update(st, act(Level::Volume, PointerPhase::Up, 0.52));
        let head = |level: Level, phase, x| Act::Slide(level, Pointer { x, ..hand(level.track(), phase, 0.0) });
        assert_eq!(runs(&update(st, head(Level::Volume, DOWN, 20.0))), ["volume mute-toggle"]);
        // It is not a drag that starts.
        assert!(update(st, act(Level::Volume, MOVE, 0.9)).is_empty());
        assert!(update(st, head(Level::Brightness, DOWN, 20.0)).is_empty());
        assert_eq!(percent(st, Level::Brightness), Some(80.0));
        assert!(update(st, act(Level::Brightness, PointerPhase::Up, 0.0)).len() == 1);
    }

    #[test]
    fn raising_a_muted_level_unmutes_it() {
        let mut app = super::super::super::ShellApp::new();
        let st = &mut app.st;
        st.topics.insert("volume", json!({"level": 40, "muted": true, "mute": {"level": 60, "state": "on"}}));
        st.topics.insert("audio_devices", json!({
            "sources": [{"name": "mic", "volume": 60}], "default_source": "mic",
        }));
        tween::forget(POP);
        assert_eq!(runs(&update(st, act(Level::Volume, DOWN, 0.1))), ["volume set 10"]);
        assert_eq!(runs(&update(st, act(Level::Volume, MOVE, 0.5))), ["volume unmute"]);
        update(st, act(Level::Volume, PointerPhase::Up, 0.5));
        timer(st, SEND);
        timer(st, SEND);
        assert_eq!(runs(&update(st, act(Level::Mic, DOWN, 0.9))), ["volume mic-unmute", "sound input-volume 90"]);
    }

    /// A shortcut, the CLI, the bar or a service: with the notch, what the
    /// laptop's old popups did is in its menus, and without it they are back.
    #[test]
    fn no_old_popup_of_the_laptop_opens_beside_the_notch() {
        use super::super::{Page, NOTCH};
        use crate::ui::App;
        let names = ["rog", "display", "keyboard", "tray_menu", "systray"];
        let app = |mode: &str| {
            let mut s = cfg::Settings::builtin();
            s.set_cli("notch.enabled", mode).unwrap();
            cfg::install(s);
            let mut app = super::super::super::ShellApp::new();
            app.st.topics.insert("rog", super::super::rog::sample(true));
            app.st.topics.insert("tray", json!({"items": [{"id": "a", "app": "a", "service": ":1.9", "path": "/x", "title": "a", "status": "Active", "icon": {}}]}));
            app
        };
        for name in names {
            for msg in [Msg::Show(name), Msg::Toggle(name)] {
                let mut app = app("on");
                app.update(msg.clone());
                assert!(names.iter().all(|n| !app.st.open.contains(n)), "{msg:?}: {:?}", app.st.open);
                let (page, pop) = (super::super::page(&app.st), pop(&app.st));
                let own = match name {
                    "rog" => page == Some(Page::Rog),
                    "display" => detail(&app.st) == Some(Detail::Display),
                    "keyboard" => detail(&app.st) == Some(Detail::Keyboard),
                    _ => pop == Some(Pop::Tray),
                };
                assert!(own, "{msg:?}: {page:?} {pop:?}");
                // Asked for again: Show leaves it, Toggle closes it.
                app.update(msg.clone());
                let open = app.st.open.contains(NOTCH) || app.st.open.contains(POP);
                assert_eq!(open, matches!(msg, Msg::Show(_)), "{msg:?}");
            }
        }
        // The menu a service brings.
        let mut with = app("on");
        with.on_topic("tray_menu", &json!({"key": ":1.9/x", "title": "a", "root": {"id": 0, "children": []}, "seq": 1}));
        assert!(!with.st.open.contains("tray_menu"));
        for name in ["rog", "display", "keyboard"] {
            let mut without = app("off");
            without.update(Msg::Show(name));
            assert!(without.st.open.contains(name), "{name}");
        }
        cfg::install(cfg::Settings::builtin());
    }

    #[test]
    fn a_page_goes_back_and_a_shortcut_to_it_closes() {
        let mut app = super::super::super::ShellApp::new();
        let st = &mut app.st;
        st.topics.insert("outputs", json!({"pending": null, "outputs": [
            {"name": "eDP-1", "primary": true, "enabled": true, "mode": "2560x1600", "rate": 239.99, "scale": 1.0, "scales": [1.0, 2.0],
                "resolutions": [{"res": "2560x1600", "rates": [60.0, 239.99]}, {"res": "1920x1200", "rates": [60.0]}]},
            {"name": "HDMI-1", "enabled": true, "mode": "1920x1080", "rate": 60.0, "resolutions": []},
            {"name": "DP-1", "enabled": false}]}));
        assert_eq!(links(st), [(Detail::Display, "240 Hz".to_owned())]);
        super::super::update(st, Notch::Pop(Pop::Controls));
        st.open.insert(POP);
        let root = height(st);
        update(st, Act::Detail(Some(Detail::Display)));
        assert!(height(st) > root);
        assert!(key(st, &KeyPress::Escape).is_some() && detail(st).is_none());
        // The monitor chosen, while it is there.
        let all = height(st);
        update(st, Act::Detail(Some(Detail::Display)));
        let own = height(st);
        update(st, Act::Output("HDMI-1".into()));
        assert!(height(st) < own);
        update(st, Act::Output("DP-1".into()));
        assert_eq!(height(st), own);
        // A change waits for an answer on either page.
        st.topics.get_mut("outputs").unwrap()["pending"] = json!({"seconds": 9});
        assert!(height(st) > own);
        update(st, Act::Detail(None));
        assert!(height(st) > all);
        // Straight to it: Escape and the same shortcut close the popup.
        st.open.clear();
        update(st, Act::Toggle(Detail::Keyboard));
        st.open.insert(POP);
        assert!(detail(st) == Some(Detail::Keyboard) && key(st, &KeyPress::Escape).is_none());
        assert!(matches!(update(st, Act::Toggle(Detail::Keyboard))[..], [Msg::Close(POP)]));
        // Opened again, it does not start with the height of that page.
        let screen = Screen { width: 1280, height: 1600 };
        st.open.clear();
        super::super::update(st, Notch::Pop(Pop::Controls));
        st.open.insert(POP);
        let first = size(st, screen).1;
        assert_eq!(first, height(st));
    }

    #[test]
    fn only_what_exists_takes_room() {
        let mut app = super::super::super::ShellApp::new();
        let st = &mut app.st;
        assert_eq!(height(st), size::MAIN);
        st.topics.insert("volume", json!({"level": 40, "muted": false}));
        let one = height(st);
        let sink = |n: &str| json!({"name": n, "description": n, "volume": 40});
        st.topics.insert("audio_devices", json!({"default_sink": "a", "sinks": [sink("a")]}));
        assert_eq!(height(st), one + GAP + DEVICE);
        st.topics.insert("audio_devices", json!({"default_sink": "a", "sinks": [sink("a"), sink("b")]}));
        assert_eq!(height(st), one + GAP + DEVICE);
        // Unfolded: the one in use, and the two to choose from.
        update(st, Act::Pick(Side::Output));
        assert_eq!(height(st), one + GAP + DEVICE + 2.0 * step());
    }
}
