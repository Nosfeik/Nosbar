//! The player: one row beside a bar that stands (the cover, the song over the
//! line that seeks, its buttons and where it sounds), or a card under a bar on
//! top, each thing in its line. The volume of everything ends it. Its outputs
//! and the other players open in the place of the notifications.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::super::kit as k;
use super::super::list::{self, List};
use super::super::outputs;
use super::art::{self, Art};
use super::super::pieces::{self as p, size, Is, Over};
use super::draw::{self, gen};
use super::{act, back, leaf, levels, run, Act, Detail, State};
use crate::services::media;
use crate::settings::tr;
use crate::ui::{self, Align, Color, Element, FontWeight, Nav, Pointer, PointerPhase, Radius, ScrollDir, Style};
use crate::views::{settings, Msg};

/// The covers, and their corners: beside the bar, where a square of
/// `size::MAIN` takes the click, and under a bar on top.
const COVER: (f32, f32) = (38.0, 10.0);
const BIG: (f32, f32) = (90.0, 14.0);
const EDGE: f32 = 4.0;
/// Between the parts of the row, and between the row and the volume.
const AIR: f32 = 11.0;
const UNDER: f32 = 10.0;
/// The middle one of the buttons.
const PLAY: f32 = 70.0;
/// The line of the song: its thickness, its knob, and what of the zone that
/// takes the pointer is its own. In the row it is under the name; alone it is
/// all of it.
const THIN: Bead = Bead { line: 3.0, knob: 11.0, own: 24.0 };
const THICK: Bead = Bead { line: 5.0, knob: 14.0, own: size::LEAST };
/// From the button going down to a drag.
const DRAG: f32 = 4.0;
/// Seconds of a step of the wheel.
const LEAP: f64 = 5.0;
/// A swipe on a touchpad sends many of them.
const LEAP_EVERY: Duration = Duration::from_millis(60);

/// Names in view transitions: the row, and the title with the artist.
const FACE: &str = "widgets-player";
const WORDS: &str = "widgets-player-words";
const TICK: &str = "notch/widgets/tick";
const SOUGHT: &str = "notch/widgets/sought";
/// The old cover stays this long while the new one comes.
const LATE: &str = "notch/widgets/late";
const LATE_MS: u64 = 1500;
/// The outputs, four in view if there is room.
const ROW: list::Shape = list::Shape { row: size::MAIN, gap: size::ROWS, view: 0.0 };
const ROWS: usize = 4;

#[derive(Default)]
pub struct Model {
    /// The cover on screen.
    art: Option<Arc<Art>>,
    /// The one of the track (`art_key`); empty without cover.
    key: String,
    /// Bus name of the player picked by hand.
    picked: Option<String>,
    /// How many outputs the list has.
    places: usize,
    roll: List,
    /// The place being chosen on the line, 0..=1, and since when it waits
    /// for the player (`media::clock`).
    seek: Option<(f32, Option<u64>)>,
    /// The button went down on the name, there: it seeks once it is dragged.
    down: Option<f32>,
    leapt: Option<Instant>,
    /// The pointer is over the line, or over the cover.
    over: bool,
    pub hover: bool,
    /// Bus name and track last seen, to notice a change.
    track: (String, String),
    /// Track asked about ("is it saved?").
    asked: String,
}

// ---------------------------------------------------------------- data

/// The player shown: the picked one while it lives, else the preferred one.
pub fn now(st: &State) -> Option<&Value> {
    let m = st.topic("media");
    let picked = st.notch.widgets.player.picked.as_deref();
    k::items(&m["players"])
        .iter()
        .find(|p| picked.is_some() && p["busName"].as_str() == picked)
        .or_else(|| Some(&m["preferred"]).filter(|p| !k::vstr(p, "busName").is_empty()))
}

fn playing(p: &Value) -> bool {
    p["status"] == "Playing"
}

/// Seconds into the track, and its length when it has one.
fn place(st: &State, p: &Value) -> Option<(f64, Option<f64>)> {
    let entry = &st.topic("media_positions")[k::vstr(p, "busName")];
    let at = media::position_at(entry, media::clock())?;
    Some((at, p["length"].as_f64().filter(|l| *l > 0.0)))
}

fn fraction(st: &State, p: &Value) -> Option<f32> {
    let (at, length) = place(st, p)?;
    Some((at / length?).clamp(0.0, 1.0) as f32)
}

