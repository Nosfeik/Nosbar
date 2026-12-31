//! Emoji picker: a grid with the ones used last on top, a search field in
//! English and Spanish (the name of the selected one at its right), and a
//! strip of groups that becomes the skin tones of an emoji (Ctrl+Enter or
//! the right button). Enter pastes it in the window that was in use.

use std::ops::Range;
use std::time::{Duration, Instant};

use super::super::{Msg, State};
use super::kit::{self as k, g};
use super::pieces::{self as p, size, Is, Over};
use super::{list, page, Page, NOTCH};
use crate::services::emoji::{self, Emoji, GROUPS, HAND, PICTURE, TONES};
use crate::settings as cfg;
use crate::theme;
use crate::ui::{self, tween, Align, Chord, Element, FontWeight, KeyPress, Radius, Screen, ScrollDir, Style};

const FIELD: &str = "notch/emoji";
const COLS: usize = 10;
/// Rows in sight.
const SEEN: usize = 6;
const WIDTH: f32 = 488.0;
/// The ghost in the corner of the cell where you are.
const GHOST: f32 = 13.0;
/// Glides, in cells: where you are, and the first row in sight.
const SEL_X: &str = "notch/emoji-x";
const SEL_Y: &str = "notch/emoji-y";
const TOP: &str = "notch/emoji-top";
const GLIDE: u32 = 160;
const STILL: Duration = Duration::from_millis(300);
/// The font and most pictures are let go this long after closing.
const FORGET: (&str, u64) = ("notch/emoji/forget", 60_000);

const SMILEY: &str = "\u{e436}";
/// A tab per group, the used ones first: glyph and name.
const TABS: [(&str, &str, &str); GROUPS as usize + 1] = [
    ("\u{e1a0}", "Recientes", "Recent"),
    (SMILEY, "Caras", "Smileys"),
    ("\u{e298}", "Personas", "People"),
    ("\u{e648}", "Animales y naturaleza", "Animals and nature"),
    ("\u{e790}", "Comida", "Food"),
    ("\u{e112}", "Viajes", "Travel"),
    ("\u{e716}", "Actividades", "Activities"),
    ("\u{e2dc}", "Objetos", "Objects"),
    ("\u{e2a8}", "Símbolos", "Symbols"),
    ("\u{e244}", "Banderas", "Flags"),
];

struct Cell {
    emoji: &'static Emoji,
    /// One of the used ones: it keeps the tone it was used with.
    text: Option<String>,
}

impl Cell {
    fn text(&self) -> String {
        self.text.clone().unwrap_or_else(|| self.emoji.toned(emoji::tone()))
    }
}

/// The strip with tones: of a cell, or the one for all of them. After them,
/// what takes a used one out.
#[derive(Clone, Copy)]
struct Tones {
    cell: Option<usize>,
    /// How many tones it has.
    n: u8,
    sel: u8,
    used: bool,
}

#[derive(Default)]
pub struct Model {
    query: String,
    cells: Vec<Cell>,
    /// Tab and cells of each row; a group starts a row.
    rows: Vec<(u8, Range<usize>)>,
    sel: usize,
    top: usize,
    tones: Option<Tones>,
    /// Opened from the launcher: Backspace goes back to it.
    back: bool,
    changed: Option<Instant>,
}

#[derive(Clone, Debug)]
pub enum Act {
    Pick(usize),
    Hover(usize),
    /// The tones of a cell.
    Tones(usize),
    /// The tone of all of them.
    ToneOfAll,
    Tone(u8),
    /// Takes a used one out.
    Forget(usize),
    Tab(u8),
    Wheel(ScrollDir),
}

fn msg(a: Act) -> Msg {
    Msg::Notch(super::Act::Emoji(a))
}

