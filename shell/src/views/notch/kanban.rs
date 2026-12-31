//! Dashboard: a small board of three lists, a card of the panel each: the first
//! one beside the other two or, beside the bar, one under another. What is in
//! them (its cards) is written in place, dragged or moved with the keyboard;
//! `services/kanban.rs` keeps the file.
//!
//! The page lays the cards out itself (`Model::stack`): the same numbers
//! place them, tell what is under the pointer and where a dragged card would
//! land, and each card glides to its place when they change.
//!
//! One under another the lists share the height by what they have (`share`),
//! and every list rests on whole cards (`ui::rows`).
//!
//! Keys: arrows select, Shift+arrows move the card, N writes a new one,
//! Enter edits, Delete removes, C changes the color, Ctrl+Z undoes. One under
//! another, Up and Down go on into the next list.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::super::{Msg, State};
use super::frame;
use super::kit::{self as k, g};
use super::pieces::{self as p, size, Is, Over};
use super::wallpapers as wall;
use crate::services::kanban::{self as service, clean, Board, Card, COLORS};
use crate::settings::tr;
use crate::theme;
use crate::ui::rows::Stops;
use crate::ui::{self, tween, Align, Chord, Color, Drag, DragPhase, Edges, Element, FontWeight, KeyPress, Radius, Screen, ScrollDir, Shadow, Side};

const COLS: usize = 3;
/// Between two lists.
const LIST_GAP: f32 = size::GAP;
/// From the start of a list to its cards, its header with them, and under them.
const TOP: f32 = size::CARD_AIR + size::MAIN + GAP;
const END: f32 = size::CARD_AIR;
/// A card of one line, and the field that writes one.
const CARD_H: f32 = size::TILE;
const CARD_R: f32 = size::BOX_R;
const GAP: f32 = size::BETWEEN;
const TEXT: f32 = size::SAYS;
/// Of the field, and of what the keyboard is on.
const BORDER: f32 = 2.0;

fn board() -> (f32, f32) {
    frame::room().size
}
/// How wide a list is: under a bar on top the last two go under the tabs.
fn wide(col: usize) -> f32 {
    let room = frame::room();
    let two = room.corner.0 - LIST_GAP;
    match (frame::upright(), col) {
        (true, _) => room.size.0,
        (_, 0) => room.size.0 - room.corner.0 - LIST_GAP,
        (_, 1) => (two / 2.0).floor(),
        _ => two - (two / 2.0).floor(),
    }
}
/// And its cards.
fn card_w(col: usize) -> f32 {
    wide(col) - 2.0 * size::CARD_AIR
}

/// Where a list is on the board, all of it, and how much of its cards shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Place {
    x: f32,
    y: f32,
    h: f32,
    view: f32,
}

/// How much shows of each list, one under another, in `room` for the cards of
/// all of them. `ends`: where each of its cards ends, one at least. They get
/// the same, and what one doesn't need is for the others: a whole card at a
/// time, for the one that shows the least.
fn share(ends: &[Vec<f32>; COLS], room: f32) -> [f32; COLS] {
    let even = (room / COLS as f32).floor();
    let mut view: [f32; COLS] = std::array::from_fn(|c| ends[c][0].min(even));
    let more = |view: &[f32; COLS], c: usize| ends[c].iter().copied().find(|end| *end > view[c]);
    loop {
        let left = room - view.iter().sum::<f32>();
        let fits = |c: &usize| more(&view, *c).is_some_and(|end| end - view[*c] <= left);
        let Some(c) = (0..COLS).filter(fits).min_by(|a, b| view[*a].total_cmp(&view[*b])) else { break };
        view[c] = more(&view, c).unwrap_or(view[c]);
    }
    if (0..COLS).all(|c| more(&view, c).is_none()) {
        // All of them fit: what is left makes them as even as it can.
        let (mut left, mut n, mut tall) = (room, COLS as f32, view);
        tall.sort_by(|a, b| b.total_cmp(a));
        for v in tall.into_iter().take(COLS - 1).take_while(|v| *v > even) {
            if v * n > left {
                (left, n) = (left - v, n - 1.0);
            }
        }
        view = view.map(|v| v.max((left / n).floor()));
    }
    view
}

const MS: u32 = 200;
/// The pointer moves this much before a press is a drag.
const SLOP: f32 = 4.0;
const DOUBLE: Duration = Duration::from_millis(400);
/// Scrolling by itself with a card held this close to the edge.
const EDGE: f32 = 28.0;
const UNDO_MS: u64 = 6000;
const UNDO_MAX: usize = 50;

const SCROLL: &str = "notch/kanban/scroll";
const HIDE_UNDO: &str = "notch/kanban/undo";
const FLY_X: &str = "notch/kanban/fly/x";
const FLY_Y: &str = "notch/kanban/fly/y";
/// How wide the card in the hand is, or the one on its way: as the ones of the
/// list it goes to.
const FLY_W: &str = "notch/kanban/fly/w";
const PILL: &str = "notch/kanban/pill";

/// A card that is cut goes out little by little; one that is whole, and has
/// more under it, only under its text.
const FADE: f32 = 24.0;

const UNDO: &str = "\u{e038}";

/// What is being written.
#[derive(Clone, Debug, PartialEq)]
enum Edit {
    New { col: usize, text: String },
    Card { id: u64, text: String },
}

/// The left button is down on a card.
#[derive(Clone, Copy, Debug)]
struct Grab {
    id: u64,
    /// Where the press was, where the pointer is, and the card's corner
    /// from the pointer.
    from: (f32, f32),
    at: (f32, f32),
    corner: (f32, f32),
    /// How wide it was there.
    wide: f32,
    moving: bool,
    /// Column and row it would land on.
    to: (usize, usize),
}

impl Grab {
    /// The floating card, `w` by `h` now: it doesn't leave the board, and the
    /// pointer stays on the same part of it.
    fn pos(&self, (w, h): (f32, f32)) -> (f32, f32) {
        let (wide, tall) = board();
        let x = self.at.0 + self.corner.0 * w / self.wide;
        (x.clamp(0.0, (wide - w).max(0.0)), (self.at.1 + self.corner.1).clamp(0.0, (tall - h).max(0.0)))
    }
    /// How wide it is on screen.
    fn wide_now(&self) -> f32 {
        tween::value(FLY_W, card_w(self.to.0), MS)
    }
}

/// A card in its column: top and height, without the scroll.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Slot {
    id: u64,
    y: f32,
    h: f32,
}

#[derive(Default)]
struct Stack {
    slots: Vec<Slot>,
    /// Where the card being dragged would land.
    hole: Option<(f32, f32)>,
    /// The field of a new card.
    field: Option<f32>,
    /// Height of everything.
    total: f32,
}

#[derive(Default)]
pub struct Model {
    board: Board,
    /// The file was read since the page opened; nothing changes before.
    loaded: bool,
    damaged: bool,
    /// Column and card of the keyboard.
    col: usize,
    sel: Option<u64>,
    /// The keyboard was used since the page opened: its place shows.
    keys: bool,
    hover: Option<u64>,
    edit: Option<Edit>,
    /// Cards written since the field opened: each one gets a new field.
    fields: u32,
    /// The card choosing its color.
    palette: Option<u64>,
    grab: Option<Grab>,
    /// The button is down: the lists stay where they are, on a board so big.
    held: Option<((f32, f32), [Place; COLS])>,
    click: Option<(Instant, Option<u64>)>,
    /// The card going to its place over everything, and since when.
    fly: Option<(u64, Instant)>,
    scroll: [f32; COLS],
    undo: Vec<Board>,
    undo_pill: bool,
}

#[derive(Clone, Debug)]
pub enum Act {
    /// Press, motion and release anywhere on the board.
    Drag(Drag),
    Hover(u64, bool),
    Scroll(usize, ScrollDir),
    New(usize),
    Typed(String),
    /// Enter in the field.
    Commit,
    Palette(u64),
    Paint(u64, &'static str),
    Remove(u64),
    Undo,
}

fn act(a: Act) -> Msg {
    Msg::Notch(super::Act::Kanban(a))
}

fn wrapped(text: &str) -> Element<Msg> {
    ui::text_with(text, ui::Ellipsize::None, true, None).halign(Align::Start).valign(Align::Center).with(|s| {
        s.font = Some(ui::Font::Condensed);
        s.font_size = Some(TEXT);
        s.font_weight = Some(FontWeight::Medium);
    })
}

/// Around the text; a colored card has its dot before it.
const PAD_X: f32 = size::ALONE;
const PAD_END: f32 = 10.0;
const PAD_Y: f32 = 13.0;
const DOT: f32 = 10.0;
const DOT_GAP: f32 = 10.0;
/// What the ghost takes before all of it.
const GHOST: f32 = size::GHOST + 10.0;

fn text_left(card: &Card) -> f32 {
    if card.color.is_empty() { PAD_X } else { PAD_X + DOT + DOT_GAP }
}
/// What is done to a card, at its end.
const TOOLS: f32 = 2.0 * (size::MAIN + size::SEAM);
/// There is room for them, the ghost and what a card of one line says.
fn roomy(w: f32) -> bool {
    w > 400.0
}

/// What there is to paint one with, side by side: no color first. In two lines
/// where they would not be as wide as something that is clicked.
fn paint_lines(w: f32) -> usize {
    let n = COLORS.len() as f32 + 1.0;
    if w >= n * (size::MAIN + size::SEAM) - size::SEAM { 1 } else { 2 }
}

thread_local! {
    /// The scale the board is drawn at: text may break elsewhere at another
    /// one, and a click or the wheel must count the same lines.
    static SCALE: Cell<Option<ui::scale::Scale>> = const { Cell::new(None) };
}

/// Height of a card `w` wide.
fn height(card: &Card, w: f32) -> f32 {
    laid(card, w).0
}
/// How wide the lines of its text are, if they are several, and whether its
/// tools fit beside them. The ghost has its room also when it is not there, and
/// so do the tools if that takes no line more: nothing breaks elsewhere when
/// they come.
fn lines_w(card: &Card, w: f32) -> (f32, bool) {
    let all = w - text_left(card) - GHOST - PAD_END;
    if laid(card, w).1 { (all - TOOLS, true) } else { (all, false) }
}
/// How tall a card `w` wide is, and whether its lines leave the tools their
/// room; measured once per text, scale and width.
fn laid(card: &Card, w: f32) -> (f32, bool) {
    type Seen = HashMap<(String, bool, u32), (u32, (f32, bool))>;
    thread_local! {
        static SEEN: RefCell<Seen> = RefCell::new(HashMap::new());
    }
    let drawn = SCALE.get().unwrap_or_else(ui::scale::global);
    let scale = drawn.factor().to_bits();
    // On glass nothing covers the end of its lines: they always leave the tools their room, in a
    // list where there is any.
    let glass = theme::is_glass() && roomy(w);
    let key = (card.text.clone(), card.color.is_empty(), if glass { -w } else { w }.to_bits());
    let seen = SEEN.with(|s| s.borrow().get(&key).copied());
    if let Some((_, laid)) = seen.filter(|(at, _)| *at == scale) {
        return laid;
    }
    let tall = |w: f32| ui::scale::viewing(drawn, || ui::measure(wrapped(&card.text), w)).1;
    // In one line, if it is one.
    let one = tall(w - text_left(card) - PAD_END) < 1.5 * tall(f32::MAX);
    let laid = if one {
        (CARD_H, false)
    } else {
        let wide = w - text_left(card) - GHOST - PAD_END;
        let lines = tall(if glass { wide - TOOLS } else { wide });
        ((lines + 2.0 * PAD_Y).ceil().max(CARD_H + 1.0), roomy(w) && tall(wide - TOOLS) <= lines)
    };
    SEEN.with(|s| {
        let mut s = s.borrow_mut();
        if s.len() > 1000 {
            s.clear();
        }
        s.insert(key, (scale, laid));
    });
    laid
}

impl Model {
    fn card(&self, id: u64) -> Option<&Card> {
        self.board.find(id).map(|(c, r)| &self.board.cols[c][r])
    }
    /// In the list `col`.
    fn height(&self, card: &Card, col: usize) -> f32 {
        let h = height(card, card_w(col));
        match &self.edit {
            Some(Edit::Card { id, .. }) if *id == card.id => CARD_H,
            _ if self.palette == Some(card.id) && paint_lines(card_w(col)) > 1 => h.max(2.0 * size::MAIN + size::SEAM),
            _ => h,
        }
    }
    /// The keyboard is on an empty list: on its button.
    fn on_plus(&self, col: usize) -> bool {
        self.keys && self.col == col && self.sel.is_none() && self.edit.is_none() && self.grab.is_none() && self.board.cols[col].is_empty()
    }
    fn dragged(&self) -> Option<Grab> {
        self.grab.filter(|g| g.moving)
    }