fn clock(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Some players reuse one file for every cover: the track tells them apart.
fn art_key(p: &Value) -> String {
    let cover = k::vstr(p, "cover");
    if cover.is_empty() { String::new() } else { format!("{cover}|{}", k::vstr(p, "title")) }
}

/// Until the next second of the track, so its clock turns on time.
fn until_tick(secs: f64) -> u64 {
    let into = (secs * 1000.0).rem_euclid(1000.0);
    (1000.0 - into) as u64 + 8
}

// ---------------------------------------------------------------- update

fn tick(st: &State) -> Vec<Msg> {
    match now(st).filter(|p| playing(p)) {
        Some(p) => vec![Msg::Arm(TICK, until_tick(place(st, p).map_or(0.0, |(at, _)| at)))],
        None => vec![Msg::Disarm(TICK)],
    }
}

fn ask_saved(st: &mut State) -> Option<Msg> {
    let p = now(st).filter(|p| p["canLike"] == true)?;
    let (bus, track) = (k::vstr(p, "busName").to_owned(), k::vstr(p, "track").to_owned());
    st.notch.widgets.player.asked = track;
    Some(run(&["player", &bus, "saved"]))
}

#[cfg(not(test))]
fn watch(on: bool) {
    crate::services::sound::watch(crate::services::sound::Viewer::Player, on);
}
#[cfg(test)]
fn watch(_on: bool) {}

pub fn opened(st: &mut State) -> Vec<Msg> {
    watch(true);
    let mut out = tick(st);
    out.extend(ask_saved(st));
    // What came while it was closed is not waited for any more.
    arrive(st, true);
    out
}

pub fn closed(st: &mut State) -> Vec<Msg> {
    watch(false);
    let m = &mut st.notch.widgets.player;
    (m.seek, m.down, m.over, m.hover) = (None, None, false, false);
    vec![Msg::Disarm(TICK)]
}

/// The cover of the track is ready: show it. `late`: the old one goes even
/// if it is not. True if what is on screen changes.
fn arrive(st: &mut State, late: bool) -> bool {
    let m = &mut st.notch.widgets.player;
    if m.art.as_ref().map_or("", |a| a.key.as_str()) == m.key {
        return false;
    }
    let new = art::get(&m.key);
    if new.is_none() && !late && !m.key.is_empty() {
        return false;
    }
    let was = m.art.is_some();
    m.art = new;
    was || m.art.is_some()
}

/// `what` of the row gives way to the next one, never both to read; the
/// rest melts.
fn give_way(what: &'static str) -> Msg {
    Msg::Motion(super::NOTCH, ui::Transition::fade().on(what).through())
}

/// A new `media`, open or not: the cover is made as soon as it is known.
pub fn changed(st: &mut State, open: bool) -> Vec<Msg> {
    let (track, key, cover) = match now(st) {
        Some(p) => (
            (k::vstr(p, "busName").to_owned(), format!("{}\n{}", k::vstr(p, "title"), k::vstr(p, "artist"))),
            art_key(p),
            k::vstr(p, "cover").to_owned(),
        ),
        None => Default::default(),
    };
    let m = &mut st.notch.widgets.player;
    let other = m.track != track;
    let what = if m.track.0.is_empty() || track.0.is_empty() { FACE } else { WORDS };
    if other {
        m.track = track;
        m.seek = None;
    }
    if m.key != key {
        m.key = key;
        if !m.key.is_empty() {
            art::want(&m.key, &cover);
        }
    }
    let gone = m.track.0.is_empty();
    // On screen the old cover stays until the new one is made (or `LATE`):
    // one that is still downloading comes empty.
    let came = arrive(st, !open || gone);
    if !open {
        return Vec::new();
    }
    let mut out = Vec::new();
    if other {
        out.push(give_way(what));
        out.push(Msg::Arm(LATE, LATE_MS));
    } else if came {
        out.push(give_way(WORDS));
    }
    let m = &st.notch.widgets.player;
    if now(st).is_some_and(|p| p["canLike"] == true && k::vstr(p, "track") != m.asked) {
        out.extend(ask_saved(st));
    }
    out.extend(tick(st));
    out
}

/// `media_art`.
pub fn art_ready(st: &mut State, open: bool) -> Vec<Msg> {
    if arrive(st, false) && open { vec![give_way(WORDS)] } else { Vec::new() }
}

/// `media_positions`: the player answered to a seek.
pub fn moved(st: &mut State) {
    let Some((v, Some(sent))) = st.notch.widgets.player.seek else { return };
    let Some(p) = now(st) else { return };
    let at = st.topic("media_positions")[k::vstr(p, "busName")]["at"].as_u64().unwrap_or(0);
    let there = fraction(st, p).is_some_and(|f| (f - v).abs() < 0.02);
    if at > sent && there {
        st.notch.widgets.player.seek = None;
    }
}

pub fn timer(st: &mut State, id: &str) -> Vec<Msg> {
    match id {
        TICK => tick(st),
        SOUGHT => {
            if st.notch.widgets.player.seek.is_some_and(|(_, sent)| sent.is_some()) {
                st.notch.widgets.player.seek = None;
            }
            Vec::new()
        }
        LATE => {
            if arrive(st, true) {
                vec![give_way(WORDS)]
            } else {
                Vec::new()
            }
        }
        _ => Vec::new(),
    }
}

pub fn pick(st: &mut State, bus: String) -> Vec<Msg> {
    st.notch.widgets.player.picked = Some(bus);
    changed(st, true)
}

/// How many players there are.
pub fn count(st: &State) -> usize {
    k::items(&st.topic("media")["players"]).len()
}

/// Where the player sounds, of `audio_devices`. None = its app does not let
/// it move.
fn voice(st: &State) -> Option<&Value> {
    Some(&st.topic("audio_devices")["players"][k::vstr(now(st)?, "busName")]).filter(|v| v.is_object())
}

/// The places it can sound on and the one in use: the player's own, or the
/// ones of everything when there is none or its app stays where it is.
fn places(st: &State) -> (Vec<outputs::Choice>, Option<usize>) {
    match voice(st) {
        Some(v) => {
            let list = outputs::choices(st);
            let at = outputs::chosen(v, &list);
            (list, Some(at))
        }
        None => outputs::all(st),
    }
}

fn shape(st: &State, n: usize) -> list::Shape {
    let mut room = super::page_size(st).1 - size::MAIN - size::BETWEEN;
    if levels::has(st, levels::Level::Player) {
        room -= size::BETWEEN + size::MAIN;
    }
    let fit = ((room + ROW.gap) / (ROW.row + ROW.gap)).floor().max(1.0) as usize;
    let rows = n.min(ROWS).min(fit) as f32;
    list::Shape { view: rows * ROW.row + (rows - 1.0).max(0.0) * ROW.gap, ..ROW }
}

/// The outputs come.
pub fn enter(st: &mut State) -> Vec<Msg> {
    let (choices, now) = places(st);
    let s = shape(st, choices.len());
    let m = &mut st.notch.widgets.player;
    m.places = choices.len();
    m.roll.select(now.unwrap_or(0), choices.len(), s);
    outputs::look(st).into_iter().collect()
}

/// `audio_devices` or `bluetooth`: one that comes or goes while they are on
/// screen.
pub fn devices(st: &mut State) -> Vec<Msg> {
    let n = places(st).0.len();
    let was = std::mem::replace(&mut st.notch.widgets.player.places, n);
    if was == n || st.notch.widgets.detail != Some(Detail::Output) { Vec::new() } else { vec![give_way(super::PAGE)] }
}

pub fn roll(st: &mut State, dir: ScrollDir) {
    let n = places(st).0.len();
    let s = shape(st, n);
    st.notch.widgets.player.roll.wheel(dir, n, s);
}

pub fn send(st: &mut State, to: &str) -> Vec<Msg> {
    let bus = voice(st).and(now(st)).map(|p| k::vstr(p, "busName").to_owned());
    vec![match bus {
        // A name on the bus has no "/" nor "~" to escape.
        Some(bus) => outputs::send(st, &[format!("/players/{bus}")], &bus, to),
        None => outputs::prefer(st, to, false),
    }]
}

pub fn play_pause(st: &State) -> Option<Msg> {
    let p = now(st)?;
    Some(run(&["player", k::vstr(p, "busName"), "play-pause"]))
}

/// How the line of the song is.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bead {
    line: f32,
    knob: f32,
    /// The part of the zone, from its end up, where a press goes there at once.
    own: f32,
}
impl Bead {
    fn now() -> Self {
        if super::frame::upright() { THIN } else { THICK }
    }
    fn zone(self) -> f32 {
        if self == THIN { size::MAIN } else { size::LEAST }
    }
}

/// The pointer over the zone of the song: all of it is dragged, and a press on
/// its line goes there.
pub fn pointer(st: &mut State, p: Pointer) -> Vec<Msg> {
    let Some(player) = now(st) else { return Vec::new() };
    let bus = k::vstr(player, "busName").to_owned();
    let length = player["length"].as_f64().unwrap_or(0.0);
    if player["canSeek"] != true || length <= 0.0 {
        return Vec::new();
    }
    let bead = Bead::now();
    let scale = p.h / bead.zone();
    // The knob is whole at both ends: its middle is what is taken.
    let knob = bead.knob * scale;
    let at = ((p.x - knob / 2.0) / (p.w - knob).max(1.0)).clamp(0.0, 1.0);
    let m = &mut st.notch.widgets.player;
    match p.phase {
        PointerPhase::Down if p.button == 1 && p.y < p.h - bead.own * scale => m.down = Some(p.x),
        PointerPhase::Down if p.button == 1 => m.seek = Some((at, None)),
        PointerPhase::Move => match (&mut m.seek, m.down) {
            (Some((v, None)), _) => *v = at,
            (_, Some(from)) if (p.x - from).abs() >= DRAG * scale => m.seek = Some((at, None)),
            (_, Some(_)) => {}
            _ => m.over = true,
        },
        PointerPhase::Up => {
            m.down = None;
            if let Some((v, None)) = m.seek {
                m.seek = Some((v, Some(media::clock())));
                m.over = (0.0..p.w).contains(&p.x) && (0.0..p.h).contains(&p.y);
                let to = format!("{:.3}", f64::from(v) * length);
                return vec![run(&["player", &bus, "position", &to]), Msg::Arm(SOUGHT, 1200)];
            }
        }
        PointerPhase::Leave => m.over = false,
        PointerPhase::Scroll(dir) => {
            let now = Instant::now();
            if m.leapt.is_none_or(|t| now.duration_since(t) >= LEAP_EVERY) {
                m.leapt = Some(now);
                return leap(st, &bus, length, dir);
            }
        }
        _ => {}
    }
    Vec::new()
}

