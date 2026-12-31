//! The pieces of the top bar, the islands they are in and the closed notch.
//! The side bar (`side.rs`) is made of the same pieces, standing up.

use serde_json::Value;
use std::time::{Duration, Instant};

use super::super::battery::Battery;
use super::super::{bar as aylur, BarPos, Msg, State};
use super::kit::{self as k, g, ic};
use super::frame::{Hang, Takes};
use super::union::{self, Part as Span};
use super::{bar_icon, bar_live, bar_tray, bar_vpn, bar_ws, contour, frame, page, pieces as p, pop, pop_claude, pop_updates, side, sky, Act as Notch, Page, Pop, BAR};
use crate::settings::{self as cfg, tr};
use crate::theme;
use crate::ui::{self, tween, Align, Color, Direction, Edges, Element, Font, FontWeight, Radius, Screen, ScrollDir, Side, Style};

/// Height of a pill and gap between two.
pub const PILL: f32 = 36.0;
pub const GAP: f32 = 4.0;
/// The closed notch with nothing going on.
pub const CLOSED: (f32, f32) = (300.0, super::ZONE);

/// The rounds of the closed notch: the avatar or the cover, the bell.
pub(super) const ROUND: f32 = 24.0;
/// What the bell and its line take, with their gaps: without a face the name stays centered.
const FACELESS: f32 = ROUND + 18.0;
/// The avatar on the launcher: the pill is the ring around it.
const PHOTO: f32 = PILL - 6.0;
pub const CLOSED_KEY: &str = "notch-closed";
/// What the closed notch spends around its center: a round on each side,
/// their separators, the gaps and the padding.
const SIDES: f32 = CLOSED.0 - CENTER;
/// Its center: who is logged in or the title, and with the player's buttons.
const CENTER: f32 = 200.0;
const CENTER_MEDIA: f32 = 292.0;
/// Its previous, pause and next buttons.
pub(super) const BUTTON: f32 = 28.0;
/// The icon in it.
pub(super) const MARK: f32 = 13.0;
/// Pills and hovers change color in this time.
const COLOR_MS: u32 = 160;
/// A paused track stays this long.
const PAUSED_MS: u64 = 20_000;
/// The wheel changes one track at a time.
const TRACK_EVERY: Duration = Duration::from_millis(350);

