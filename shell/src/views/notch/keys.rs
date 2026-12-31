//! Every shortcut there is, as keys to look at: on the left all of them by
//! what they are for, on the right the chosen one doing it on a little
//! desktop, beside the ones it is easy to mix up with.
//!
//! `keys/data.rs` makes the entries out of the topic `shortcuts`,
//! `keys/caps.rs` draws the keys and `keys/scenes.rs` the examples. On GNOME
//! the extension lets the shortcuts through to this page while it is open
//! (`atajos.mudos`): pressing one goes to it instead of running it.
//!
//! The example goes at 60 frames per second for a couple of seconds, goes once
//! more after a timer and stays on its end: a page that is only open paints
//! nothing. A click on the chosen one plays it again. Nothing moves with the page
//! closed, nor with the animations off, where it is one frame that says it.

use std::cell::Cell;
use std::time::{Duration, Instant};

use super::super::{settings, settings_p3, Msg, State};
use super::kit as k;
use super::pieces::{self as p, size, Is, Over};
use super::widgets::draw::gen;
use super::{list, NOTCH};
use crate::settings::tr;
use crate::theme;
use crate::ui::transition::{self, Motion};
use crate::ui::{self, tween, Align, Chord, Color, Edges, Element, FontWeight, KeyPress, Radius, Screen, ScrollDir, ShortcutKey, Style};

mod caps;
use caps::Cap;
pub mod data;
mod desk;
mod other;
pub mod row;
#[cfg(test)]
pub mod sample;
mod scenes;
#[cfg(test)]
pub(super) mod tests;

pub use data::available;
use data::{Entry, Group, Way, MODS};

const FIELD: &str = "notch/keys";
const LOOP: &str = "notch/keys/loop";
const SIDE: &str = "notch/keys/side";
const ABOVE_TAB: u8 = 49;
/// One frame of the example: more would only repaint the same.
const STEP: u32 = 16;
/// It goes this many times each time it is asked for.
const TIMES: u8 = 2;

const PENCIL: &str = "\u{e3b4}";

// Measures (logical px).
const BOARD: f32 = 832.0;
const DETAIL: f32 = 424.0;
const HIGH: f32 = 567.0;
const ROW: f32 = size::LEAST;
/// The name of a group, over its rows, and what its card has around them.
const HEAD: f32 = 22.0;
const INSET: f32 = 8.0;
/// The keys of a row.
const CAP: f32 = 24.0;
/// The ghost of where you are, from the edge of its row, and what a row says,
/// from the ghost. Tighter than in the other lists: there are two columns.
const LEAD: f32 = 6.0;
const NAME_AT: f32 = LEAD + size::GHOST + 8.0;
/// What a row leaves at its end, and between its name and its keys.
const END: f32 = 10.0;
const APART: f32 = 12.0;
/// A row takes this at least, so that its name is whole beside its keys.
const NAMED: f32 = 376.0;
/// The board with one column.
const SINGLE: f32 = 460.0;
/// A stage is a screen of 16:10.
const RATIO: f32 = 1.6;

/// From the top of a row to the next one's, on whole pixels.
fn step() -> f32 {
    ui::whole(ROW) + ui::whole(size::SEAM)
}

/// What fits of the page on this screen.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fit {
    w: f32,
    h: f32,
    board: f32,
    cols: usize,
    detail: bool,
}
impl Fit {
    fn of(screen: Screen) -> Self {
        let room = (screen.width as f32 - 160.0).max(280.0);
        let h = (screen.height as f32 - 140.0).clamp(240.0, HIGH);
        let side = size::GAP + DETAIL;
        let detail = room >= 400.0 + side;
        let board = if detail { (room - side).min(BOARD) } else { room.min(BOARD) };
        let cols = if board >= 2.0 * (NAMED + INSET) + size::BETWEEN { 2 } else { 1 };
        // The keys of a single column don't go far from their names.
        let board = if cols == 1 { board.min(SINGLE) } else { board };
        Self { w: board + if detail { side } else { 0.0 }, h, board, cols, detail }
    }
    /// Height of the cards in view.
    fn view(&self) -> f32 {
        self.h - ui::whole(size::MAIN) - ui::whole(size::GAP)
    }
    fn cell(&self) -> f32 {
        (self.board - 2.0 * INSET - size::BETWEEN * (self.cols - 1) as f32) / self.cols as f32
    }
}
thread_local! {
    /// The one of the last frame: what a key does depends on it.
    static FIT: Cell<Fit> = const { Cell::new(Fit { w: BOARD + size::GAP + DETAIL, h: HIGH, board: BOARD, cols: 2, detail: true }) };
}

/// A line of the board.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Line {
    Head(Group),
    /// Places in `Model::entries`.
    Row([Option<usize>; 2]),
}

#[derive(Clone, Default)]
pub struct Model {
    query: String,
    entries: Vec<Entry>,
    /// The board, each line at its height: a head is where its card starts.
    lines: Vec<(f32, Line)>,
    /// The columns those lines are of.
    cols: usize,
    /// The chosen entry, its way and, if it was pressed, which of its things.
    sel: usize,
    way: usize,
    at: Option<usize>,
    /// Pixels above the view.
    off: f32,
    /// The modifiers down right now, and the last ones that were.
    held: u8,
    dim: u8,
    /// Something else was pressed with them: Super was not alone.
    used: bool,
    /// When Super went down and up alone, as the extension tells.
    tapped: Option<Instant>,
    /// The example goes since then; `again`: it is not the first time, and how
    /// many it has left.
    start: Option<Instant>,
    again: bool,
    left: u8,
}