/// A few seconds on or back. A turn of the wheel is one seek: it waits for
/// the player as a drag does, and the next step starts from there.
fn leap(st: &mut State, bus: &str, length: f64, dir: ScrollDir) -> Vec<Msg> {
    let waiting = st.notch.widgets.player.seek.map(|(v, _)| f64::from(v) * length);
    let Some(at) = waiting.or_else(|| place(st, now(st)?).map(|(at, _)| at)) else { return Vec::new() };
    // Not into the next track.
    let to = (at + if dir == ScrollDir::Up { LEAP } else { -LEAP }).clamp(0.0, (length - 1.0).max(0.0));
    st.notch.widgets.player.seek = Some(((to / length) as f32, Some(media::clock())));
    vec![run(&["player", bus, "position", &format!("{to:.3}")]), Msg::Arm(SOUGHT, 1200)]
}

// ---------------------------------------------------------------- view

const NOTES: &str = "\u{e340}";
const REPEAT_ONCE: &str = "\u{e3f8}";
const HEART: &str = "\u{e2a8}";
const OPEN: &str = "\u{e5de}"; // arrow-square-out

/// How tall it is beside a bar that stands.
pub fn height(st: &State) -> f32 {
    2.0 * size::CARD_ROOMY + size::MAIN + if levels::has(st, levels::Level::Volume) { UNDER + size::MAIN } else { 0.0 }
}

/// Beside a bar that stands: one row, `wide` px with the air around it, and
/// the volume of everything under it.
pub fn row(st: &State, wide: f32) -> Element<Msg> {
    let now = now(st);
    let mut buttons = buttons(st, now);
    buttons.extend(others(st));
    let all = buttons.iter().map(|b| b.style.width.unwrap_or(0.0)).sum::<f32>() + size::BETWEEN * (buttons.len() - 1) as f32;
    // The face responds in a square as big as any other, and starts where the
    // ones of the notices do.
    let spill = (size::MAIN - COVER.0) / 2.0;
    let before = super::super::widgets_notes::FACES + size::CARD_AIR - size::CARD_ROOMY - spill;
    let face = cover(st, now, COVER).halign(Align::Center);
    let face = target(now, ui::row(vec![face.expand(true)])).valign(Align::Center).with(|s| {
        (s.width, s.height, s.margin.left) = (Some(size::MAIN), Some(size::MAIN), before);
        // The mark of the keyboard goes there, around the cover.
        s.radius = Radius::all(size::BOX_R);
    });
    let song = wide - 2.0 * size::CARD_ROOMY - before - size::MAIN - 2.0 * AIR + spill - all;
    let line = ui::row(vec![
        face,
        strip(st, now, song.max(0.0)).with(|s| s.margin.left = AIR - spill),
        ui::row(buttons).spacing(size::BETWEEN).nav(Nav::Grid("widgets-play".into())).with(|s| s.margin.left = AIR),
    ]);
    let line = line.transition(FACE).with(|s| s.height = Some(size::MAIN));
    p::card(size::CARD_ROOMY, UNDER, std::iter::once(line).chain(levels::one(st, levels::Level::Volume)).collect())
}

/// Under a bar on top: a card `wide` px wide, each thing in its line, with the
/// same air between them.
pub fn card(st: &State, wide: f32) -> Element<Msg> {
    let now = now(st);
    let inner = wide - 2.0 * size::CARD_ROOMY;
    // Around it there is room for the mark of the keyboard.
    let face = target(now, ui::row(vec![cover(st, now, BIG)])).halign(Align::Center).with(|s| {
        (s.padding, s.margin) = (ui::Edges::all(EDGE), ui::Edges::all(-EDGE));
        s.radius = Radius::all(BIG.1 + EDGE);
    });
    let mut top = vec![face];
    top.extend(others(st).map(|e| e.halign(Align::End).valign(Align::Center)));
    // They share the line as they do beside the bar.
    let buttons = buttons(st, now);
    let gaps = size::BETWEEN * (buttons.len() - 1) as f32;
    let (each, main) = ((inner - gaps) / (buttons.len() as f32 + 0.4), Some("widgets-play"));
    let buttons = buttons.into_iter().map(|b| {
        let part = if b.key.as_deref() == main { 1.4 } else { 1.0 };
        b.with(|s| s.width = Some(ui::within(each * part)))
    });
    let buttons = ui::row(vec![ui::row(buttons.collect()).spacing(size::BETWEEN).halign(Align::Center).expand(true)]);
    let parts = vec![
        ui::overlay(top),
        words(st, now, inner),
        song(st, now, THICK).unwrap_or_else(ui::spacer).expand(false).with(|s| s.height = Some(THICK.zone())),
        buttons.nav(Nav::Grid("widgets-play".into())),
    ];
    let mut all = Vec::new();
    for e in parts.into_iter().chain(levels::one(st, levels::Level::Volume)) {
        if !all.is_empty() {
            all.push(ui::spacer());
        }
        all.push(e);
    }
    p::card(size::CARD_ROOMY, 0.0, vec![ui::column(all).transition(FACE).expand(true)])
}

/// What there is to press: the player's, or what wakes one, and where it
/// sounds. They are all always there, so none of them moves.
fn buttons(st: &State, p: Option<&Value>) -> Vec<Element<Msg>> {
    let mut all = p.map_or_else(|| wake(st), controls);
    all.push(output_button(st));
    all
}

/// The picture of the song, `size` with those corners.
fn cover(st: &State, p: Option<&Value>, (size, corner): (f32, f32)) -> Element<Msg> {
    let round = |s: &mut Style| {
        (s.width, s.height) = (Some(size), Some(size));
        s.radius = Radius::all(corner);
    };
    let mut layers = vec![match st.notch.widgets.player.art.clone().filter(|_| p.is_some()) {
        Some(art) => ui::canvas(gen(("cover", &art.key)), move |w, _| draw::tile(&art.cover, w, w as f32 * corner / size)),
        None => ui::row(vec![k::glyph(NOTES, (size * 0.46).round().min(36.0)).expand(true)]).with(|s| {
            s.radius = Radius::all(corner);
            s.background = Some(k::common());
            s.color = Some(p::dim());
        }),
    }];
    let on = k::lit("notch/player/cover", p.is_some() && st.notch.widgets.player.hover);
    if on > 0.0 {
        layers.push(ui::row(vec![k::glyph(OPEN, if size > size::MAIN { 24.0 } else { 18.0 }).expand(true)]).with(|s| {
            s.radius = Radius::all(corner);
            s.background = Some(Color::rgba(0, 0, 0, 140));
            s.color = Some(Color::rgb(255, 255, 255));
            s.raw_color = true;
            s.opacity = on;
        }));
    }
    ui::overlay(layers).valign(Align::Center).with(round)
}
/// `e`, with the cover in it: a click brings its application.
fn target(p: Option<&Value>, e: Element<Msg>) -> Element<Msg> {
    let Some(p) = p else { return e };
    let raise = Msg::Many(vec![run(&["player", k::vstr(p, "busName"), "raise"]), Msg::Close(super::NOTCH)]);
    e.on_hover(|on| act(Act::Cover(on))).on_click(raise).key("widgets-cover").tooltip(identity(p))
}

/// The title and what goes with it; without a song, the application a click
/// opens.
fn said<'a>(st: &'a State, p: Option<&'a Value>) -> (&'a str, &'a str) {
    match p {
        Some(p) => names(p),
        None => (tr("Nada sonando", "Nothing playing"), k::vstr(&st.topic("media")["app"], "name")),
    }
}
/// The second of them, and in its place the clock while the pointer is on the
/// line: one gone before the other.
fn second(st: &State, p: Option<&Value>, artist: &str) -> (String, f32) {
    let t = grown(st, p);
    match p.and_then(|p| reading(st, p)) {
        Some(says) if t >= 0.5 => (says, 2.0 * t - 1.0),
        Some(_) => (artist.to_owned(), 1.0 - 2.0 * t),
        None => (artist.to_owned(), 1.0),
    }
}
fn title(text: &str) -> Element<Msg> {
    k::label(text, size::NAME, FontWeight::Bold).with(|s| s.color = Some(k::text()))
}
fn under(text: String, seen: f32) -> Element<Msg> {
    k::label(text, size::SMALL, FontWeight::Normal).with(|s| (s.color, s.opacity) = (Some(p::dim()), seen))
}