impl Model {
    fn fill(&mut self) {
        (self.sel, self.top, self.tones) = (0, 0, None);
        self.changed = Some(Instant::now());
        self.cells.clear();
        self.rows.clear();
        let Some(all) = emoji::ready() else { return };
        if self.query.trim().is_empty() {
            let used = emoji::recent();
            self.cells.extend(used.into_iter().filter_map(|t| Some(Cell { emoji: emoji::find(&t)?, text: Some(t) })));
            self.group(0, 0);
            for group in 0..GROUPS {
                let from = self.cells.len();
                self.cells.extend(all.iter().filter(|e| e.group == group).map(|emoji| Cell { emoji, text: None }));
                self.group(group + 1, from);
            }
        } else {
            self.cells.extend(emoji::search(&self.query).into_iter().map(|i| Cell { emoji: &all[i], text: None }));
            self.group(u8::MAX, 0);
        }
    }

    /// The cells from `from` on, in rows.
    fn group(&mut self, tab: u8, from: usize) {
        let end = self.cells.len();
        self.rows.extend((from..end).step_by(COLS).map(|i| (tab, i..end.min(i + COLS))));
    }

    /// Row and column of a cell.
    fn place(&self, cell: usize) -> (usize, usize) {
        let row = self.rows.iter().position(|r| r.1.contains(&cell)).unwrap_or(0);
        (row, cell.saturating_sub(self.rows.get(row).map_or(0, |r| r.1.start)))
    }

    fn select(&mut self, cell: usize) {
        self.sel = cell.min(self.cells.len().saturating_sub(1));
        let row = self.place(self.sel).0;
        self.top = self.top.clamp((row + 1).saturating_sub(SEEN), row);
    }

    fn step(&mut self, rows: isize, cols: isize) {
        self.changed = Some(Instant::now());
        if self.rows.is_empty() {
            return;
        }
        if cols != 0 {
            return self.select(self.sel.saturating_add_signed(cols));
        }
        let (row, col) = self.place(self.sel);
        let to = row.saturating_add_signed(rows).min(self.rows.len() - 1);
        // The column is kept in shorter rows as far as they go.
        let r = &self.rows[to].1;
        self.select((r.start + col).min(r.end - 1));
    }

    fn last_top(&self) -> usize {
        self.rows.len().saturating_sub(SEEN)
    }

    /// The first row of a group on top.
    fn tab(&mut self, tab: u8) {
        let Some(row) = self.rows.iter().position(|r| r.0 == tab) else { return };
        self.changed = Some(Instant::now());
        self.sel = self.rows[row].1.start;
        self.top = row.min(self.last_top());
    }

    /// The group in sight: the selection's, or the one on top after the wheel.
    fn tab_now(&self) -> Option<u8> {
        let row = self.place(self.sel).0;
        let row = if (self.top..self.top + SEEN).contains(&row) { row } else { self.top };
        self.rows.get(row).map(|r| r.0)
    }

    fn tones_of(&mut self, cell: usize) {
        let Some(c) = self.cells.get(cell) else { return };
        let (n, used) = (if c.emoji.has_tones() { TONES } else { 0 }, c.text.is_some());
        if n > 0 || used {
            self.select(cell);
            self.tones = Some(Tones { cell: Some(cell), n, sel: emoji::tone().min(n), used });
        }
    }

    /// A used one goes away; the next takes its place.
    fn forget(&mut self, cell: usize) {
        let Some(text) = self.cells.get(cell).and_then(|c| c.text.clone()) else { return };
        emoji::unuse(&text);
        self.fill();
        self.select(cell);
    }
}

fn put(text: String) -> Vec<Msg> {
    std::thread::spawn(move || {
        if let Err(e) = emoji::put(&text) {
            eprintln!("nosbar: {e}");
        }
    });
    vec![Msg::Close(NOTCH)]
}

fn pick(m: &Model, cell: usize) -> Vec<Msg> {
    m.cells.get(cell).map(|c| put(c.text())).unwrap_or_default()
}

fn pick_tone(m: &mut Model, tone: u8) -> Vec<Msg> {
    let Some(t) = m.tones.take() else { return Vec::new() };
    if let (true, Some(c)) = (tone >= t.n, t.cell) {
        m.forget(c);
        return Vec::new();
    }
    emoji::set_tone(tone);
    match t.cell.and_then(|c| m.cells.get(c)) {
        Some(c) => put(c.emoji.toned(tone)),
        None => Vec::new(),
    }
}