#[derive(Clone, Debug)]
pub enum Act {
    Pick(usize),
    Way(usize),
    Wheel(ScrollDir),
    /// To Ajustes → Teclado, to give it other keys.
    Change(usize),
    /// The row that has its example there.
    Row(Option<String>),
}
fn msg(a: Act) -> Msg {
    Msg::Notch(super::Act::Keys(a))
}

// ---------------------------------------------------------------- the board

impl Model {
    /// The entries that match, in lines of `cols`.
    fn arrange(&mut self) {
        let cols = FIT.get().cols;
        self.cols = cols;
        let query = self.query.trim();
        let shown: Vec<usize> = (0..self.entries.len())
            .filter(|&i| if query.is_empty() { !self.entries[i].rare } else { data::matches(&self.entries[i], query) })
            .collect();
        self.lines.clear();
        let mut y = 0.0;
        for g in Group::ALL {
            let of: Vec<usize> = shown.iter().copied().filter(|&i| self.entries[i].group == g).collect();
            if of.is_empty() {
                continue;
            }
            if y > 0.0 {
                y += ui::whole(size::GAP);
            }
            self.lines.push((y, Line::Head(g)));
            y += ui::whole(INSET) + ui::whole(HEAD);
            for pair in of.chunks(cols) {
                self.lines.push((y, Line::Row([pair.first().copied(), pair.get(1).copied()])));
                y += step();
            }
            y += ui::whole(INSET) - ui::whole(size::SEAM);
        }
    }
    /// It was arranged as it opened, before it was known for what screen and what size of text:
    /// if those have other columns than the last time, in these.
    fn settle(&mut self) {
        if self.cols != FIT.get().cols {
            self.arrange();
            self.reveal();
        }
    }
    fn high(&self) -> f32 {
        self.lines.last().map_or(0.0, |(y, _)| y + ui::whole(ROW) + ui::whole(INSET))
    }
    fn most(&self) -> f32 {
        (self.high() - FIT.get().view()).max(0.0)
    }
    /// Where an entry is: its line and its column.
    fn place(&self, i: usize) -> Option<(usize, usize)> {
        self.lines.iter().enumerate().find_map(|(n, (_, l))| match l {
            Line::Row(r) => r.iter().position(|e| *e == Some(i)).map(|c| (n, c)),
            Line::Head(_) => None,
        })
    }
    fn first(&self) -> Option<usize> {
        self.lines.iter().find_map(|(_, l)| if let Line::Row([Some(i), _]) = l { Some(*i) } else { None })
    }
    /// The entry in view, with the edge of its card if it is the first row
    /// or the last one.
    fn reveal(&mut self) {
        let Some((n, _)) = self.place(self.sel) else { return };
        let y = self.lines[n].0;
        let top = if n > 0 && matches!(self.lines[n - 1].1, Line::Head(_)) { self.lines[n - 1].0 } else { y };
        let last = !matches!(self.lines.get(n + 1), Some((_, Line::Row(_))));
        let end = y + ui::whole(ROW) + if last { ui::whole(INSET) } else { 0.0 };
        self.off = self.off.min(top).max(end - FIT.get().view()).clamp(0.0, self.most());
    }
    /// `by` rows down (or up).
    fn step(&self, by: isize) -> Option<usize> {
        let (n, col) = self.place(self.sel)?;
        let rows: Vec<usize> = (0..self.lines.len()).filter(|&i| matches!(self.lines[i].1, Line::Row(_))).collect();
        let now = rows.iter().position(|&i| i == n)?;
        let to = rows[now.saturating_add_signed(by).min(rows.len() - 1)];
        let Line::Row(r) = self.lines[to].1 else { return None };
        r[col].or(r[0])
    }
    /// The next one, or the one before.
    fn beside(&self, by: isize) -> Option<usize> {
        let all: Vec<usize> = self.lines.iter().flat_map(|(_, l)| if let Line::Row(r) = l { *r } else { [None; 2] }).flatten().collect();
        let now = all.iter().position(|&i| i == self.sel)?;
        all.get(now.saturating_add_signed(by).min(all.len() - 1)).copied()
    }

    /// The ones shown on the right, with the chosen one among them.
    fn set(&self) -> Vec<usize> {
        data::alike(&self.entries, self.sel)
    }

    /// What an entry of the set does now, with which keys and when.
    fn example(&self, i: usize) -> Option<(scenes::Scene, Way, scenes::Script)> {
        let e = self.entries.get(i)?;
        let own = i == self.sel;
        let way = e.ways.get(if own { self.way } else { 0 }).or(e.ways.first())?.clone();
        // The one that was pressed, or the third of a series.
        let at = self.at.filter(|at| own && way.keys.iter().any(|(n, _)| n == at));
        let scene = match (e.scene, at) {
            (scenes::Scene::Go { take, .. }, Some(at)) if e.ways[0].run => scenes::Scene::Go { to: at.min(9) as u8 + 1, take },
            (s, _) => s,
        };
        let script = scenes::script(scene, &at.map_or_else(|| way.clone(), |at| way.only(at)));
        Some((scene, way, script))
    }
    /// All the examples on the right are done by then.
    fn long(&self) -> u32 {
        self.set().iter().filter_map(|&i| self.example(i)).map(|(.., s)| s.ms).max().unwrap_or(0)
    }