#[derive(Default)]
pub struct Model {
    pub ws: bar_ws::Model,
    /// The pill under the pointer, and the monitor of its bar.
    hover: Option<(&'static str, String)>,
    /// The monitor of the closed notch whose player the pointer reached.
    over: Option<String>,
    /// The track was paused a moment ago.
    paused: bool,
    playing: bool,
    track_at: Option<Instant>,
    /// The second hand of an activity is armed.
    ticking: bool,
    /// The last track, also once its player is gone.
    last: Option<Value>,
    title: k::Swap,
    cover: k::Swap,
    /// The side of the bar the pointer is on (the one of the `end`) and its
    /// monitor, and the piece it got to.
    inside: Option<(bool, String)>,
    near: Option<&'static str>,
    /// The side that shows all it has (`TUCKS`), and the piece nearest its
    /// corner the pointer got to.
    wide: Option<(bool, String, &'static str)>,
}

#[derive(Clone, Debug)]
pub enum Act {
    Hover(&'static str, String, bool),
    /// On the closed notch, and on its face or its center.
    Over(String, bool),
    Reach(String, bool),
    /// On one side of the bar, and on a piece of it.
    Side(bool, String, bool),
    On(&'static str, String),
    /// The wheel on the closed notch.
    Wheel(ScrollDir),
    Ws(bar_ws::Act),
}

const TICK: &str = "notch/bar/tick";
const PAUSED: &str = "notch/bar/paused";
/// A side opens when the pointer stays on it, not when it goes by, and closes
/// a while after it left.
const WIDEN: &str = "notch/bar/widen";
const WIDEN_MS: u64 = 120;
const FOLD: &str = "notch/bar/fold";
const FOLD_MS: u64 = 450;

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    match act {
        Act::Hover(name, out, true) => {
            if name == "controls" {
                super::pop_controls::near();
            }
            st.notch.bar.hover = Some((name, out.clone()));
            return got_to(st, name, out);
        }
        Act::Hover(name, out, false) => {
            st.notch.bar.hover.take_if(|h| *h == (name, out));
        }
        // The player's buttons come out for who goes for the player: they
        // push the bell away. Once out they stay until the pointer leaves.
        Act::Reach(out, true) => {
            st.notch.bar.over = Some(out);
            sync(st);
        }
        Act::Over(out, false) => {
            st.notch.bar.over.take_if(|o| *o == out);
            sync(st);
        }
        Act::Reach(_, false) | Act::Over(_, true) => {}
        Act::On(name, out) => {
            if name == "tray" {
                super::pop_controls::near();
            }
            return got_to(st, name, out);
        }
        Act::Side(end, out, true) => {
            st.notch.bar.inside = Some((end, out));
            return vec![Msg::Disarm(FOLD)];
        }
        Act::Side(end, out, false) => {
            let b = &mut st.notch.bar;
            if b.inside.take_if(|i| *i == (end, out)).is_some() {
                b.near = None;
                return [Msg::Disarm(WIDEN)].into_iter().chain(fold(st)).collect();
            }
        }
        Act::Wheel(dir) => return wheel(st, dir),
        Act::Ws(a) => return bar_ws::update(st, a),
    }
    Vec::new()
}

/// The bar keeps things for when the pointer is on it.
fn tucks() -> bool {
    cfg::with(|s| s.notch_sym() && s.b("notch.tuck"))
}
/// What comes and goes on its own, from the notch on.
const COMES: &[&str] = &["countdown", "recording", "privacy", "keyboard", pop_claude::NAME, bar_vpn::NAME];
/// The pieces of each side, from the notch to the corner, as they may be.
fn lines_up() -> [Vec<&'static str>; 2] {
    let order = cfg::with(|s| s.notch_order());
    let at = order.iter().position(|p| *p == "notch").unwrap_or(0);
    [order[..at].iter().rev().copied().collect(), [COMES, &order[at + 1..]].concat()]
}
/// The side a piece is on, and how far from the notch.
fn place_of(name: &str) -> Option<(bool, usize)> {
    let [left, right] = lines_up();
    let at = |l: &[&str]| l.iter().position(|n| *n == name);
    at(&left).map(|i| (false, i)).or_else(|| at(&right).map(|i| (true, i)))
}

/// Where a piece the bar doesn't show now would be, for what opens from it:
/// halfway between the ones before and after it on its side, or right beside
/// the only one there is. `place`: where a piece is; `up`: the bar stands.
pub(super) fn between(name: &str, up: bool, place: impl Fn(&str) -> Option<(f32, f32, f32, f32)>) -> Option<(f32, f32, f32, f32)> {
    let (end, at) = place_of(name)?;
    let all = &lines_up()[usize::from(end)];
    // From the notch to the corner: along the bar for the side at its end.
    let inner = all[..at].iter().rev().find_map(|n| place(n));
    let outer = all[at + 1..].iter().find_map(|n| place(n));
    let (before, after) = if end { (inner, outer) } else { (outer, inner) };
    let (x, y, w, h) = before.or(after)?;
    let ends = |(x, y, w, h): (f32, f32, f32, f32)| if up { (y, y + h) } else { (x, x + w) };
    let (from, to) = match (before.map(ends), after.map(ends)) {
        (Some(a), Some(b)) => (a.1, b.0),
        (Some(a), None) => (a.1, a.1),
        (None, Some(b)) => (b.0, b.0),
        (None, None) => return None,
    };
    let long = (to - from).max(0.0);
    Some(if up { (x, from, w, long) } else { (from, y, long, h) })
}
/// Nothing hangs from an icon of the bar: under what does everything stays
/// where it is.
fn quiet(st: &State) -> bool {
    pop(st).is_none() && !frame::on_icon(st)
}

/// The pointer is on this piece. What is under it doesn't move: it and the
/// ones from it to the notch open, the ones on its way to the corner when it
/// gets there.
fn got_to(st: &mut State, name: &'static str, out: String) -> Vec<Msg> {
    let Some((end, at)) = place_of(name).filter(|_| tucks()) else { return Vec::new() };
    let quiet = quiet(st);
    let b = &mut st.notch.bar;
    b.near = Some(name);
    b.inside = Some((end, out.clone()));
    match &mut b.wide {
        Some((e, o, reach)) if (*e, o.as_str()) == (end, out.as_str()) => {
            // Under a popup everything stays where it is.
            if quiet && place_of(reach).is_none_or(|(_, was)| at > was) {
                *reach = name;
            }
            vec![Msg::Disarm(FOLD)]
        }
        _ => vec![Msg::Arm(WIDEN, WIDEN_MS)],
    }
}
/// The pointer left the side that is open.
fn fold(st: &State) -> Option<Msg> {
    let b = &st.notch.bar;
    (b.wide.is_some() && b.inside.is_none()).then_some(Msg::Arm(FOLD, FOLD_MS))
}
/// The popup of a piece is gone: what waited for it goes on.
pub(super) fn pop_closed(st: &State) -> Vec<Msg> {
    let b = &st.notch.bar;
    let opens = tucks() && b.wide.is_none() && b.inside.is_some() && b.near.is_some();
    if opens { vec![Msg::Arm(WIDEN, WIDEN_MS)] } else { fold(st).into_iter().collect() }
}
/// As with the pointer at the far end of that side of every bar.
#[cfg(test)]
pub(super) fn unfold(st: &mut State, end: bool) {
    st.notch.bar.wide = lines_up()[usize::from(end)].last().map(|name| (end, String::new(), *name));
}
/// The side of the bar being drawn that is open, and how far from the notch.
fn wide(st: &State) -> Option<(bool, usize)> {
    if !tucks() || page(st).is_some() && here(&st.notch.page_out) && !frame::on_icon(st) {
        return None;
    }
    // An icon being carried may go to the bar.
    let carried = place_of("tray").filter(|_| super::tray_drag::shown(st));
    let open = st.notch.bar.wide.as_ref().filter(|(_, out, _)| here(out)).and_then(|(end, _, reach)| place_of(reach).filter(|(e, _)| e == end));
    match (open, carried) {
        (Some((e, a)), Some((f, b))) if e == f => Some((e, a.max(b))),
        (_, Some(c)) => Some(c),
        (open, None) => open,
    }
}

/// Up: louder, or the next track.
fn wheel(st: &mut State, dir: ScrollDir) -> Vec<Msg> {
    let up = dir == ScrollDir::Up;
    if cfg::with(|s| s.s("notch.scroll")) != "track" {
        return vec![volume(up)];
    }
    let now = Instant::now();
    let b = &mut st.notch.bar;
    if b.track_at.is_some_and(|t| now.duration_since(t) < TRACK_EVERY) {
        return Vec::new();
    }
    b.track_at = Some(now);
    match media(st) {
        Some(m) => vec![m.run(if up { "next" } else { "prev" })],
        None => Vec::new(),
    }
}
pub(super) fn volume(up: bool) -> Msg {
    Msg::Run(vec!["volume".into(), if up { "up" } else { "down" }.into()])
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    match name {
        "wm" | "wsicons" => bar_ws::topic(st, name),
        "media" => {
            let now = player(st).cloned();
            let b = &mut st.notch.bar;
            if let Some(p) = &now {
                b.title.put(k::vstr(p, "title"));
                b.cover.put(k::vstr(p, "cover"));
            }
            let playing = now.as_ref().is_some_and(|p| k::vstr(p, "status") == "Playing");
            b.last = now.or(b.last.take());
            let was = std::mem::replace(&mut b.playing, playing);
            let out = match (was, playing) {
                (true, false) => {
                    b.paused = true;
                    vec![Msg::Arm(PAUSED, PAUSED_MS)]
                }
                (false, true) => {
                    b.paused = false;
                    vec![Msg::Disarm(PAUSED)]
                }
                _ => Vec::new(),
            };
            sync(st);
            out
        }
        "activity" => tick(st),
        _ => Vec::new(),
    }
}

pub fn timer(st: &mut State, id: &'static str) -> Vec<Msg> {
    match id {
        TICK => return tick(st),
        PAUSED => st.notch.bar.paused = false,
        WIDEN => {
            let quiet = quiet(st);
            let b = &mut st.notch.bar;
            if let (Some((end, out)), Some(name), true) = (&b.inside, b.near, quiet) {
                b.wide = Some((*end, out.clone(), name));
            }
        }
        FOLD if super::tray_drag::shown(st) => return vec![Msg::Arm(FOLD, FOLD_MS)],
        // It stays with its popup (`pop_closed`).
        FOLD if quiet(st) && st.notch.bar.inside.is_none() => st.notch.bar.wide = None,
        _ => {}
    }
    Vec::new()
}

/// Wake up on each second only while an activity shows a running time.
fn tick(st: &mut State) -> Vec<Msg> {
    let runs = k::items(&st.topic("activity")["items"]).iter().any(|a| a["until"].is_i64() || a["since"].is_i64());
    let was = std::mem::replace(&mut st.notch.bar.ticking, runs);
    match (runs, was) {
        (true, _) => vec![Msg::Arm(TICK, 1000 - u64::from(chrono::Local::now().timestamp_subsec_millis()).min(999) + 5)],
        (false, true) => vec![Msg::Disarm(TICK)],
        (false, false) => Vec::new(),
    }
}

/// This bar shows how far the track is: with its controls, and around the
/// cover on a side.
fn times(st: &State) -> bool {
    let side = matches!(st.pos, BarPos::Left | BarPos::Right);
    media(st).is_some_and(|m| m.controls || side && m.playing)
}

/// The player's position is only asked for while something shows it: this
/// bar, whatever is open, or pildora's bar (always).
pub fn sync(st: &State) {
    let shown = !super::on() || crate::theme::pildora() || !st.open.is_empty() || times(st);
    #[cfg(not(test))]
    crate::services::media::watch_positions(shown);
    #[cfg(test)]
    let _ = shown;
}

/// `topic` changes something of this bar (the player's position arrives
/// every second, and it is not always shown).
pub fn watches(st: &State, topic: &str) -> bool {
    match topic {
        "media_positions" => times(st),
        _ => true,
    }
}

// ---------------------------------------------------------------- pills

/// A pill: `on` while what it opens is on screen.
pub fn pill(name: &'static str, children: Vec<Element<Msg>>, on: bool, msg: Msg) -> Element<Msg> {
    let lit = lit(name, on);
    let out = output();
    line(children)
        .spacing(8.0)
        .with(|s| {
            if upright() {
                s.width = Some(PILL);
                s.min_height = Some(PILL - 20.0);
                s.padding = Edges::vh(10.0, 0.0);
            } else {
                s.height = Some(PILL);
                s.min_width = Some(PILL);
                s.padding = Edges::vh(0.0, 14.0);
            }
            s.radius = Radius::all(PILL / 2.0);
            if theme::is_glass() {
                wet(s, over(name), opens(name, on));
            } else {
                s.background = Some(k::accent().mix(k::bg().mix(k::common(), 1.0 - over(name)), lit));
            }
            k::inked(s, k::text(), lit);
        })
        .pressed(Style { background: Some(k::accent().mix(k::common_hover(), lit)), ..Style::new() })
        .on_hover(move |h| Msg::Notch(Notch::Bar(Act::Hover(name, out.clone(), h))))
        .on_click(msg)
        .key(key(name))
}
/// A round pill with an icon.
pub fn round(name: &'static str, icon: &str, on: bool, msg: Msg) -> Element<Msg> {
    disc(name, k::glyph(icon, k::ICON).with(|s| k::inked(s, tint(name, on), lit(name, on))), on, msg)
}
fn disc(name: &'static str, child: Element<Msg>, on: bool, msg: Msg) -> Element<Msg> {
    pill(name, vec![child.expand(true)], on, msg).with(|s| {
        s.width = Some(PILL);
        s.height = Some(PILL);
        s.padding = Edges::ZERO;
    })
}
/// How much of the pill is in the accent (0..=1), as it opens and closes: on glass nothing
/// (`wet`), and what it says keeps its ink.
pub(super) fn lit(name: &str, on: bool) -> f32 {
    let open = opens(name, on);
    if theme::is_glass() { 0.0 } else { open }
}
/// How much what it opens is there.
pub(super) fn opens(name: &str, on: bool) -> f32 {
    tween::value(&slot(&format!("on/{name}")), f32::from(u8::from(on)), COLOR_MS)
}
/// The box of a piece on glass. It has none of its own, the pieces are in the island as what
/// lives in the water: a veil under the pointer (`over`) and a stronger one while what it
/// opens is there (`open`), each with the light the pointer leaves in a rim.
pub(super) fn wet(s: &mut Style, over: f32, open: f32) {
    let lights = k::under_pointer(k::common_hover());
    s.background = Some(k::common_hover().mix(part(k::common(), over), open));
    let there = over.max(open);
    if there > 0.0 {
        s.shadows = lights.shadows.into_iter().map(|l| ui::Shadow { color: part(l.color, there), ..l }).collect();
    }
}
/// `much` of a color there is a part of already: a veil.
pub(super) fn part(c: Color, much: f32) -> Color {
    c.mix(c.alpha(0.0), much)
}
/// How much of the pointer's color it has. Read by `pill` from the model
/// through `HOVER`, so the other bar files get it without asking.
fn over(name: &str) -> f32 {
    let now = HOVER.with(|h| h.get()) == Some(name);
    tween::value(&slot(&format!("over/{name}")), f32::from(u8::from(now)), COLOR_MS)
}
/// The accent of an icon on a pill, and `on_accent` once it is lit.
pub fn ink(name: &str, on: bool) -> Color {
    k::on_accent().mix(tint(name, on), lit(name, on))
}
/// The accent as the glyph of a piece. On the bare glass it needs less white (light: black) than
/// on a veil, so it is more of its color until there is one under it.
pub(super) fn tint(name: &str, on: bool) -> Color {
    if !theme::is_glass() {
        return k::accent();
    }
    let veiled = over(name).max(opens(name, on));
    if veiled >= 1.0 { k::accent_ink() } else { k::accent_ink().mix(bare_tint(), veiled) }
}
/// The same for what never has a veil.
pub(super) fn bare_tint() -> Color {
    let (dark, light) = theme::BODY;
    if theme::is_glass() { theme::notch_ink_on(Color::hex(if theme::is_light() { light } else { dark })) } else { k::accent() }
}
/// The red of a dot and a mark, which is seen and not read. On glass the one for letters
/// (`k::red`) has so much white in it, or so much black in light, that nothing in it says red.
pub(super) fn alarm() -> Color {
    seen("red", k::red)
}
/// And the orange: something waits.
pub(super) fn waits() -> Color {
    seen("orange", k::orange)
}
/// A color of the palette as it is there, on glass; `letter`, the one that reads, in a theme of ink.
fn seen(name: &str, letter: fn() -> Color) -> Color {
    match theme::notch_palette(name) {
        Some((dark, light)) if theme::is_glass() => Color::hex(if theme::is_light() { light } else { dark }),
        _ => letter(),
    }
}

thread_local! {
    static HOVER: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
    static OUTPUT: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    static WINDOW: std::cell::Cell<&'static str> = const { std::cell::Cell::new(BAR) };
}

/// Run `view` for the side bar `window`: the same pieces, one under another.
pub(super) fn standing<T>(window: &'static str, view: impl FnOnce() -> T) -> T {
    let was = WINDOW.replace(window);
    let e = view();
    WINDOW.set(was);
    e
}
/// The bar being drawn stands on a side.
pub fn upright() -> bool {
    window() != BAR
}
pub(super) fn window() -> &'static str {
    WINDOW.get()
}
/// Pieces along the bar.
pub(super) fn line(children: Vec<Element<Msg>>) -> Element<Msg> {
    if upright() { ui::column(children) } else { ui::row(children) }
}

/// Tell the pills about to be drawn which one is under the pointer.
pub(super) fn point(st: &State) {
    HOVER.with(|h| h.set(st.notch.bar.hover.as_ref().filter(|(_, out)| here(out)).map(|(name, _)| *name)));
}
/// The pointer was on a bar whose monitor is not there any more.
pub fn gone(st: &mut State, there: impl Fn(&str) -> bool) {
    if st.notch.bar.hover.as_ref().is_some_and(|(_, out)| !out.is_empty() && !there(out)) {
        let_go(st);
    }
}
/// The bar under the pointer went away without a word.
pub(super) fn let_go(st: &mut State) {
    let b = &mut st.notch.bar;
    (b.hover, b.over, b.inside, b.near, b.wide) = (None, None, None, None, None);
}

/// Run `view` for the window that is on this output: there is a bar on each.
pub fn on_output<T>(name: &str, view: impl FnOnce() -> T) -> T {
    let was = OUTPUT.replace(name.to_owned());
    let e = view();
    OUTPUT.set(was);
    e
}
pub(in crate::views) fn output() -> String {
    OUTPUT.with_borrow(String::clone)
}
/// What is on `out` belongs to the bar being drawn.
pub fn here(out: &str) -> bool {
    OUTPUT.with_borrow(|o| o.is_empty() || out.is_empty() || o == out)
}
/// The key of a value that glides in this bar.
pub fn slot(what: &str) -> String {
    OUTPUT.with_borrow(|o| format!("{}/{what}@{o}", window()))
}

thread_local! {
    static ONCE: std::cell::RefCell<std::collections::HashMap<String, Box<dyn std::any::Any>>> = Default::default();
}
/// What `work` gets out of the model and of nothing else, for the window being
/// drawn: while that only moves (`tween::ticking`) it is what it was.
pub(super) fn once<T: Clone + 'static>(what: &str, work: impl FnOnce() -> T) -> T {
    let key = slot(what);
    if tween::ticking() {
        let was = ONCE.with_borrow(|m| m.get(&key).and_then(|v| v.downcast_ref::<T>()).cloned());
        if let Some(was) = was {
            return was;
        }
    }
    let now = work();
    ONCE.with_borrow_mut(|m| m.insert(key, Box::new(now.clone())));
    now
}

/// The key of a piece; the side bar's are also what `item_box` looks for.
pub fn key(name: &str) -> String {
    if upright() { format!("side/{name}") } else { format!("notch-pill-{name}") }
}

/// Where a pill is (x, y, width, height), to hang its popup from it.
pub fn pill_box(st: &State, screen: Screen, name: &str) -> Option<(f32, f32, f32, f32)> {
    rest_box(st, screen, &key(name))
}
fn rest_box(st: &State, screen: Screen, key: &str) -> Option<(f32, f32, f32, f32)> {
    tween::at_rest(|| ui::locate(&draw(st, screen, false, [f32::INFINITY; 2]), screen.width as f32, super::ZONE, key))
}

/// Around the notch: at each end its joint with the edge, the one of the
/// side that ends there, what that one keeps after its last pill and a gap
/// between the two.
pub(super) const AROUND: f32 = 4.0 * frame::JOINT + 4.0 * GAP;

/// What a crowded bar leaves out, first to last: what is one key away, then
/// what comes on its own (of Claude's the last, someone waits there), and only
/// then what is there every day. The names that are no piece are in `part_of`:
/// "icons" leaves the tray with the ones that fit, and "format" the side
/// bar's clock with the time alone.
pub(super) const DROPS: &[&str] = &[bar_vpn::PIN, "percent", "forecast", "presets", "tools", "overview", bar_vpn::TARGET, bar_vpn::NAME, "updates", pop_claude::NAME, "icons", "tray", "controls", "workspaces", "battery", "format"];
/// The pieces that get longer and shorter little by little (`there`).
const GLIDE: &[&str] = &["tray", "workspaces", "updates", "battery", "clock", LIVE];
/// What comes and goes on its own (`bar_live`), first after the notch.
const LIVE: &str = "live";

/// What the longer side of the bar keeps until the pointer is on it, first to
/// last, and the piece that has it: what is behind the arrow of the tray too,
/// then what is only said, and then how many there are. Never what asks for
/// something: how many of Claude's wait, an icon with news, a low battery.
const TUCKS: &[(&str, &str)] = &[
    (bar_tray::APPS, "tray"),
    ("forecast", "clock"),
    ("percent", "battery"),
    (pop_updates::COUNT, "updates"),
    (pop_claude::COUNT, pop_claude::NAME),
    (bar_vpn::WORDS, bar_vpn::NAME),
];
/// What it still keeps then if it has no room for all of it, first to last:
/// the icons one may want to press are the last.
const KEPT: &[&str] = &["forecast", "percent", pop_updates::COUNT, pop_claude::COUNT, bar_vpn::WORDS, bar_tray::APPS];
/// So many px better or worse are the same: a clock that is a bit wider each
/// minute must not take things in and out.
const SAME: f32 = 8.0;

/// The piece that has what `drop` leaves out.
fn part_of(drop: &str) -> &str {
    match drop {
        "percent" => "battery",
        "forecast" | "format" => "clock",
        "icons" | bar_tray::APPS => "tray",
        pop_updates::COUNT => "updates",
        bar_vpn::PIN | bar_vpn::TARGET | bar_vpn::NAME | bar_vpn::WORDS | pop_claude::NAME | pop_claude::COUNT => LIVE,
        name => name,
    }
}

/// The pieces of a side give each other room in some time: it is as long as
/// all of them.
fn paced() -> bool {
    upright() || cfg::with(|s| s.notch_even())
}
/// How much there is now of something the bar can do without (0..=1): it comes
/// and goes in the same time as its side takes to give it room (`apart`).
pub(super) fn there(what: &str, out: &[&str]) -> f32 {
    tween::value(&slot(&format!("part/{what}")), f32::from(u8::from(!out.contains(&what))), if paced() { k::MS } else { 0 })
}
/// From what a pill has on each side of its icon alone to what it has with more.
pub(super) fn grown(full: f32, t: f32) -> f32 {
    const ALONE: f32 = (PILL - k::ICON) / 2.0;
    ALONE + (full - ALONE) * t
}
/// The ends of a pill along the bar, as short as it is.
pub(super) fn ends(s: &mut Style, pad: f32) {
    (s.min_width, s.min_height) = (None, None);
    if upright() {
        (s.padding.top, s.padding.bottom) = (pad, pad);
    } else {
        (s.padding.left, s.padding.right) = (pad, pad);
    }
}
/// `text` as `partly` wants it: along the bar a letter shows after another,
/// each where it is in the whole of it.
pub(super) fn letters(text: &str, one: impl Fn(String) -> Element<Msg>) -> Vec<Element<Msg>> {
    if upright() {
        return vec![one(text.to_owned())];
    }
    let mut at = 0.0;
    let each = text.char_indices().map(|(i, c)| {
        let to = measured(one(text[..i + c.len_utf8()].to_owned())).1;
        let (e, w) = measured(one(c.to_string()));
        let next = to - std::mem::replace(&mut at, to);
        e.with(|s| s.margin.right += next - w)
    });
    each.collect()
}
/// What comes or goes of a pill, with `t` (0..=1) of its room there. It goes
/// `lead` px after what is `before` it, or as many before what comes next. Each
/// of its `bits` shows while there is room for it, with the `free` px there are
/// always past that: nothing is cut, and nothing is over anything else.
pub(super) fn partly(bits: Vec<Element<Msg>>, before: bool, lead: f32, t: f32, free: f32) -> Element<Msg> {
    let bits: Vec<_> = bits.into_iter().map(measured).collect();
    let all = lead + bits.iter().map(|(_, w)| w).sum::<f32>();
    let room = all * t;
    // How far from what stays the end of each one is.
    let mut far = if before { lead } else { all };
    let bits = bits.into_iter().map(|(e, w)| {
        let end = if before { far + w } else { far };
        far += if before { w } else { -w };
        e.with(|s| s.opacity *= ((room + free - end) / free).clamp(0.0, 1.0))
    });
    line(bits.collect()).with(|s| {
        // `beside`, of what stays and of the other end.
        *beside(s, !before) += lead;
        *beside(s, before) -= all - room;
    })
}

/// A piece of the bar (None = nothing to show, or left out by `out`).
fn piece(st: &State, screen: Screen, name: &'static str, out: &[&str]) -> Vec<Element<Msg>> {
    let open = |p: Pop| (pop(st) == Some(p) && here(&st.notch.pop_out), Msg::Notch(Notch::Pop(p)));
    let toggle = |p: Page| (page(st) == Some(p) && here(&st.notch.page_out), Msg::Notch(Notch::Toggle(p)));
    // From here, and not from where the keyboard has it.
    let strip = |p: Page| (page(st) == Some(p) && here(&st.notch.page_out), Msg::Notch(Notch::Icon(p)));
    if out.contains(&name) {
        return Vec::new();
    }
    let one = match name {
        "launcher" => {
            let (on, msg) = toggle(Page::Launcher);
            launcher(on, msg)
        }
        "workspaces" => return bar_ws::view(st, screen).into_iter().collect(),
        // Its pictures are a part of their own there (services/hypr/vistas.rs).
        "overview" if crate::session::is_hyprland() && !crate::services::gnome::serves("overview") => return Vec::new(),
        "overview" => {
            let msg = Msg::Run(vec!["gnome".into(), "overview".into()]);
            round("overview", ic::OVERVIEW, st.topic("wm")["overview"] == true, msg).tooltip(tr("Vista general", "Overview"))
        }
        "presets" => {
            let (on, msg) = open(Pop::Presets);
            round("presets", ic::PRESETS, on, msg).tooltip("Presets")
        }
        "tools" => {
            let (on, msg) = strip(Page::Tools);
            round("tools", ic::TOOLS, on, msg).tooltip(tr("Herramientas", "Tools"))
        }
        "updates" => {
            let Some(n) = pop_updates::count(st) else { return Vec::new() };
            let (on, msg) = open(Pop::Updates);
            updates(n, on, there(pop_updates::COUNT, out), msg)
        }
        "tray" => {
            bar_tray::tuck(out.contains(&bar_tray::APPS));
            return bar_tray::view(st, screen).into_iter().collect();
        }
        LIVE => return bar_live::view(st, out),
        "controls" => {
            let (on, msg) = open(Pop::Controls);
            round("controls", ic::CONTROLS_PANEL, on, msg)
                .tooltip(tr("Controles", "Controls"))
                .on_scroll(|d| volume(d == ScrollDir::Up))
        }
        "battery" => {
            let Some(b) = Battery::from_sys(st.topic("sys")) else { return Vec::new() };
            let (on, msg) = open(Pop::Battery);
            battery(&b, on, there("percent", out), msg)
        }
        "clock" => {
            let (on, msg) = open(Pop::Clock);
            clock(st, on, out, msg)
        }
        _ => {
            let (on, msg) = strip(Page::Power);
            round("power", ic::SHUT_DOWN, on, msg).tooltip(tr("Energía", "Power"))
        }
    };
    vec![one]
}

fn launcher(on: bool, msg: Msg) -> Element<Msg> {
    if cfg::with(|s| s.launcher_photo(upright())) {
        let face = picture(aylur::avatar_path(), PHOTO / 2.0).with(|s| (s.width, s.height) = (Some(PHOTO), Some(PHOTO)));
        return disc("launcher", face, on, msg).tooltip(tr("Apps", "Apps"));
    }
    // The file is made in the two colors it rests in, not in every step.
    let still = if lit("launcher", on) > 0.5 { k::on_accent() } else if theme::is_glass() { bare_tint() } else { k::accent_ink() };
    let icon = match bar_icon::path(&cfg::with(|s| s.s("notch.launcher_icon")), still) {
        Some(file) => ui::image(file, false).halign(Align::Center).valign(Align::Center).with(|s| {
            s.width = Some(26.0);
            s.height = Some(26.0);
        }),
        None => k::glyph(frame::GHOST, k::BIG).with(|s| k::inked(s, tint("launcher", on), lit("launcher", on))),
    };
    disc("launcher", icon, on, msg).tooltip(tr("Apps", "Apps"))
}

/// How many packages have a new version, and with nothing of the number
/// `there` a dot: that there are.
fn updates(n: usize, on: bool, there: f32, msg: Msg) -> Element<Msg> {
    const DOT: f32 = 8.0;
    let icon = k::glyph(ic::UPDATES, k::ICON).with(|s| k::inked(s, tint("updates", on), lit("updates", on))).counts("updates", n as i64);
    // On its corner of the icon, a circle around both.
    let dot = |top: f32, right: f32| {
        ui::row(vec![]).halign(Align::End).valign(Align::Start).with(|s| {
            (s.width, s.height) = (Some(DOT), Some(DOT));
            s.margin = Edges::trbl(top, right, 0.0, 0.0);
            s.radius = Radius::all(DOT / 2.0);
            s.background = Some(k::on_accent().mix(waits(), lit("updates", on)));
        })
    };
    let count = pop_updates::count_text(n);
    if there <= 0.0 {
        let tip = crate::i18n::count(n as usize, ("actualización", "actualizaciones"), ("update", "updates"));
        return disc("updates", ui::overlay(vec![ui::row(vec![icon.expand(true)]), dot(8.0, 7.0)]), on, msg).tooltip(tip);
    }
    let (size, lead, pad) = if upright() { (k::SMALL, 2.0, 10.0) } else { (k::BODY, 6.0, 14.0) };
    let number = |t: String| k::label(t, size, FontWeight::Bold).halign(Align::Center).valign(Align::Center);
    let tip = tr("Actualizaciones", "Updates");
    if there >= 1.0 {
        return pill("updates", vec![icon, number(count)], on, msg).spacing(lead).tooltip(tip);
    }
    let edge = (PILL - k::ICON) / 2.0;
    let icon = ui::overlay(vec![icon, dot(8.0 - edge, 7.0 - edge).with(|s| s.opacity = 1.0 - there)]).halign(Align::Center).valign(Align::Center);
    let count = partly(letters(&count, number), true, lead, there, edge);
    pill("updates", vec![icon, count], on, msg).spacing(0.0).tooltip(tip).with(|s| ends(s, grown(pad, there)))
}

/// The drawn battery, its charge and a bolt while it charges.
fn battery(b: &Battery, on: bool, percent: f32, msg: Msg) -> Element<Msg> {
    let color = if b.low() { k::on_accent().mix(alarm(), lit("battery", on)) } else { ink("battery", on) };
    // (On glass nothing is of the color of the bar: around the bolt goes the one of its ink.)
    let back = k::accent().mix(k::bg(), lit("battery", on));
    let mut parts = vec![cell(b.percent as f32 / 100.0, b.charging(), color, back)];
    let (lead, pad) = if upright() { (4.0, 10.0) } else { (8.0, 14.0) };
    if percent > 0.0 {
        // "100 %" fits across the side bar.
        let (number, sign) = if upright() { (k::SMALL, 10.0) } else { (k::BODY, k::SMALL) };
        let sign = k::label("%", sign, FontWeight::Normal).valign(Align::Center).with(|s| {
            // (On glass it is told by its weight: a part of an ink reads less than it says.)
            s.opacity = if theme::is_glass() { 1.0 } else { 0.7 + 0.3 * lit("battery", on) };
        });
        let number = |t: String| k::label(t, number, FontWeight::Bold).valign(Align::Center);
        let whole = |sign| ui::row(vec![number(b.percent_text()), sign]).spacing(1.0).halign(Align::Center);
        parts.push(match (percent < 1.0, upright()) {
            (false, _) => whole(sign),
            (true, true) => partly(vec![whole(sign)], true, lead, percent, pad),
            (true, false) => {
                let mut bits = letters(&b.percent_text(), number);
                bits.push(sign.with(|s| s.margin.left = 1.0));
                partly(bits, true, lead, percent, pad)
            }
        });
    }
    let e = pill("battery", parts, on, msg).spacing(if percent < 1.0 { 0.0 } else { lead });
    let e = if upright() || percent <= 0.0 || percent >= 1.0 {
        e
    } else {
        // Alone it has some more air at its end: the pill is no shorter.
        e.with(|s| {
            ends(s, pad);
            s.padding.right += (PILL - CELL.0 - CELL.1) * (1.0 - percent);
        })
    };
    if upright() && percent <= 0.0 { e.tooltip(crate::i18n::with(tr("{} %", "{}%"), &b.percent_text())) } else { e }
}
/// How long the battery is, and its tip with the gap between the two.
const CELL: (f32, f32) = (24.0, 3.0);
/// A battery lying down (on its feet in the side bar), `level` full, over
/// `back`.
fn cell(level: f32, charging: bool, color: Color, back: Color) -> Element<Msg> {
    const W: f32 = CELL.0;
    const H: f32 = 13.0;
    const EDGE: f32 = 1.4;
    const INSET: f32 = EDGE + 1.6;
    let up = upright();
    let turned = |w: f32, h: f32| if up { (h, w) } else { (w, h) };
    // Charge from the left end, or from the feet.
    let bar = |w: f32, h: f32, r: f32, c: Color| {
        let (halign, valign) = if up { (Align::Center, Align::End) } else { (Align::Start, Align::Center) };
        let (w, h) = turned(w, h);
        ui::row(vec![]).halign(halign).valign(valign).with(|s| {
            s.width = Some(w);
            s.height = Some(h);
            s.radius = Radius::all(r);
            s.background = Some(c);
        })
    };
    let inset = |s: &mut Style| if up { s.margin.bottom = INSET } else { s.margin.left = INSET };
    let room = W - 2.0 * INSET;
    // What it has is green while more comes in.
    let charge = if charging { k::green() } else { color };
    // On glass they are marks (`mark`), so that their ink is turned with the one of the bar.
    let marks = theme::is_glass().then(|| {
        let (inside, tall) = (EDGE + 1.6, H - 2.0 * INSET);
        let of = |parts: Vec<Blot>, c: Color| mark(parts, (W + CELL.1, H), up, c);
        let part = |at, size, r, much| Blot { at, size, r, much, line: 0.0 };
        let tip = part((W + 1.0, (H - 5.0) / 2.0), (CELL.1 - 1.0, 5.0), 1.0, 1.0);
        let outline = Blot { line: EDGE, ..part((0.0, 0.0), (W, H), 4.0, 1.0) };
        vec![
            of(vec![part((inside, inside), (room, tall), 1.6, 0.3), outline, tip], color),
            of(vec![part((inside, inside), ((room * level).max(1.6), tall), 1.6, 1.0)], charge),
        ]
    });
    let glass = marks.is_some();
    let mut layers = marks.unwrap_or_else(|| vec![
        bar(room, H - 2.0 * INSET, 1.6, color.alpha(0.3)).with(inset),
        bar((room * level).max(1.6), H - 2.0 * INSET, 1.6, charge).with(inset),
        ui::row(vec![]).with(|s| {
            s.radius = Radius::all(4.0);
            s.border_width = EDGE;
            s.border_color = Some(color);
        }),
    ]);
    // The charger goes: its bolt falls out of the battery. As it comes, it is the one that moves.
    let moves = ui::icon_motion::when() != ui::icon_motion::When::Never;
    let there = f32::from(u8::from(charging));
    let bolted = if moves { tween::value(&slot("bolt"), there, if charging { 0 } else { UNPLUGS }) } else { there };
    if bolted > 0.0 {
        // In the ink of the bar with the bar's own color around it: it reads
        // over the charge, over what is empty and across both.
        let bolt = |c: Color, (x, y): (f32, f32)| {
            ui::text(BOLT).halign(Align::Center).valign(Align::Center).with(move |s| {
                s.font = Some(ui::Font::Nerd);
                s.font_size = Some(BOLT_SIZE);
                s.color = Some(c);
                s.raw_color = true;
                (s.margin.left, s.margin.top) = (2.0 * x, 2.0 * y);
            })
        };
        let around = [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0), (-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)];
        // (Its tip is in the same picture: the middle is the one of the cell.)
        let bolt = |c: Color, at| {
            bolt(c, at).with(|s| {
                if glass {
                    if up { s.margin.top += CELL.1 } else { s.margin.left -= CELL.1 }
                }
                if bolted < 1.0 {
                    s.opacity *= bolted;
                    s.margin.top += 2.0 * 6.0 * (1.0 - bolted);
                }
            })
        };
        layers.extend(around.map(|at| bolt(back, at)));
        layers.push(bolt(color, (0.0, 0.0)));
    }
    let (w, h) = if glass { turned(W + CELL.1, H) } else { turned(W, H) };
    let body = ui::overlay(layers).halign(Align::Center).valign(Align::Center).tells("charger", charging).with(|s| {
        s.width = Some(w);
        s.height = Some(h);
    });
    if glass {
        return line(vec![body]).halign(Align::Center).valign(Align::Center);
    }
    let tip = bar(CELL.1 - 1.0, 5.0, 1.0, color);
    line(if up { vec![tip, body] } else { vec![body, tip] }).spacing(1.0).halign(Align::Center).valign(Align::Center)
}
/// A box of a `mark`, lying down, logical px: where, how big, its corners, how much of the ink it
/// has, and how thick its line is (0: it is full).
#[derive(Clone, Copy)]
pub(super) struct Blot {
    pub at: (f32, f32),
    pub size: (f32, f32),
    pub r: f32,
    pub much: f32,
    pub line: f32,
}
/// `parts` in one picture of one ink, `size` big: what is of one ink takes the one that is read
/// where it is. `up`: on its feet, the start of them down.
pub(super) fn mark(parts: Vec<Blot>, size: (f32, f32), up: bool, ink: Color) -> Element<Msg> {
    let of = |v: f32| (v * 64.0).round() as i32;
    let told: Vec<_> = parts.iter().map(|p| [p.at.0, p.at.1, p.size.0, p.size.1, p.r, p.much, p.line].map(of)).collect();
    let picture = ui::canvas(super::widgets::draw::gen(("bar-mark", told, of(size.0), up, ink)), move |w, h| {
        use tiny_skia::{FillRule, Paint, Pixmap, Stroke, Transform};
        let mut pm = Pixmap::new(w, h)?;
        let s = if up { h } else { w } as f32 / size.0;
        for p in &parts {
            let mut paint = Paint { anti_alias: true, ..Default::default() };
            paint.set_color_rgba8(ink.r, ink.g, ink.b, (255.0 * p.much) as u8);
            // The line goes along the middle of its width.
            let l = p.line * s;
            let (x, y, long, deep) = (p.at.0 * s + l / 2.0, p.at.1 * s + l / 2.0, p.size.0 * s - l, p.size.1 * s - l);
            let (x, y, wide, tall) = if up { (y, h as f32 - x - long, deep, long) } else { (x, y, long, deep) };
            let path = k::round_rect(x, y, wide, tall, (p.r * s - l / 2.0).max(0.0))?;
            if p.line > 0.0 {
                pm.stroke_path(&path, &paint, &Stroke { width: l, ..Stroke::default() }, Transform::identity(), None);
            } else {
                pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
        Some(pm)
    });
    picture.expand(false).with(|s| {
        (s.width, s.height) = if up { (Some(size.1), Some(size.0)) } else { (Some(size.0), Some(size.1)) };
        (s.color, s.raw_color) = (Some(ink), true);
    })
}

/// Solid, unlike Phosphor's.
const BOLT: &str = "\u{f0241}";
const BOLT_SIZE: f32 = 12.0;
const UNPLUGS: u32 = 420;

/// The sky and the time.
fn clock(st: &State, on: bool, out: &[&str], msg: Msg) -> Element<Msg> {
    let lit = lit("clock", on);
    let mut parts = Vec::new();
    let w = st.topic("weather");
    let sky = there("forecast", out);
    if sky > 0.0 && w["code"].is_i64() && cfg::with(|s| s.b("notch.weather")) {
        let icon = sky::icon(w["code"].as_i64().unwrap_or(0), k::vbool(w, "is_day"), k::ICON);
        let sep = sep().with(|s| s.background = Some(k::on_accent().alpha(0.3).mix(k::line(), lit)));
        if sky < 1.0 {
            // As far from each other as `pill` puts them.
            let sep = sep.with(|s| *beside(s, false) = 8.0);
            parts.push(partly(vec![icon, sep], false, 8.0, sky, if upright() { 10.0 } else { 14.0 }));
        } else {
            parts.extend([icon, sep]);
        }
    }
    let gap = if (0.0..1.0).contains(&sky) { 0.0 } else { 8.0 };
    parts.push(if upright() { side::time(&time(st), out.contains(&"format")) } else { k::bold(time(st)).valign(Align::Center) });
    pill("clock", parts, on, msg).spacing(gap)
}
fn time(st: &State) -> String {
    let format = cfg::with(|s| s.clock_effective(false));
    if format != cfg::DEFAULT_CLOCK {
        if let Some(t) = cfg::format_clock(&format, &chrono::Local::now()) {
            return t;
        }
    }
    let c = &st.topic("sys")["clock"];
    format!("{}:{}", c["hour"].as_str().unwrap_or("--"), c["minutes"].as_str().unwrap_or("--"))
}

/// The short line between two parts of a pill or of the notch, across them.
pub(super) fn sep() -> Element<Msg> {
    let (w, h) = if upright() { (20.0, 2.0) } else { (2.0, 20.0) };
    ui::row(vec![]).halign(Align::Center).valign(Align::Center).with(|s| {
        s.width = Some(w);
        s.height = Some(h);
        s.radius = Radius::all(1.0);
        s.background = Some(k::line());
    })
}

// ---------------------------------------------------------------- fit

/// Both sides of the bar, each piece with its length along it.
pub(super) struct Sides {
    pub left: Vec<(Element<Msg>, f32)>,
    pub right: Vec<(Element<Msg>, f32)>,
    /// The room they leave the notch.
    pub notch: f32,
    /// How far the notch rests from the middle of the bar.
    pub middle: f32,
    /// What each side has of more to be as long as the other, and the key of
    /// the piece it goes after, seen from the corner.
    pub slack: [(f32, String); 2],
}

/// The natural length of an element along the bar, which comes back.
fn measured(e: Element<Msg>) -> (Element<Msg>, f32) {
    let len = if upright() { ui::size_of(&e, super::ZONE, 8192.0).1 } else { ui::width_of(&e, 8192.0, super::ZONE) };
    (e, len)
}

type Pieces = Vec<(&'static str, Vec<(Element<Msg>, f32)>)>;

/// What `sides` came to: while only the time passes the pieces are made again from
/// it, once each, and nothing is measured nor fitted.
#[derive(Clone)]
struct Fitted {
    /// Each piece with the length of what it is made of, and what its side goes without.
    pieces: Vec<(&'static str, Vec<f32>)>,
    out: [Vec<&'static str>; 2],
    /// The first one of the right side.
    cut: usize,
    notch: f32,
    middle: f32,
    slack: [(f32, String); 2],
}
impl Fitted {
    /// The pieces of now. None: there is one more, or one less.
    fn sides(&self, st: &State, screen: Screen) -> Option<Sides> {
        let mut both = [Vec::new(), Vec::new()];
        for (i, (name, long)) in self.pieces.iter().enumerate() {
            let side = usize::from(i >= self.cut);
            let made = piece(st, screen, name, &self.out[side]);
            if made.len() != long.len() {
                return None;
            }
            both[side].extend(made.into_iter().zip(long.iter().copied()));
        }
        let [left, right] = both;
        Some(Sides { left, right, notch: self.notch, middle: self.middle, slack: self.slack.clone() })
    }
}
thread_local! {
    static FITTED: std::cell::RefCell<std::collections::HashMap<String, Fitted>> = Default::default();
}

/// The pieces of both sides, and where the notch is.
///
/// With `notch.place` "sym" one side is as long as the other and the notch in
/// the middle: the longer one keeps its `TUCKS` until the pointer is on it,
/// and what the other still lacks goes between its pieces. With less room than
/// that, the sides end up as long as what they have, with the notch halfway;
/// and with less than that, some of it goes (`DROPS`).
pub(super) fn sides(st: &State, screen: Screen) -> Sides {
    let key = slot("fitted");
    let had = FITTED.with_borrow(|f| f.get(&key).filter(|_| tween::ticking()).cloned());
    had.and_then(|f| f.sides(st, screen)).unwrap_or_else(|| {
        let (sides, fitted) = fitted(st, screen);
        FITTED.with_borrow_mut(|f| f.insert(key, fitted));
        sides
    })
}
fn fitted(st: &State, screen: Screen) -> (Sides, Fitted) {
    let length = |p: &[(Element<Msg>, f32)]| p.iter().map(|(_, w)| w + GAP).sum::<f32>();
    let (order, even, sym) = cfg::with(|s| {
        (s.notch_order().into_iter().filter(|p| s.notch_shows(p)).collect::<Vec<_>>(), s.notch_even(), s.notch_sym())
    });
    let at = order.iter().position(|p| *p == "notch").unwrap_or(0);
    let (before, after) = (&order[..at], [&[LIVE], &order[at + 1..]].concat());
    let made = |name: &'static str, out: &[&str]| {
        let all = || piece(st, screen, name, out).into_iter().map(measured).collect::<Vec<_>>();
        // They glide to their length, and here they count as they will be.
        if GLIDE.contains(&name) { tween::at_rest(all) } else { all() }
    };
    let make = |names: &[&'static str]| -> Pieces {
        if names.contains(&"tray") {
            bar_tray::fit(None);
        }
        names.iter().map(|n| (*n, made(n, &[]))).collect()
    };
    // `kept`: what they are already without; all they are, back.
    let fit = |pieces: &mut Pieces, room: f32, kept: &[&'static str]| {
        let mut out: Vec<&str> = Vec::new();
        let without = |out: &[&'static str]| [kept, out].concat();
        let mut drops = DROPS.iter();
        loop {
            let mut w: f32 = pieces.iter().map(|(_, p)| length(p)).sum();
            let next = if w > room { drops.next() } else { None };
            let Some(drop) = next else {
                // What went before a longer one, and has room without it, is
                // back: the ones that matter most first. (With the tray cut
                // to what fits there is none.)
                for drop in if out.contains(&"icons") { Vec::new() } else { out.clone() }.into_iter().rev() {
                    let less: Vec<_> = out.iter().copied().filter(|o| *o != drop).collect();
                    let Some((name, p)) = pieces.iter_mut().find(|(n, _)| *n == part_of(drop)) else { continue };
                    let back = made(name, &without(&less));
                    let long = w - length(p) + length(&back);
                    if long <= room {
                        (*p, w, out) = (back, long, less);
                    }
                }
                return without(&out);
            };
            out.push(drop);
            if let Some((name, p)) = pieces.iter_mut().find(|(n, _)| *n == part_of(drop)) {
                if *drop == "icons" {
                    bar_tray::fit(Some(room - w + p.iter().map(|(_, w)| w).sum::<f32>()));
                }
                *p = made(name, &without(&out));
            }
        }
    };
    // As it is now, on its way.
    let moving = |pieces: &mut Pieces, out: &[&str]| {
        for (name, p) in pieces.iter_mut().filter(|(n, _)| GLIDE.contains(n)) {
            for ((e, _), now) in p.iter_mut().zip(piece(st, screen, name, out)) {
                *e = now;
            }
        }
    };
    let flat = |pieces: Pieces| pieces.into_iter().flat_map(|(_, p)| p).collect::<Vec<_>>();
    let up = upright();
    let all = if up { screen.height } else { screen.width } as f32 - AROUND;
    if !up && !even {
        // The notch at rest always fits in the middle: the sides give way.
        let half = all / 2.0;
        let mut had = Vec::new();
        let [(left, a), (right, b)] = [before, &after[..]].map(|names| {
            let mut pieces = make(names);
            let out = fit(&mut pieces, half - CLOSED.0 / 2.0, &[]);
            moving(&mut pieces, &out);
            had.extend(lengths(&pieces));
            (flat(pieces), out)
        });
        let notch = (half - length(&left).max(length(&right))) * 2.0;
        let fitted = Fitted { pieces: had, out: [a, b], cut: before.len(), notch, middle: 0.0, slack: Default::default() };
        return (Sides { left, right, notch, middle: 0.0, slack: Default::default() }, fitted);
    }

    // What one side doesn't need is for the other.
    let least = if up { side::LEAST } else { CLOSED.0 };
    let cut = before.len();
    // Each side as it is drawn, every length on whole pixels.
    let long = |p: &Pieces| {
        let sum = |p: &[(&str, Vec<(Element<Msg>, f32)>)]| p.iter().flat_map(|(_, p)| p).map(|(_, w)| w + ui::whole(GAP)).sum::<f32>();
        [sum(&p[..cut]), sum(&p[cut..])]
    };
    let mut pieces = make(&[before, &after[..]].concat());
    // A side without pieces is not there.
    let sym = sym && long(&pieces).iter().all(|l| *l > 0.0);
    let mut kept: Vec<&'static str> = Vec::new();
    let had = long(&pieces);
    let longer = usize::from(had[1] > had[0]);
    if sym && tucks() {
        let low = Battery::from_sys(st.topic("sys")).is_some_and(|b| b.low());
        for (tuck, _) in TUCKS {
            let now = long(&pieces);
            let more = now[longer] - now[1 - longer];
            let key = slot(&format!("tuck/{tuck}"));
            let was = tween::shown(&key) == Some(1.0);
            let at = pieces.iter().position(|(n, _)| *n == part_of(tuck)).filter(|i| usize::from(*i >= cut) == longer);
            let less = at.filter(|_| more > 0.0 && !(*tuck == "percent" && low)).map(|i| {
                let less = made(pieces[i].0, &[&kept[..], &[*tuck]].concat());
                (i, length(&pieces[i].1) - length(&less), less)
            });
            // Only if that leaves them nearer to each other.
            let good = less.filter(|(_, saves, _)| *saves > 0.0 && *saves <= 2.0 * more + if was { SAME } else { -SAME });
            tween::value(&key, f32::from(u8::from(good.is_some())), 0);
            if let Some((i, _, less)) = good {
                kept.push(tuck);
                pieces[i].1 = less;
            }
        }
    }
    let mut out = fit(&mut pieces, all - least, &kept);
    let [l, r] = long(&pieces);
    let notch = all - pieces.iter().map(|(_, p)| length(p)).sum::<f32>();
    let own = tween::at_rest(|| if up { side::length(st, notch) } else { closed_width(st, notch) });
    let free = (all - l - r - own).max(0.0);
    // What the shorter side lacks, or as much of it as there is.
    let lacks = if sym { (l - r).abs().min(free) } else { 0.0 };
    let mut slack: [(f32, String); 2] = Default::default();
    if lacks > 0.0 {
        let (short, from) = if l < r { (0, 0..cut) } else { (1, cut..pieces.len()) };
        slack[short] = (lacks, breaks(&pieces[from], short == 1));
    }
    let ends = |long: f32| if long > 0.0 { long + ui::whole(GAP) } else { 0.0 };
    let middle = (ends(l) + slack[0].0 - ends(r) - slack[1].0) / 2.0;
    let middle = if middle.abs() < 0.01 { 0.0 } else { middle };

    // With the pointer on it, a side takes of the gap what it needs for what
    // it kept; the notch stays where it is.
    let open = wide(st).filter(|(end, _)| usize::from(*end) == longer && !kept.is_empty() && out.len() == kept.len());
    if let Some((_, reach)) = open {
        let most = [l, r][longer] + (free - lacks) / 2.0;
        let opens: Vec<&str> = TUCKS.iter().filter(|(t, p)| kept.contains(t) && place_of(p).is_some_and(|(_, at)| at <= reach)).map(|(t, _)| *t).collect();
        out.retain(|t| !opens.contains(t));
        for (_, p) in opens.iter().map(|t| (t, part_of(t))) {
            if let Some((name, piece)) = pieces.iter_mut().find(|(n, _)| *n == p) {
                *piece = made(name, &out);
            }
        }
        let rest = [l, r][longer];
        let mut again = Vec::new();
        for tuck in KEPT.iter().copied().filter(|t| opens.contains(t)) {
            let over = long(&pieces)[longer] - most;
            if over <= 0.0 {
                break;
            }
            let Some(i) = pieces.iter().position(|(n, _)| *n == part_of(tuck)) else { continue };
            if tuck == bar_tray::APPS {
                // As many of them as fit, and never less than there was.
                bar_tray::fit(Some(pieces[i].1.iter().map(|(_, w)| w).sum::<f32>() - over));
                pieces[i].1 = made(pieces[i].0, &out);
                if long(&pieces)[longer] > rest {
                    continue;
                }
                bar_tray::fit(None);
            }
            out.push(tuck);
            again.push(tuck);
            pieces[i].1 = made(pieces[i].0, &out);
        }
        // Without a longer one there may be room for some of those.
        for tuck in again.into_iter().rev().filter(|t| *t != bar_tray::APPS) {
            let Some(i) = pieces.iter().position(|(n, _)| *n == part_of(tuck)) else { continue };
            let less: Vec<_> = out.iter().copied().filter(|t| *t != tuck).collect();
            let back = made(pieces[i].0, &less);
            let was = std::mem::replace(&mut pieces[i].1, back);
            if long(&pieces)[longer] <= most {
                out = less;
            } else {
                pieces[i].1 = was;
            }
        }
    }
    moving(&mut pieces, &out);
    let fitted = Fitted { pieces: lengths(&pieces), out: [out.clone(), out], cut, notch, middle, slack: slack.clone() };
    let right = flat(pieces.split_off(cut));
    (Sides { left: flat(pieces), right, notch, middle, slack }, fitted)
}
fn lengths(pieces: &Pieces) -> Vec<(&'static str, Vec<f32>)> {
    pieces.iter().map(|(n, p)| (*n, p.iter().map(|(_, w)| *w).collect())).collect()
}

/// After which piece of a side, seen from its corner, goes what it has of
/// more: after the workspaces, what is next to the notch stays there; without
/// them, about the middle. The key of that piece.
fn breaks(pieces: &[(&'static str, Vec<(Element<Msg>, f32)>)], end: bool) -> String {
    let mut all: Vec<_> = pieces.iter().flat_map(|(n, p)| p.iter().map(move |(e, w)| (*n, e, w + GAP))).collect();
    if end {
        all.reverse();
    }
    let half = all.iter().map(|p| p.2).sum::<f32>() / 2.0;
    let last = all.len().saturating_sub(1);
    let ws = all.iter().position(|p| p.0 == "workspaces").filter(|i| *i < last);
    let mut to = 0.0;
    let off = all.iter().take(last.max(1)).map(|p| {
        to += p.2;
        (to - half).abs()
    });
    let near = off.enumerate().min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i);
    ws.or(near).and_then(|i| all[i].1.key.as_deref().map(str::to_owned)).unwrap_or_default()
}

// ---------------------------------------------------------------- the closed notch

/// What plays, as the closed notch shows it.
#[derive(Clone, Copy)]
pub(super) struct Media<'a> {
    pub player: &'a Value,
    pub playing: bool,
    /// With its buttons and its progress.
    pub controls: bool,
}
impl Media<'_> {
    pub fn run(&self, what: &str) -> Msg {
        Msg::Run(vec!["player".into(), k::vstr(self.player, "name").into(), what.into()])
    }
    /// The icon of what a click does.
    pub fn mark(&self, size: f32) -> Element<Msg> {
        k::either(&slot("pause"), self.playing, (g::PAUSE, g::PLAY), size)
    }
}

/// The last track, to see it go.
pub(super) fn last(st: &State) -> Option<Media<'_>> {
    st.notch.bar.last.as_ref().map(|player| Media { player, playing: k::vstr(player, "status") == "Playing", controls: false })
}

/// The player of the notch: the one of the dashboard, unless only another plays.
fn player(st: &State) -> Option<&Value> {
    let m = st.topic("media");
    let plays = |p: &&Value| k::vstr(p, "status") == "Playing";
    let preferred = super::widgets::player_now(st).unwrap_or(&m["preferred"]);
    Some(preferred)
        .filter(plays)
        .or_else(|| k::items(&m["players"]).iter().find(plays))
        .or(Some(preferred))
        .filter(|p| !k::vstr(p, "title").is_empty() && !k::vstr(p, "name").is_empty())
}

pub(super) fn media(st: &State) -> Option<Media<'_>> {
    let show = cfg::with(|s| s.s("notch.media"));
    if show == "off" {
        return None;
    }
    let b = &st.notch.bar;
    let player = player(st)?;
    let playing = k::vstr(player, "status") == "Playing";
    let over = b.over.as_deref().is_some_and(here);
    // Paused a while ago: the name is back until the pointer comes.
    (playing || b.paused || over).then_some(Media { player, playing, controls: over || show == "always" })
}

/// The middle of the closed notch along the top bar, where it rests, and its
/// width now.
pub fn closed_at(st: &State, screen: Screen) -> (f32, f32) {
    let (middle, w, _) = closed_in(st, screen);
    (middle, w)
}
/// The same, and the widest it could be there between its sides.
pub fn closed_in(st: &State, screen: Screen) -> (f32, f32, f32) {
    // (Each piece of the bar is made to know it.)
    let (middle, notch, slack) = once("ends", || {
        let s = sides(st, screen);
        (s.middle, s.notch, s.slack[0].0 + s.slack[1].0)
    });
    (screen.width as f32 / 2.0 + middle, closed_width(st, notch), notch - slack)
}
fn closed_width(st: &State, room: f32) -> f32 {
    let mut w = SIDES + if media(st).is_some_and(|m| m.controls) { CENTER_MEDIA } else { CENTER };
    for a in activities(st.topic("activity")) {
        w += measured(a).1 + 8.0;
    }
    // Text as it ticks must not move the notch.
    let w = (w / 8.0).ceil() * 8.0;
    // The pieces that never give way can take it all: it stays whole, a circle.
    tween::value(&slot("closed"), w.min(room.floor()).max(CLOSED.1), k::MS)
}

fn closed(st: &State, room: f32) -> Element<Msg> {
    let w = closed_width(st, room);
    let media = media(st);
    let t = tween::value(&slot("plays"), f32::from(u8::from(media.is_some())), k::MS);
    let shown = media.or_else(|| last(st)).filter(|_| t > 0.0);
    let t = if shown.is_some() { t } else { 0.0 };
    // Not twice in the same bar.
    let faceless = cfg::with(|s| s.launcher_photo(false));
    // One name is gone before the other comes.
    let (gone, new) = ((1.0 - 3.0 * t).max(0.0), (1.5 * t - 0.5).max(0.0));
    let (mut faces, mut names) = (Vec::new(), Vec::new());
    if t < 1.0 {
        if !faceless {
            faces.push(avatar().with(|s| s.opacity = 1.0 - t));
        }
        names.push(today().expand(true).with(|s| s.opacity = gone));
    }
    if let Some(m) = &shown {
        faces.push(cover(st, m).with(|s| s.opacity *= t));
        names.push(playing(st, m).expand(true).with(|s| s.opacity = new));
    }
    // Without a face, the name is in the center of the notch.
    let mut parts = Vec::new();
    if faces.is_empty() {
        names[0].style.margin.left = FACELESS;
    } else {
        parts.extend([reach(ui::overlay(faces)), sep().with(|s| s.opacity = if faceless { t } else { 1.0 })]);
    }
    parts.push(reach(ui::overlay(names)).expand(true));
    parts.extend(activities(st.topic("activity")));
    parts.extend([sep(), bell(st)]);
    let row = ui::row(parts).spacing(8.0);
    let out = output();
    frame::hanging(row, w, CLOSED.1, CLOSED.1 / 2.0, Edges::vh(0.0, 10.0))
        // (A pane casts as much as its rim is wide.)
        .with(|s| if super::rec::covers(st) { s.rim = 2.0 })
        .on_click(Msg::Notch(Notch::Dash))
        .on_right_click(settings())
        .on_hover(move |h| Msg::Notch(Notch::Bar(Act::Over(out.clone(), h))))
        .on_scroll(|d| Msg::Notch(Notch::Bar(Act::Wheel(d))))
        .key(CLOSED_KEY)
}

/// Opens the settings of the bar, or closes them.
pub(super) fn settings() -> Msg {
    Msg::Toggle(super::super::settings::WINDOW)
}

/// A part of the closed notch that brings out the player's buttons.
pub(super) fn reach(e: Element<Msg>) -> Element<Msg> {
    let out = output();
    e.on_hover(move |h| Msg::Notch(Notch::Bar(Act::Reach(out.clone(), h))))
}

/// The day of the week and the date, as the notch says them.
pub(super) fn today_words() -> (String, String) {
    let now = chrono::Local::now();
    let say = |format: &str| cfg::format_clock(format, &now).unwrap_or_default();
    let (day, date) = (say("%A"), say(crate::i18n::short_date()));
    (crate::i18n::capital(&day), date)
}

/// What the notch says at rest: the day it is.
fn today() -> Element<Msg> {
    let (day, date) = today_words();
    let date = k::label(date, k::BODY, FontWeight::Medium).with(|s| s.color = Some(k::text2()));
    let middle = |e: Element<Msg>| e.valign(Align::Center);
    ui::row(vec![ui::spacer(), middle(k::bold(day)), middle(date), ui::spacer()]).spacing(6.0)
}

fn picture(path: impl Into<std::path::PathBuf>, radius: f32) -> Element<Msg> {
    ui::image(path, true).halign(Align::Center).valign(Align::Center).with(|s| {
        s.width = Some(ROUND);
        s.height = Some(ROUND);
        s.radius = Radius::all(radius);
    })
}
pub(super) fn avatar() -> Element<Msg> {
    picture(aylur::avatar_path(), ROUND / 2.0)
}
/// The cover; the one of the next track shows over it.
pub(super) fn cover(st: &State, m: &Media) -> Element<Msg> {
    let shown = tween::value(&slot("playing"), if m.playing { 1.0 } else { 0.45 }, k::MS);
    let one = |file: &str| {
        if !file.is_empty() {
            return picture(file, 8.0);
        }
        ui::row(vec![k::glyph(g::MUSIC, 14.0).expand(true)]).halign(Align::Center).valign(Align::Center).with(|s| {
            s.width = Some(ROUND);
            s.height = Some(ROUND);
            s.radius = Radius::all(8.0);
            let (back, ink) = if theme::is_glass() { (p::on_soft().0, p::on_ink()) } else { (k::bg().mix(k::accent(), 0.8), k::accent()) };
            s.background = Some(back);
            s.color = Some(ink);
        })
    };
    st.notch.bar.cover.draw(&slot("cover"), k::vstr(m.player, "cover"), false, one).with(|s| s.opacity *= shown)
}

/// How far the track is, in steps too small to see: the bar is only painted
/// when there is one. Only a jump glides, and it stays where it was once the
/// player is gone.
pub(super) fn played(st: &State, m: &Media) -> f32 {
    let key = slot("played");
    let shown = tween::shown(&key);
    let at = &st.topic("media_positions")[k::vstr(m.player, "name")];
    let length = k::vnum(m.player, "length");
    let at = match (at.is_null(), length > 0.0) {
        (true, _) => shown.unwrap_or(0.0),
        (false, true) => ((k::vnum(at, "position") / length).clamp(0.0, 1.0) * 100.0).floor() as f32 / 100.0,
        (false, false) => 0.0,
    };
    let jump = shown.is_some_and(|s| (s - at).abs() > 0.03);
    tween::value(&key, at, if jump { k::MS } else { 0 })
}

/// The title, and with the pointer on it the buttons and how far it is.
fn playing(st: &State, m: &Media) -> Element<Msg> {
    let open = tween::value(&slot("media"), f32::from(u8::from(m.controls)), k::MS);
    let title = st.notch.bar.title.draw(&slot("title"), k::vstr(m.player, "title"), true, |t| k::bold(t).halign(Align::Center).valign(Align::Center));
    let mut left = vec![title];
    if open > 0.0 {
        if k::vnum(m.player, "length") > 0.0 {
            let bar = ui::progress(played(st, m), Direction::Row, k::common(), k::accent(), 3.0);
            left.push(bar.with(|s| {
                s.height = Some(3.0 * open);
                s.opacity = open;
            }));
        }
    }
    let left = ui::column(left).spacing(4.0 * open).valign(Align::Center).expand(true);
    if open <= 0.0 {
        return left;
    }
    let button = |icon: Element<Msg>, what: &str, can: bool| {
        let e = k::bare(icon, BUTTON, m.run(what)).valign(Align::Center).with(|s| {
            s.width = Some(BUTTON * open);
            s.radius = Radius::all(10.0);
            s.opacity = open * if can { 1.0 } else { 0.35 };
        });
        e.hover(Style { background: Some(k::common()), ..Style::new() })
    };
    ui::row(vec![
        left,
        button(k::glyph(g::PREV, MARK), "prev", k::vbool(m.player, "canPrev")).with(|s| s.margin.left = 8.0 * open),
        button(m.mark(MARK), "play-pause", true),
        button(k::glyph(g::NEXT, MARK), "next", k::vbool(m.player, "canNext")),
    ])
}

/// What the `activity` topic says is going on.
pub(super) fn activities(topic: &Value) -> Vec<Element<Msg>> {
    let now = ui::transition::wall_ms();
    k::items(&topic["items"]).iter().map(|a| activity(a, now)).collect()
}
fn activity(a: &Value, now: i64) -> Element<Msg> {
    let color = match k::vstr(a, "tint") {
        "red" => alarm(),
        "green" => k::green(),
        "yellow" => k::yellow(),
        "pink" => k::pink(),
        _ => bare_tint(),
    };
    let icon = k::glyph(k::vstr(a, "icon"), 16.0);
    let mut parts = vec![match a["progress"].as_f64() {
        Some(p) => ui::ring(p as f32, 2.0, k::line(), color, Some(k::glyph(k::vstr(a, "icon"), 11.0).with(|s| {
            s.width = Some(18.0);
            s.height = Some(18.0);
        })))
        .valign(Align::Center),
        None => icon,
    }];
    let text = match (a["until"].as_i64(), a["since"].as_i64()) {
        (Some(t), _) => span(t.saturating_sub(now).saturating_add(999) / 1000),
        (_, Some(t)) => span(now.saturating_sub(t) / 1000),
        _ => k::vstr(a, "text").to_owned(),
    };
    if !text.is_empty() {
        parts.push(k::bold(text).valign(Align::Center));
    }
    let e = ui::row(parts).spacing(6.0).with(|s| s.color = Some(color));
    let run: Vec<String> = k::items(&a["run"]).iter().filter_map(|w| w.as_str().map(str::to_owned)).collect();
    match run.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => e,
        // A place of the notch opens here; the rest goes to the services.
        ["notch", w] if Page::parse(w).is_some() => e.on_click(Msg::Notch(Notch::Toggle(Page::parse(w).unwrap()))),
        ["notch", w] if Pop::parse(w).is_some() => e.on_click(Msg::Notch(Notch::Pop(Pop::parse(w).unwrap()))),
        _ => e.on_click(Msg::Run(run)),
    }
}
/// Seconds as `1:02:03` or `2:03`.
fn span(secs: i64) -> String {
    let s = secs.max(0);
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s % 3600 / 60, s % 60),
    }
}