    /// A new card is being written in it.
    fn writes(&self, col: usize) -> bool {
        matches!(self.edit, Some(Edit::New { col: c, .. }) if c == col)
    }

    /// Where everything in a column goes now.
    fn stack(&self, col: usize) -> Stack {
        let held = self.dragged();
        let mut out = Stack::default();
        let mut y = 0.0;
        let mut row = 0;
        for card in &self.board.cols[col] {
            if held.is_some_and(|g| g.id == card.id) {
                continue;
            }
            self.hole(&mut out, &mut y, (col, row), held);
            let h = self.height(card, col);
            out.slots.push(Slot { id: card.id, y, h });
            y += h + GAP;
            row += 1;
        }
        self.hole(&mut out, &mut y, (col, row), held);
        if self.writes(col) {
            out.field = Some(y);
            y += CARD_H + GAP;
        }
        out.total = (y - GAP).max(0.0);
        out
    }
    fn hole(&self, out: &mut Stack, y: &mut f32, at: (usize, usize), held: Option<Grab>) {
        if let Some(card) = held.filter(|g| g.to == at).and_then(|g| self.card(g.id)) {
            let h = self.height(card, at.0);
            out.hole = Some((*y, h));
            *y += h + GAP;
        }
    }

    /// Where the lists are.
    fn places(&self) -> [Place; COLS] {
        let (w, h) = board();
        if let Some((_, held)) = self.held.filter(|(on, _)| *on == (w, h)) {
            return held;
        }
        if !frame::upright() {
            let under = frame::room().corner.1;
            let (first, second) = (wide(0) + LIST_GAP, wide(1) + LIST_GAP);
            return [(0.0, 0.0), (first, under), (first + second, under)].map(|(x, y)| Place { x, y, h: h - y, view: h - y - TOP - END });
        }
        let ends = std::array::from_fn(|col| {
            let mut end = -GAP;
            let mut next = |h: f32| {
                end += GAP + h;
                end
            };
            let mut ends: Vec<f32> = self.board.cols[col].iter().map(|card| next(self.height(card, col))).collect();
            if self.writes(col) || ends.is_empty() {
                ends.push(next(CARD_H));
            }
            ends
        });
        let apart = (COLS - 1) as f32 * LIST_GAP;
        let view = share(&ends, h - COLS as f32 * (TOP + END) - apart);
        // What is less than a card goes under the ones of each, alike.
        let left = h - apart - view.iter().map(|v| v + TOP + END).sum::<f32>();
        let mut y = 0.0;
        std::array::from_fn(|col| {
            let end = y + TOP + view[col] + END + left / COLS as f32;
            let place = Place { x: 0.0, y: y.round(), h: end.round() - y.round(), view: view[col] };
            y = end + LIST_GAP;
            place
        })
    }
    fn corner(&self, col: usize) -> (f32, f32) {
        let p = self.places()[col];
        (p.x, p.y)
    }
    fn view_h(&self, col: usize) -> f32 {
        self.places()[col].view
    }
    /// The list at a point: the last one that starts before it.
    fn nearest(&self, x: f32, y: f32) -> usize {
        let before = |p: &Place| if frame::upright() { p.y <= y } else { p.x <= x };
        self.places().iter().rposition(before).unwrap_or(0)
    }

    fn max_scroll(&self, col: usize) -> f32 {
        (self.stack(col).total - self.view_h(col)).max(0.0)
    }
    /// Where a list rests.
    fn stops(&self, col: usize) -> Stops {
        let (stack, view) = (self.stack(col), self.view_h(col));
        Stops::new(stack.slots.iter().map(|s| s.y).chain(stack.field), view, (stack.total - view).max(0.0), CARD_H)
    }
    /// The lists go to whole cards, unless something is held over them.
    fn rest(&mut self) {
        for col in (0..COLS).filter(|_| self.held.is_none()).collect::<Vec<_>>() {
            self.scroll_to(col, self.stops(col).rest(self.scrolled(col)));
        }
    }
    /// Where a column is: the list may be shorter by now, or have more room.
    fn scrolled(&self, col: usize) -> f32 {
        self.scroll[col].min(self.max_scroll(col))
    }
    fn scroll_to(&mut self, col: usize, to: f32) {
        self.scroll[col] = to.clamp(0.0, self.max_scroll(col));
    }
    fn scroll_by(&mut self, col: usize, by: f32) {
        self.scroll_to(col, self.scrolled(col) + by);
    }
    /// Scroll as little as it takes to see `y..y + h` of a column.
    fn reveal(&mut self, col: usize, y: f32, h: f32) {
        // Of one that doesn't fit, its start.
        self.scroll_to(col, self.scrolled(col).min(y).max((y + h - self.view_h(col)).min(y)));
    }
    fn reveal_card(&mut self, id: u64) {
        if let Some((col, slot)) = self.slot(id) {
            self.reveal(col, slot.y, slot.h);
        }
    }

    fn slot(&self, id: u64) -> Option<(usize, Slot)> {
        let (col, _) = self.board.find(id)?;
        self.stack(col).slots.into_iter().find(|s| s.id == id).map(|s| (col, s))
    }
    /// Its corner on the board.
    fn pos(&self, id: u64) -> Option<(f32, f32)> {
        let (col, slot) = self.slot(id)?;
        let (x, y) = self.corner(col);
        Some((x + size::CARD_AIR, y + TOP + slot.y - self.scrolled(col)))
    }

    /// The column and the card under a point of the board.
    fn hit(&self, x: f32, y: f32) -> (usize, Option<u64>) {
        let col = self.nearest(x, y);
        let list = self.places()[col];
        let (x, y) = (x - list.x - size::CARD_AIR, y - list.y - TOP);
        if !(0.0..card_w(col)).contains(&x) || !(0.0..list.view).contains(&y) {
            return (col, None);
        }
        let y = y + self.scrolled(col);
        (col, self.stack(col).slots.iter().find(|s| (s.y..s.y + s.h).contains(&y)).map(|s| s.id))
    }

    /// Where the card held by `at`, with its corner at `pos`, would land: past
    /// every card whose middle is above its top, counted without its own hole.
    fn landing(&self, id: u64, at: (f32, f32), pos: (f32, f32)) -> (usize, usize) {
        // Beside the bar by its middle, and from halfway between two of them. On
        // top by the pointer: there it is as wide as the list it is over.
        let col = match frame::upright() {
            true => self.nearest(0.0, pos.1 + (CARD_H + LIST_GAP) / 2.0),
            false => self.nearest(at.0 + LIST_GAP / 2.0, 0.0),
        };
        let top = pos.1 - self.corner(col).1 - TOP + self.scrolled(col);
        let (mut y, mut row) = (0.0, 0);
        for card in self.board.cols[col].iter().filter(|c| c.id != id) {
            let h = self.height(card, col);
            if y + h / 2.0 >= top {
                break;
            }
            y += h + GAP;
            row += 1;
        }
        (col, row)
    }

    // ---- changes

    /// Everything that changes the board: one step of undo, saved at once.
    fn change(&mut self, f: impl FnOnce(&mut Board)) {
        let before = self.board.clone();
        f(&mut self.board);
        if self.board == before {
            return;
        }
        if self.undo.len() == UNDO_MAX {
            self.undo.remove(0);
        }
        self.undo.push(before);
        self.changed();
    }
    fn changed(&mut self) {
        service::save(&self.board);
        self.settle();
    }
    /// A card may be gone.
    fn settle(&mut self) {
        let gone = |id: &u64| self.board.find(*id).is_none();
        let (sel, hover, palette) = (self.sel.filter(|i| !gone(i)), self.hover.filter(|i| !gone(i)), self.palette.filter(|i| !gone(i)));
        (self.sel, self.hover, self.palette) = (sel, hover, palette);
    }

    /// Take a card to its new place, gliding over the rest from `from`: where it
    /// was, and how wide.
    fn place(&mut self, id: u64, to: (usize, usize), from: Option<(f32, f32, f32)>) {
        self.change(|b| {
            b.place(id, to.0, to.1);
        });
        self.col = to.0;
        self.reveal_card(id);
        let (Some(from), Some(to), Some((_, slot))) = (from, self.pos(id), self.slot(id)) else { return };
        self.fly = Some((id, Instant::now()));
        tween::glide(FLY_X, from.0, to.0, MS);
        tween::glide(FLY_Y, from.1, to.1, MS);
        tween::glide(FLY_W, from.2, card_w(self.col), MS);
        tween::glide(&y_key(id), slot.y, slot.y, 0);
    }

    /// Keep what is written. True if there was something to keep.
    fn commit(&mut self) -> bool {
        match self.edit.take() {
            Some(Edit::New { col, text }) => {
                let text = clean(&text);
                if text.is_empty() {
                    return false;
                }
                let card = Card::new(text);
                self.sel = Some(card.id);
                self.change(|b| b.cols[col].push(card));
                true
            }
            Some(Edit::Card { id, text }) => {
                let text = clean(&text);
                // Emptied: it stays as it was.
                if !text.is_empty() {
                    self.change(|b| {
                        if let Some((c, r)) = b.find(id) {
                            b.cols[c][r].text = text;
                        }
                    });
                }
                self.reveal_card(id);
                true
            }
            None => false,
        }
    }

    fn write_new(&mut self, col: usize) {
        self.commit();
        self.palette = None;
        self.col = col;
        self.fields += 1;
        self.edit = Some(Edit::New { col, text: String::new() });
        self.scroll_to(col, f32::MAX);
    }
    fn write_card(&mut self, id: u64) {
        self.commit();
        self.palette = None;
        if let Some(card) = self.card(id) {
            self.edit = Some(Edit::Card { id, text: card.text.clone() });
            self.reveal_card(id);
        }
    }

    fn remove(&mut self, id: u64) -> Vec<Msg> {
        let Some((col, row)) = self.board.find(id) else { return Vec::new() };
        self.change(|b| {
            b.cols[col].remove(row);
        });
        if self.sel.is_none() {
            let left = &self.board.cols[col];
            self.sel = left.get(row).or(left.last()).map(|c| c.id);
        }
        self.undo_pill = true;
        vec![Msg::Arm(HIDE_UNDO, UNDO_MS)]
    }

    fn undo(&mut self) -> Vec<Msg> {
        let Some(old) = self.undo.pop() else { return Vec::new() };
        let new = std::mem::replace(&mut self.board, old);
        self.changed();
        // Show what came back or changed.
        let back = self.board.cols.iter().flatten().find(|c| {
            new.find(c.id).is_none_or(|(col, row)| new.cols[col][row] != **c || self.board.find(c.id) != Some((col, row)))
        });
        if let Some(id) = back.map(|c| c.id) {
            self.sel = Some(id);
            self.col = self.board.find(id).map_or(self.col, |(c, _)| c);
            self.reveal_card(id);
        }
        self.undo_pill = false;
        vec![Msg::Disarm(HIDE_UNDO)]
    }

    // ---- the pointer

    fn drag(&mut self, d: Drag) -> Vec<Msg> {
        let (wide, tall) = board();
        let at = (d.x * wide, d.y * tall);
        match d.phase {
            DragPhase::Start => {
                // What is under it is what shows, before the field goes.
                let (col, id) = self.hit(at.0, at.1);
                self.held = Some((board(), self.places()));
                self.commit();
                self.palette = None;
                self.col = col;
                self.sel = id;
                self.grab = id.filter(|_| self.loaded).and_then(|id| {
                    let (x, y) = self.pos(id)?;
                    let to = self.board.find(id)?;
                    Some(Grab { id, from: at, at, corner: (x - at.0, y - at.1), wide: card_w(to.0), moving: false, to })
                });
                Vec::new()
            }
            DragPhase::Move => {
                let Some(g) = &mut self.grab else { return Vec::new() };
                g.at = at;
                if !g.moving {
                    tween::glide(FLY_W, g.wide, g.wide, 0);
                }
                g.moving |= (at.0 - g.from.0).hypot(at.1 - g.from.1) > SLOP;
                if !g.moving {
                    return Vec::new();
                }
                self.click = None;
                // It leaves its place, and nobody says that the pointer did.
                self.hover = None;
                self.aim();
                match self.edge() {
                    Some(_) => vec![Msg::Arm(SCROLL, 30)],
                    None => vec![Msg::Disarm(SCROLL)],
                }
            }
            DragPhase::End => {
                let grab = self.grab.take();
                if let Some(g) = grab.filter(|g| g.moving) {
                    let from = self.card(g.id).map(|c| {
                        let w = g.wide_now();
                        let (x, y) = g.pos((w, self.height(c, g.to.0)));
                        (x, y, w)
                    });
                    self.held = None;
                    self.place(g.id, g.to, from);
                    return vec![Msg::Disarm(SCROLL)];
                }
                let (col, id) = self.hit(at.0, at.1);
                let free = at.1 > self.corner(col).1 + TOP;
                self.held = None;
                let twice = self.click.take().is_some_and(|(t, on)| on == id && t.elapsed() < DOUBLE);
                match (twice, id) {
                    _ if !self.loaded => {}
                    (true, Some(id)) => self.write_card(id),
                    // On the free part of a column.
                    (true, None) if free => self.write_new(col),
                    _ => self.click = Some((Instant::now(), id)),
                }
                Vec::new()
            }
        }
    }