    /// Milliseconds of the example, in steps; None: a frame that stays.
    fn time(&self) -> Option<u32> {
        let start = self.start.filter(|_| transition::motion() == Motion::Full)?;
        let ms = transition::now().saturating_duration_since(start).as_millis().min(60_000) as u32;
        Some(ms / STEP * STEP)
    }
    /// Until its next step.
    fn step_in(&self) -> Option<Duration> {
        let gone = transition::now().saturating_duration_since(self.start?);
        let step = Duration::from_millis(u64::from(STEP));
        Some(step * (gone.as_nanos() / step.as_nanos() + 1) as u32 - gone)
    }
}

/// The example starts, and the timer that starts it again if it goes once more.
fn play(m: &mut Model, again: bool) -> Vec<Msg> {
    start(m, again, transition::motion() == Motion::Full)
}
fn start(m: &mut Model, again: bool, moves: bool) -> Vec<Msg> {
    vec![begin(m, again, moves).map_or(Msg::Disarm(LOOP), |ms| Msg::Arm(LOOP, ms))]
}
/// The example goes from now on, if it `moves`: when to start it again.
fn begin(m: &mut Model, again: bool, moves: bool) -> Option<u64> {
    m.start = Some(transition::now()).filter(|_| moves && !m.entries.is_empty());
    m.again = again;
    m.left = if again { m.left.saturating_sub(1) } else { TIMES - 1 };
    m.start.filter(|_| m.left > 0).map(|_| u64::from(m.long() + scenes::REST))
}
/// The example is on its way. The last frame is drawn for sure: one step more.
fn goes(m: &Model) -> bool {
    m.time().is_some_and(|t| t <= m.long() + 2 * STEP)
}

/// The page moves on its own (`App::animating`): not while it rests.
pub fn playing(st: &State) -> bool {
    super::page(st) == Some(super::Page::Keys) && goes(&st.notch.keys)
}

/// While only the example moves (`App::still_for`).
pub fn still_for(st: &State) -> Option<Duration> {
    st.notch.keys.step_in().filter(|_| playing(st))
}
/// The side with the examples, on its own.
pub fn part(st: &State) -> Option<Element<Msg>> {
    let f = FIT.get();
    f.detail.then(|| side(st, &st.notch.keys, f))
}
fn side(st: &State, m: &Model, f: Fit) -> Element<Msg> {
    ui::column(vec![detail(st, m, f.h).expand(true)]).key(SIDE).with(|s| s.width = Some(DETAIL))
}

fn pick(m: &mut Model, i: usize) -> Vec<Msg> {
    if i >= m.entries.len() {
        return Vec::new();
    }
    let same = i == m.sel && m.at.is_none();
    (m.sel, m.way, m.at) = (i, 0, None);
    m.reveal();
    if same { Vec::new() } else { play(m, false) }
}

/// The entries again, on the same one.
fn load(st: &mut State) {
    let entries = data::entries(st);
    let m = &mut st.notch.keys;
    let id = m.entries.get(m.sel).map(|e| e.id.clone());
    m.entries = entries;
    let same = id.and_then(|id| m.entries.iter().position(|e| e.id == id));
    m.sel = same.unwrap_or(0);
    m.arrange();
    if m.place(m.sel).is_none() {
        m.sel = m.first().unwrap_or(0);
    }
    m.way = m.way.min(m.entries.get(m.sel).map_or(0, |e| e.ways.len().saturating_sub(1)));
}

/// To the page of Ajustes that changes it.
fn change(m: &Model, i: usize) -> Vec<Msg> {
    let Some(name) = m.entries.get(i).and_then(|e| e.setting.clone()) else { return Vec::new() };
    if m.entries[i].id.starts_with(data::RECORDER) {
        // Its own window changes them.
        return vec![Msg::Close(NOTCH), Msg::Run(vec!["rec".into(), "keys".into()])];
    }
    let Some(page) = settings::SECTIONS.iter().position(|s| s.id == "keyboard") else { return Vec::new() };
    let id = m.entries[i].id.trim_end_matches('+');
    let row = format!("settings_sc_{id}");
    vec![
        Msg::Close(NOTCH),
        Msg::Show(settings::WINDOW),
        Msg::SetUi(settings::SECTION_KEY, page as i64),
        Msg::Input(settings_p3::SHORTCUTS_SEARCH, name),
        msg(Act::Row(Some(id.to_owned()))),
        Msg::IntoView(settings::WINDOW, row),
    ]
}

/// Let the shortcuts through to the page, or run again.
fn mute(on: bool) {
    if crate::services::gnome::offers("atajos.mudos") {
        crate::services::gnome::send("atajos.mudos", serde_json::json!({ "si": on }));
    }
}