/// Notifications waiting, or do not disturb (the right button changes it).
pub(super) fn bell(st: &State) -> Element<Msg> {
    let n = st.topic("notifications");
    let quiet = k::vbool(&n["dnd"], "enabled") || k::vbool(&n["dnd"], "active");
    let (icon, color) = match (quiet, k::vnum(n, "count") > 0.0) {
        (true, _) => (BELL_Z, k::text2()),
        (_, true) => (BELL_RINGING, k::accent_glyph()),
        _ => (g::BELL, k::text()),
    };
    // One more rings it, if it is not asked to be quiet.
    let many = if quiet { 0 } else { k::vnum(n, "count") as i64 };
    ui::row(vec![k::glyph(icon, k::ICON).expand(true).counts("notices", many)])
        .tells("quiet", quiet)
        .valign(Align::Center)
        .with(|s| {
            s.width = Some(ROUND);
            s.height = Some(ROUND);
            s.radius = Radius::all(8.0);
            s.color = Some(color);
        })
        .hover(Style { background: Some(k::common()), ..Style::new() })
        .tooltip(if quiet { tr("No molestar", "Do not disturb") } else { tr("Notificaciones", "Notifications") })
        .on_click(Msg::Notch(Notch::Toggle(Page::Widgets)))
        .on_right_click(Msg::Run(vec!["notify".into(), "dnd".into()]))
}
const BELL_RINGING: &str = "\u{e5e8}";
const BELL_Z: &str = "\u{e5ee}";