// ---------------------------------------------------------------- page

/// From a cell to the next, on whole pixels as they are laid out.
fn step() -> f32 {
    ui::whole(size::LEAST) + ui::whole(size::SEAM)
}
/// What `n` of them take.
fn cells(n: usize) -> f32 {
    n as f32 * step() - ui::whole(size::SEAM)
}

pub fn size(_st: &State, _screen: Screen) -> (f32, f32) {
    let gaps = 2.0 * ui::whole(size::BETWEEN);
    let high = ui::whole(size::MAIN) + list::card_of(cells(SEEN)) + ui::whole(size::LEAST) + gaps;
    // At some scales the cells round up.
    (list::card_of(cells(COLS)).max(WIDTH), high)
}

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    let m = &st.notch.emoji;
    let hand = emoji::find(HAND).map_or_else(|| HAND.into(), |e| e.toned(emoji::tone()));
    let hand = p::faced(Over::Window, Is::Plain, picture(hand, PICTURE), msg(Act::ToneOfAll)).tooltip(cfg::tr("Tono de piel", "Skin tone"));
    let head = ui::row(vec![field(m).expand(true), list::beside(hand)]).spacing(size::BETWEEN);
    let strip = match m.tones {
        Some(t) => tones(m, t),
        None => tabs(m),
    };
    ui::column(vec![head, list::card(grid(m)).expand(true), strip]).spacing(size::BETWEEN)
}

fn field(m: &Model) -> Element<Msg> {
    let search = list::field(FIELD, &m.query, g::MAGNIFIER);
    // Long texts need the room.
    let name = m.cells.get(m.sel).filter(|_| m.query.chars().count() < 24).map_or("", |c| {
        cfg::tr(c.emoji.spanish, c.emoji.english)
    });
    let name = p::dimmed(k::label(name, size::NAME, FontWeight::Normal)).halign(Align::End).valign(Align::Center).with(|s| {
        s.max_width = Some(220.0);
        s.margin.right = 14.0;
    });
    ui::overlay(vec![search, name])
}

fn picture(text: String, size: f32) -> Element<Msg> {
    let gen = {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut h = DefaultHasher::new();
        ("emoji", &text).hash(&mut h);
        h.finish()
    };
    ui::canvas(gen, move |w, _| emoji::picture(&text, w).map(|p| (*p).clone()))
        .expand(false)
        .halign(Align::Center)
        .valign(Align::Center)
        .with(|s| {
            s.width = Some(size);
            s.height = Some(size);
        })
}

/// A cell of the grid, or of the tones: only the highlight fills it.
fn cell(face: Element<Msg>, m: Msg) -> Element<Msg> {
    ui::row(vec![face.halign(Align::Center).valign(Align::Center).expand(true)]).on_click(m).with(|s| {
        (s.width, s.height) = (Some(size::LEAST), Some(size::LEAST));
        s.radius = Radius::all(size::CELL_R);
    })
}

/// Where you are: the soft box, and the ghost in the corner that the faces
/// leave.
fn here() -> Element<Msg> {
    let ghost = p::ghost(GHOST).halign(Align::End).valign(Align::End).with(|s| (s.margin.right, s.margin.bottom) = (1.0, 1.0));
    ui::overlay(vec![ghost]).with(|s| {
        (s.width, s.height) = (Some(size::LEAST), Some(size::LEAST));
        s.radius = Radius::all(size::CELL_R);
        s.fill(if theme::is_glass() { ui::Fill::drop(k::thick(), 1.0) } else { k::common().into() });
    })
}