/// Title and artist in `wide` px, a line each. They are only read.
fn words(st: &State, p: Option<&Value>, wide: f32) -> Element<Msg> {
    let (name, artist) = said(st, p);
    let (text, seen) = second(st, p, artist);
    let line = |e: Element<Msg>| e.halign(Align::Center).with(|s| s.max_width = Some(wide));
    let (long, name_e) = settings::natural_width(title(name));
    // The second one keeps its place when it has nothing to say.
    let text = if text.is_empty() { " ".into() } else { text };
    let e = ui::column(vec![line(name_e), line(under(text, seen))]).transition(WORDS).with(|s| s.width = Some(wide));
    if long > wide { e.tooltip(name) } else { e }
}

/// The song in one line over how far it is, `wide` px: all of it is the slider.
fn strip(st: &State, p: Option<&Value>, wide: f32) -> Element<Msg> {
    let (name, artist) = said(st, p);
    let (text, seen) = second(st, p, artist);
    let ((own, name_e), (other, text)) = (settings::natural_width(title(name)), settings::natural_width(under(text, seen)));
    // The title is whole while the other one keeps something.
    let least = if other > 0.0 { k::GAP + other.min((wide * 0.3).floor()) } else { 0.0 };
    let first = own.min((wide - least).max(0.0));
    let rest = (wide - first - k::GAP).max(0.0);
    let words = ui::row(vec![
        name_e.valign(Align::Center).with(|s| s.max_width = Some(first)),
        text.valign(Align::Center).with(|s| (s.max_width, s.margin.top) = (Some(rest), 1.0)),
    ]);
    let words = words.spacing(k::GAP).transition(WORDS);
    let Some(song) = song(st, p, THIN) else {
        let e = ui::row(vec![words]).valign(Align::Center).with(|s| s.width = Some(wide));
        return if own > first { e.tooltip(name) } else { e };
    };
    // The canvas takes the whole zone and the name goes over it.
    let words = words.valign(Align::Start).with(|s| s.margin.top = NAMED).untouched();
    let e = ui::overlay(vec![song, words]).with(|s| (s.width, s.height) = (Some(wide), Some(size::MAIN)));
    if own > first { e.tooltip(name) } else { e }
}
/// Where the name starts in that zone, and the middle of its line.
const NAMED: f32 = 6.0;
const LINED: f32 = 35.0;

/// How much the line of the song shows that it can be taken: 0..=1.
fn grown(st: &State, p: Option<&Value>) -> f32 {
    let m = &st.notch.widgets.player;
    let on = p.is_some_and(|p| p["canSeek"] == true) && (m.over || matches!(m.seek, Some((_, None))));
    ui::tween::value("notch/player/line", f32::from(u8::from(on)), 160)
}

/// "1:37 / 4:14", where it is or where it is being taken.
fn reading(st: &State, p: &Value) -> Option<String> {
    let length = p["length"].as_f64().filter(|l| *l > 0.0)?;
    let at = st.notch.widgets.player.seek.map(|(v, _)| f64::from(v) * length).or_else(|| place(st, p).map(|(at, _)| at))?;
    Some(format!("{} / {}", clock(at), clock(length)))
}

/// How far the song is, painted over its zone, which takes the pointer. None:
/// nobody says.
fn song(st: &State, p: Option<&Value>, bead: Bead) -> Option<Element<Msg>> {
    let p = p?;
    let value = st.notch.widgets.player.seek.map(|(v, _)| v).or_else(|| fraction(st, p))?;
    let grown = grown(st, Some(p));
    let able = p["canSeek"] == true;
    let glass = crate::theme::is_glass();
    let ink = match glass {
        true => draw::Ink { done: crate::theme::notch_gel(), rest: crate::theme::notch_track(false).0, mark: Color::rgb(255, 255, 255) },
        false => draw::Ink { done: p::dim(), rest: p::raised(), mark: p::dim_raised().mix(k::text(), 1.0 - grown) },
    };
    let (steps, grow) = ((value * 4000.0).round() as u32, (grown * 20.0).round() as u32);
    let e = ui::canvas(gen(("song", steps, grow, able, bead == THIN, ink)), move |w, h| {
        let scale = h as f32 / bead.zone();
        let y = if bead == THIN { LINED * scale } else { h as f32 / 2.0 };
        let knob = if able { bead.knob + 2.0 * grow as f32 / 20.0 } else { 0.0 };
        if glass {
            return song_on_glass((w, h), y, (bead.line * scale, knob * scale, bead.knob * scale), steps as f32 / 4000.0, ink, scale);
        }
        paint_song((w, h), y, (bead.line * scale, knob * scale, bead.knob * scale), steps as f32 / 4000.0, ink)
    });
    let e = e.with(|s| {
        s.height = Some(bead.zone());
        // On glass it is not a mark of one ink: its capsule is white over anything.
        if !glass {
            (s.color, s.raw_color) = (Some(k::text()), true);
        } else {
            s.margin = ui::Edges::vh(0.0, -SHADED);
        }
    });
    if !able {
        return Some(e);
    }
    // The pointer is told from the line, and not from the room of the shade.
    let e = if glass { ui::overlay(vec![e.untouched(), ui::spacer()]).expand(true).with(|s| s.height = Some(bead.zone())) } else { e };
    Some(e.key("widgets-seek").nav(Nav::Level(value)).cursor(ui::Cursor::Pointer).on_pointer(|p| act(Act::Seek(p))))
}

/// Out of the line at each side, for the shade of its capsule on glass: it was cut at the end of a song.
const SHADED: f32 = 8.0;
/// The same on glass, as any other slider: a track, what is over in the accent and a white capsule.
fn song_on_glass((w, h): (u32, u32), y: f32, (thick, knob, room): (f32, f32, f32), value: f32, ink: draw::Ink, scale: f32) -> Option<tiny_skia::Pixmap> {
    use crate::ui::glass::piece::{self, Cast, Look, Piece};
    let mut pm = tiny_skia::Pixmap::new(w, h)?;
    let air = SHADED * scale;
    let (light, long) = (crate::theme::is_light(), w as f32 - 2.0 * air);
    let at = room / 2.0 + (long - room) * value.clamp(0.0, 1.0);
    // (Its track is of the side of its place, as the one of a level.)
    let turn = f32::from(u8::from(crate::ui::glass::ink::turned_here()));
    for (to, c) in [(long, ink.rest), (at.max(thick), ink.done)] {
        piece::on(&mut pm, &Piece { turn, ..Piece::new(ui::RectF::new(air, y - thick / 2.0, to, thick), Radius::all(thick / 2.0), Look::of(Cast::Groove, c, light), scale) });
    }
    if knob > 0.0 {
        let wide = knob * 1.5;
        let x = (at - wide / 2.0).clamp(0.0, long - wide);
        piece::on(&mut pm, &Piece::new(ui::RectF::new(air + x, y - knob / 2.0, wide, knob), Radius::all(knob / 2.0), Look::knob(light), scale));
    }
    Some(pm)
}