/// The `notch_bar` window.
pub fn view(st: &State, screen: Screen) -> Element<Msg> {
    let open = page(st).filter(|_| here(&st.notch.page_out) && !frame::on_icon(st));
    let room = open.map_or([f32::INFINITY; 2], |p| once("room", || room_beside(screen, frame::span(st, screen, p))));
    draw(st, screen, true, room)
}
/// How long each side may be beside something that starts at `x` and is `w` wide.
pub(super) fn room_beside(screen: Screen, (x, w): (f32, f32)) -> [f32; 2] {
    [x, screen.width as f32 - x - w].map(|free| free - 2.0 * frame::JOINT - GAP)
}
/// Where the island before the notch of the top bar ends and the one after it
/// starts, once both rest in that `room`. None: there is no such island.
pub(super) fn ends_beside(st: &State, screen: Screen, room: [f32; 2]) -> [Option<f32>; 2] {
    let [left, right] = tween::at_rest(|| {
        let ([l, r], _) = apart(sides(st, screen), true, room);
        [island(l, false), island(r, true)].map(|e| measured(e).1)
    });
    [Some(left), Some(screen.width as f32 - right)].map(|at| at.filter(|at| *at > 0.0 && *at < screen.width as f32))
}

/// `moving`: what comes and goes glides, else everything rests. `room`: how
/// far from its corner a piece of each side may end. Beside the open notch
/// that is where the joint of its island touches the joint of the notch: any
/// closer, and what the two leave of the screen between them is a spike.
fn draw(st: &State, screen: Screen, moving: bool, room: [f32; 2]) -> Element<Msg> {
    point(st);
    contour::point(st, screen);
    let sides = sides(st, screen);
    let notch = closed(st, sides.notch);
    let hangs = moving.then(|| frame::hangs(st, screen));
    let pills = laid(sides, notch, hangs, room, screen.width as f32).with(|s| s.height = Some(super::ZONE));
    // The window goes on below for the shadows (`super::below`).
    ui::column(vec![pills]).with(|s| {
        s.font = Some(Font::Condensed);
        s.font_size = Some(k::BODY);
        s.color = Some(k::text());
    })
}