fn grid(m: &Model) -> Element<Msg> {
    let top = m.top as f32;
    let (row, col) = m.place(m.sel);
    let shift = tween::value(TOP, top, GLIDE);
    let (x, y) = (tween::value(SEL_X, col as f32, GLIDE), tween::value(SEL_Y, row as f32, GLIDE));
    // Only the rows in sight, now and at the end of the glide.
    let from = shift.min(top) as usize;
    let to = (shift.max(top).ceil() as usize + SEEN).min(m.rows.len());
    let from = from.min(to);
    // A page further each way, the nearest ones drawn first (the last asked).
    let (up, down) = (&m.rows[from.saturating_sub(SEEN)..from], &m.rows[to..(to + SEEN).min(m.rows.len())]);
    emoji::ahead(up.iter().chain(down.iter().rev()).flat_map(|(_, r)| r.clone()).map(|i| m.cells[i].text()));
    let rows = m.rows[from..to]
        .iter()
        .map(|(_, r)| {
            let one = |i: usize| {
                // It is pasted in another program, as the clipboard does.
                let c = cell(picture(m.cells[i].text(), PICTURE), msg(Act::Pick(i))).on_release();
                // As the launcher's rows.
                c.on_hover(move |over| if over { msg(Act::Hover(i)) } else { Msg::Many(Vec::new()) }).on_right_click(msg(Act::Tones(i)))
            };
            ui::row(r.clone().map(one).collect()).spacing(size::SEAM)
        })
        .collect();
    let at = |e: Element<Msg>, col: f32, row: f32| {
        e.halign(Align::Start).valign(Align::Start).with(|s| (s.margin.left, s.margin.top) = (col * step(), (row - shift) * step()))
    };
    let mark = here().visible(!m.cells.is_empty());
    let all = ui::overlay(vec![at(mark, x, y), at(ui::column(rows).spacing(size::SEAM), 0.0, from as f32)]);
    let all = ui::scroll("notch/emoji-grid", all).on_scroll(|d| msg(Act::Wheel(d)));
    // The card may be a pixel wider.
    ui::column(vec![all.expand(true)]).halign(Align::Center).with(|s| s.width = Some(cells(COLS)))
}

fn tabs(m: &Model) -> Element<Msg> {
    let now = m.tab_now();
    let groups: Vec<Element<Msg>> = TABS
        .iter()
        .enumerate()
        .map(|(i, (glyph, es, en))| {
            let e = ui::row(vec![k::glyph(glyph, 20.0).expand(true)]).tooltip(cfg::tr(es, en));
            // Nothing was used yet: there is no such group.
            let there = !m.query.is_empty() || m.rows.is_empty() || m.rows.iter().any(|r| r.0 == i as u8);
            match there {
                true => e.on_click(msg(Act::Tab(i as u8))),
                // (An ink that asks to be read gets a glow around, on light glass.)
                false if theme::is_glass() => k::faint(e),
                false => e.with(|s| s.color = Some(p::dots())),
            }
        })
        .collect();
    p::segments(Over::Window, "notch/emoji-tab", now.map(usize::from).filter(|t| *t < TABS.len()), (size::LEAST, size::SEAM), groups)
}

/// The tones instead of the groups, each in its box.
fn tones(m: &Model, t: Tones) -> Element<Msg> {
    let e = t.cell.and_then(|c| m.cells.get(c)).map(|c| c.emoji).or_else(|| emoji::find(HAND));
    let fill = |c| Style { background: Some(c), ..Style::new() };
    let boxed = |face: Element<Msg>, on: bool, act: Act| {
        let e = cell(face, msg(act));
        // The ones of an emoji paste it, as the grid does.
        let e = if t.cell.is_some() { e.on_release() } else { e };
        if on {
            return ui::overlay(vec![here(), e]).expand(false);
        }
        if theme::is_glass() {
            return e.hover(k::pressable()).pressed(k::pressable()).with(|s| s.fill(k::clear()));
        }
        e.hover(fill(p::raised())).pressed(fill(k::pane())).with(|s| s.background = Some(k::pane()))
    };
    let mut all: Vec<Element<Msg>> = (0..t.n)
        .filter_map(|n| Some(boxed(picture(e?.toned(n), PICTURE), n == t.sel, Act::Tone(n))))
        .collect();
    if let (true, Some(c)) = (t.used, t.cell) {
        all.push(boxed(k::glyph(g::TRASH, size::ICON), t.sel >= t.n, Act::Forget(c)).tooltip(cfg::tr("Quitar de recientes", "Remove from recent")));
    }
    ui::row(all).spacing(size::SEAM).halign(Align::Center).with(|s| s.height = Some(size::LEAST))
}