/// The line of a song at the height `y`: what is over, the knob with air at its
/// sides, and the rest. Its middle goes from half of `room` to the same of the
/// other end.
fn paint_song((w, h): (u32, u32), y: f32, (thick, knob, room): (f32, f32, f32), value: f32, ink: draw::Ink) -> Option<tiny_skia::Pixmap> {
    use tiny_skia::{FillRule, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};
    let mut pm = Pixmap::new(w, h)?;
    let paint = |c: Color| {
        let mut p = Paint { anti_alias: true, ..Default::default() };
        p.set_color_rgba8(c.r, c.g, c.b, c.a);
        p
    };
    let long = w as f32;
    let at = room / 2.0 + (long - room) * value.clamp(0.0, 1.0);
    let clear = if knob > 0.0 { room * 0.72 } else { 0.0 };
    for (from, to, c) in [(0.0, at - clear, ink.done), (at + clear, long, ink.rest)] {
        let (from, to) = (from + thick / 2.0, to - thick / 2.0);
        if to <= from {
            continue;
        }
        let mut p = PathBuilder::new();
        p.move_to(from, y);
        p.line_to(to, y);
        let stroke = Stroke { width: thick, line_cap: LineCap::Round, ..Default::default() };
        pm.stroke_path(&p.finish()?, &paint(c), &stroke, Transform::identity(), None);
    }
    if knob > 0.0 {
        pm.fill_path(&PathBuilder::from_circle(at, y, knob / 2.0)?, &paint(ink.mark), FillRule::Winding, Transform::identity(), None);
    }
    Some(pm)
}

/// A button of the row; None = the player can't.
fn button(face: Element<Msg>, is: Is, msg: Option<Msg>, tip: &str) -> Element<Msg> {
    let is = if msg.is_some() { is } else { Is::Unable };
    p::faced(Over::Card, is, face, msg.unwrap_or(act(Act::Nothing))).tooltip(tip)
}
fn step(icon: &str, msg: Option<Msg>, tip: &str) -> Element<Msg> {
    match msg {
        Some(msg) => p::lesser(Over::Card, icon, msg).tooltip(tip),
        None => button(k::glyph(icon, size::ICON), Is::Plain, None, tip),
    }
}

/// The one of the middle.
fn play(playing: bool, msg: Option<Msg>, tip: &str) -> Element<Msg> {
    let face = k::either("notch/play-icon", playing, (k::g::PAUSE, k::g::PLAY), size::TILE_ICON);
    button(face, Is::Main, msg, tip).key("widgets-play").with(|s| s.width = Some(PLAY))
}

fn app_icon(p: &Value, size: f32) -> Element<Msg> {
    match p["appIcon"].as_str() {
        Some(path) => ui::icon(path, size),
        None => k::glyph(k::g::APP_WINDOW, size * 0.8),
    }
}

fn identity(p: &Value) -> &str {
    Some(k::vstr(p, "identity")).filter(|i| !i.is_empty()).unwrap_or(k::vstr(p, "name"))
}

/// Title and artist, or the application of what has none; what the service
/// says it does not know is left out.
fn names(p: &Value) -> (&str, &str) {
    let app = identity(p);
    let title = Some(k::vstr(p, "title")).filter(|t| *t != "Unknown title" && !t.is_empty());
    let artist = Some(k::vstr(p, "artist")).filter(|a| *a != "Unknown artist" && !a.is_empty());
    match title {
        Some(title) => (title, artist.unwrap_or(app)),
        None => (app, artist.unwrap_or("")),
    }
}

fn play_name(playing: bool) -> &'static str {
    if playing { tr("Pausar", "Pause") } else { tr("Reproducir", "Play") }
}

fn controls(p: &Value) -> Vec<Element<Msg>> {
    let bus = k::vstr(p, "busName");
    let cmd = |word: &str| run(&["player", bus, word]);
    let able = |key: &str, word: &str| (p[key] == true).then(|| cmd(word));
    let on = playing(p);
    // An ad, a station that is still loading.
    let can = on || p["canPlay"] != false;
    around(able("canPrev", "prev"), play(on, can.then(|| cmd("play-pause")), play_name(on)), able("canNext", "next"))
}
fn around(prev: Option<Msg>, play: Element<Msg>, next: Option<Msg>) -> Vec<Element<Msg>> {
    vec![step(k::g::PREV, prev, tr("Anterior", "Previous")).key("widgets-prev"), play, step(k::g::NEXT, next, tr("Siguiente", "Next")).key("widgets-next")]
}

/// What a click on the player nobody opened does: the preferred one comes.
fn wake(st: &State) -> Vec<Element<Msg>> {
    let app = &st.topic("media")["app"];
    let open = app["id"].as_str().map(|id| Msg::Many(vec![run(&["apps", "launch", id]), Msg::Close(super::NOTCH)]));
    let tip = if open.is_some() { k::vstr(app, "name") } else { play_name(false) };
    around(None, play(false, open, tip), None)
}

/// Where it sounds, which opens the rest: always there.
fn output_button(st: &State) -> Element<Msg> {
    let device = outputs::sounds_on(st, voice(st).unwrap_or(&Value::Null));
    let open = st.notch.widgets.detail == Some(Detail::Output);
    let name = Some(k::vstr(device, "description")).filter(|n| !n.is_empty()).unwrap_or(tr("Salida", "Output"));
    detail_button("notch/player/outputs", outputs::icon(device), open, Detail::Output, name).key("widgets-output")
}
/// The other players, if there are.
fn others(st: &State) -> Option<Element<Msg>> {
    let open = st.notch.widgets.detail == Some(Detail::Players);
    (count(st) > 1).then(|| detail_button("notch/player/others", k::g::CARET_DOWN, open, Detail::Players, tr("Reproductores", "Players")).key("widgets-players"))
}
/// A button that opens something in the place of the notifications.
fn detail_button(key: &str, icon: &str, open: bool, to: Detail, tip: &str) -> Element<Msg> {
    let is = Is::on(key, open);
    let Is::On(t) = is else { unreachable!() };
    let face = k::glyph(icon, size::ICON).with(|s| (s.color, s.raw_color) = (Some(p::on_glyph().mix(crate::theme::readable_text(p::dim_raised()), t)), true));
    button(face, is, Some(act(Act::Detail(Some(to)))), tip)
}

// ---------------------------------------------------------------- its details

/// Where it sounds and how loud, with what else the player can do.
pub fn output(st: &State) -> Element<Msg> {
    let more = now(st).map(extras).unwrap_or_default();
    let head = back(tr("Salida", "Output"), more);
    let (choices, at) = places(st);
    let mut out = Vec::new();
    if choices.is_empty() {
        out.push(super::nothing(tr("Sin salidas", "No outputs")).expand(true));
    } else {
        let s = shape(st, choices.len());
        let mut roll = st.notch.widgets.player.roll;
        roll.sel = at.unwrap_or(0);
        let list = roll.view("notch/widgets/outputs", choices.len(), s, Color::TRANSPARENT, |d| act(Act::Roll(d)), |i, _| {
            let c = &choices[i];
            let pale = |e: Element<Msg>| e.with(|s| s.opacity = c.pale());
            let parts = [pale(p::row_icon(c.icon)), pale(p::row_name(&c.name))].into_iter().chain(c.end(st)).collect();
            let msg = if c.is == outputs::Is::Coming { Msg::Many(Vec::new()) } else { act(Act::Output(c.to.clone())) };
            let is = Is::chosen(&format!("notch/widgets/output-{}", c.to), at == Some(i));
            p::row(Over::Card, is, size::MAIN, parts, msg).key(format!("widgets-output-{i}"))
        });
        out.push(list);
    }
    out.extend(levels::one(st, levels::Level::Player).map(|e| e.with(|s| s.margin.top = size::BETWEEN)));
    leaf(head, ui::column(out))
}