/// The two islands and the notch, which goes to its place little by little
/// while they get longer or shorter, in the same time as they do; under them,
/// what is black between them for what hangs from the bar (`hangs`, None:
/// everything rests), which is `long`.
pub(super) fn laid(sides: Sides, mut notch: Element<Msg>, hangs: Option<[Option<Hang>; 2]>, room: [f32; 2], long: f32) -> Element<Msg> {
    let now = tween::value(&slot("halfway"), sides.middle, k::MS);
    let ([left, right], lengths) = apart(sides, hangs.is_some(), room);
    let (mut left, mut right) = (island(left, false), island(right, true));
    let dir = if upright() { Direction::Column } else { Direction::Row };
    if upright() {
        (left, right) = (left.halign(side::edge()), right.halign(side::edge()));
    }
    let hangs = hangs.filter(|h| h.iter().enumerate().any(|(i, h)| h.is_some() || stains(i)));
    let own = |e: &Element<Msg>| if upright() { ui::size_of(e, super::ZONE, 8192.0).1 } else { ui::width_of(e, 8192.0, super::ZONE) };
    let ends = (now != 0.0).then(|| [own(&left), own(&right)]);
    // The layout has it halfway between what shows, or in the very middle.
    let off = ends.map(|[l, r]| now - (l - r) / 2.0);
    // Measuring them in each frame costs as much as the rest of this.
    let ends = hangs.is_some().then(|| ends.unwrap_or(lengths));
    #[cfg(test)]
    if let Some([l, r]) = ends.filter(|_| !tween::moving(window())) {
        assert!((l - own(&left)).abs() < 0.01 && (r - own(&right)).abs() < 0.01, "{l} {r}, they are {} {}", own(&left), own(&right));
    }
    let (mut under, mut filled) = (Vec::new(), Vec::new());
    if let Some((hangs, [l, r])) = hangs.zip(ends) {
        // As the layout does it, on the pixels of the screen.
        let scale = ui::scale::global();
        let px = |v: f32| scale.px(v);
        let (l, r, whole) = (px(l), px(r), px(long));
        // (It says how long it is.)
        let middle = if upright() { notch.style.height } else { notch.style.width };
        let (at, took) = ui::center_slot(whole, l, r, px(middle.unwrap_or_else(|| own(&notch))), off.map(px));
        let aside = if upright() { px(side::AROUND) } else { 0.0 };
        let islands = [(0.0, l), (at.round() + aside, (at + took).round() - aside), (whole - r, whole)].map(|(a, b)| (a / scale.factor(), b / scale.factor()));
        let (mut black, mut ends) = (Vec::new(), Vec::new());
        for (i, h) in hangs.iter().enumerate() {
            let (now, end) = self::black(i, h.as_ref(), &union::parts(&islands, &black), long);
            black.extend(now);
            ends.extend(end);
        }
        for (part, of) in union::merged(&islands, &black) {
            if of.len() == 1 && islands[of[0]] == part {
                continue;
            }
            // One box instead of theirs.
            for i in of {
                match i {
                    0 => bare(&mut left),
                    1 if upright() => side::bare(&mut notch),
                    1 => bare(&mut notch),
                    _ => bare(&mut right),
                }
            }
            under.push(stretch(part, long));
        }
        // It takes the pointer between them, where it will be once it is still:
        // what moves is only the box.
        for (part, of) in union::merged(&islands, &ends) {
            let mut from = part.0;
            for i in of {
                filled.push((from, islands[i].0));
                from = islands[i].1;
            }
            filled.push((from, part.1));
        }
    }
    let pills = ui::center_box(dir, Some(left), Some(notch), Some(right));
    let pills = match off {
        Some(off) => pills.halfway(off),
        None => pills,
    };
    let fills = filled.into_iter().filter(|(a, b)| b - a >= 1.0).map(|part| fill(part, long));
    ui::overlay([ui::overlay(under), pills].into_iter().chain(fills).collect())
}
/// What is black between two islands is a part of the bar: a click there is
/// neither on the window behind nor out of the menu, and does nothing; the
/// other button does what it does on an island.
fn fill(part: Span, long: f32) -> Element<Msg> {
    let e = along(ui::row(vec![]), part, long).on_click(Msg::Many(Vec::new())).on_right_click(settings());
    e.cursor(ui::Cursor::Default).with(|s| if upright() { s.width = Some(super::ZONE) } else { s.height = Some(super::ZONE) })
}
fn bare(e: &mut Element<Msg>) {
    e.style.background = None;
    e.style.shadows.clear();
}

