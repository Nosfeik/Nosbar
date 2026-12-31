//! Where it sounds and what it hears, under the sound's icon: the output over
//! the input, each with its level, what mutes it and all of its devices, and
//! under them the apps that are playing (`mixer`). The levels and what a click
//! does are the ones of the controls (`pop_controls`), whose drafts it shares:
//! only one of the two is open.

use super::super::settings::natural_width;
use super::super::{Msg, State};
use super::kit::{self as k, g};
use super::pieces::{size, Over};
use super::pop_controls::{self as controls, step, Level, Side};
use super::widgets::{self, nets};
use super::{mixer, pop, Pop, POP};
use crate::settings::{self as cfg, tr};
use crate::ui::{self, Color, Element, Ellipsize, FontWeight, KeyPress, Kind, Screen};

const SIDES: [(Side, Level); 2] = [(Side::Output, Level::Volume), (Side::Input, Level::Mic)];
/// What is on both sides of the name of a device: its glyph and the check.
const AROUND: f32 = 2.0 * (size::ENDS + size::AIR) + size::ROW_ICON + 18.0;

#[derive(Default)]
pub struct Model {
    /// The devices on screen, to move them when they change.
    shape: Option<String>,
}

/// It is there: it has a level, or devices to choose from.
fn has(st: &State, (side, level): (Side, Level)) -> bool {
    let quiet = side == Side::Output && st.topic("volume")["output"].is_null();
    !controls::offered(st, side).0.is_empty() || !quiet && controls::percent(st, level).is_some()
}

fn tall(rows: usize) -> f32 {
    (rows as f32 * step() - ui::whole(size::ROWS)).max(0.0)
}

/// The height of the list of each side: whole, or its part of `room` when
/// they don't fit. One that is short leaves the rest to the other, and one
/// that is cut ends in the middle of a device: there are more.
fn share(all: [f32; 2], room: f32) -> [f32; 2] {
    let of = |a: f32, b: f32| {
        let most = (room / 2.0).max(room - b);
        let (each, half) = (step(), nets::ROW / 2.0);
        if a <= most { a } else { ((most - half) / each).floor().max(1.0) * each + half }
    };
    [of(all[0], all[1]), of(all[1], all[0])]
}

/// The apps are under the devices, unless Ajustes says no.
fn apps(st: &State) -> bool {
    mixer::tall(st).0 > 0.0 && cfg::with(|s| s.get("sound.menu_apps").as_bool()) != Some(false)
}

/// The height of the popup, of the lists of devices and of the apps. The
/// devices keep theirs when an app comes, where the screen has room for both.
fn heights(st: &State, screen: Screen) -> (f32, [f32; 2], f32) {
    let room = nets::room(screen);
    let pad = ui::whole(size::BETWEEN);
    let (all, least) = if apps(st) { (mixer::tall(st).0, mixer::least(st)) } else { (0.0, 0.0) };
    let taken = if all > 0.0 { pad + least } else { 0.0 };
    let (tall, lists) = devices_tall(st, (room - taken).min(nets::TALL));
    if all == 0.0 {
        return (tall, lists, 0.0);
    }
    let own = all.min(room - tall - pad);
    (tall + pad + own, lists, own)
}

/// The height of what is over the apps, and of the lists in it.
fn devices_tall(st: &State, room: f32) -> (f32, [f32; 2]) {
    let all = SIDES.map(|(side, _)| tall(controls::offered(st, side).0.len()));
    // The header, and the level of each side with the gap over and under it.
    let there = SIDES.map(|s| has(st, s));
    let (pad, header) = (ui::whole(size::BETWEEN), ui::whole(size::MAIN));
    let fixed = SIDES.iter().enumerate().map(|(i, _)| match (there[i], all[i] > 0.0) {
        (false, _) => 0.0,
        (true, list) => pad + header + if list { pad } else { 0.0 },
    });
    let fixed = header + fixed.sum::<f32>();
    if there == [false; 2] {
        return (fixed + pad + ui::whole(nets::BLANK), [0.0; 2]);
    }
    let lists = share(all, (room - fixed).max(0.0));
    ((fixed + lists[0] + lists[1]).min(room), lists)
}

pub fn size(st: &State, screen: Screen) -> (f32, f32) {
    (nets::WIDTH, heights(st, screen).0)
}