/// Like, shuffle and repeat, if the player has them.
fn extras(p: &Value) -> Vec<Element<Msg>> {
    let cmd = |word: &str| run(&["player", k::vstr(p, "busName"), word]);
    let mut row = Vec::new();
    if let Some(liked) = p["liked"].as_bool() {
        let (on, pink) = (k::lit("notch/player/like", liked), k::pink());
        let full = ui::canvas(gen(("heart", pink)), move |w, _| draw::heart(w, pink)).halign(Align::Center).valign(Align::Center);
        let face = ui::overlay(vec![
            k::glyph(HEART, size::ICON).with(|s| s.opacity = 1.0 - on),
            full.with(|s| (s.width, s.height, s.opacity) = (Some(size::ICON), Some(size::ICON), on)),
        ]);
        let tip = if liked { tr("Quitar de Me gusta", "Remove from liked") } else { tr("Me gusta", "Like") };
        row.push(p::faced(Over::Card, Is::Plain, face, cmd("like")).tooltip(tip));
    }
    if let Some(on) = p["shuffle"].as_bool() {
        row.push(p::button(Over::Card, Is::on("notch/player/shuffle", on), k::g::SHUFFLE, cmd("shuffle")).tooltip(tr("Aleatorio", "Shuffle")));
    }
    if let Some(mode) = p["loop"].as_str() {
        let (g, on, tip) = match mode {
            "Track" => (REPEAT_ONCE, true, tr("Repetir esta", "Repeat one")),
            "Playlist" => (k::g::REPEAT, true, tr("Repetir todo", "Repeat all")),
            _ => (k::g::REPEAT, false, tr("Repetir", "Repeat")),
        };
        row.push(p::button(Over::Card, Is::on("notch/player/loop", on), g, cmd("loop")).tooltip(tip));
    }
    row
}

/// The players that run: a click shows one.
pub fn players(st: &State) -> Element<Msg> {
    let here = now(st).map(|p| k::vstr(p, "busName"));
    let rows = k::items(&st.topic("media")["players"]).iter().map(|p| {
        let bus = k::vstr(p, "busName");
        let on = Some(bus) == here;
        let ink = if on { k::on_row() } else { k::text() };
        let (title, _) = names(p);
        let mut text = vec![k::label(identity(p), size::NAME, FontWeight::Bold)];
        if title != identity(p) {
            // (On glass its weight tells it from the name: a part of an ink reads less than it says.)
            text.push(k::label(title, size::SMALL, FontWeight::Normal).with(|s| s.opacity = if crate::theme::is_glass() { 1.0 } else { 0.8 }));
        }
        let icon = ui::row(vec![app_icon(p, 28.0).expand(true)]).with(|s| s.width = Some(28.0));
        let playing = playing(p);
        let face = k::either(&format!("notch/players/{bus}"), playing, (k::g::PAUSE, k::g::PLAY), 20.0);
        // The row in use is all of the accent: its button is a shade of it.
        let over = |a: f32| Style { background: Some(ink.alpha(a)), color: Some(ink), raw_color: true, ..Style::new() };
        let msg = (playing || p["canPlay"] != false).then(|| run(&["player", bus, "play-pause"]));
        let able = msg.is_some();
        let play = button(face, Is::Plain, msg, play_name(playing)).valign(Align::Center);
        let play = match (able, on) {
            (true, true) => play.with(|s| (s.background, s.color, s.raw_color) = (Some(ink.alpha(0.12)), Some(ink), true)).hover(over(0.22)).pressed(over(0.12)),
            _ => play,
        };
        let is = if on { Is::Chosen(1.0) } else { Is::Plain };
        p::row(Over::Card, is, size::MAIN + 2.0 * size::BETWEEN, vec![icon, ui::column(text).valign(Align::Center).expand(true), play], act(Act::Pick(bus.to_owned())))
            .key(format!("widgets-player-{bus}"))
            .with(|s| s.padding.right = size::BETWEEN)
    });
    let rows = ui::column(rows.collect()).rows().spacing(size::ROWS);
    leaf(back(tr("Reproductores", "Players"), Vec::new()), super::rolls("notch/widgets/players", rows))
}

#[cfg(test)]
impl Model {
    pub fn sought(&self) -> Option<f32> {
        self.seek.map(|(v, _)| v)
    }
}