/// The black goes ahead of what opens along the bar, and leaves after it: a
/// bit more than a panel takes to close, or to go from one piece to another
/// (`ui::morph`).
const LEAD_MS: u32 = 100;
const JOIN_MS: u32 = 270;
/// What hangs from the bar, as `frame::hangs` has it: a popup, and the notch.
fn stain(which: usize, what: &str) -> String {
    slot(&format!("black/{which}/{what}"))
}
/// There is still something of its black.
fn stains(which: usize) -> bool {
    ["from", "to"].iter().any(|end| {
        let key = stain(which, end);
        tween::glides(&key) || tween::shown(&key) != tween::shown(&stain(which, &format!("home-{end}")))
    })
}
/// What of the bar is black now for that one, and what will be. It comes out of
/// its piece, where the bar is black already, and goes back there once it closes.
fn black(which: usize, hang: Option<&Hang>, islands: &[Span], long: f32) -> (Option<Span>, Option<Span>) {
    let keys = ["from", "to"].map(|end| (stain(which, end), stain(which, &format!("home-{end}"))));
    let open = stain(which, "open");
    let Some(hang) = hang else {
        tween::value(&open, 0.0, 0);
        if !stains(which) {
            return (None, None);
        }
        let mut there = true;
        let [a, b] = keys.map(|(key, home)| {
            let home = tween::shown(&home).unwrap_or(0.0);
            let now = tween::trail(&key, home, JOIN_MS);
            there &= now == home;
            now
        });
        return ((!there).then_some((a, b)), None);
    };
    let fresh = tween::shown(&open) != Some(1.0) && !stains(which);
    tween::value(&open, 1.0, 0);
    let homes = [hang.home.0, hang.home.1];
    let to = match hang.takes {
        Takes::Part(menu) => union::black(islands, menu, long).into(),
        Takes::Fills(ends) => [0, 1].map(|i| ends[i].unwrap_or(homes[i])),
    };
    let mut now = [0.0; 2];
    for (i, (key, home)) in keys.iter().enumerate() {
        tween::value(home, homes[i], 0);
        if fresh {
            // The round corners of its island may be right there. Where nothing
            // is filled there is no black past it at all.
            let past = if to[i] == homes[i] { 0.0 } else { union::REACH };
            tween::value(key, homes[i] + if i == 0 { -past } else { past }, 0);
        }
        let shown = tween::shown(key).unwrap_or(to[i]);
        let out = if i == 0 { to[i] <= shown } else { to[i] >= shown };
        now[i] = if out { tween::value(key, to[i], LEAD_MS) } else { tween::trail(key, to[i], JOIN_MS) };
    }
    (Some((now[0], now[1])), Some((to[0], to[1])))
}