// ---------------------------------------------------------------- events

fn jump(m: &Model) {
    let (row, col) = m.place(m.sel);
    for (key, v) in [(SEL_X, col), (SEL_Y, row), (TOP, m.top)] {
        tween::glide(key, v as f32, v as f32, 0);
    }
}

/// The launcher sends here (its prefix): Backspace goes back to it.
pub fn from_launcher(st: &mut State) {
    st.notch.emoji.back = true;
}

pub fn opened(st: &mut State) -> Vec<Msg> {
    let m = &mut st.notch.emoji;
    m.query.clear();
    m.fill();
    jump(m);
    let px = ui::scale::global().px(PICTURE).round() as u32;
    std::thread::spawn(move || {
        let first = emoji::ready().is_none();
        emoji::prepare(px);
        if first {
            crate::services::apps::changed();
        }
    });
    vec![Msg::Disarm(FORGET.0)]
}

pub fn closed(st: &mut State) -> Vec<Msg> {
    st.notch.emoji.back = false;
    vec![Msg::Arm(FORGET.0, FORGET.1)]
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    let m = &mut st.notch.emoji;
    match act {
        Act::Pick(i) => return pick(m, i),
        Act::Tone(t) => return pick_tone(m, t),
        Act::Hover(i) => {
            if m.tones.is_none() && m.changed.is_none_or(|t| t.elapsed() > STILL) && i < m.cells.len() {
                m.sel = i;
            }
        }
        Act::Tones(i) => m.tones_of(i),
        Act::ToneOfAll => m.tones = Some(Tones { cell: None, n: TONES, sel: emoji::tone(), used: false }),
        Act::Forget(i) => m.forget(i),
        Act::Tab(t) => {
            if m.query.is_empty() {
                m.tab(t);
            } else {
                m.query.clear();
                m.fill();
                m.tab(t);
                jump(m);
            }
        }
        Act::Wheel(d) => {
            m.top = match d {
                ScrollDir::Up => m.top.saturating_sub(1),
                ScrollDir::Down => (m.top + 1).min(m.last_top()),
            }
        }
    }
    Vec::new()
}

/// Escape goes back a step: the tones, the text, the notch.
pub fn key(st: &mut State, key: &KeyPress) -> Option<Vec<Msg>> {
    let m = &mut st.notch.emoji;
    match key {
        KeyPress::Escape if m.tones.is_some() => m.tones = None,
        KeyPress::Escape if !m.query.is_empty() => return Some(typed(st, String::new())),
        _ => return None,
    }
    Some(Vec::new())
}

pub fn chord(st: &mut State, c: Chord) -> Option<Vec<Msg>> {
    let (key, mods) = (c.key, c.mods);
    const CTRL: u16 = 0x04;
    let m = &mut st.notch.emoji;
    if let Some(t) = &mut m.tones {
        match key {
            KeyPress::Left | KeyPress::BackTab => t.sel = t.sel.saturating_sub(1),
            KeyPress::Right | KeyPress::Tab => t.sel = (t.sel + 1).min((t.n + u8::from(t.used)).saturating_sub(1)),
            KeyPress::Enter => {
                let tone = t.sel;
                return Some(pick_tone(m, tone));
            }
            KeyPress::Up | KeyPress::Down => m.tones = None,
            _ => return None,
        }
        return Some(Vec::new());
    }
    match key {
        KeyPress::Left => m.step(0, -1),
        KeyPress::Right => m.step(0, 1),
        KeyPress::Up => m.step(-1, 0),
        KeyPress::Down => m.step(1, 0),
        KeyPress::PageUp => m.step(1 - SEEN as isize, 0),
        KeyPress::PageDown => m.step(SEEN as isize - 1, 0),
        KeyPress::Home => m.step(0, isize::MIN),
        KeyPress::End => m.step(0, isize::MAX),
        KeyPress::Tab | KeyPress::BackTab if m.query.is_empty() => {
            let now = m.place(m.sel).0;
            let tab = m.rows.get(now).map_or(0, |r| r.0);
            let next = match key {
                KeyPress::Tab => m.rows[now..].iter().map(|r| r.0).find(|&t| t > tab),
                _ => m.rows[..now].iter().rev().map(|r| r.0).find(|&t| t < tab),
            };
            if let Some(t) = next {
                m.tab(t);
            }
        }
        KeyPress::Enter if mods & CTRL != 0 && m.cells.get(m.sel).is_some_and(|c| c.emoji.has_tones()) => m.tones_of(m.sel),
        KeyPress::Delete if m.query.is_empty() && m.cells.get(m.sel).is_some_and(|c| c.text.is_some()) => m.forget(m.sel),
        KeyPress::Enter => return Some(pick(m, m.sel)),
        KeyPress::Backspace if m.query.is_empty() && m.back => return Some(vec![Msg::Notch(super::Act::Open(Page::Launcher))]),
        _ => return None,
    }
    Some(Vec::new())
}