/// A key as the window manager would have seen it, while the page is open.
/// None: it is the search field's.
pub fn shortcut(st: &mut State, key: &ShortcutKey) -> Option<Vec<Msg>> {
    use xkbcommon::xkb::keysyms as x;
    let m = &mut st.notch.keys;
    m.settle();
    let bit = match key.sym {
        x::KEY_Super_L | x::KEY_Super_R => data::SUPER,
        x::KEY_Control_L | x::KEY_Control_R => data::CTRL,
        x::KEY_Alt_L | x::KEY_Alt_R | x::KEY_Meta_L | x::KEY_Meta_R => data::ALT,
        x::KEY_Shift_L | x::KEY_Shift_R => data::SHIFT,
        _ => 0,
    };
    // Core modifier state: Shift, Control, Mod1 and Mod4.
    let state = [(0x40, data::SUPER), (0x04, data::CTRL), (0x08, data::ALT), (0x01, data::SHIFT)];
    let mods = state.iter().filter(|(mask, _)| key.mods & mask > 0).fold(0, |all, (_, bit)| all | bit);
    if bit > 0 {
        // In a quick one the extension may tell before the key gets here.
        if bit == data::SUPER && !key.release && m.tapped.take().is_some_and(|t| t.elapsed().as_millis() < 150) {
            return Some(Vec::new());
        }
        // Super let go with nothing in between is a shortcut too.
        let alone = key.release && bit == data::SUPER && !m.used;
        m.used = !key.release && mods & !bit > 0 || key.release && m.used && mods & !bit > 0;
        hold(m, if key.release { mods & !bit } else { mods | bit });
        return Some(if alone { super_alone(m) } else { Vec::new() });
    }
    if key.release {
        return None;
    }
    m.used = true;
    if mods != m.held {
        hold(m, mods);
    }
    let mut name = data::name_of(key.sym)?;
    // What writes in the field is not a shortcut, whoever has it.
    if mods & !data::SHIFT == 0 && (name.chars().count() == 1 || name == "Space") {
        return None;
    }
    // The key over Tab writes something else in other layouts.
    if key.code == ABOVE_TAB && data::pressed(&m.entries, mods, &name).is_none() {
        name = "`".into();
    }
    let found = data::pressed(&m.entries, mods, &name)?;
    // The arrows and Enter are the page's, unless they are held with something.
    if mods == 0 && !caps::pictured(&name) && !name.starts_with('F') && name != "Print" {
        return None;
    }
    // Its own closes it.
    if m.entries[found.0].id == "nuestros/teclas" {
        return Some(vec![Msg::Close(NOTCH)]);
    }
    Some(show(m, found, mods, &name))
}

/// Super went down and up with nothing in between. Mutter keeps that release
/// to itself, so there the extension tells (topic `super_alone`).
fn super_alone(m: &mut Model) -> Vec<Msg> {
    hold(m, 0);
    data::pressed(&m.entries, 0, "Super").map_or_else(Vec::new, |f| show(m, f, 0, "Super"))
}

fn hold(m: &mut Model, mods: u8) {
    m.held = mods;
    if mods > 0 {
        m.dim = mods;
    }
}

/// The entry a combination runs, with that way of it.
fn show(m: &mut Model, (i, at): (usize, usize), mods: u8, name: &str) -> Vec<Msg> {
    let mut out = Vec::new();
    if m.place(i).is_none() {
        // It is not among the ones that were looked for.
        m.query.clear();
        m.arrange();
        // Nor among all of them, without looking for it.
        if m.place(i).is_none() {
            m.query = caps::names(name).pop().unwrap_or_default();
            m.arrange();
        }
        out.push(Msg::Focus(FIELD, false));
    }
    m.sel = i;
    m.at = Some(at);
    let is = |w: &Way| w.mods == mods && w.keys.iter().any(|(n, k)| *n == at && *k == data::Press::Key(name.to_owned()));
    m.way = m.entries[i].ways.iter().position(is).unwrap_or(0);
    m.reveal();
    tween::glide("notch/keys/hit", 1.0, 0.0, 900);
    out.extend(play(m, false));
    out
}

pub fn size(_st: &State, screen: Screen) -> (f32, f32) {
    let f = Fit::of(screen);
    (f.w, f.h)
}

pub fn view(st: &State, screen: Screen) -> Element<Msg> {
    let f = Fit::of(screen);
    FIT.set(f);
    let m = &st.notch.keys;
    let settled = (m.cols != f.cols).then(|| {
        let mut m = m.clone();
        m.settle();
        m
    });
    let m = settled.as_ref().unwrap_or(m);
    let search = list::field(FIELD, &m.query, k::ic::SHORTCUTS);
    let board = ui::column(vec![search, board(m, f)]).spacing(size::GAP).with(|s| s.width = Some(f.board));
    if !f.detail {
        return board;
    }
    ui::row(vec![board, side(st, m, f)]).spacing(size::GAP)
}