/// The box of an island: it hangs from the edge of the screen as the notch does.
pub(super) fn black_box(e: Element<Msg>, edge: Side) -> Element<Msg> {
    let r = super::ZONE / 2.0;
    let round = |a: Side, b: Side| if a == edge || b == edge { 0.0 } else { r };
    e.with(|s| {
        s.fill(k::surface());
        s.radius = Radius {
            tl: round(Side::Top, Side::Left),
            tr: round(Side::Top, Side::Right),
            br: round(Side::Bottom, Side::Right),
            bl: round(Side::Bottom, Side::Left),
        };
        s.joint = frame::JOINT;
        s.shadows = contour::of_bar();
        if upright() {
            s.width = Some(super::ZONE);
        } else {
            s.height = Some(super::ZONE);
        }
    })
}
/// The edge of the screen the bar being drawn is on.
fn edge() -> Side {
    match window() {
        BAR => Side::Top,
        "bar_left" => Side::Left,
        _ => Side::Right,
    }
}
/// The box of what is one along a bar `long`. At a corner it goes on past it.
fn stretch((from, to): Span, long: f32) -> Element<Msg> {
    let past = |at: f32, out: f32| if at <= 0.0 { out } else { at };
    along(black_box(ui::row(vec![]), edge()), (past(from, -ui::shape::HUG), long - past(long - to, -ui::shape::HUG)), long)
}
/// `e` on the edge of the screen, in that part of a bar `long`.
fn along(e: Element<Msg>, (from, to): Span, long: f32) -> Element<Msg> {
    if upright() {
        e.halign(side::edge()).with(|s| (s.margin.top, s.margin.bottom) = (from, long - to))
    } else {
        e.valign(Align::Start).with(|s| (s.margin.left, s.margin.right) = (from, long - to))
    }
}

/// One side of the bar: its pieces in a box that hangs from the edge of the
/// screen as the notch does, around the corner where the bar starts or, at
/// the `end`, the one where it ends. Nothing without pieces.
pub(super) fn island(pieces: Vec<Element<Msg>>, end: bool) -> Element<Msg> {
    if pieces.is_empty() {
        return line(pieces);
    }
    let hug = match (upright(), end) {
        (false, false) => Side::Left,
        (false, true) => Side::Right,
        (true, false) => Side::Top,
        (true, true) => Side::Bottom,
    };
    let e = black_box(line(pieces), edge()).with(|s| {
        s.hug = Some(hug);
        s.padding = if upright() { Edges::vh(0.0, GAP) } else { Edges::vh(GAP, 0.0) };
    });
    // The other button anywhere on the bar is its settings; a piece that has
    // its own use for it keeps it.
    let e = e.on_right_click(settings());
    let out = output();
    let e = if tucks() { e.on_hover(move |h| Msg::Notch(Notch::Bar(Act::Side(end, out.clone(), h)))) } else { e };
    // The last pill is as far from the end as from the edge.
    e.with(|s| {
        let pad = match (upright(), end) {
            (true, false) => &mut s.padding.bottom,
            (true, true) => &mut s.padding.top,
            (false, false) => &mut s.padding.right,
            (false, true) => &mut s.padding.left,
        };
        *pad = GAP;
    })
}

/// The margin of a piece on the side of the corner of the screen, or on the
/// other one: the pieces at the `end` hang from the far corner.
fn beside(s: &mut Style, end: bool) -> &mut f32 {
    match (upright(), end) {
        (true, false) => &mut s.margin.top,
        (true, true) => &mut s.margin.bottom,
        (false, false) => &mut s.margin.left,
        (false, true) => &mut s.margin.right,
    }
}