/// Put a picture as the cover of the track (shots.rs).
#[cfg(test)]
pub fn test_art(st: &mut State, img: image::RgbaImage) {
    let key = format!("{:?}", img.get_pixel(0, 0));
    st.notch.widgets.player.art = Some(Arc::new(art::make(key, img)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn media(names: &[&str]) -> Value {
        let list: Vec<Value> = names
            .iter()
            .map(|n| {
                json!({"busName": format!("org.mpris.MediaPlayer2.{n}"), "name": n, "title": "T", "artist": "A",
                       "status": "Playing", "length": 200.0, "canSeek": true})
            })
            .collect();
        json!({"preferred": list.first().cloned().unwrap_or(json!({"busName": ""})), "players": list})
    }

    #[test]
    fn a_picked_player_stays_while_it_lives() {
        let mut st = crate::views::ShellApp::new().st;
        assert!(now(&st).is_none());
        st.topics.insert("media", media(&["a", "b"]));
        assert_eq!(now(&st).unwrap()["name"], "a");
        pick(&mut st, "org.mpris.MediaPlayer2.b".into());
        assert_eq!(now(&st).unwrap()["name"], "b");
        st.topics.insert("media", media(&["a"]));
        assert_eq!(now(&st).unwrap()["name"], "a");
        st.topics.insert("media", media(&[]));
        assert!(now(&st).is_none());
    }

    /// The two shapes of it, by their widest.
    fn both(st: &State) -> [(Element<Msg>, f32); 2] {
        let e = |e: Element<Msg>, wide: f32| (ui::column(vec![e]).with(|s| s.width = Some(wide)), wide);
        [e(row(st, 578.0), 578.0), e(card(st, 268.0), 268.0)]
    }

    /// The buttons are all there with a player, without one and with nothing
    /// to sound on, each where it always is.
    #[test]
    fn the_buttons_are_always_at_hand() {
        use super::super::shots;
        const ALL: [&str; 4] = ["widgets-prev", "widgets-play", "widgets-next", "widgets-output"];
        let places = |st: &State| both(st).map(|(e, wide)| ALL.map(|key| ui::locate(&e, wide, 358.0, key).unwrap()));
        let mut st = crate::views::ShellApp::new().st;
        st.topics.insert("volume", json!({"level": 40, "muted": false}));
        let empty = places(&st);
        assert!(empty.iter().flatten().all(|r| r.2 >= size::MAIN && r.3 == size::MAIN), "{empty:?}");
        st.topics.insert("audio_devices", shots::outputs());
        assert_eq!(places(&st), empty);
        // Alone, it is the output of everything.
        assert_eq!(self::places(&st).1, Some(0));
        super::super::show(&mut st, Some(Detail::Output));
        assert!(matches!(&send(&mut st, "lg")[..], [Msg::Run(w)] if w == &["sound", "output", "lg"]));
        assert_eq!(self::places(&st).1, Some(2));
        let mut app = shots::full(None);
        app.st.topics.get_mut("media").unwrap()["players"].as_array_mut().unwrap().truncate(1);
        assert_eq!(places(&app.st), empty);
        // Without a song it is what wakes the last player, or nothing.
        for (app, acts) in [(json!({"id": "x.desktop", "name": "X"}), true), (json!({}), false)] {
            st.topics.insert("media", json!({"preferred": {}, "players": [], "app": app}));
            let play = &buttons(&st, None)[1];
            assert_eq!((play.key.as_deref(), play.on_click.is_some()), (Some("widgets-play"), acts));
        }
    }

    /// The other players are a button of their own while there are some, and
    /// the name of the song is only read.
    #[test]
    fn more_players_are_a_button_of_their_own() {
        let mut st = crate::views::ShellApp::new().st;
        for (names, there) in [(&["a", "b"][..], true), (&["a"][..], false)] {
            st.topics.insert("media", media(names));
            for (e, wide) in both(&st) {
                let r = ui::locate(&e, wide, 358.0, "widgets-players");
                assert_eq!(r.is_some(), there);
                assert!(r.is_none_or(|r| r.2 == size::MAIN && r.3 == size::MAIN));
            }
        }
    }

    #[test]
    fn the_player_is_sent_to_a_device_and_says_so_at_once() {
        use super::super::shots;
        let mut app = shots::full(None);
        let st = &mut app.st;
        let all = |st: &State| places(st).0.into_iter().map(|c| c.to).collect::<Vec<_>>();
        assert_eq!(all(st), ["default", "ryzen", "pods", "lg"]);
        super::super::show(st, Some(Detail::Output));
        assert_eq!(st.notch.widgets.player.roll.sel, 2);
        let out = send(st, "lg");
        assert!(matches!(&out[0], Msg::Run(w) if w[1] == "app-output" && w[2].ends_with(".spotifast") && w[3] == "lg"), "{out:?}");
        let now = voice(st).unwrap();
        assert_eq!((places(st).1, k::vstr(outputs::sounds_on(st, now), "name")), (Some(3), "lg"));
        // Back with the system's.
        send(st, "default");
        let now = voice(st).unwrap();
        assert_eq!((places(st).1, k::vstr(outputs::sounds_on(st, now), "name")), (Some(0), "ryzen"));
        // Escape closes it; the ones that come and go do not.
        assert!(super::super::key(st, &crate::ui::KeyPress::Escape).is_some() && st.notch.widgets.detail.is_none());
        super::super::show(st, Some(Detail::Output));
        for left in [2, 1, 0] {
            st.topics.get_mut("audio_devices").unwrap()["sinks"].as_array_mut().unwrap().truncate(left);
            assert!(!devices(st).is_empty() && devices(st).is_empty() && st.notch.widgets.detail == Some(Detail::Output));
        }
        assert!(super::super::super::sound_tests::says(&output(st), tr("Sin salidas", "No outputs")));
    }

    /// One output is listed once, without the default one that is the same,
    /// and the paired headphones that are not connected come after it.
    #[test]
    fn with_a_single_output_the_list_opens_too() {
        use super::super::shots;
        use outputs::Is;
        let mut app = shots::full(None);
        let st = &mut app.st;
        let mut one = shots::outputs();
        one["sinks"].as_array_mut().unwrap().truncate(1);
        one["players"][shots::BUS] = json!({"output": null, "sink": "ryzen"});
        st.topics.insert("audio_devices", one);
        st.topics.insert("bluetooth", json!({"available": true, "powered": true, "devices": []}));
        let list = |st: &State| outputs::choices(st).into_iter().map(|c| (c.to, c.is)).collect::<Vec<_>>();
        assert_eq!(list(st), [("ryzen".into(), Is::Here)]);
        assert_eq!(outputs::chosen(voice(st).unwrap(), &outputs::choices(st)), 0);
        super::super::show(st, Some(Detail::Output));
        let shown = |st: &State, what: &str| super::super::super::sound_tests::says(&output(st), what);
        assert!(shown(st, tr("Bocinas", "Speakers")) && !shown(st, tr("Predeterminada", "Default")));
        let device = |connected: bool| json!({"address": "AA:01", "name": "WH-1000XM6", "icon": "audio-headset", "paired": true, "connected": connected});
        let mouse = json!({"address": "AA:02", "name": "MX", "icon": "input-mouse", "paired": true, "connected": false});
        let new = json!({"address": "AA:03", "name": "JBL", "icon": "audio-card", "paired": false, "connected": false});
        let mut b = json!({"available": true, "powered": true, "devices": [device(false), mouse, new]});
        st.topics.insert("bluetooth", b.clone());
        assert!(!devices(st).is_empty(), "the list grows");
        let away = "bluetooth:AA:01".to_owned();
        assert_eq!(list(st), [("ryzen".into(), Is::Here), (away.clone(), Is::Away)]);
        // A click connects it for this player alone, which is still where it was.
        let out = send(st, &away);
        assert!(matches!(&out[0], Msg::Run(w) if w[..2] == ["sound", "app-output"] && w[2] == shots::BUS && w[3] == away), "{out:?}");
        assert_eq!(voice(st).unwrap()["sink"], "ryzen");
        (b["busy"], b["doing"]) = (json!("AA:01"), json!("connect"));
        st.topics.insert("bluetooth", b.clone());
        assert!(list(st)[1].1 == Is::Coming && outputs::coming(st));
        assert!(!outputs::topic(st, "bluetooth").is_empty(), "the arrows turn");
        // It fails: it can be tried again.
        (b["busy"], b["doing"], b["error"]) = (Value::Null, Value::Null, json!({"address": "AA:01", "code": "page_timeout"}));
        st.topics.insert("bluetooth", b.clone());
        assert!(list(st)[1].1 == Is::Failed && !outputs::coming(st) && shown(st, tr("No responde", "Not responding")));
        (b["error"], b["devices"][0]) = (Value::Null, device(true));
        st.topics.insert("bluetooth", b.clone());
        assert_eq!(list(st).len(), 1);
        // It is here: one of the outputs, and now there is a default one.
        let sinks = st.topics.get_mut("audio_devices").unwrap()["sinks"].as_array_mut().unwrap();
        sinks.push(json!({"name": "bluez_output.AA_01.1", "description": "WH-1000XM6", "kind": "headphones", "bluetooth": true}));
        assert_eq!(list(st).into_iter().map(|c| c.0).collect::<Vec<_>>(), ["default", "ryzen", "bluez_output.AA_01.1"]);
        // With the radio off none can be connected.
        (b["powered"], b["devices"][0]) = (json!(false), device(false));
        st.topics.insert("bluetooth", b);
        assert_eq!(list(st).len(), 3);
    }

    /// The two ports of a card are to choose from, but they are one output.
    #[test]
    fn two_ports_of_a_card_can_be_chosen() {
        use super::super::shots;
        let mut app = shots::full(None);
        let st = &mut app.st;
        let port = |id: &str, name: &str, kind: &str| json!({"name": id, "description": name, "kind": kind});
        st.topics.insert("audio_devices", json!({"available": true, "default_sink": "card#speaker", "default_source": "mic", "sources": [],
            "sinks": [port("card#speaker", "Speakers", "speaker"), port("card#jack", "Headphones", "headphones")],
            "apps": [{"index": 1, "app": "Zen", "output": null, "sink": "card#speaker"}],
            "players": {shots::BUS: {"output": null, "sink": "card#speaker"}}}));
        let at = |st: &State| outputs::chosen(voice(st).unwrap(), &outputs::choices(st));
        assert_eq!(outputs::choices(st).into_iter().map(|c| c.to).collect::<Vec<_>>(), ["card#speaker", "card#jack"]);
        assert_eq!(at(st), 0);
        let out = send(st, "card#jack");
        assert!(matches!(&out[0], Msg::Run(w) if w[3] == "card#jack"), "{out:?}");
        // Everything on that card goes with it.
        let a = st.topic("audio_devices");
        assert_eq!((at(st), &a["default_sink"], &a["apps"][0]["sink"]), (1, &json!("card#jack"), &json!("card#jack")));
        assert_eq!(outputs::all(st).1, Some(1));
        outputs::prefer(st, "card#speaker", false);
        assert_eq!((at(st), outputs::all(st).1), (0, Some(0)));
    }

    /// The shade of its capsule goes to nothing at both ends of the line, and is not cut.
    #[test]
    fn the_knob_of_a_song_has_its_shade_at_its_ends() {
        let ink = draw::Ink { done: Color::hex(0x9caac0), rest: Color::hex(0xffffff).alpha(0.2), mark: Color::hex(0xffffff) };
        for (scale, value) in [(1.0f32, 0.0), (1.0, 1.0), (1.25, 1.0), (2.0, 0.0)] {
            let size = ((160.0 * scale) as u32, (THICK.zone() * scale) as u32);
            let pm = song_on_glass(size, size.1 as f32 / 2.0, (THICK.line * scale, THICK.knob * scale, THICK.knob * scale), value, ink, scale).unwrap();
            let seen = |x: u32| (0..size.1).map(|y| pm.pixel(x, y).unwrap().alpha()).max().unwrap();
            assert!(seen(0) <= 3 && seen(size.0 - 1) <= 3, "{scale} {value}: {} {}", seen(0), seen(size.0 - 1));
            assert!((0..size.0).any(|x| seen(x) == 255));
        }
    }

    /// Beside a bar all of the zone is dragged, the name too; a press alone
    /// only goes there on the line, the lower half.
    #[test]
    fn a_drag_on_the_line_seeks_when_it_ends() {
        let mut st = crate::views::ShellApp::new().st;
        st.topics.insert("media", media(&["a"]));
        // Twice as big, with room for its knob: 400 px of way.
        let (wide, knob) = (400.0 + THICK.knob, THICK.knob / 2.0);
        let at = |phase, x: f32, y: f32| Pointer { phase, x: (x + knob) * 2.0, y: y * 2.0, w: wide * 2.0, h: 2.0 * THICK.zone(), button: 1, mods: 0 };
        let sought = |st: &State| st.notch.widgets.player.sought().map(|v| (v * 1000.0).round() / 1000.0);
        assert!(pointer(&mut st, at(PointerPhase::Down, 40.0, 9.0)).is_empty());
        assert_eq!(sought(&st), Some(0.1));
        // It follows the pointer out of the line, and stops at its ends.
        assert!(pointer(&mut st, at(PointerPhase::Move, 900.0, 90.0)).is_empty());
        assert_eq!(sought(&st), Some(1.0));
        assert!(pointer(&mut st, at(PointerPhase::Move, 200.0, 9.0)).is_empty());
        let out = pointer(&mut st, at(PointerPhase::Up, 200.0, 9.0));
        assert!(matches!(&out[0], Msg::Run(w) if w == &["player", "org.mpris.MediaPlayer2.a", "position", "100.000"]), "{out:?}");
        assert!(st.notch.widgets.player.over);
        // One that can't seek keeps still.
        let mut still = media(&["a"]);
        still["preferred"]["canSeek"] = json!(false);
        (still["players"][0]["canSeek"], st.notch.widgets.player.seek) = (json!(false), None);
        st.topics.insert("media", still);
        pointer(&mut st, at(PointerPhase::Down, 40.0, 9.0));
        assert_eq!(sought(&st), None);
    }

    /// The zone of the row: over the line there is the name.
    #[test]
    fn a_press_on_the_name_seeks_only_if_it_is_dragged() {
        let mut st = crate::views::ShellApp::new().st;
        st.topics.insert("media", media(&["a"]));
        super::super::tests::beside(&mut st, |st| {
            let at = |phase, x: f32, y: f32| Pointer { phase, x: x + THIN.knob / 2.0, y, w: 250.0 + THIN.knob, h: THIN.zone(), button: 1, mods: 0 };
            for p in [at(PointerPhase::Down, 50.0, 10.0), at(PointerPhase::Move, 52.0, 10.0), at(PointerPhase::Up, 52.0, 10.0)] {
                assert!(pointer(st, p).is_empty() && st.notch.widgets.player.sought().is_none());
            }
            pointer(st, at(PointerPhase::Down, 50.0, 10.0));
            pointer(st, at(PointerPhase::Move, 125.0, 10.0));
            assert_eq!(st.notch.widgets.player.sought(), Some(0.5));
            assert!(matches!(&pointer(st, at(PointerPhase::Up, 125.0, 10.0))[0], Msg::Run(w) if w[3] == "100.000"));
            // On the line it goes there at once.
            pointer(st, at(PointerPhase::Down, 25.0, 36.0));
            assert_eq!(st.notch.widgets.player.sought(), Some(0.1));
            assert!(!pointer(st, at(PointerPhase::Up, 25.0, 36.0)).is_empty());
        });
    }

    /// A long title is cut in its line, in the card and in the row: nothing
    /// goes over the cover nor the buttons, which are where they were.
    #[test]
    fn a_long_title_stays_in_its_place() {
        let mut st = crate::views::ShellApp::new().st;
        st.topics.insert("volume", json!({"level": 40, "muted": false}));
        let mut seen: Vec<Vec<(f32, f32, f32, f32)>> = Vec::new();
        for title in ["Faint", "Luz de medianoche", &"Una canción muy larga ".repeat(6), &"W".repeat(60)] {
            let mut m = media(&["a", "b"]);
            for p in ["/preferred", "/players/0"] {
                let p = m.pointer_mut(p).unwrap();
                (p["title"], p["artist"]) = (json!(title), json!("Un artista de nombre larguísimo y otros más"));
            }
            st.topics.insert("media", m);
            st.topics.insert("media_positions", json!({"org.mpris.MediaPlayer2.a": {"exact": 60.0, "at": media::clock(), "playing": false, "rate": 1.0, "length": 200.0}}));
            let mut all = Vec::new();
            for (e, wide) in both(&st) {
                let at = |k: &str| ui::locate(&e, wide, 358.0, k).unwrap_or_else(|| panic!("{k}"));
                let (cover, seek, play, out) = (at("widgets-cover"), at("widgets-seek"), at("widgets-play"), at("widgets-output"));
                let inside: (f32, f32) = if wide > 400.0 {
                    assert!(cover.0 + cover.2 <= seek.0 && seek.0 + seek.2 <= play.0 - size::MAIN, "{cover:?} {seek:?} {play:?}");
                    (seek.0, seek.0 + seek.2)
                } else {
                    let middle = |r: (f32, f32, f32, f32)| r.0 + r.2 / 2.0;
                    assert!((middle(cover) - wide / 2.0).abs() < 1.0 && cover.1 + cover.3 < seek.1 && seek.1 + seek.3 <= play.1, "{cover:?} {seek:?} {play:?}");
                    (size::CARD_ROOMY, wide - size::CARD_ROOMY)
                };
                for (text, r) in ui::texts(&e, wide, 358.0).into_iter().filter(|(t, _)| t.chars().count() > 4) {
                    assert!(r.0 >= inside.0 - 0.5 && r.0 + r.2 <= inside.1 + 0.5, "{text}: {r:?} in {inside:?}");
                }
                all.extend([cover, seek, play, out]);
            }
            seen.push(all);
        }
        assert!(seen.windows(2).all(|s| s[0] == s[1]), "{seen:?}");
    }

    #[test]
    fn the_wheel_moves_a_few_seconds_from_where_it_goes() {
        let mut st = crate::views::ShellApp::new().st;
        st.topics.insert("media", media(&["a"]));
        let bus = "org.mpris.MediaPlayer2.a";
        st.topics.insert("media_positions", json!({bus: {"exact": 60.0, "at": media::clock(), "playing": false, "rate": 1.0, "length": 200.0}}));
        let mut turn = |dir| match &leap(&mut st, bus, 200.0, dir)[0] {
            Msg::Run(w) => w[3].clone(),
            m => panic!("{m:?}"),
        };
        assert_eq!([turn(ScrollDir::Up), turn(ScrollDir::Up), turn(ScrollDir::Down)], ["65.000", "70.000", "65.000"]);
        assert_eq!((0..40).map(|_| turn(ScrollDir::Up)).last().unwrap(), "199.000");
    }

    #[test]
    fn the_clock_turns_on_time() {
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(61.9), "1:01");
        assert_eq!(clock(3725.0), "1:02:05");
        assert_eq!(until_tick(10.0), 1008);
        assert_eq!(until_tick(10.4), 608);
        assert_eq!(until_tick(10.9), 108);
    }
}