fn board(m: &Model, f: Fit) -> Element<Msg> {
    let view = f.view();
    if m.lines.is_empty() {
        let what = if m.entries.is_empty() { ui::spacer() } else { k::empty(k::ic::SHORTCUTS, "") };
        return p::card(INSET, 0.0, vec![what.expand(true)]).with(|s| s.height = Some(view));
    }
    let off = tween::value("notch/keys/off", m.off.min(m.most()), k::MS);
    let (line, col) = m.place(m.sel).unwrap_or((0, 0));
    let to = m.lines.get(line).map_or(0.0, |l| l.0);
    let (y, x) = (tween::value("notch/keys/y", to, 160), tween::value("notch/keys/x", col as f32, 160));
    let (wide, step) = (f.cell(), f.cell() + size::BETWEEN);
    let at = |e: Element<Msg>, left: f32, top: f32, w: f32, h: f32| {
        e.halign(Align::Start).valign(Align::Start).with(|s| {
            s.width = Some(w);
            s.height = Some(h);
            s.margin = Edges { top: ui::whole(top), left, ..Edges::ZERO };
        })
    };
    let mut layers = Vec::new();
    // The cards go under the mark, which goes under what the rows say.
    for (i, (top, l)) in m.lines.iter().enumerate() {
        let Line::Head(g) = l else { continue };
        let end = m.lines[i + 1..].iter().find(|l| matches!(l.1, Line::Head(_))).map_or(m.high(), |l| l.0 - ui::whole(size::GAP));
        let (top, tall) = (top - off, end - top);
        if top < view && top + tall > 0.0 {
            // On glass there is no ink to paint over what sticks out of it: the card itself
            // ends where the list does, with its corners there.
            let (from, to) = if theme::is_glass() { (top.max(0.0), (top + tall).min(view)) } else { (top, top + tall) };
            let name = p::dimmed(k::label(g.name(), size::SMALL, FontWeight::Bold)).valign(Align::Start);
            let card = p::card(0.0, 0.0, vec![name.with(|s| (s.margin.left, s.margin.top) = (INSET + size::CHANNEL, INSET + 1.0 + top - from))]);
            layers.push(at(card, 0.0, from, f.board, to - from));
        }
    }
    if m.place(m.sel).is_some() {
        layers.push(at(mark(), INSET + x * step, y - off, wide, ROW));
    }
    let hit = tween::value("notch/keys/hit", 0.0, 0);
    let dim = tween::value("notch/keys/dim", f32::from(u8::from(m.held > 0)), 120);
    for (top, l) in &m.lines {
        let top = top - off;
        let Line::Row(r) = l else { continue };
        if top > view || top + ROW < 0.0 {
            continue;
        }
        for (c, i) in r.iter().enumerate().filter_map(|(c, i)| i.map(|i| (c, i))) {
            let hit = if i == m.sel { hit } else { 0.0 };
            layers.push(at(cell(m, i, wide, i == m.sel, hit, dim), INSET + c as f32 * step, top, wide, ROW));
        }
    }
    let high = m.high();
    if high > view {
        let long = (view * view / high).max(28.0);
        let thumb = ui::row(vec![]).with(|s| {
            s.background = Some(p::dots());
            s.radius = Radius::all(1.5);
        });
        // Clear of the round corners of the cards.
        let edge = size::AIR;
        layers.push(at(thumb, f.board - 6.0, edge + off / (high - view) * (view - long - 2.0 * edge), 3.0, long));
    }
    let list = ui::overlay(layers).nav(ui::Nav::Grid(cell_key(m, m.sel).into()));
    let list = ui::scroll("notch/keys", list).on_scroll(|d| msg(Act::Wheel(d)));
    // A card that goes on past an end is cut with its corners, not square.
    let mut layers = vec![list];
    for (cut, y) in [(off > 0.0, Align::Start), (off + view < high, Align::End)] {
        if cut && !theme::is_glass() {
            layers.extend([Align::Start, Align::End].map(|x| corner(x, y)));
        }
    }
    ui::overlay(layers).with(|s| s.height = Some(view))
}

/// What a round corner of a card leaves out, in the black of the window.
fn corner(x: Align, y: Align) -> Element<Msg> {
    let (c, right, low) = (k::bg(), x == Align::End, y == Align::End);
    let draw = move |w: u32, h: u32| {
        let mut pm = tiny_skia::Pixmap::new(w, h)?;
        pm.fill(tiny_skia::Color::from_rgba8(c.r, c.g, c.b, c.a));
        let at = |far: bool, side: u32| if far { 0.0 } else { side as f32 };
        let round = tiny_skia::PathBuilder::from_circle(at(right, w), at(low, h), w as f32)?;
        let paint = tiny_skia::Paint { anti_alias: true, blend_mode: tiny_skia::BlendMode::Clear, ..Default::default() };
        pm.fill_path(&round, &paint, tiny_skia::FillRule::Winding, tiny_skia::Transform::identity(), None);
        Some(pm)
    };
    ui::canvas(gen(("corner", right, low, c)), draw).expand(false).halign(x).valign(y).untouched().with(|s| {
        (s.width, s.height) = (Some(size::CARD_R), Some(size::CARD_R));
    })
}

/// Where you are: the soft box with the ghost, as in every other list.
fn mark() -> Element<Msg> {
    let mut e = p::cursor();
    if let ui::Kind::Overlay { children } = &mut e.kind {
        children.iter_mut().for_each(|ghost| ghost.style.margin.left = LEAD);
    }
    e
}

fn cell_key(m: &Model, i: usize) -> String {
    format!("notch-keys-{}", m.entries.get(i).map_or("", |e| e.id.as_str()))
}