    fn aim(&mut self) {
        let Some(g) = self.dragged() else { return };
        let Some(h) = self.card(g.id).map(|c| self.height(c, g.to.0)) else {
            self.grab = None;
            return;
        };
        let to = self.landing(g.id, g.at, g.pos((g.wide, h)));
        if let Some(g) = &mut self.grab {
            g.to = to;
        }
    }
    /// The step of the column that scrolls by itself under a held card.
    fn edge(&self) -> Option<(usize, f32)> {
        let g = self.dragged()?;
        let col = g.to.0;
        let up = g.at.1 - self.corner(col).1 - TOP;
        let down = self.view_h(col) - up;
        let near = up.min(down);
        if near >= EDGE {
            return None;
        }
        let step = 4.0 + 10.0 * (1.0 - near.max(0.0) / EDGE);
        let step = if up < down { -step } else { step };
        let room = if step < 0.0 { self.scrolled(col) } else { self.max_scroll(col) - self.scrolled(col) };
        (room > 0.5).then_some((col, step))
    }

    // ---- the keyboard

    fn step(&mut self, key: &KeyPress) {
        let fresh = !std::mem::replace(&mut self.keys, true);
        let along = frame::upright() && !fresh;
        let (col, row) = match self.sel.and_then(|id| self.board.find(id)) {
            Some(at) => at,
            // Nothing selected: the first card, in this column if it has one.
            None => {
                let empty = self.board.cols[self.col].is_empty();
                let step: isize = match key {
                    KeyPress::Left => -1,
                    KeyPress::Right => 1,
                    KeyPress::Up if empty && along => -1,
                    KeyPress::Down if empty && along => 1,
                    _ => 0,
                };
                let to = self.col.saturating_add_signed(step).min(COLS - 1);
                return self.enter(to, *key == KeyPress::Up && to != self.col);
            }
        };
        let list = &self.board.cols[col];
        match key {
            KeyPress::Up if row == 0 && along && col > 0 => return self.enter(col - 1, true),
            KeyPress::Down if row + 1 == list.len() && along && col + 1 < COLS => return self.enter(col + 1, false),
            KeyPress::Up => self.sel = Some(list[row.saturating_sub(1)].id),
            KeyPress::Down => self.sel = Some(list[(row + 1).min(list.len() - 1)].id),
            KeyPress::Left | KeyPress::Right => {
                let to = if *key == KeyPress::Left { col.checked_sub(1) } else { Some(col + 1).filter(|c| *c < COLS) };
                let Some(to) = to else { return };
                // The card beside it, by where they are on screen: under a bar on
                // top the first list starts over the others.
                let start = |col: usize| if frame::upright() { 0.0 } else { self.corner(col).1 };
                let y = self.slot(self.sel.unwrap_or(0)).map_or(0.0, |(_, s)| s.y + s.h / 2.0) + start(col) - self.scrolled(col) + self.scrolled(to) - start(to);
                let beside = self.stack(to).slots.into_iter().min_by(|a, b| {
                    let d = |s: &Slot| (s.y + s.h / 2.0 - y).abs();
                    d(a).total_cmp(&d(b))
                });
                self.col = to;
                self.sel = beside.map(|s| s.id);
            }
            _ => {}
        }
        if let Some(id) = self.sel {
            self.reveal_card(id);
        }
    }

    /// The keyboard goes to a list: to its first card or the last one.
    fn enter(&mut self, col: usize, last: bool) {
        let list = &self.board.cols[col];
        let card = if last { list.last() } else { list.first() };
        (self.col, self.sel) = (col, card.map(|c| c.id));
        if let Some(id) = self.sel {
            self.reveal_card(id);
        }
    }

    fn carry(&mut self, key: &KeyPress) {
        let Some((id, (col, row))) = self.sel.and_then(|id| Some((id, self.board.find(id)?))) else { return };
        let to = match key {
            KeyPress::Up if row > 0 => (col, row - 1),
            KeyPress::Down if row + 1 < self.board.cols[col].len() => (col, row + 1),
            KeyPress::Up if frame::upright() && col > 0 => (col - 1, self.board.cols[col - 1].len()),
            KeyPress::Down if frame::upright() && col + 1 < COLS => (col + 1, 0),
            KeyPress::Left if col > 0 => (col - 1, row),
            KeyPress::Right if col + 1 < COLS => (col + 1, row),
            _ => return,
        };
        // In its own column the neighbours just trade places.
        let from = if to.0 == col { None } else { self.pos(id).map(|(x, y)| (x, y, card_w(col))) };
        self.place(id, to, from);
    }

    fn paint(&mut self, id: u64, color: &'static str) {
        self.change(|b| {
            if let Some((c, r)) = b.find(id) {
                b.cols[c][r].color = color;
            }
        });
    }
}

fn y_key(id: u64) -> String {
    format!("notch/kanban/y/{id}")
}
/// Where a list starts, how tall it is and how much of its cards shows.
fn place_keys(col: usize) -> [String; 3] {
    ["top", "all", "tall"].map(|what| format!("notch/kanban/{what}/{col}"))
}

// ---------------------------------------------------------------- page

pub fn size(st: &State, screen: Screen) -> (f32, f32) {
    frame::room_of(st, screen).size
}

pub fn opened(st: &mut State) -> Vec<Msg> {
    let m = &mut st.notch.kanban;
    (m.loaded, m.keys) = (false, false);
    service::load();
    Vec::new()
}

pub fn closed(st: &mut State) -> Vec<Msg> {
    let m = &mut st.notch.kanban;
    m.commit();
    (m.grab, m.palette, m.hover, m.sel, m.click, m.fly) = (None, None, None, None, None, None);
    m.held = None;
    m.undo_pill = false;
    vec![Msg::Disarm(SCROLL), Msg::Disarm(HIDE_UNDO)]
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    let m = &mut st.notch.kanban;
    let out = happens(m, act);
    m.rest();
    out
}
fn happens(m: &mut Model, act: Act) -> Vec<Msg> {
    match act {
        Act::Drag(d) => return m.drag(d),
        Act::Hover(id, on) => {
            if on {
                m.hover = Some(id);
            } else if let Some(left) = m.hover.take() {
                // (Whichever it says: the board may have changed under it.)
                if m.palette == Some(left) {
                    m.palette = None;
                }
            }
        }
        Act::Scroll(col, dir) => {
            m.scroll_to(col, m.stops(col).step(m.scrolled(col), dir == ScrollDir::Down));
            m.aim();
        }
        Act::Typed(t) => match &mut m.edit {
            Some(Edit::New { text, .. } | Edit::Card { text, .. }) => *text = t,
            None => {}
        },
        // Nothing else until the file was read.
        _ if !m.loaded => {}
        Act::New(col) => m.write_new(col),
        Act::Commit => {
            let col = match m.edit {
                Some(Edit::New { col, .. }) => Some(col),
                _ => None,
            };
            // One after another, until Enter on an empty field.
            if let (true, Some(col)) = (m.commit(), col) {
                m.write_new(col);
            }
        }
        Act::Palette(id) => {
            m.commit();
            m.sel = Some(id);
            m.palette = if m.palette == Some(id) { None } else { Some(id) };
            m.reveal_card(id);
        }
        Act::Paint(id, color) => {
            m.palette = None;
            m.paint(id, color);
        }
        Act::Remove(id) => {
            m.commit();
            return m.remove(id);
        }
        Act::Undo => return m.undo(),
    }
    Vec::new()
}

/// None = not handled (Escape then closes, and past the first list or the last
/// one the arrows go on to the next tab).
pub fn key(st: &mut State, key: &KeyPress) -> Option<Vec<Msg>> {
    let m = &mut st.notch.kanban;
    let out = pressed(m, key);
    m.rest();
    out
}
fn pressed(m: &mut Model, key: &KeyPress) -> Option<Vec<Msg>> {
    if *key == KeyPress::Escape {
        let back = m.edit.take().is_some() | m.grab.take().is_some() | m.palette.take().is_some();
        m.settle();
        return back.then(|| vec![Msg::Disarm(SCROLL)]);
    }
    // The field has the keyboard; a held card, the pointer.
    if m.edit.is_some() || m.grab.is_some() {
        return Some(Vec::new());
    }
    let edge = match key {
        KeyPress::Left => m.col == 0,
        KeyPress::Right => m.col + 1 == COLS,
        _ => false,
    };
    if edge {
        return None;
    }
    if !m.loaded {
        return Some(Vec::new());
    }
    match key {
        KeyPress::Up | KeyPress::Down | KeyPress::Left | KeyPress::Right => m.step(key),
        KeyPress::Enter => {
            if let Some(id) = m.sel {
                m.write_card(id);
            } else if m.on_plus(m.col) {
                m.write_new(m.col);
            }
        }
        KeyPress::Char(c) if c.eq_ignore_ascii_case("n") => {
            let col = m.col;
            m.write_new(col);
        }
        KeyPress::Char(c) if c.eq_ignore_ascii_case("c") => {
            if let Some(card) = m.sel.and_then(|id| m.card(id)) {
                let (id, now) = (card.id, COLORS.iter().position(|c| *c == card.color));
                let next = now.map_or(0, |i| i + 1);
                m.paint(id, COLORS.get(next).copied().unwrap_or(""));
            }
        }
        KeyPress::Backspace | KeyPress::Delete => return Some(m.sel.map(|id| m.remove(id)).unwrap_or_default()),
        _ => return None,
    }
    Some(Vec::new())
}

/// Keys with Shift or Ctrl. A field being written keeps its own.
pub fn chord(st: &mut State, c: Chord) -> Option<Vec<Msg>> {
    const SHIFT: u16 = 0x01;
    let m = &mut st.notch.kanban;
    if m.edit.is_some() || m.grab.is_some() || !m.loaded {
        return None;
    }
    match c.key {
        KeyPress::Up | KeyPress::Down | KeyPress::Left | KeyPress::Right if c.mods & SHIFT != 0 => m.carry(c.key),
        _ if c.ctrl('z') => {
            let out = m.undo();
            m.rest();
            return Some(out);
        }
        _ => return None,
    }
    m.rest();
    Some(Vec::new())
}

pub fn typed(_st: &mut State, _text: String) -> Vec<Msg> {
    Vec::new()
}

pub fn submit(_st: &mut State) -> Vec<Msg> {
    Vec::new()
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    if name != "kanban" {
        return Vec::new();
    }
    let d = st.topic("kanban");
    let (board, damaged) = (Board::parse(&d["board"]), d["damaged"].is_string());
    let m = &mut st.notch.kanban;
    let first = !std::mem::replace(&mut m.loaded, true);
    m.damaged = damaged;
    // Edited by hand since the last time.
    if let Some(board) = board.filter(|b| b.to_json() != m.board.to_json()) {
        m.board = board;
        m.undo.clear();
        m.settle();
    }
    m.rest();
    if first {
        // The lists come where they go: they don't move there.
        for (col, p) in m.places().into_iter().enumerate() {
            for (key, v) in place_keys(col).iter().zip([p.y, p.h, p.view]) {
                tween::glide(key, v, v, 0);
            }
        }
    }
    Vec::new()
}

pub fn timer(st: &mut State, id: &'static str) -> Vec<Msg> {
    let m = &mut st.notch.kanban;
    match id {
        HIDE_UNDO => m.undo_pill = false,
        SCROLL => {
            if let Some((col, step)) = m.edge() {
                m.scroll_by(col, step);
                m.aim();
                return vec![Msg::Arm(SCROLL, 30)];
            }
        }
        _ => {}
    }
    Vec::new()
}

// ---------------------------------------------------------------- view

fn color(name: &str) -> Option<Color> {
    Some(match name {
        "pink" => k::hue("pink", k::pink()),
        "peach" => k::hue("orange", k::peach()),
        "yellow" => k::hue("yellow", k::yellow()),
        "green" => k::hue("green", k::green()),
        "sky" => k::hue("blue", k::sky()),
        "violet" => k::hue("purple", k::violet()),
        _ => return None,
    })
}
fn color_name(name: &str) -> &'static str {
    match name {
        "pink" => tr("Rosa", "Pink"),
        "peach" => tr("Durazno", "Peach"),
        "yellow" => tr("Amarillo", "Yellow"),
        "green" => tr("Verde", "Green"),
        "sky" => tr("Azul", "Blue"),
        "violet" => tr("Violeta", "Violet"),
        _ => tr("Sin color", "No color"),
    }
}