pub fn typed(st: &mut State, text: String) -> Vec<Msg> {
    let m = &mut st.notch.emoji;
    m.query = text;
    m.fill();
    jump(m);
    Vec::new()
}

pub fn submit(st: &mut State) -> Vec<Msg> {
    pick(&st.notch.emoji, st.notch.emoji.sel)
}

/// The list was read.
pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    let m = &mut st.notch.emoji;
    if name == "launcher" && m.cells.is_empty() && page(st) == Some(Page::Emoji) {
        let m = &mut st.notch.emoji;
        m.fill();
        jump(m);
    }
    Vec::new()
}

pub fn timer(st: &mut State, id: &'static str) -> Vec<Msg> {
    if id == FORGET.0 && page(st) != Some(Page::Emoji) {
        std::thread::spawn(emoji::forget);
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> Model {
        emoji::all();
        let mut m = Model::default();
        m.fill();
        m
    }

    #[test]
    fn groups_start_a_row_and_columns_are_kept() {
        let mut m = model();
        assert!(m.rows.windows(2).all(|w| w[0].0 <= w[1].0 && w[0].1.end == w[1].1.start));
        assert_eq!(m.rows.last().unwrap().1.end, m.cells.len());
        m.tab(2);
        let first = m.sel;
        m.select(first + 7);
        m.step(-1, 0);
        // The row above may be shorter.
        let (row, col) = m.place(m.sel);
        assert_eq!(m.rows[row].0, 1);
        assert_eq!(col, 7.min(m.rows[row].1.len() - 1));
        m.step(0, isize::MAX);
        assert_eq!((m.sel, m.top), (m.cells.len() - 1, m.last_top()));
        assert_eq!(m.tab_now(), Some(GROUPS));
        m.step(0, 1);
        assert_eq!(m.sel, m.cells.len() - 1);
        m.step(0, isize::MIN);
        assert_eq!((m.sel, m.top), (0, 0));
    }

    #[test]
    fn found_ones_fill_the_grid_and_none_is_fine() {
        let mut m = model();
        m.query = "cat".into();
        m.fill();
        assert!(!m.cells.is_empty() && m.tab_now() == Some(u8::MAX));
        m.query = "zzzz".into();
        m.fill();
        m.step(1, 0);
        m.step(0, 1);
        assert!(m.cells.is_empty() && m.tab_now().is_none() && pick(&m, 0).is_empty());
    }

    #[test]
    fn only_used_ones_can_be_taken_out() {
        let mut m = model();
        let plain = m.cells.iter().position(|c| c.text.is_none() && !c.emoji.has_tones()).unwrap();
        m.tones_of(plain);
        assert!(m.tones.is_none());
        m.cells[plain].text = Some(m.cells[plain].emoji.toned(0));
        m.tones_of(plain);
        assert!(m.tones.is_some_and(|t| (t.n, t.sel, t.used) == (0, 0, true)));
        let hand = m.cells.iter().position(|c| c.text.is_none() && c.emoji.has_tones()).unwrap();
        m.tones_of(hand);
        assert!(m.tones.is_some_and(|t| t.n == TONES && !t.used));
    }
}