/// An entry of the board: its name and as many of its ways as fit. `here`:
/// the highlight is on it, or on its way.
fn cell(m: &Model, i: usize, wide: f32, here: bool, hit: f32, dim: f32) -> Element<Msg> {
    let e = &m.entries[i];
    // A little more than what the name takes.
    let name = e.name.chars().count() as f32 * 7.2 + APART;
    let mut room = wide - NAME_AT - END - name;
    let mut ways = Vec::new();
    for w in e.ways.iter().filter(|w| !w.back) {
        let size = caps::way_width(Cap::Flat, w, CAP, false);
        if !ways.is_empty() && size > room {
            continue;
        }
        room -= size + APART;
        // The modifiers that are down, and what was just pressed.
        let held = m.dim & w.mods;
        let bits: Vec<u8> = MODS.iter().map(|(b, _)| *b).filter(|b| w.mods & b > 0).collect();
        let own = e.ways.get(m.way).is_some_and(|o| o == w);
        let down = |modifier: bool, n: usize| {
            let pressed = if own { hit } else { 0.0 };
            if modifier { (f32::from(u8::from(held & bits[n] > 0)) * dim).max(pressed) } else if w.keys.get(n).is_some_and(|(at, _)| m.at == Some(*at)) { pressed } else { 0.0 }
        };
        let mut way = caps::way(Cap::Flat, w, CAP, false, down);
        // On the veil of the row one is in, one more was a key whose letters needed a blot.
        if let (true, ui::Kind::Box { children, .. }) = (here && hit <= 0.0 && m.dim == 0 && theme::is_glass() && !theme::is_light(), &mut way.kind) {
            children.iter_mut().filter(|c| c.style.height == Some(CAP)).for_each(|c| c.style.fill(k::dark_key()));
        }
        ways.push(way);
    }
    let fits = m.dim > 0 && e.ways.iter().any(|w| w.mods & m.dim == m.dim);
    let mut parts = vec![named(&e.name).expand(true)];
    parts.extend(ways);
    let cell = ui::row(parts).spacing(APART).with(|s| {
        s.padding = Edges { left: NAME_AT, right: END, ..Edges::ZERO };
        s.radius = Radius::all(size::BOX_R);
        s.opacity = if fits { 1.0 } else { 1.0 - 0.7 * dim };
    });
    let fill = |c: Color| Style { background: Some(c), ..Style::new() };
    let cell = if here { cell } else { cell.hover(fill(p::row_over())).pressed(fill(k::common())) };
    cell.on_click(msg(Act::Pick(i))).key(cell_key(m, i))
}
fn named(name: &str) -> Element<Msg> {
    k::label(name, size::NAME, FontWeight::Medium).valign(Align::Center)
}

// ---------------------------------------------------------------- the example

/// The corners of the little desktop inside of a card.
const STAGE_R: f32 = 10.0;

/// The little desktop, `w` wide, with corners of `radius`.
fn stage(st: &State, m: &Model, i: usize, w: f32, radius: f32) -> Element<Msg> {
    let Some((scene, _, script)) = m.example(i) else { return ui::spacer() };
    let look = desk::Look::now(st.pos);
    let time = m.time();
    let t = time.unwrap_or(script.still).min(script.ms.max(scenes::FADE));
    let again = time.is_some() && m.again;
    let high = (w / RATIO).round();
    let scale = ui::scale::global();
    let r = scale.px(radius);
    // The same picture while nothing in it changes.
    let mark = scenes::mark(scene, look, &script, t, again, (scale.px(w).round() as u32, scale.px(high).round() as u32));
    let film = if time.is_some() { scenes::going } else { scenes::film };
    ui::canvas(mark, move |w, h| film(scene, look, &script, t, again, (w, h), r))
        .expand(false)
        .halign(Align::Center)
        .valign(Align::Start)
        .with(|s| {
            s.width = Some(w);
            s.height = Some(high);
        })
}

/// The keys of an entry, pressed as its example goes.
fn played(cap: Cap, m: &Model, i: usize, way: &Way, h: f32, all: bool) -> Element<Msg> {
    match cap {
        Cap::Flat => caps::way(cap, way, h, all, moving(m, i, way)),
        Cap::Solid => caps::way(cap, way, h, all, sunk(m, i, way)),
    }
}
/// `sunk`, but up when nothing moves: on the page the accent of the keyboard
/// says already which ones they are.
fn moving<'a>(m: &Model, i: usize, way: &'a Way) -> impl Fn(bool, usize) -> f32 + 'a {
    let (down, still) = (sunk(m, i, way), m.time().is_none());
    move |modifier, n| if still { 0.0 } else { down(modifier, n) }
}
/// How far down the modifiers and the keys of `way` are now.
fn sunk<'a>(m: &Model, i: usize, way: &'a Way) -> impl Fn(bool, usize) -> f32 + 'a {
    let time = m.time();
    let script = m.example(i).filter(|(_, own, _)| *way == *own || way.mods == own.mods && way.keys.iter().all(|k| own.keys.contains(k))).map(|e| e.2);
    move |modifier, n| match (&script, time) {
        (None, _) => 0.0,
        (Some(s), Some(t)) => s.down(way, modifier, n, t),
        // Without moving, what is pressed is down.
        (Some(s), None) => f32::from(u8::from(modifier || way.keys.get(n).is_some_and(|(at, _)| s.acts.iter().any(|a| a.0 == *at)))),
    }
}

/// `is`: how it looks at rest, over what it is on.
fn pencil(m: &Model, i: usize, is: Is) -> Option<Element<Msg>> {
    m.entries[i].setting.as_ref()?;
    let glyph = k::glyph(PENCIL, 20.0).with(|s| (s.color, s.raw_color) = (Some(p::dim_raised()), true));
    Some(p::faced(Over::Card, is, glyph, msg(Act::Change(i))).tooltip(tr("Cambiar", "Change")).valign(Align::Center))
}

fn detail(st: &State, m: &Model, h: f32) -> Element<Msg> {
    if m.entries.get(m.sel).is_none() || m.place(m.sel).is_none() {
        return ui::spacer();
    }
    let set = m.set();
    match set.len() {
        1 => alone(st, m, h),
        n => {
            let high = ((h - size::GAP * (n - 1) as f32) / n as f32).floor();
            ui::column(set.into_iter().map(|i| tile(st, m, i, high, n > 2)).collect()).spacing(size::GAP)
        }
    }
}