pub fn view(st: &State, screen: Screen) -> Element<Msg> {
    let gear = nets::tool(Over::Window, controls::GEAR, Msg::Many(widgets::section("sound"))).tooltip(tr("Ajustes", "Settings"));
    let mut out = vec![ui::row(vec![nets::title(tr("Sonido", "Sound")).expand(true), nets::loose(gear)]).spacing(size::BETWEEN)];
    let (_, lists, own) = heights(st, screen);
    for (at, list) in SIDES.into_iter().zip(lists) {
        if !has(st, at) {
            continue;
        }
        out.push(level(st, at.1));
        if list > 0.0 {
            out.push(devices(st, at.0, list));
        }
    }
    if out.len() == 1 {
        out.push(k::empty(g::SPEAKER_X, tr("Sin dispositivos", "No devices")).expand(true));
    }
    if own > 0.0 {
        out.push(mixer::card(st, own, nets::WIDTH));
    }
    ui::column(out).spacing(size::BETWEEN)
}

fn level(st: &State, level: Level) -> Element<Msg> {
    controls::level_row(st, level, Over::Window).transition(format!("sound-{level:?}"))
}

/// The devices of a side. The box of the one in use slides to the next.
fn devices(st: &State, side: Side, height: f32) -> Element<Msg> {
    let (list, at) = controls::offered(st, side);
    let bold = |name: &str| k::label(name, size::NAME, FontWeight::Bold);
    let face = |i: usize, lit: bool| {
        let c = &list[i];
        let end = c.end(st).or_else(|| (at == Some(i)).then(controls::check));
        let mut parts = controls::device(c, end.into_iter().collect(), lit);
        // Two outputs of a card differ in how they end: a long name loses its
        // middle.
        parts[1].style.font_weight = Some(FontWeight::Bold);
        if let Kind::Text { ellipsize, .. } = &mut parts[1].kind {
            *ellipsize = Ellipsize::Middle;
        }
        parts
    };
    let does = |i: usize| (format!("sound-{side:?}-{}", list[i].to), controls::picks(side, &list[i], false));
    let (rows, passing) = controls::options(&format!("{POP}/sound/{side:?}"), (list.len(), at), Over::Window, nets::WIDTH, face, does);
    let rows = rows.into_iter().zip(&list).map(|(e, c)| {
        let key = e.key.clone().unwrap_or_default();
        let e = e.transition(key);
        let cut = natural_width(bold(&c.name)).0 > nets::WIDTH - AROUND;
        if cut { e.tooltip(c.name.as_str()) } else { e }
    });
    let own = ui::column(rows.collect()).rows().spacing(size::ROWS);
    let rows = ui::overlay(std::iter::once(own).chain(passing).collect());
    let key = if side == Side::Output { "notch/sound/output" } else { "notch/sound/input" };
    ui::scroll_bar(key, rows, Color::TRANSPARENT, k::line()).with(|s| s.height = Some(height))
}

// ---------------------------------------------------------------- what happens

fn shape(st: &State) -> String {
    let names = |side| controls::offered(st, side).0.iter().map(|c| format!("{}\n{}\n{:?}\n", c.to, c.name, c.is)).collect::<String>();
    let apps = if apps(st) { mixer::shape(st) } else { String::new() };
    SIDES.map(|s| format!("{} {}", has(st, s), names(s.0))).concat() + &apps
}

pub fn opened(st: &mut State) -> Vec<Msg> {
    let mut out = controls::opened(st);
    st.notch.pop_sound.shape = Some(shape(st));
    // The one in use may be past the end of a long list.
    out.extend(SIDES.map(|(side, _)| Msg::IntoView(POP, format!("sound-{side:?}-{}", controls::devices(st, side).1))));
    out
}

pub fn closed(st: &mut State) -> Vec<Msg> {
    st.notch.pop_sound = Model::default();
    controls::closed(st)
}

/// None = not handled (Escape then closes).
pub fn key(st: &mut State, key: &KeyPress) -> Option<Vec<Msg>> {
    mixer::key(st, key)
}

pub fn typed(_st: &mut State, _text: String) -> Vec<Msg> {
    Vec::new()
}

pub fn submit(_st: &mut State) -> Vec<Msg> {
    Vec::new()
}

/// The devices and the apps come and go, and the popup grows with them.
pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    if !matches!(name, "audio_devices" | "volume" | "bluetooth") || pop(st) != Some(Pop::Sound) {
        return Vec::new();
    }
    moved(st)
}

/// Move what is another one since the last time.
pub fn moved(st: &mut State) -> Vec<Msg> {
    let now = shape(st);
    let same = st.notch.pop_sound.shape.as_ref() == Some(&now);
    st.notch.pop_sound.shape = Some(now);
    if same { Vec::new() } else { vec![mixer::motion()] }
}