/// Both sides with their gaps. `moving`: a piece that comes fades in while
/// the others make it room, and one that goes leaves it little by little. The
/// ones that end past `room` from their corner go too: the end of their island
/// goes back over them, and they are where they were when it comes again. And
/// how long the island of each is (moving, but for a pixel).
fn apart(sides: Sides, moving: bool, room: [f32; 2]) -> ([Vec<Element<Msg>>; 2], [f32; 2]) {
    let gapped = |e: Element<Msg>, end| e.with(|s| *beside(s, end) = GAP);
    let air = |long: f32| ui::row(vec![]).with(|s| if upright() { s.height = Some(long) } else { s.width = Some(long) });
    let (whole, hears) = (paced(), tucks());
    let place = |mut pieces: Vec<(Element<Msg>, f32)>, names: &[&'static str], (slack, after): (f32, String), end: bool| {
        // From the corner.
        if end {
            pieces.reverse();
        }
        let mut side = Laid::default();
        if !moving {
            for (e, long) in pieces {
                let breaks = slack > 0.0 && e.key.as_deref() == Some(after.as_str());
                side.all.push(Part { name: "", e: Some(e), long, own: long, takes: long, ends: 0.0, fits: true });
                side.all.extend(breaks.then(|| Part { name: "", e: None, long: slack, own: slack, takes: slack, ends: 0.0, fits: true }));
            }
            return side;
        }
        let room = room[usize::from(end)];
        let mut pieces = pieces.into_iter().peekable();
        for name in names.iter().rev().copied() {
            let own = key(if name == "tray" { bar_tray::PILL } else { name });
            let now = pieces.next_if(|(e, _)| e.key.as_deref() == Some(own.as_str()));
            let long = now.as_ref().map_or(0.0, |(_, w)| w + ui::whole(GAP));
            // One already there changes its size at once, and the ones after it
            // go to their place: little by little, that has no room left for
            // one that goes and what comes back in its place, and the notch
            // goes with them (the tray has a pace of its own).
            let there = now.is_some() && tween::shown(&slot(&format!("in/{name}"))).is_none_or(|v| v >= 1.0);
            let paced = whole && name != "tray";
            let takes = tween::value(&slot(&format!("room/{name}")), long, if there && !paced { 0 } else { k::MS });
            // On its way it may still have what it will not (`there`).
            let (e, drawn) = match now {
                Some((e, _)) if takes != long => {
                    let (e, w) = measured(e);
                    (Some(e), w + ui::whole(GAP))
                }
                now => (now.map(|(e, _)| e), long),
            };
            side.add(room, Part { name, e, long, own: drawn, takes, ends: 0.0, fits: true });
            // What the side has of more to be as long as the other.
            let long = if after == own { slack } else { 0.0 };
            let takes = tween::value(&slot(&format!("slack/{name}")), long, k::MS);
            if long > 0.0 || takes > 0.0 {
                side.add(room, Part { name: "", e: None, long, own: long, takes, ends: 0.0, fits: true });
            }
        }
        debug_assert!(pieces.next().is_none(), "a piece out of order");
        side
    };
    let [left, right] = lines_up();
    let [l, r] = sides.slack;
    let (left, right) = (place(sides.left, &left, l, false), place(sides.right, &right, r, true));
    // With both cut, one ends where the other does.
    let cut = |s: &Laid, end: bool| s.rest > room[usize::from(end)];
    let most = if cfg::with(|s| s.notch_sym()) && cut(&left, false) && cut(&right, true) { left.kept.max(right.kept) } else { 0.0 };
    let one = |side: Laid, end: bool| {
        let mut out = Vec::new();
        let (over, room) = (cut(&side, end), room[usize::from(end)]);
        let Laid { all, total, kept, .. } = side;
        let mut long = total;
        if !moving {
            out.extend(all.into_iter().map(|p| p.e.map_or_else(|| air(p.long), |e| gapped(e, end))));
        } else {
            // The island ends with its last piece, or as far as it may.
            let at = slot(if end { "kept/right" } else { "kept/left" });
            let less = tween::value(&format!("{at}/less"), f32::from(u8::from(over)), k::MS);
            let kept = if over { kept.max(most.min(room)) } else { tween::shown(&at).unwrap_or(total) };
            let kept = tween::value(&at, kept, if less > 0.0 { k::MS } else { 0 });
            let last = total + (kept.min(total) - total) * less;
            long = last;
            for Part { name, e, own, takes, ends, fits, .. } in all {
                // Past the end nothing shows; inside again, it fades in.
                let past = if less > 0.0 { (ends - last).max(0.0) } else { 0.0 };
                let (lack, takes) = (own - takes, (takes - past).max(0.0));
                if name.is_empty() {
                    out.extend((takes > 0.0).then(|| air(takes)));
                    continue;
                }
                let shown = tween::value(&slot(&format!("in/{name}")), f32::from(u8::from(e.is_some() && fits && past < OVER)), k::MS);
                let shown = shown * (1.0 - past / OVER).max(0.0);
                match e {
                    // Nothing to click or to point at once it is out of sight.
                    Some(e) if shown > 0.0 || past == 0.0 => {
                        let e = gapped(e, end).with(|s| {
                            s.opacity *= shown;
                            // What it still lacks is under the next one, which
                            // is drawn later, so that what it had stays put
                            // (the forecast is before the hour); what is past
                            // the end, out there.
                            *beside(s, name != "clock") -= lack;
                            *beside(s, !end) -= own - lack - takes;
                        });
                        let monitor = output();
                        // (The others say it with `Act::Hover`.)
                        let hears = hears && e.on_hover.is_none();
                        out.push(if hears { e.on_hover(move |h| if h { Msg::Notch(Notch::Bar(Act::On(name, monitor.clone()))) } else { Msg::Many(Vec::new()) }) } else { e });
                    }
                    _ if takes > 0.0 => out.push(air(takes)),
                    _ => {}
                }
            }
        }
        if end {
            out.reverse();
        }
        let long = if out.is_empty() { 0.0 } else { long + ui::whole(GAP) };
        (out, long)
    };
    let ((left, l), (right, r)) = (one(left, false), one(right, true));
    ([left, right], [l, r])
}
/// A piece in its place, or what a side has of more (no name). `ends`: how far
/// from its corner. `fits`: not past the room of its side.
struct Part {
    name: &'static str,
    e: Option<Element<Msg>>,
    long: f32,
    /// How long it is as it is drawn.
    own: f32,
    takes: f32,
    ends: f32,
    fits: bool,
}
/// A side from its corner: what it takes now, what it will take, and how much
/// of that has room.
#[derive(Default)]
struct Laid {
    all: Vec<Part>,
    total: f32,
    rest: f32,
    kept: f32,
}
impl Laid {
    fn add(&mut self, room: f32, mut p: Part) {
        (self.total, self.rest) = (self.total + p.takes, self.rest + p.long);
        (p.ends, p.fits) = (self.total, self.rest <= room);
        if p.fits {
            self.kept = self.rest;
        }
        self.all.push(p);
    }
}
/// A piece fades out while its island ends so many px before it does.
const OVER: f32 = 16.0;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{Settings, Val};
    use serde_json::json;

    #[test]
    fn no_pill_gets_to_the_notch() {
        let mut app = super::super::super::ShellApp::new();
        let topics = &mut app.st.topics;
        topics.insert("sys", json!({"battery": {"percent": 100, "status": "Charging"}}));
        topics.insert("weather", json!({"code": 0, "is_day": true}));
        topics.insert("media", json!({"preferred": {"name": "a", "title": "A song", "status": "Playing"}, "players": []}));
        app.st.notch.bar.over = Some(String::new());
        let now = chrono::Utc::now().timestamp_millis();
        app.st.topics.insert("activity", json!({"items": [{"id": "a", "icon": "x", "until": now + 5_000_000}, {"id": "b", "icon": "x", "until": now + 5_000_000}]}));
        // A normal clock, and one so long that pieces have to go.
        for format in ["%I:%M %p", "%A %d %B %Y, week %V, %I:%M:%S %p"] {
            let mut s = Settings::builtin();
            s.set("bar.clock_format", Val::Str(format.into())).unwrap();
            cfg::install(s);
            for width in [1024, 1280, 1600, 2048, 2560] {
                tween::forget(BAR);
                let screen = Screen { width, height: 1280 };
                let el = view(&app.st, screen);
                let at = |key: &str| ui::locate(&el, width as f32, super::super::ZONE, key);
                let (x, _, w, _) = at("notch-closed").unwrap();
                let [left, right] = ends(view(&app.st, screen), width);
                let (before, after) = (x - left, width as f32 - right - x - w);
                assert!((before - after).abs() < 1.0 && before >= 2.0 * frame::JOINT, "{width}: {before} and {after}");
                // (At 1024 that clock alone takes more than half of the bar.)
                assert!(w >= if width == 1024 { CLOSED.1 } else { CLOSED.0 }, "{width}: {w}");
                let mut end = 0.0;
                for name in ["launcher", "overview"] {
                    if let Some((px, _, pw, _)) = at(&key(name)) {
                        assert!(px >= end && px + pw <= x, "{width} {format} {name}");
                        end = px + pw;
                    }
                }
                let mut end = x + w;
                for name in ["presets", "tools", "controls", "battery", "clock", "power"] {
                    if let Some((px, _, pw, _)) = at(&key(name)) {
                        assert!(px >= end && px + pw <= width as f32, "{width} {format} {name}");
                        end = px + pw;
                    }
                }
                assert!(at(&key("clock")).is_some() && at(&key("power")).is_some());
            }
        }
        cfg::install(Settings::builtin());
    }

    #[test]
    fn the_player_does_not_push_the_bell_away_from_the_pointer() {
        let mut app = super::super::super::ShellApp::new();
        app.st.topics.insert("media", json!({"preferred": {"name": "a", "title": "A song", "status": "Playing"}, "players": []}));
        let mut controls = |act: Act| {
            update(&mut app.st, act);
            media(&app.st).unwrap().controls
        };
        let out = String::new;
        assert!(!controls(Act::Over(out(), true)), "straight to the bell");
        assert!(controls(Act::Reach(out(), true)));
        assert!(controls(Act::Reach(out(), false)), "from the player to the bell");
        assert!(!controls(Act::Over(out(), false)));
    }

    #[test]
    fn a_pill_lights_up_on_the_monitor_of_its_popup() {
        let mut app = super::super::super::ShellApp::new();
        let st = &mut app.st;
        st.open.insert(super::super::POP);
        st.notch.pop = Some(Pop::Clock);
        super::super::opened_on(st, super::super::POP, "eDP-1");
        let accent = Some(k::accent());
        let back = |st: &State, out: &str| {
            tween::forget(BAR);
            let pill = on_output(out, || piece(st, Screen { width: 2048, height: 1280 }, "clock", &[])).remove(0);
            pill.style.background
        };
        assert_eq!(back(st, "eDP-1"), accent);
        assert_ne!(back(st, "HDMI-1"), accent);
        // X11 has only one bar.
        assert_eq!(back(st, ""), accent);
    }

    #[test]
    fn the_open_notch_cuts_no_pill() {
        let mut app = super::super::super::ShellApp::new();
        app.st.topics.insert("sys", json!({"battery": {"percent": 100, "status": "Charging"}}));
        app.st.open.insert(super::super::NOTCH);
        for width in [1024, 1280, 1366, 1600, 2048, 3440] {
            let screen = Screen { width, height: 800 };
            app.st.notch.page = None;
            tween::forget(BAR);
            let names = ["launcher", "overview", "presets", "tools", "controls", "battery", "clock", "power"];
            let rest: Vec<_> = names.map(|n| (n, pill_box(&app.st, screen, n))).into_iter().filter_map(|(n, b)| Some((n, b?))).collect();
            for p in Page::ALL {
                app.st.notch.page = Some(*p);
                tween::forget(BAR);
                let el = view(&app.st, screen);
                let (x, w) = frame::span(&app.st, screen, *p);
                let (from, to) = (x - 2.0 * frame::JOINT - GAP, x + w + 2.0 * frame::JOINT + GAP);
                for (name, (x, y, w, h)) in &rest {
                    let clear = x + w <= from || *x >= to;
                    let now = ui::locate(&el, width as f32, super::super::ZONE, &key(name));
                    // Gone, or right where it was.
                    assert_eq!(now, clear.then_some((*x, *y, *w, *h)), "{width} {p:?} {name}");
                    // The popups still know its place.
                    assert_eq!(pill_box(&app.st, screen, name), Some((*x, *y, *w, *h)));
                }
            }
        }
        tween::forget(BAR);
    }

    /// While an island goes back its pieces stay where they are, and none shows
    /// out of it; with the notch closed again it is as it was, and rests.
    #[test]
    fn an_island_goes_back_over_its_pieces() {
        let mut app = super::super::super::ShellApp::new();
        let mut s = Settings::builtin();
        s.set("notch.enabled", Val::Str("on".into())).unwrap();
        cfg::install(s);
        app.st.topics.insert("sys", json!({"battery": {"percent": 100, "status": "Charging"}}));
        app.st.open.insert(super::super::NOTCH);
        let (width, t0) = (1280, Instant::now());
        let screen = Screen { width, height: 800 };
        let names = ["launcher", "overview", "presets", "tools", "controls", "battery", "clock", "power"];
        let rest = names.map(|n| pill_box(&app.st, screen, n));
        tween::forget(BAR);
        let mut at = |page: Option<Page>, ms: u64| {
            app.st.notch.page = page;
            ui::transition::set_now(Some(t0 + Duration::from_millis(ms)));
            let [left, right] = ends(view(&app.st, screen), width);
            let el = view(&app.st, screen);
            for (name, rest) in names.iter().zip(rest) {
                let Some((x, y, w, h)) = ui::locate(&el, width as f32, super::super::ZONE, &key(name)) else { continue };
                assert_eq!(Some((x, y, w, h)), rest, "{name} at {ms}");
                let out = if x < 640.0 { x + w - left } else { width as f32 - right - x };
                assert!(out < OVER, "{name} at {ms}: {out} px out of its island");
            }
            (left, right)
        };
        let whole = at(None, 0);
        let (mut was, mut half) = (whole, 0);
        for ms in (0..=400).step_by(20) {
            let now = at(Some(Page::Widgets), ms);
            assert!(now.0 <= was.0 && now.1 <= was.1, "{ms}: {now:?} after {was:?}");
            half += usize::from(now != was);
            was = now;
        }
        assert!(was.0 < whole.0 && was.1 < whole.1, "{was:?} of {whole:?}");
        assert!(half > 5 || ui::transition::motion() != ui::transition::Motion::Full, "it goes little by little: {half}");
        for ms in (400..=1200).step_by(20) {
            let now = at(None, ms);
            assert!(now.0 >= was.0 && now.1 >= was.1, "{ms}: {now:?} after {was:?}");
            was = now;
        }
        assert_eq!(was, whole);
        assert!(!tween::moving(BAR));
        ui::transition::set_now(None);
        cfg::install(Settings::builtin());
        tween::forget(BAR);
    }

    /// Where each island ends towards the notch, from its corner; 0 without
    /// pieces.
    fn ends(el: Element<Msg>, width: u32) -> [f32; 2] {
        let ui::Kind::Box { mut children, .. } = el.kind else { panic!() };
        let ui::Kind::Overlay { children: mut layers } = children.remove(0).kind else { panic!() };
        let mut pills = layers.remove(1);
        let ui::Kind::CenterBox { start, end, .. } = &mut pills.kind else { panic!() };
        let sides = [start.as_mut().unwrap(), end.as_mut().unwrap()];
        let has = sides.map(|e| {
            // (Its box may be a part of a bigger one.)
            let has = e.style.hug.is_some();
            e.key = Some(if e.style.hug == Some(Side::Left) { "left" } else { "right" }.into());
            has
        });
        let long = |key| ui::locate(&pills, width as f32, super::super::ZONE, key).unwrap().2;
        [if has[0] { long("left") } else { 0.0 }, if has[1] { long("right") } else { 0.0 }]
    }

    /// What is black between two islands is the bar's: a click there goes
    /// nowhere and closes nothing, and the other button is the one of an island.
    /// Where the wallpaper shows, and with nothing open, there is no such thing.
    #[test]
    fn a_click_on_the_black_stays_in_the_bar() {
        crate::theme::scoped(Some((crate::theme::Theme::Dark, crate::theme::ColorStyle::Nosbar)));
        for pos in ["left", "top"] {
            let mut s = Settings::builtin();
            s.set("notch.enabled", Val::Str("on".into())).unwrap();
            s.set("bar.position", Val::Str(pos.into())).unwrap();
            cfg::install(s);
            let mut app = super::super::super::ShellApp::new();
            app.st.pos = BarPos::parse(pos).unwrap();
            let window = if pos == "top" { BAR } else { "bar_left" };
            tween::forget(window);
            let screen = Screen { width: 1600, height: 1000 };
            let (w, h) = if pos == "top" { (1600.0, super::super::ZONE) } else { (super::super::super::left_dock(), 1000.0) };
            let find = |st: &State| {
                let el = if pos == "top" { view(st, screen) } else { side::view(st, "bar_left", screen) };
                let nothing = |e: &Element<Msg>| matches!(&e.on_click, Some(Msg::Many(m)) if m.is_empty()) && matches!(&e.on_right_click, Some(Msg::Toggle(_)));
                // What takes a click in the middle of the bar, all along it.
                let black = |at: f32| {
                    let path = ui::under(&el, (w, h), if pos == "top" { (at, 22.0) } else { (22.0, at) })?;
                    let mut over = (0..=path.len()).rev().filter_map(|n| ui::element_at(&el, &path[..n]));
                    over.find(|e| e.on_click.is_some() || e.on_right_click.is_some()).map(nothing)
                };
                (0..if pos == "top" { 1600 } else { 1000 }).filter(|at| black(*at as f32 + 0.5) == Some(true)).collect::<Vec<_>>()
            };
            assert!(find(&app.st).is_empty(), "{pos}: nothing is open");
            app.st.open.insert(super::super::NOTCH);
            app.st.notch.page = Some(Page::Widgets);
            // At its end: the glides are over.
            tween::forget(window);
            crate::ui::transition::set_motion(crate::ui::transition::Motion::Off);
            let own = find(&app.st);
            if pos == "left" {
                assert!(own.len() > 40, "{pos}: {own:?}");
                let (_, y, _, l) = side::piece_box(&app.st, "bar_left", screen, "notch").unwrap();
                assert!(own.iter().map(|at| *at as f32 + 0.5).all(|at| at < y || at > y + l), "{pos}: never on the notch");
            }
            crate::ui::transition::set_motion(crate::ui::transition::Motion::Full);
            tween::forget(window);
        }
        crate::theme::scoped(None);
        cfg::install(Settings::builtin());
    }

    /// Whatever the screen, the page and the pieces, what shows between an
    /// island and the open notch has room for the two joints: never a spike.
    /// And an island is no shorter than it has to be. Also where each piece
    /// rounds on its own, but for a pixel of that screen (one per piece in
    /// what the island is short of).
    #[test]
    fn no_island_almost_touches_the_open_notch() {
        let mut app = super::super::super::ShellApp::new();
        let t = &mut app.st.topics;
        t.insert("sys", json!({"battery": {"percent": 100, "status": "Charging"}}));
        t.insert("weather", json!({"code": 0, "is_day": true}));
        t.insert("wm", json!({"workspaces": (1..=10).map(|i| json!({"id": i, "windows": i % 3})).collect::<Vec<_>>(), "active": 2}));
        app.st.open.insert(super::super::NOTCH);
        let least = 2.0 * frame::JOINT;
        let mut seen = 0;
        let all: Vec<u32> = (1280..=3840).step_by(32).chain([1366, 1707, 2194]).collect();
        let some = [1280, 1366, 1536, 1707, 1920, 2048, 2560];
        for order in ["", "launcher,workspaces,overview,presets,tools,notch,tray,controls,battery,clock,power"] {
            let mut s = Settings::builtin();
            s.set("bar.clock_format", Val::Str("%I:%M %p".into())).unwrap();
            if !order.is_empty() {
                s.set("notch.order", Val::Str(order.into())).unwrap();
            }
            cfg::install(s);
            for icons in [0, 2, 5] {
                let icon = |i: usize| json!({"id": i.to_string(), "app": i.to_string(), "service": format!(":1.{i}"), "path": "/x", "title": "x", "status": "Active", "icon": {}});
                app.st.topics.insert("tray", json!({"items": (0..icons).map(icon).collect::<Vec<_>>()}));
                for (width, scale) in all.iter().map(|w| (*w, 1.0)).chain(ui::fit::SCALES.into_iter().flat_map(|s| some.map(|w| (w, s)))) {
                    let (scaled, px) = (ui::scale::Scale::output(scale), if scale == 1.0 { 0.0 } else { 1.0 / scale });
                    let ends = |st: &State, screen: Screen| ui::scale::viewing(scaled, || ends(view(st, screen), width));
                    let screen = Screen { width, height: 800 };
                    app.st.notch.page = None;
                    tween::forget(BAR);
                    let rest = ends(&app.st, screen);
                    let mut wides = Vec::new();
                    for p in Page::ALL {
                        let (x, wide) = ui::scale::viewing(scaled, || frame::span(&app.st, screen, *p));
                        if wides.contains(&wide) {
                            continue;
                        }
                        wides.push(wide);
                        app.st.notch.page = Some(*p);
                        tween::forget(BAR);
                        let now = ends(&app.st, screen);
                        for ((now, rest), panel) in now.into_iter().zip(rest).zip([x, width as f32 - x - wide]) {
                            let what = format!("{p:?} at {width} x{scale:.2} with {icons} icons: {now} of {rest}, the notch at {panel}");
                            assert!(now == 0.0 || panel - now >= least - px, "{what}");
                            assert!(now <= rest && (now == rest || panel - rest < least + 8.0 * px), "{what}");
                            seen += usize::from(now < rest);
                        }
                    }
                }
            }
        }
        assert!(seen > 0, "no island ever had to give way");
        cfg::install(Settings::builtin());
        tween::forget(BAR);
    }
}