/// The only one on the right: everything about it.
fn alone(st: &State, m: &Model, h: f32) -> Element<Msg> {
    let e = &m.entries[m.sel];
    const INSET: f32 = 11.0;
    const AIR: f32 = 14.0;
    let room = DETAIL - 2.0 * INSET;
    let title = k::label(e.name.clone(), 21.0, FontWeight::Bold).valign(Align::Center).expand(true).with(|s| s.margin.left = 6.0);
    let mut head = vec![title];
    head.extend(pencil(m, m.sel, Is::Plain));
    let mut ways = Vec::new();
    for (n, w) in e.ways.iter().enumerate() {
        // The one that goes is the big one; the rest are clicked too.
        let now = n == m.way;
        let sizes: &[f32] = if now { &[61.0, 56.0, 48.0, 40.0, 34.0, 28.0] } else { &[32.0, 28.0, 24.0] };
        let whole = caps::fits(Cap::Flat, w, room, true, if w.run { &sizes[sizes.len() - 2..] } else { sizes });
        let (size, all) = whole.map_or_else(|| (caps::fits(Cap::Flat, w, room, false, sizes).unwrap_or(24.0), false), |s| (s, true));
        let keys = played(Cap::Flat, m, m.sel, w, size, all).halign(Align::Center);
        let tall = if now { size } else { size::LEAST };
        let keys = if now { keys } else { other(keys, msg(Act::Way(n))) };
        ways.push((now, tall, keys));
    }
    ways.sort_by_key(|w| !w.0);
    let stage_h = (DETAIL / RATIO).round();
    let mut left = h - stage_h - size::GAP - 2.0 * INSET - size::MAIN - ways.iter().map(|w| w.1).sum::<f32>();
    let mut below: Vec<Element<Msg>> = ways.into_iter().map(|w| w.2).collect();
    let more = below.len() > 1;
    let air = if more { size::BETWEEN } else { AIR };
    left -= air * below.len() as f32;
    // Where they are on the keyboard, as big as there is room for.
    let wide = room.min((left / caps::board_height(1000.0) * 1000.0).floor());
    if wide >= 300.0 {
        let way = &e.ways[m.way.min(e.ways.len() - 1)];
        below.extend(caps::board(way, wide, moving(m, m.sel, way)));
    }
    let below = ui::column(below).spacing(air).valign(Align::Center).halign(Align::Center).expand(true);
    let card = p::card(INSET, 0.0, vec![ui::row(head).with(|s| s.height = Some(size::MAIN)), below]);
    let card = card.with(|s| s.height = Some(h - stage_h - size::GAP));
    ui::column(vec![stage(st, m, m.sel, DETAIL, size::CARD_R), card]).spacing(size::GAP)
}

/// Another way of the same entry, which a click plays: all of its box.
fn other(keys: Element<Msg>, act: Msg) -> Element<Msg> {
    let fill = |c: Color| Style { background: Some(c), ..Style::new() };
    let e = ui::row(vec![keys.valign(Align::Center)]).halign(Align::Center).with(|s| {
        (s.height, s.min_width) = (Some(size::LEAST), Some(size::LEAST));
        s.padding = Edges::vh(0.0, size::CHANNEL);
        s.radius = Radius::all(size::BOX_R);
    });
    e.hover(fill(p::row_over())).pressed(fill(k::common())).on_click(act)
}

/// One of a few that are alike, `high` tall: its example over its name, or
/// beside it when they are three. The one where you are is lit, with the ghost.
fn tile(st: &State, m: &Model, i: usize, high: f32, three: bool) -> Element<Msg> {
    let e = &m.entries[i];
    let own = i == m.sel;
    const INSET: f32 = 8.0;
    const FOOT: f32 = size::MAIN;
    let Some((_, way, script)) = m.example(i) else { return ui::spacer() };
    // Of a series, the key of the example: 3 and 3 are easy to compare.
    let way = if way.run { way.only(script.acts[0].0) } else { way };
    let pencil = pencil(m, i, Is::Main).filter(|_| own);
    // It keeps its place on the others: nothing moves over.
    let ghost = || p::ghost(size::GHOST).with(|s| s.opacity = f32::from(u8::from(own)));
    let inside = if three {
        let tall = high - 2.0 * INSET;
        let wide = (tall * RATIO).min(DETAIL * 0.63).round();
        let room = DETAIL - 2.0 * INSET - wide - 12.0;
        let size = caps::fits(Cap::Flat, &way, room, true, &[32.0, 28.0, 24.0, 20.0]).unwrap_or(18.0);
        let name = ui::text_with(e.name.clone(), ui::Ellipsize::EndThirdLine, true, None).halign(Align::Start).with(|s| {
            s.font_size = Some(size::NAME);
            s.font_weight = Some(FontWeight::Bold);
            s.max_width = Some(room);
        });
        let side = ui::column(vec![name, played(Cap::Flat, m, i, &way, size, true)]).spacing(10.0).valign(Align::Center).expand(true);
        let mut layers = vec![ui::row(vec![stage(st, m, i, wide, STAGE_R).valign(Align::Center), side]).spacing(12.0)];
        layers.push(ghost().halign(Align::End).valign(Align::Start));
        layers.extend(pencil.map(|p| p.halign(Align::End).valign(Align::End)));
        ui::overlay(layers)
    } else {
        let wide = ((high - 2.0 * INSET - FOOT - 4.0) * RATIO).min(DETAIL - 2.0 * INSET).round();
        let size = caps::fits(Cap::Flat, &way, 200.0, true, &[32.0, 28.0, 24.0]).unwrap_or(22.0);
        let name = k::label(e.name.clone(), size::SAYS, FontWeight::Bold);
        let mut foot = vec![ghost(), name.valign(Align::Center).expand(true), played(Cap::Flat, m, i, &way, size, true)];
        foot.extend(pencil);
        let foot = ui::row(foot).spacing(10.0).with(|s| {
            s.height = Some(FOOT);
            s.padding.left = 3.0;
        });
        ui::column(vec![stage(st, m, i, wide, STAGE_R), foot.valign(Align::End).expand(true)])
    };
    let card = p::card(INSET, 0.0, vec![inside.expand(true)]).with(|s| s.height = Some(high));
    let fill = |c: Color| Style { background: Some(c), ..Style::new() };
    if own { card.with(|s| s.fill(if theme::is_glass() { k::half(k::common_hover()) } else { k::common() })) } else { card.hover(fill(p::row_over())).pressed(fill(k::common())).on_click(msg(Act::Pick(i))) }
}