fn at(e: Element<Msg>, x: f32, y: f32) -> Element<Msg> {
    e.halign(Align::Start).valign(Align::Start).with(|s| {
        s.margin.left = x;
        s.margin.top = y;
    })
}

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    SCALE.set(Some(ui::scale::global()));
    let m = &st.notch.kanban;
    let column = |(col, p): (usize, Place)| {
        let [y, h, view] = place_keys(col);
        let now = |key: &str, to: f32| tween::value(key, to, MS).round();
        let (y, h, view) = (now(&y, p.y), now(&h, p.h), now(&view, p.view));
        at(column(m, col, h, view), p.x, y)
    };
    let mut layers: Vec<Element<Msg>> = m.places().into_iter().enumerate().map(column).collect();

    // Over the columns: the card in the hand, or on its way.
    if let Some((g, card)) = m.dragged().and_then(|g| Some((g, m.card(g.id)?))) {
        let size = (g.wide_now(), m.height(card, g.to.0));
        let (x, y) = g.pos(size);
        layers.push(at(lifted(m, card, size), x, y));
    } else if let Some((id, x, y)) = flying(m) {
        let size = |c: &Card| (tween::value(FLY_W, card_w(m.col), MS), m.height(c, m.col));
        layers.extend(m.card(id).map(|c| at(lifted(m, c, size(c)), x, y)));
    }

    let v = tween::value(PILL, if m.undo_pill { 1.0 } else { 0.0 }, MS);
    if v > 0.0 {
        let pill = p::named(Over::Window, Is::Main, Some(UNDO), tr("Deshacer", "Undo"), act(Act::Undo)).key("kanban-undo").on_press();
        layers.push(pill.halign(Align::Center).valign(Align::End).with(|s| {
            s.padding = Edges::vh(0.0, size::ALONE);
            s.shadows = vec![shadow()];
            if theme::is_glass() {
                s.fill(k::over(p::raised()));
            }
            s.margin.bottom = 4.0 + 8.0 * v;
            s.opacity = v;
        }));
    }
    ui::overlay(layers).on_drag(|d| act(Act::Drag(d))).with(|s| {
        (s.width, s.height) = (Some(board().0), Some(board().1));
    })
}

fn shadow() -> Shadow {
    k::lifted(6.0, 18.0, 90.0 / 255.0)
}

/// The card on its way and where it is now; none once it is there.
fn flying(m: &Model) -> Option<(u64, f32, f32)> {
    let (id, since) = m.fly?;
    if since.elapsed() > Duration::from_millis(u64::from(MS) * 4) {
        return None;
    }
    let to = m.pos(id)?;
    let now = (tween::value(FLY_X, to.0, MS), tween::value(FLY_Y, to.1, MS));
    (now != to).then_some((id, now.0, now.1))
}

/// A list `h` tall, `view` of its cards on screen.
fn column(m: &Model, col: usize, h: f32, view: f32) -> Element<Msg> {
    let name = [tr("Por hacer", "To do"), tr("En curso", "Doing"), tr("Hecho", "Done")][col];
    let n = m.board.cols[col].len();
    let damaged = (col == 0 && m.damaged).then(|| {
        k::glyph(g::WARNING, size::ICON)
            .valign(Align::Center)
            .with(|s| (s.color, s.margin.right) = (Some(k::yellow()), size::BETWEEN))
            .tooltip(tr("kanban.json estaba dañado, quedó una copia al lado", "kanban.json was damaged; a copy was kept next to it"))
    });
    let plus = p::button(Over::Card, Is::Plain, g::PLUS, act(Act::New(col))).tooltip(tr("Nueva tarjeta", "New card")).on_press();
    let plus = plus.key(format!("kanban-new-{col}")).with(|s| {
        s.border_width = BORDER;
        s.border_color = Some(if m.on_plus(col) { k::accent() } else { Color::TRANSPARENT });
    });
    let head = p::heading(name, (n > 0).then_some(n), damaged.into_iter().chain([plus]).collect());
    p::card(size::CARD_AIR, GAP, vec![head, list(m, col, view)]).with(|s| (s.width, s.height) = (Some(wide(col)), Some(h)))
}

fn list(m: &Model, col: usize, view: f32) -> Element<Msg> {
    let stack = m.stack(col);
    let max = m.max_scroll(col);
    let scroll = tween::value(&format!("notch/kanban/s/{col}"), m.scroll[col].min(max), 140).round();
    let away = flying(m).map(|f| f.0);
    let w = card_w(col);
    // Every card keeps its place in the tree, seen or not: what is hovered
    // is known by it.
    let hole = stack.hole.unwrap_or_default();
    let mut cards = vec![at(
        ui::row(vec![]).with(|s| {
            (s.width, s.height) = (Some(w), Some(hole.1));
            // (As round as the engine makes the card that goes there.)
            s.radius = Radius::all(if theme::is_glass() { (hole.1 / 2.0).min(32.0) } else { CARD_R });
            (s.border_width, s.border_color) = (BORDER, Some(p::raised()));
        }),
        0.0,
        hole.0,
    )
    .visible(stack.hole.is_some())];
    let mut slots: Vec<(&Slot, f32)> =
        stack.slots.iter().map(|s| (s, tween::value(&y_key(s.id), s.y, MS).round())).collect();
    // One that trades places by the keyboard passes over the others.
    slots.sort_by_key(|(s, y)| (m.sel == Some(s.id) && (*y - s.y).abs() >= 1.0, s.id));
    for (slot, y) in slots {
        let (id, seen) = (slot.id, y + slot.h > scroll && y < scroll + view);
        cards.push(match m.card(slot.id) {
            Some(card) if seen && away != Some(slot.id) => at(face(m, card, (w, slot.h)), 0.0, y).with(|s| {
                if theme::is_glass() {
                    let left = ((y + slot.h).min(scroll + view) - y.max(scroll)) / slot.h.min(CARD_H);
                    s.opacity = left.clamp(0.0, 1.0);
                }
            }),
            // (The pointer may leave the place of one that is no longer seen.)
            _ => ui::spacer().visible(false).on_hover(move |on| act(Act::Hover(id, on))),
        });
    }
    if let (Some(y), Some(Edit::New { text, .. })) = (stack.field, &m.edit) {
        cards.push(at(field(format!("notch/kanban/new/{}", m.fields), text, "", w), 0.0, y));
    }
    let inner = ui::overlay(cards).with(|s| {
        s.width = Some(w);
        s.height = Some(stack.total.max(view));
        s.margin.top = -scroll;
    });
    let list = ui::scroll(format!("kanban-{col}"), inner).with(|s| s.height = Some(view));
    let mut layers = vec![list.on_scroll(move |d| act(Act::Scroll(col, d)))];
    // What a card has past an edge, and before it.
    let cut = |edge: f32| {
        let of = |y: f32, h: f32| (y < edge && edge < y + h).then_some((edge - y, y + h - edge));
        stack.slots.iter().map(|s| (s.y, s.h)).chain(stack.field.map(|y| (y, CARD_H))).find_map(|(y, h)| of(y, h))
    };
    layers.extend(cut(scroll).and_then(|(out, left)| fade(out, left, Side::Top)));
    layers.extend(cut(scroll + view).and_then(|(left, out)| fade(out, left, Side::Bottom)));
    layers.extend(wall::bar(scroll, view + max, view));
    ui::overlay(layers).with(|s| s.height = Some(view))
}

/// What is under it goes out into `c`, towards `side`.
fn veil(c: Color, side: Side, long: f32) -> Element<Msg> {
    const STEPS: usize = 8;
    let (upright, back) = (matches!(side, Side::Top | Side::Bottom), matches!(side, Side::Top | Side::Left));
    let step = |i: usize| {
        let i = if back { STEPS - 1 - i } else { i };
        ui::row(vec![]).with(|s| {
            *(if upright { &mut s.height } else { &mut s.width }) = Some(long / STEPS as f32);
            s.background = Some(c.alpha((i as f32 + 0.5) / STEPS as f32));
        })
    };
    let steps = (0..STEPS).map(step).collect();
    if upright { ui::column(steps) } else { ui::row(steps) }.untouched()
}

/// The end of a list with `more` past it, over the `last` px before it.
fn fade(more: f32, last: f32, side: Side) -> Option<Element<Msg>> {
    // On glass nothing covers: the card itself is fainter the less of it is left (`list`).
    let e = (more > 0.0 && !theme::is_glass()).then(|| veil(k::pane(), side, last.min(FADE)))?;
    Some(e.valign(if side == Side::Top { Align::Start } else { Align::End }).with(|s| s.opacity = (more / FADE).min(1.0)))
}

/// The field a card is written in, over it.
fn field(key: String, text: &str, tag: &str, w: f32) -> Element<Msg> {
    let input = ui::input(key, text, "", |t| act(Act::Typed(t)), Some(act(Act::Commit))).valign(Align::Center).expand(true);
    let mut row = Vec::new();
    row.extend(color(tag).map(|c| dot(c).with(|s| s.margin.top -= BORDER)));
    row.push(input.with(|s| {
        s.font = Some(ui::Font::Condensed);
        s.font_size = Some(TEXT);
        s.font_weight = Some(FontWeight::Medium);
        s.color = Some(k::text());
    }));
    ui::row(row).spacing(DOT_GAP).with(|s| {
        (s.width, s.height) = (Some(w), Some(CARD_H));
        s.radius = Radius::all(CARD_R);
        s.padding = Edges { left: PAD_X - BORDER, right: PAD_END - BORDER, ..Edges::ZERO };
        s.border_width = BORDER;
        if theme::is_glass() {
            // The one that is on: more of a veil, and the caret in it.
            s.border_color = Some(Color::TRANSPARENT);
            return s.fill(ui::Fill::drop(k::thick(), 1.0));
        }
        s.background = Some(k::common());
        s.border_color = Some(k::accent());
    })
}

/// The color of a card, beside its first line.
fn dot(c: Color) -> Element<Msg> {
    ui::row(vec![]).valign(Align::Start).with(|s| {
        (s.width, s.height) = (Some(DOT), Some(DOT));
        s.radius = Radius::all(DOT / 2.0);
        s.background = Some(c);
        s.margin.top = (CARD_H - DOT) / 2.0;
    })
}

/// How much there is of the color of a card, once it gets another.
fn tint(card: &Card) -> f32 {
    let which = COLORS.iter().position(|c| *c == card.color).map_or(0, |i| i as u64 + 1);
    tween::anew(&format!("notch/kanban/tint/{}", card.id), which, k::COLOR_MS)
}

/// The box of a card and what it says. `here`: you are on it, with the ghost
/// before its text, which makes it room; `up`: how much it stands out. `full`:
/// how wide the card is with what is beside its box.
fn plain(card: &Card, done: bool, (w, h): (f32, f32), full: f32, here: bool, up: f32) -> Element<Msg> {
    let t = k::open(&format!("notch/kanban/here/{}", card.id), here);
    let mut row = Vec::new();
    // The text makes room for the dot too, and goes dim once it is done.
    let room = (DOT + DOT_GAP) * k::open(&format!("notch/kanban/dot/{}", card.id), !card.color.is_empty());
    let done = k::lit(&format!("notch/kanban/done/{}", card.id), done);
    // (On light glass a paler ink would get a glow around to be read.)
    let paler = if theme::is_glass() && theme::is_light() { 0.55 } else { 1.0 };
    let ink = p::dim_raised().mix(p::dim(), up).mix(k::text(), done * paler);
    let one = h <= CARD_H;
    let text = if one { k::label(&card.text, TEXT, FontWeight::Medium).valign(Align::Center).expand(true) } else { wrapped(&card.text) };
    let mut text = text.with(|s| (s.color, s.raw_color) = (Some(ink), true));
    if let Some(c) = color(card.color) {
        row.push(dot(c.mix(k::pane(), 1.0 - 0.3 * done)).with(|s| {
            s.margin.left = room - (DOT + DOT_GAP);
            s.margin.right = DOT_GAP;
            s.opacity = tint(card);
        }));
    } else {
        text.style.margin.left = room;
    }
    if !one {
        text.style.width = Some(lines_w(card, full).0);
    }
    row.push(text);
    let row = ui::row(row).with(|s| s.padding = Edges { left: PAD_X + GHOST * t, right: PAD_END, ..Edges::ZERO });
    let ghost = (t > 0.0).then(|| {
        p::ghost(size::GHOST).halign(Align::Start).valign(Align::Start).with(|s| {
            (s.margin.left, s.margin.top) = (PAD_X, (CARD_H - size::GHOST) / 2.0);
            s.opacity = t * t;
        })
    });
    ui::overlay(std::iter::once(row).chain(ghost).collect()).with(|s| {
        (s.width, s.height) = (Some(w), Some(h));
        s.radius = Radius::all(CARD_R);
        let veil = p::raised().mix(k::common(), up);
        // On glass one more of the things that are taken: of the side of its place, as its tools.
        s.fill(if theme::is_glass() { ui::Fill::drop(veil, 1.0) } else { veil.into() });
    })
}