// ---------------------------------------------------------------- the page

pub fn opened(st: &mut State) -> Vec<Msg> {
    tween::forget(FIELD);
    settings_p3::ask_shortcuts(st);
    let m = &mut st.notch.keys;
    *m = Model::default();
    load(st);
    mute(true);
    play(&mut st.notch.keys, false)
}

pub fn closed(st: &mut State) -> Vec<Msg> {
    mute(false);
    scenes::forget();
    st.notch.keys = Model::default();
    vec![Msg::Disarm(LOOP)]
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    let m = &mut st.notch.keys;
    m.settle();
    match act {
        // The chosen one, at rest: once more.
        Act::Pick(i) if i == m.sel && m.at.is_none() && !goes(m) => return play(m, false),
        Act::Pick(i) => return pick(m, i),
        Act::Way(n) => {
            (m.way, m.at) = (n, None);
            return play(m, false);
        }
        Act::Wheel(d) => {
            let by = if d == ScrollDir::Up { -2.0 * step() } else { 2.0 * step() };
            m.off = (m.off + by).clamp(0.0, m.most());
        }
        Act::Change(i) => return change(m, i),
        Act::Row(open) => row::set(st, open),
    }
    Vec::new()
}

pub fn timer(st: &mut State, id: &'static str) -> Vec<Msg> {
    if id == row::LOOP {
        return row::timer(st);
    }
    if id == LOOP && super::page(st) == Some(super::Page::Keys) {
        return play(&mut st.notch.keys, true);
    }
    Vec::new()
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    if super::page(st) != Some(super::Page::Keys) || !matches!(name, "shortcuts" | "input" | "super_alone") {
        return Vec::new();
    }
    if name == "super_alone" {
        // Only if its key has not been seen yet.
        let m = &mut st.notch.keys;
        m.tapped = (m.held & data::SUPER == 0).then(Instant::now);
        return super_alone(m);
    }
    let was = st.notch.keys.entries.is_empty();
    load(st);
    // The first ones, or other keys for the one that shows.
    if was { play(&mut st.notch.keys, false) } else { Vec::new() }
}

/// For the pictures: an entry alone, one of two that are alike and one of
/// three.
#[cfg(test)]
pub(super) fn kinds(st: &State) -> Vec<usize> {
    let all = &st.notch.keys.entries;
    let of = |n: usize| (0..all.len()).find(|&i| !all[i].rare && all[i].setting.is_some() && data::alike(all, i).len() == n);
    let ways = (0..all.len()).find(|&i| all[i].ways.len() > 1 && data::alike(all, i).len() == 1);
    [of(2), of(3), ways].into_iter().flatten().collect()
}

pub fn typed(st: &mut State, text: String) -> Vec<Msg> {
    let m = &mut st.notch.keys;
    m.query = text;
    m.arrange();
    m.off = 0.0;
    let first = if m.place(m.sel).is_some() && !m.query.trim().is_empty() { Some(m.sel) } else { m.first() };
    let old = m.sel;
    if let Some(i) = first {
        (m.sel, m.way, m.at) = (i, 0, None);
        m.reveal();
    }
    // The highlight is where the new list has it.
    if let Some((n, c)) = m.place(m.sel) {
        tween::glide("notch/keys/y", m.lines[n].0, m.lines[n].0, 0);
        tween::glide("notch/keys/x", c as f32, c as f32, 0);
    }
    if m.sel == old { Vec::new() } else { play(m, false) }
}

pub fn submit(st: &mut State) -> Vec<Msg> {
    change(&st.notch.keys, st.notch.keys.sel)
}

pub fn key(_st: &mut State, _key: &KeyPress) -> Option<Vec<Msg>> {
    None
}

pub fn chord(st: &mut State, c: Chord) -> Option<Vec<Msg>> {
    let m = &mut st.notch.keys;
    m.settle();
    let page = (FIT.get().view() / step()) as isize - 1;
    let to = match c.key {
        KeyPress::Escape if !m.query.is_empty() => return Some(typed(st, String::new())),
        KeyPress::Down => m.step(1),
        KeyPress::Up => m.step(-1),
        KeyPress::PageDown => m.step(page),
        KeyPress::PageUp => m.step(-page),
        KeyPress::Left if m.query.is_empty() => m.beside(-1),
        KeyPress::Right if c.end => m.beside(1),
        KeyPress::Home if m.query.is_empty() => m.step(isize::MIN),
        KeyPress::End if m.query.is_empty() => m.step(isize::MAX),
        KeyPress::Enter => return Some(change(m, m.sel)),
        _ => return None,
    };
    Some(to.map(|i| pick(m, i)).unwrap_or_default())
}