/// A card off the board, as it looks where it would land.
fn lifted(m: &Model, card: &Card, size: (f32, f32)) -> Element<Msg> {
    let col = m.dragged().map(|g| g.to.0).or(m.board.find(card.id).map(|(c, _)| c));
    plain(card, col == Some(COLS - 1), size, size.0, true, 1.0).with(|s| {
        s.shadows = vec![shadow()];
        if theme::is_glass() {
            s.fill(k::over(p::raised()));
        }
    })
}

fn face(m: &Model, card: &Card, (w, h): (f32, f32)) -> Element<Msg> {
    let id = card.id;
    if let Some(Edit::Card { id: now, text }) = &m.edit {
        if *now == id {
            return field(format!("notch/kanban/edit/{id}"), text, card.color, w);
        }
    }
    let done = m.board.find(id).is_some_and(|(c, _)| c == COLS - 1);
    // Not under a card that is held.
    let free = m.grab.is_none();
    let over = m.hover == Some(id) && free;
    let here = m.sel == Some(id) && m.edit.is_none();
    // Under the pointer at once, as anything else.
    let up = k::lit(&format!("notch/kanban/up/{id}"), here).max(f32::from(u8::from(over)));
    // On the one under the pointer or else where you are. In a narrow list there
    // is no room for them, the ghost and what it says: they are only under the
    // pointer, and the ghost gives them its place.
    let tooled = over || here && free && m.hover.is_none() && roomy(w);
    let here = here && (!tooled || roomy(w) || h > CARD_H);
    let e = if m.palette == Some(id) {
        paints(card, (w, h))
    } else if tooled {
        let tool = |icon: &str, a: Act, tip: &str, key: &str| p::cell(Over::Card, Is::Main, h, icon, act(a)).tooltip(tip).key(format!("card-{key}-{id}"));
        let tools = vec![tool(k::ic::PALETTE, Act::Palette(id), tr("Color", "Color"), "color").on_press(), tool(g::TRASH, Act::Remove(id), tr("Borrar", "Delete"), "delete")];
        if h <= CARD_H || lines_w(card, w).1 {
            p::joined(true, std::iter::once(plain(card, done, (w - TOOLS, h), w, here, up)).chain(tools).collect())
        } else {
            ui::overlay(vec![plain(card, done, (w, h), w, here, up), corner(tools, p::raised().mix(k::common(), up))])
        }
    } else {
        plain(card, done, (w, h), w, here, up)
    };
    ui::overlay(vec![e])
        .key(format!("card-{id}"))
        .on_hover(move |on| act(Act::Hover(id, on)))
        .on_right_click(act(Act::Palette(id)))
        .with(|s| (s.width, s.height) = (Some(w), Some(h)))
}

/// `tools` cut out of the corner of a card whose lines go all the way, over the
/// end of the first ones: the rest is still there to read.
fn corner(tools: Vec<Element<Msg>>, card: Color) -> Element<Msg> {
    if theme::is_glass() {
        // As the rest of what floats over a page.
        let tools = tools.into_iter().map(|e| {
            e.hover(k::film()).pressed(k::film()).with(|s| {
                s.fill(Color::TRANSPARENT);
                s.radius = Radius::all(CARD_H / 2.0);
            })
        });
        return ui::row(tools.collect()).halign(Align::End).valign(Align::Start).with(|s| {
            (s.height, s.radius) = (Some(CARD_H), Radius::all(CARD_H / 2.0));
            s.fill(k::over(p::raised()));
            s.shadows = k::over_shadow();
        });
    }
    let last = tools.len() - 1;
    let tools = tools.into_iter().enumerate().map(|(i, e)| {
        e.with(|s| {
            s.height = Some(CARD_H - size::SEAM);
            s.radius = Radius { tr: if i == last { CARD_R } else { size::SEAM_R }, ..Radius::all(size::SEAM_R) };
        })
    });
    let tools = ui::row(tools.collect()).spacing(size::SEAM).with(|s| {
        s.background = Some(k::pane());
        s.radius = Radius { tl: 0.0, tr: CARD_R, br: 0.0, bl: size::SEAM_R + size::SEAM };
        s.padding = Edges { left: size::SEAM, bottom: size::SEAM, ..Edges::ZERO };
    });
    ui::row(vec![veil(card, Side::Right, FADE).with(|s| s.margin.bottom = size::SEAM), tools]).halign(Align::End).valign(Align::Start).with(|s| s.height = Some(CARD_H))
}

/// The colors there are for a card, in its place: cells of its box.
fn paints(card: &Card, (w, h): (f32, f32)) -> Element<Msg> {
    let id = card.id;
    let one = |name: &'static str| {
        let (on, msg) = (card.color == name, act(Act::Paint(id, name)));
        let e = match color(name) {
            Some(c) => p::swatch(c, on, None, msg),
            None => p::faced(Over::Card, Is::Plain, hollow(on), msg).with(|s| s.width = None),
        };
        e.key(format!("card-paint-{id}-{name}")).tooltip(color_name(name)).on_press().expand(true)
    };
    let mut all = std::iter::once("").chain(COLORS).map(one).collect::<Vec<_>>();
    let lines = paint_lines(w);
    let tall = (h - (lines - 1) as f32 * size::SEAM) / lines as f32;
    let rest = all.split_off(all.len().div_ceil(lines));
    let lines: Vec<_> = [all, rest].into_iter().filter(|l| !l.is_empty()).collect();
    let bottom = lines.len() - 1;
    let line = |(i, cells): (usize, Vec<Element<Msg>>)| {
        let end = cells.len() - 1;
        let of = |j: usize, right: bool, low: bool| {
            let edge = j == if right { end } else { 0 } && i == if low { bottom } else { 0 };
            if edge { CARD_R } else { size::SEAM_R }
        };
        let cells = cells.into_iter().enumerate().map(|(j, e)| {
            e.with(|s| {
                s.height = Some(tall);
                s.radius = Radius { tl: of(j, false, false), tr: of(j, true, false), br: of(j, true, true), bl: of(j, false, true) };
            })
        });
        ui::row(cells.collect()).spacing(size::SEAM).homogeneous(true)
    };
    ui::column(lines.into_iter().enumerate().map(line).collect()).spacing(size::SEAM)
}
/// No color: the edge of one, with the ring of the chosen one around it, as big
/// as the ones of `pieces::swatch`.
fn hollow(chosen: bool) -> Element<Msg> {
    let ring = |wide: f32, edge: f32, c: Color, inside: Vec<Element<Msg>>| {
        ui::row(inside).with(|s| {
            (s.width, s.height) = (Some(wide), Some(wide));
            s.radius = Radius::all(wide / 2.0);
            (s.border_width, s.border_color) = (edge, Some(c));
        })
    };
    let disc = ring(24.0, 2.0, p::dim(), Vec::new()).halign(Align::Center).valign(Align::Center).expand(true);
    ring(35.0, 2.5, if chosen { k::text() } else { Color::TRANSPARENT }, vec![disc])
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::super::ShellApp;
    use super::*;
    use crate::settings::{self as cfg, Settings, Val};
    use serde_json::json;

    /// A board open and read.
    fn app(cols: [&[&str]; 3]) -> ShellApp {
        let mut app = ShellApp::new();
        let st = &mut app.st;
        opened(st);
        let [todo, doing, done] = cols;
        st.topics.insert("kanban", json!({"board": {"todo": todo, "doing": doing, "done": done}, "damaged": null}));
        topic(st, "kanban");
        app
    }
    fn texts(st: &State) -> [Vec<&str>; 3] {
        [0, 1, 2].map(|c| st.notch.kanban.board.cols[c].iter().map(|c| c.text.as_str()).collect())
    }
    fn id(st: &State, col: usize, row: usize) -> u64 {
        st.notch.kanban.board.cols[col][row].id
    }
    fn press(st: &mut State, k: KeyPress, shift: bool) {
        let c = Chord { key: &k, sym: 0, mods: shift.into(), field: None, end: true };
        chord(st, c).or_else(|| key(st, &k)).expect("handled");
    }
    fn pointer(st: &mut State, phase: DragPhase, (x, y): (f32, f32)) {
        let (w, h) = board();
        update(st, Act::Drag(Drag { phase, x: x / w, y: y / h, at: (x, y) }));
    }
    /// The middle of a card.
    fn middle(st: &State, id: u64) -> (f32, f32) {
        let (x, y) = st.notch.kanban.pos(id).unwrap();
        let col = st.notch.kanban.board.find(id).unwrap().0;
        (x + card_w(col) / 2.0, y + CARD_H / 2.0)
    }

    #[test]
    fn a_card_dragged_opens_a_hole_and_lands_there() {
        let mut app = app([&["a", "b", "c"], &["d"], &[]]);
        let st = &mut app.st;
        let (a, d) = (id(st, 0, 0), id(st, 1, 0));
        let from = middle(st, a);
        pointer(st, DragPhase::Start, from);
        pointer(st, DragPhase::Move, (from.0 + 2.0, from.1));
        assert!(st.notch.kanban.dragged().is_none(), "a shaky click is not a drag");
        // Where it was picked up it would go back to the same place.
        pointer(st, DragPhase::Move, (from.0 + 6.0, from.1));
        assert_eq!(st.notch.kanban.grab.unwrap().to, (0, 0));
        pointer(st, DragPhase::Move, (from.0, from.1 + CARD_H + GAP));
        assert_eq!(st.notch.kanban.grab.unwrap().to, (0, 1));
        // Over "d", below its middle.
        let over = middle(st, d);
        pointer(st, DragPhase::Move, (over.0, over.1 + CARD_H));
        let m = &st.notch.kanban;
        assert_eq!(m.grab.unwrap().to, (1, 1));
        assert_eq!(m.stack(0).slots.len(), 2);
        assert_eq!(m.stack(1).hole, Some((CARD_H + GAP, CARD_H)));
        pointer(st, DragPhase::End, (over.0, over.1 + CARD_H));
        assert_eq!(texts(st), [vec!["b", "c"], vec!["d", "a"], vec![]]);
        assert_eq!(st.notch.kanban.sel, Some(a));
        update(st, Act::Undo);
        assert_eq!(texts(st), [vec!["a", "b", "c"], vec!["d"], vec![]]);
    }

    /// The board is dragged from anywhere; a new card is not.
    #[test]
    fn the_cards_wait_for_the_release_and_the_plus_does_not() {
        let mut app = app([&["a"], &[], &[]]);
        let st = &mut app.st;
        let e = view(st, Screen { width: 1240, height: 500 });
        assert_eq!(ui::acts_on(&e, &format!("card-{}", id(st, 0, 0)), 1), ui::Acts::Release);
        assert_eq!(ui::acts_on(&e, "kanban-new-0", 1), ui::Acts::Press);
    }

    #[test]
    fn two_clicks_edit_and_a_press_elsewhere_keeps_the_text() {
        let mut app = app([&["a"], &[], &[]]);
        let st = &mut app.st;
        let a = id(st, 0, 0);
        let at = middle(st, a);
        for _ in 0..2 {
            pointer(st, DragPhase::Start, at);
            pointer(st, DragPhase::End, at);
        }
        assert_eq!(st.notch.kanban.edit, Some(Edit::Card { id: a, text: "a".into() }));
        update(st, Act::Typed("  a  b ".into()));
        let free = (board().0 * 0.6, board().1 - 20.0);
        pointer(st, DragPhase::Start, free);
        pointer(st, DragPhase::End, free);
        assert_eq!(texts(st)[0], ["a b"]);
        assert_eq!((st.notch.kanban.edit.clone(), st.notch.kanban.col), (None, 1));
        // Emptied or cancelled, it stays as it was.
        for keep in [true, false] {
            st.notch.kanban.write_card(a);
            update(st, Act::Typed("".into()));
            if keep { drop(update(st, Act::Commit)) } else { press(st, KeyPress::Escape, false) }
            assert_eq!(texts(st)[0], ["a b"]);
        }
    }

    #[test]
    fn cards_are_written_one_after_another_and_kept_on_close() {
        let mut app = app([&[], &[], &[]]);
        let st = &mut app.st;
        press(st, KeyPress::Char("n".into()), false);
        for t in ["one", "two"] {
            update(st, Act::Typed(t.into()));
            update(st, Act::Commit);
        }
        assert!(st.notch.kanban.edit.is_some());
        // Letters are text while the field is there.
        press(st, KeyPress::Up, true);
        update(st, Act::Typed("half".into()));
        closed(st);
        assert_eq!(texts(st)[0], ["one", "two", "half"]);
        update(st, Act::Commit);
        assert_eq!(texts(st)[0].len(), 3);
        // Nothing to step back from: Escape closes.
        assert!(key(st, &KeyPress::Escape).is_none());
    }

    #[test]
    fn the_keyboard_selects_moves_paints_and_removes() {
        let mut app = app([&["a", "b"], &[], &["z"]]);
        let st = &mut app.st;
        press(st, KeyPress::Down, false);
        press(st, KeyPress::Down, false);
        assert_eq!(st.notch.kanban.sel, Some(id(st, 0, 1)));
        press(st, KeyPress::Up, true);
        assert_eq!(texts(st)[0], ["b", "a"]);
        press(st, KeyPress::Right, true);
        assert_eq!(texts(st), [vec!["a"], vec!["b"], vec!["z"]]);
        press(st, KeyPress::Right, false);
        assert_eq!(st.notch.kanban.sel, Some(id(st, 2, 0)));
        press(st, KeyPress::Char("c".into()), false);
        assert_eq!(st.notch.kanban.board.cols[2][0].color, "pink");
        assert!(matches!(key(st, &KeyPress::Delete).unwrap()[..], [Msg::Arm(HIDE_UNDO, _)]));
        assert_eq!(texts(st)[2], Vec::<&str>::new());
        // An empty column can be reached, and N writes there.
        assert_eq!((st.notch.kanban.col, st.notch.kanban.sel), (2, None));
        chord(st, Chord { key: &KeyPress::Other, sym: 0x7a, mods: 0x04, field: None, end: true }).unwrap();
        assert_eq!((texts(st)[2].clone(), st.notch.kanban.board.cols[2][0].color), (vec!["z"], "pink"));
        press(st, KeyPress::Left, false);
        press(st, KeyPress::Left, false);
        assert_eq!(st.notch.kanban.sel, Some(id(st, 0, 0)));
    }

    #[test]
    fn a_long_column_scrolls_to_what_is_selected_and_under_a_held_card() {
        let many: Vec<String> = (0..20).map(|i| i.to_string()).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let mut app = app([&many, &[], &[]]);
        let st = &mut app.st;
        for _ in 0..20 {
            press(st, KeyPress::Down, false);
        }
        let m = &st.notch.kanban;
        assert_eq!(m.scroll[0], m.max_scroll(0));
        update(st, Act::Scroll(0, ScrollDir::Up));
        assert!(st.notch.kanban.scroll[0] < st.notch.kanban.max_scroll(0));
        let last = st.notch.kanban.hit(20.0, TOP + st.notch.kanban.view_h(0) - 5.0).1.unwrap();
        let at = middle(st, last);
        pointer(st, DragPhase::Start, at);
        pointer(st, DragPhase::Move, (at.0, TOP + 4.0));
        let before = st.notch.kanban.scroll[0];
        assert!(matches!(timer(st, SCROLL)[..], [Msg::Arm(SCROLL, _)]));
        assert!(st.notch.kanban.scroll[0] < before);
        st.notch.kanban.scroll[0] = 0.0;
        assert!(timer(st, SCROLL).is_empty(), "it stops at the end");
    }

    #[test]
    fn the_wheel_reaches_the_end_of_what_is_drawn() {
        // At 1.25 its lines are not as tall as at 1.
        let long = "Escribir el resumen de la junta vecinal con todos los acuerdos, las propuestas y las recomendaciones para el equipo de mantenimiento";
        let tall = |scale: f32| ui::scale::viewing(ui::scale::Scale::new(scale), || ui::measure(wrapped(long), card_w(1) - PAD_X - GHOST - PAD_END)).1;
        assert!((tall(1.0) - tall(1.25)).abs() > 0.5, "{} {}", tall(1.0), tall(1.25));
        let mut app = app([&[], &[long, long, "a", "b", "c", "last"], &[]]);
        let st = &mut app.st;
        let last = id(st, 1, 5);
        let screen = Screen { width: 2048, height: 1280 };
        let shown = |st: &State| ui::scale::viewing(ui::scale::Scale::new(1.25), || (view(st, screen), st.notch.kanban.max_scroll(1)));
        let max = shown(st).1;
        assert_eq!(st.notch.kanban.max_scroll(1), max);
        for _ in 0..9 {
            update(st, Act::Scroll(1, ScrollDir::Down));
        }
        tween::forget("notch");
        let (_, y, _, h) = ui::locate(&shown(st).0, board().0, board().1, &format!("card-{last}")).unwrap();
        let m = &st.notch.kanban;
        assert!((y + h - (m.corner(1).1 + TOP + m.view_h(1))).abs() <= 1.0, "{y} + {h}");
    }

    /// The bar on top, or beside the page on a screen so tall. What the page
    /// has then.
    fn stand(st: &mut State, tall: Option<u32>) -> (f32, f32) {
        let side = if tall.is_some() { "left" } else { "top" };
        let mut s = Settings::builtin();
        s.set("notch.enabled", Val::Str("on".into())).unwrap();
        s.set("bar.position", Val::Str(side.into())).unwrap();
        cfg::install(s);
        st.pos = super::super::super::BarPos::parse(side).unwrap();
        st.notch.page = Some(super::super::Page::Kanban);
        st.open.insert(super::super::NOTCH);
        st.screen = Screen { width: 2048, height: tall.unwrap_or(1280) };
        frame::view(st, st.screen);
        board()
    }
    /// On top and beside the bar, on high screens and on low ones.
    fn everywhere(st: &mut State, mut see: impl FnMut(&mut State, Option<u32>, &str)) {
        for tall in [None, Some(1280), Some(768), Some(720)] {
            let room = stand(st, tall);
            see(st, tall, &format!("{room:?}"));
        }
        stand(st, None);
        cfg::install(Settings::builtin());
    }

    #[test]
    fn everything_fits_and_no_list_is_over_another() {
        let long = "Escribir el resumen de la junta vecinal con todos los acuerdos, las propuestas y las recomendaciones";
        let mut app = app([&["a", long, "https://example.com/a/very/long/address/without/any/space/in/it?session=0123456789abcdef", "d", "e", "f", "g"], &["a"], &[]]);
        everywhere(&mut app.st, |st, tall, room| {
            let (w, h) = board();
            for edit in [None, Some(Edit::New { col: 1, text: long.into() })] {
                st.notch.kanban.edit = edit;
                tween::forget("notch");
                let places = st.notch.kanban.places();
                for (col, p) in places.iter().enumerate() {
                    assert!(p.x + wide(col) <= w + 0.5 && p.y + p.h <= h + 0.5 && TOP + p.view + END <= p.h + 0.5, "{room} {col}: {p:?}");
                    if let Some((b, was)) = col.checked_sub(1).map(|b| (b, places[b])) {
                        let apart = if tall.is_some() { p.y - was.y - was.h } else { p.x - was.x - wide(b) };
                        assert!((apart - LIST_GAP).abs() < 0.5, "{room} {col}: {apart}");
                    }
                    // One whole card at least.
                    let first = st.notch.kanban.stack(col).slots.first().map_or(CARD_H, |s| s.h);
                    assert!(p.view >= first.min(90.0), "{room} {}", p.view);
                }
                // They take all there is.
                let last = places[COLS - 1];
                assert!((last.x + wide(COLS - 1) - w).abs() < 1.0 && (last.y + last.h - h).abs() < 1.0, "{room}: {places:?}");
                let el = || view(st, st.screen);
                assert_eq!(ui::measure(el(), w), (w, h), "{room}");
                for (col, p) in places.iter().enumerate() {
                    let (x, y, bw, bh) = ui::locate(&el(), w, h, &format!("kanban-new-{col}")).unwrap();
                    // The button ends where the cards do.
                    assert!((x + bw + size::CARD_AIR - p.x - wide(col)).abs() < 1.0 && (y - size::CARD_AIR - p.y).abs() < 1.0, "{room} {col}");
                    assert_eq!((bw, bh), (size::MAIN, size::MAIN));
                }
                for (col, card) in st.notch.kanban.board.cols.iter().enumerate().flat_map(|(c, l)| l.iter().map(move |card| (c, card))) {
                    let Some((x, y, cw, ch)) = ui::locate(&el(), w, h, &format!("card-{}", card.id)) else { continue };
                    let at = st.notch.kanban.pos(card.id).unwrap();
                    assert!((x - at.0).abs() < 1.0 && (y - at.1).abs() < 1.0, "{room}: {:?} and {at:?}", (x, y));
                    assert_eq!((cw, ch), (card_w(col), height(card, card_w(col))));
                    // Its text is whole, with air around, also with the ghost.
                    if ch > CARD_H {
                        let text = ui::measure(wrapped(&card.text), lines_w(card, cw).0);
                        assert!(text.1 + 2.0 * PAD_Y <= ch + 1.0, "{} {text:?} in {ch}", card.text);
                    }
                }
            }
            st.notch.kanban.edit = None;
        });
    }

    /// The sizes of the design, in logical px.
    #[test]
    fn it_measures_what_was_drawn() {
        let mut app = app([
            &["Ordenar las fotos del viaje", "Comparar los boletos para octubre", "Llevar la bici al taller"],
            &["Revisar el borrador de la encuesta", "Cena del viernes"],
            &["Pagar los cursos", "Devolver los libros"],
        ]);
        let st = &mut app.st;
        for (col, row, color) in [(0, 0, "pink"), (0, 1, "sky"), (1, 0, "yellow"), (2, 0, "green")] {
            st.notch.kanban.board.cols[col][row].color = color;
        }
        for (tall, first, others) in [(None, 502.4, 264.0), (Some(1280), 559.2, 559.2)] {
            let (w, h) = stand(st, tall);
            let on = id(st, 0, 0);
            st.notch.kanban.sel = Some(on);
            tween::forget("notch");
            let size = |key: String| ui::locate(&view(st, st.screen), w, h, &key).map(|r| (r.2, r.3)).unwrap_or_else(|| panic!("no {key}"));
            let near = |key: String, (dw, dh): (f32, f32)| {
                let (kw, kh) = size(key.clone());
                assert!((kw - dw).abs() <= 2.0 && (kh - dh).abs() <= 1.0, "{key}: {kw}x{kh}, drawn {dw}x{dh}");
            };
            for (col, dw) in [(0, first), (1, others), (2, others)] {
                near(format!("kanban-new-{col}"), (48.0, 48.0));
                for card in &st.notch.kanban.board.cols[col] {
                    near(format!("card-{}", card.id), (dw, 51.2));
                }
            }
            for tool in ["color", "delete"] {
                near(format!("card-{tool}-{on}"), (48.0, 51.2));
            }
        }
        stand(st, None);
        cfg::install(Settings::builtin());
    }

    /// The tools don't make a card taller: they are beside its lines when these
    /// are as many without them.
    #[test]
    fn long_cards_leave_the_tools_their_room_if_it_costs_nothing() {
        let word = |n: usize| Card::new("palabra ".repeat(n));
        let mut seen = [0, 0];
        for n in 1..80 {
            let card = word(n);
            let (h, beside) = laid(&card, 540.0);
            if h > CARD_H {
                seen[usize::from(beside)] += 1;
                let all = 540.0 - PAD_X - GHOST - PAD_END;
                assert_eq!(h, (ui::measure(wrapped(&card.text), all).1 + 2.0 * PAD_Y).ceil(), "{n}");
                assert_eq!(lines_w(&card, 540.0).0, if beside { all - TOOLS } else { all });
            }
            assert!(!laid(&card, 264.0).1, "there is no room for them in a narrow one");
        }
        assert!(seen.iter().all(|n| *n > 3), "{seen:?}");
    }

    /// What is done to a card is on one at a time: the one under the pointer, or
    /// where you are. Its height and where it is do not change with it.
    #[test]
    fn the_tools_are_on_one_card_and_nothing_moves() {
        let long = "Escribir el resumen de la junta vecinal con todos los acuerdos, las propuestas y las recomendaciones";
        let mut app = app([&["a", long, "c"], &[long, "e"], &[]]);
        everywhere(&mut app.st, |st, _, room| {
            let (w, h) = board();
            let all: Vec<u64> = st.notch.kanban.board.cols.iter().flatten().map(|c| c.id).collect();
            let with = |st: &State| -> Vec<u64> { all.iter().copied().filter(|id| ui::locate(&view(st, st.screen), w, h, &format!("card-delete-{id}")).is_some()).collect() };
            let places = |st: &State| -> Vec<_> { all.iter().map(|id| st.notch.kanban.slot(*id).unwrap()).collect() };
            let was = places(st);
            assert!(with(st).is_empty());
            // In a narrow list they need the pointer.
            st.notch.kanban.sel = Some(all[4]);
            tween::forget("notch");
            assert_eq!(with(st).len(), usize::from(roomy(card_w(1))), "{room}");
            for (sel, hover, tools) in [(Some(0), None, 0), (Some(1), None, 1), (Some(1), Some(3), 3), (Some(4), Some(4), 4), (None, Some(2), 2)] {
                (st.notch.kanban.sel, st.notch.kanban.hover) = (sel.map(|i: usize| all[i]), hover.map(|i: usize| all[i]));
                // On a low screen it may be out of its list.
                st.notch.kanban.reveal_card(all[tools]);
                tween::forget("notch");
                assert_eq!((with(st), places(st)), (vec![all[tools]], was.clone()), "{room}");
                // Easy to press, and inside of the card.
                let card = ui::locate(&view(st, st.screen), w, h, &format!("card-{}", all[tools])).unwrap();
                for what in ["color", "delete"] {
                    let r = ui::locate(&view(st, st.screen), w, h, &format!("card-{what}-{}", all[tools])).unwrap();
                    assert!(r.2 >= size::MAIN && r.3 >= size::MAIN - 0.5 && r.0 >= card.0 && r.0 + r.2 <= card.0 + card.2 + 0.5, "{room}: {r:?} in {card:?}");
                }
            }
            (st.notch.kanban.sel, st.notch.kanban.hover) = (None, None);
        });
    }

    /// Every color is as big as anything that is clicked, also in a narrow list.
    #[test]
    fn the_colors_take_the_place_of_the_card() {
        let mut app = app([&["a", "b"], &["c", "d"], &[]]);
        everywhere(&mut app.st, |st, _, room| {
            let (w, h) = board();
            for (col, row) in [(0, 0), (1, 1)] {
                let card = id(st, col, row);
                update(st, Act::Palette(card));
                tween::forget("notch");
                let el = view(st, st.screen);
                let at = |key: String| ui::locate(&el, w, h, &key).unwrap_or_else(|| panic!("{room}: no {key}"));
                let all = at(format!("card-{card}"));
                for name in std::iter::once("").chain(COLORS) {
                    let r = at(format!("card-paint-{card}-{name}"));
                    assert!(r.2.min(r.3) >= size::MAIN - 0.5, "{room} {col} {name}: {r:?}");
                    assert!(r.0 >= all.0 - 0.5 && r.0 + r.2 <= all.0 + all.2 + 0.5 && r.1 + r.3 <= all.1 + all.3 + 0.5, "{room} {col} {name}: {r:?} in {all:?}");
                }
                // The same button takes them away, and so does Escape.
                update(st, Act::Palette(card));
                assert_eq!(st.notch.kanban.palette, None);
                update(st, Act::Palette(card));
                assert!(key(st, &KeyPress::Escape).is_some() && st.notch.kanban.palette.is_none());
                update(st, Act::Palette(card));
                update(st, Act::Paint(card, "green"));
                assert_eq!((st.notch.kanban.card(card).unwrap().color, st.notch.kanban.palette), ("green", None));
            }
        });
    }

    /// The card in the hand is as wide as the list it is over, and lands where
    /// it shows.
    #[test]
    fn a_card_goes_from_the_wide_list_to_a_narrow_one() {
        let mut app = app([&["a", "b"], &["c"], &[]]);
        let st = &mut app.st;
        stand(st, None);
        let a = id(st, 0, 0);
        let from = middle(st, a);
        let c = middle(st, id(st, 1, 0));
        pointer(st, DragPhase::Start, from);
        pointer(st, DragPhase::Move, (from.0 + 9.0, from.1));
        assert_eq!(st.notch.kanban.grab.unwrap().to, (0, 0));
        pointer(st, DragPhase::Move, (c.0, c.1 + CARD_H));
        let m = &st.notch.kanban;
        assert_eq!((m.grab.unwrap().to, m.stack(1).hole), ((1, 1), Some((CARD_H + GAP, CARD_H))));
        // The pointer is on the same part of it, whatever its width.
        let (x, _) = m.grab.unwrap().pos((card_w(1), CARD_H));
        assert!((c.0 - x - card_w(1) / 2.0).abs() < 1.0, "{x} for {}", c.0);
        pointer(st, DragPhase::End, (c.0, c.1 + CARD_H));
        assert_eq!(texts(st), [vec!["b"], vec!["c", "a"], vec![]]);
        // To the left again, by the keyboard and by where they are on screen.
        press(st, KeyPress::Left, false);
        assert_eq!(st.notch.kanban.sel, Some(id(st, 0, 0)));
        stand(st, None);
        cfg::install(Settings::builtin());
    }

    /// By whole cards, and even while nobody needs more.
    #[test]
    fn the_lists_share_by_what_they_have() {
        let of = |cards: [&[f32]; COLS], room: f32| {
            let ends = cards.map(|c| {
                let ends: Vec<f32> = c.iter().scan(-GAP, |y, h| Some({ *y += GAP + h; *y })).collect();
                if ends.is_empty() { vec![CARD_H] } else { ends }
            });
            share(&ends, room)
        };
        let n = |n: usize| -> f32 { n as f32 * (CARD_H + GAP) - GAP };
        let one = [CARD_H; 20];
        let cards = |a: usize, b: usize, c: usize| of([&one[..a], &one[..b], &one[..c]], 413.0);
        assert_eq!(cards(1, 6, 3), [n(1), n(3), n(3)]);
        assert_eq!(cards(1, 6, 1), [n(1), n(5), n(1)]);
        assert_eq!(cards(0, 20, 0), [n(1), n(5), n(1)], "an empty one has room for a card");
        assert_eq!(cards(9, 9, 9), [n(3), n(2), n(2)]);
        // All of them fit: even, or as much as they can be.
        assert_eq!(cards(1, 2, 0), [137.0; 3]);
        assert_eq!(cards(3, 1, 2), [n(3), 124.0, 124.0]);
        assert_eq!(cards(3, 1, 3), [n(3), 83.0, n(3)]);
        // One of many lines goes in whole while it leaves the others theirs.
        assert_eq!(of([&[180.0, 48.0], &[48.0], &[48.0]], 413.0), [234.0, 89.0, 89.0]);
        assert_eq!(of([&[400.0], &one, &one], 413.0), [137.0, n(3), n(2)]);
    }

    /// Beside the bar a list with a card leaves its room to the one that has
    /// more, which goes card by card.
    #[test]
    fn beside_the_bar_the_wheel_leaves_whole_cards() {
        let long = "Escribir el resumen de la junta vecinal con todos los acuerdos, las propuestas y las recomendaciones";
        let mut app = app([&["a"], &["b", "c", long, "d", "e", "f"], &["g", "h"]]);
        let st = &mut app.st;
        everywhere(st, |st, tall, room| {
            st.notch.kanban.scroll = Default::default();
            let m = &st.notch.kanban;
            let (tops, max): (Vec<f32>, f32) = (m.stack(1).slots.iter().map(|s| s.y).collect(), m.max_scroll(1));
            assert!(height(&m.board.cols[1][2], card_w(1)) > CARD_H && max > CARD_H, "{room}");
            if tall.is_some() {
                assert!(m.view_h(0) < m.view_h(1) && m.max_scroll(0) == 0.0 && m.max_scroll(2) == 0.0, "{tall:?}");
            }
            let mut seen = vec![0.0];
            while *seen.last().unwrap() < max {
                update(st, Act::Scroll(1, ScrollDir::Down));
                seen.push(st.notch.kanban.scroll[1]);
            }
            assert!(seen[..seen.len() - 1].iter().zip(&tops).all(|(a, b)| a == b) && seen.last() == Some(&max), "{tall:?} {seen:?} {tops:?}");
            for _ in &seen {
                update(st, Act::Scroll(1, ScrollDir::Up));
            }
            assert_eq!(st.notch.kanban.scroll[1], 0.0);
        });
    }

    /// What is written makes room for itself, and nothing moves under a card
    /// that is held.
    #[test]
    fn a_full_list_takes_a_new_card_and_one_from_another_list() {
        let mut app = app([&["a"], &["b", "c", "d", "e", "f", "g"], &["h", "i", "j"]]);
        let st = &mut app.st;
        stand(st, Some(1280));
        // The field shows whole in the full one, at its end.
        for col in [1, 0] {
            let was = st.notch.kanban.view_h(col);
            update(st, Act::New(col));
            let m = &st.notch.kanban;
            let (y, view) = (m.stack(col).field.unwrap() - m.scrolled(col), m.view_h(col));
            assert!(y >= 0.0 && y + CARD_H <= view + 0.5, "{col}: {y} in {view}");
            assert!(col == 1 || view > was, "the one with a card grows for it");
        }
        update(st, Act::Typed("new".into()));
        // A press on what shows takes it, wherever it goes when the field does.
        let h = id(st, 2, 0);
        let from = middle(st, h);
        let places = st.notch.kanban.places();
        update(st, Act::Hover(h, true));
        pointer(st, DragPhase::Start, from);
        assert_eq!((st.notch.kanban.sel, texts(st)[0].clone()), (Some(h), vec!["a", "new"]));
        // Over the full list: it opens there, and the lists stay.
        let over = (from.0, places[1].y + TOP + CARD_H + GAP + 2.0);
        for step in [6.0, 20.0, 60.0] {
            pointer(st, DragPhase::Move, (from.0, from.1 - step));
            assert_eq!(st.notch.kanban.places(), places);
        }
        pointer(st, DragPhase::Move, over);
        assert_eq!((st.notch.kanban.places(), st.notch.kanban.grab.unwrap().to.0), (places, 1));
        pointer(st, DragPhase::End, over);
        let m = &st.notch.kanban;
        assert_eq!((texts(st)[1].len(), texts(st)[2].len(), m.held), (7, 2, None));
        assert_eq!(m.hover, None, "until the pointer says it is over it");
        let (y, view) = (m.pos(h).unwrap().1 - m.corner(1).1 - TOP, m.view_h(1));
        assert!(y >= 0.0 && y + CARD_H <= view, "{y} in {view}");
        stand(st, None);
        cfg::install(Settings::builtin());
    }

    #[test]
    fn an_empty_list_is_its_name_and_its_button() {
        let mut app = app([&["a", "b"], &[], &[]]);
        let st = &mut app.st;
        cfg::install(Settings::builtin());
        let (w, h) = stand(st, None);
        let texts: Vec<String> = ui::texts(&view(st, st.screen), w, h).into_iter().map(|t| t.0).collect();
        let names = [tr("Por hacer", "To do"), tr("En curso", "Doing"), tr("Hecho", "Done")];
        assert_eq!(texts, [names[0], "2", g::PLUS, "a", "b", names[1], g::PLUS, names[2], g::PLUS]);
        // The keyboard gets there, and Enter writes the first one.
        press(st, KeyPress::Down, false);
        press(st, KeyPress::Right, false);
        assert!(st.notch.kanban.on_plus(1) && !st.notch.kanban.on_plus(2));
        press(st, KeyPress::Enter, false);
        assert_eq!(st.notch.kanban.edit, Some(Edit::New { col: 1, text: String::new() }));
        cfg::install(Settings::builtin());
    }

    /// One under another, the lists are one for the arrows and the pointer.
    #[test]
    fn beside_the_bar_up_and_down_go_through_the_three_lists() {
        let mut app = app([&["a", "b"], &["c"], &[]]);
        let st = &mut app.st;
        stand(st, Some(1280));
        let sel = |st: &State| (st.notch.kanban.col, st.notch.kanban.sel.and_then(|id| st.notch.kanban.card(id)).map(|c| c.text.clone()));
        let at = |c: usize, t: &str| (c, Some(t.to_owned()));
        for (key, to) in [
            (KeyPress::Down, at(0, "a")),
            (KeyPress::Down, at(0, "b")),
            (KeyPress::Down, at(1, "c")),
            (KeyPress::Down, (2, None)),
            (KeyPress::Down, (2, None)),
            (KeyPress::Up, at(1, "c")),
            (KeyPress::Up, at(0, "b")),
            (KeyPress::Right, at(1, "c")),
            (KeyPress::Left, at(0, "a")),
        ] {
            press(st, key.clone(), false);
            assert_eq!(sel(st), to, "{key:?}");
        }
        press(st, KeyPress::Down, false);
        press(st, KeyPress::Down, true);
        assert_eq!(texts(st), [vec!["a"], vec!["b", "c"], vec![]]);
        press(st, KeyPress::Up, true);
        assert_eq!(texts(st), [vec!["a", "b"], vec!["c"], vec![]]);
        // A card dragged down to the last list, and two clicks in its room.
        let b = id(st, 0, 1);
        let from = middle(st, b);
        let to = (from.0, st.notch.kanban.corner(2).1 + TOP + CARD_H);
        pointer(st, DragPhase::Start, from);
        pointer(st, DragPhase::Move, to);
        assert_eq!(st.notch.kanban.grab.unwrap().to, (2, 0));
        pointer(st, DragPhase::End, to);
        assert_eq!(texts(st), [vec!["a"], vec!["c"], vec!["b"]]);
        let free = (100.0, st.notch.kanban.corner(1).1 + TOP + st.notch.kanban.view_h(1) - 10.0);
        for _ in 0..2 {
            pointer(st, DragPhase::Start, free);
            pointer(st, DragPhase::End, free);
        }
        assert!(matches!(st.notch.kanban.edit, Some(Edit::New { col: 1, .. })));
        st.notch.kanban.edit = None;
        stand(st, None);
        cfg::install(Settings::builtin());
    }

    #[test]
    fn the_scroll_bar_shows_while_there_is_more() {
        if ui::transition::motion() != ui::transition::Motion::Full {
            return;
        }
        let mut app = app([&["a", "b", "c", "d", "e", "f", "g"], &["a"], &[]]);
        let st = &mut app.st;
        // A list, its fades and its line.
        let shown = |st: &State, col: usize| ui::child_count(&list(&st.notch.kanban, col, st.notch.kanban.view_h(col)));
        let t0 = Instant::now();
        let at = |ms: u64| ui::transition::set_now(Some(t0 + Duration::from_millis(ms)));
        at(0);
        assert!(shown(st, 0) > 1 && shown(st, 1) == 1);
        update(st, Act::Scroll(0, ScrollDir::Down));
        update(st, Act::Scroll(1, ScrollDir::Down));
        for ms in [0, 100, 300] {
            at(ms);
            assert!(shown(st, 0) > 1 && shown(st, 1) == 1, "{ms}");
        }
        at(1300);
        view(st, st.screen);
        assert!(!tween::moving("notch"), "and then nothing is painted");
        ui::transition::set_now(None);
        tween::forget("notch");
    }

    /// Whatever comes, no card gets lost and what is pressed is what is there.
    #[test]
    fn anything_leaves_the_board_whole() {
        let mut app = app([&["a", "b", "c", "d", "e", "f", "g"], &["h"], &[]]);
        let st = &mut app.st;
        let mut seed = 7u64;
        let mut any = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for i in 0..40 {
            let (w, h) = stand(st, [None, Some(1280), Some(720), Some(1280)][i % 4]);
            st.notch.kanban.rest();
            for i in 0..600 {
                let was: usize = st.notch.kanban.board.cols.iter().map(Vec::len).sum();
                let keys = [KeyPress::Up, KeyPress::Down, KeyPress::Left, KeyPress::Right, KeyPress::Enter, KeyPress::Escape, KeyPress::Char("c".into())];
                let picks = st.notch.kanban.sel;
                let at = (any(w as usize + 80) as f32 - 40.0, any(h as usize + 80) as f32 - 40.0);
                match any(9) {
                    0 | 1 => drop(key(st, &keys[any(keys.len())])),
                    2 => drop(chord(st, Chord { key: &keys[any(4)], sym: 0, mods: 1, field: None, end: true })),
                    3 => pointer(st, DragPhase::Start, at),
                    4 => pointer(st, DragPhase::Move, at),
                    5 => pointer(st, DragPhase::End, at),
                    6 => drop(update(st, Act::Scroll(any(COLS), if any(2) == 0 { ScrollDir::Up } else { ScrollDir::Down }))),
                    7 => drop(picks.map(|id| update(st, Act::Palette(id)))),
                    _ => drop(timer(st, SCROLL)),
                }
                if i % 20 == 0 {
                    view(st, st.screen);
                }
                let m = &st.notch.kanban;
                assert_eq!(m.board.cols.iter().map(Vec::len).sum::<usize>(), was, "{i}");
                let held = m.dragged().map(|g| g.id);
                for card in m.board.cols.iter().flatten().filter(|c| held != Some(c.id)) {
                    let ((x, y), (col, _)) = (m.pos(card.id).unwrap(), m.board.find(card.id).unwrap());
                    let y = y + 10.0;
                    let seen = (0.0..m.view_h(col)).contains(&(y - m.corner(col).1 - TOP));
                    assert_eq!(m.hit(x + 10.0, y) == (col, Some(card.id)), seen, "{i} {}", card.text);
                    // And no list goes past its end.
                    assert!(m.stack(col).total - m.scrolled(col) >= m.view_h(col) || m.scrolled(col) == 0.0, "{i} {:?}", m.scroll);
                }
                // With nothing held they all start with a whole card.
                for col in (0..COLS).filter(|_| m.held.is_none()) {
                    let off = m.scrolled(col);
                    assert!(off == m.max_scroll(col) || m.stack(col).slots.iter().any(|s| s.y == off), "{i} {col} {off}");
                }
            }
            (st.notch.kanban.edit, st.notch.kanban.grab, st.notch.kanban.held, st.notch.kanban.palette) = (None, None, None, None);
        }
        stand(st, None);
        tween::forget("notch");
        cfg::install(Settings::builtin());
    }

    /// `NOSBAR_SHOTS=DIR scripts/dev/cargo-prueba test --profile prueba --lib kanban::tests::shots
    /// -- --ignored --test-threads 1`
    #[test]
    #[ignore = "changes the global theme; writes PNGs to $NOSBAR_SHOTS"]
    fn shots() {
        use crate::theme::{self, ColorStyle, Theme};
        let mut app = app([&[], &[], &[]]);
        let st = &mut app.st;
        let mut s = Settings::builtin();
        for (k, v) in [("general.language", "es"), ("notch.enabled", "on")] {
            s.set_cli(k, v).unwrap();
        }
        cfg::install(s);
        // As it was drawn, and with more than fits.
        let drawn = json!({"damaged": null, "board": {
            "todo": [{"text": "Ordenar las fotos del viaje", "color": "pink"}, {"text": "Comparar los boletos para octubre", "color": "sky"}, "Llevar la bici al taller"],
            "doing": [{"text": "Revisar el borrador de la encuesta", "color": "yellow"}, "Cena del viernes"],
            "done": [{"text": "Pagar los cursos", "color": "green"}, "Devolver los libros"],
        }});
        let full = json!({"damaged": "x", "board": {
            "todo": [{"text": "Choose the photos of the last trip", "color": "pink"}, "Ask for the spare keys",
                     {"text": "Write the list of what is missing in the kitchen with the sizes, the prices and where to get it all, and send it before Friday", "color": "sky"},
                     "Renew the library card", {"text": "Backup of the photos", "color": "violet"},
                     "https://example.com/a/very/long/address/without/any/space/in/it?session=0123456789abcdef", "Call the bank"],
            "doing": [{"text": "Paint the front door", "color": "yellow"}, "New curtains"],
            "done": [{"text": "Report of the meeting", "color": "green"}, "New desk lamp", {"text": "Kernel update", "color": "peach"}],
        }});
        for (theme, tag) in [(Theme::Dark, ""), (Theme::Light, "-claro")] {
            theme::scoped(Some((theme, ColorStyle::Nosbar)));
            theme::set_notch_accent((0xf75e7d, 0xd11f42));
            for file in ["", "-llena", "-encima", "-varias", "-colores", "-colores-angosta", "-bajada", "-arrastra", "-nueva", "-vacia"] {
                for (upright, side) in [(true, "lado"), (false, "arriba")] {
                    let board = if file.is_empty() { &drawn } else { &full };
                    st.topics.insert("kanban", if file == "-vacia" { json!({"damaged": null, "board": {}}) } else { board.clone() });
                    stand(st, upright.then_some(1280));
                    topic(st, "kanban");
                    let m = &mut st.notch.kanban;
                    (m.sel, m.hover, m.palette, m.edit, m.grab, m.held, m.undo_pill) = (None, None, None, None, None, None, false);
                    m.scroll = Default::default();
                    if file != "-vacia" {
                        let ids = [id(st, 0, 0), id(st, 0, 2), id(st, 1, 0)];
                        let m = &mut st.notch.kanban;
                        m.sel = Some(ids[0]);
                        match file {
                            "-encima" => (m.hover, m.undo_pill) = (Some(ids[2]), true),
                            "-varias" => m.sel = Some(ids[1]),
                            "-colores" => m.palette = Some(ids[0]),
                            "-colores-angosta" => m.palette = Some(ids[2]),
                            "-bajada" => m.scroll_to(0, 90.0),
                            "-arrastra" => {
                                let (at, to) = (middle(st, ids[0]), middle(st, ids[2]));
                                pointer(st, DragPhase::Start, at);
                                pointer(st, DragPhase::Move, (at.0 + 9.0, at.1));
                                pointer(st, DragPhase::Move, (to.0 + 20.0, to.1 + 42.0));
                            }
                            "-nueva" => {
                                m.write_new(1);
                                update(st, Act::Typed("Leer el capítulo".into()));
                            }
                            _ => {}
                        }
                    }
                    wall::tests::alone(st, super::super::Page::Kanban, upright, &format!("tareas-{side}{file}{tag}"));
                }
            }
        }
        theme::scoped(None);
    }

    /// Its states for `pages_glass`.
    pub fn in_glass() -> Vec<(String, ShellApp)> {
        let full = json!({"damaged": null, "board": {
            "todo": [{"text": "Choose the photos of the last trip", "color": "pink"}, "Ask for the spare keys",
                     {"text": "Write the list of what is missing in the kitchen with the sizes, the prices and where to get it all, and send it before Friday", "color": "sky"},
                     "Renew the library card", {"text": "Backup of the photos", "color": "violet"}, "https://example.com/a/very/long/address", "Call the bank"],
            "doing": [{"text": "Paint the front door", "color": "yellow"}, "New curtains"],
            "done": [{"text": "Report of the meeting", "color": "green"}, "New desk lamp", {"text": "Kernel update", "color": "peach"}],
        }});
        let left = cfg::with(|s| s.get("notch.bar_position").as_str() == Some("left"));
        let of = |what: &str| {
            let mut app = app([&[], &[], &[]]);
            let st = &mut app.st;
            st.topics.insert("kanban", if what == "none" { json!({"damaged": null, "board": {}}) } else { full.clone() });
            stand(st, left.then_some(1280));
            topic(st, "kanban");
            if what != "none" {
                let ids = [id(st, 0, 0), id(st, 0, 2), id(st, 1, 0)];
                st.notch.kanban.sel = Some(ids[0]);
                match what {
                    "over" => (st.notch.kanban.hover, st.notch.kanban.undo_pill) = (Some(ids[2]), true),
                    "colors" => st.notch.kanban.palette = Some(ids[0]),
                    "hand" => {
                        let (at, to) = (middle(st, ids[0]), middle(st, ids[2]));
                        pointer(st, DragPhase::Start, at);
                        pointer(st, DragPhase::Move, (at.0 + 9.0, at.1));
                        pointer(st, DragPhase::Move, (to.0 + 20.0, to.1 + 42.0));
                    }
                    "new" => {
                        st.notch.kanban.write_new(1);
                        update(st, Act::Typed("Read the chapter".into()));
                    }
                    _ => {}
                }
            }
            (format!("kanban-{what}"), app)
        };
        ["board", "over", "colors", "hand", "new", "none"].map(of).into()
    }
}
