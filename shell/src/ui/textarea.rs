//! Multi-line text field (`Kind::TextArea`). The app and the engine share an
//! `Area`: the engine edits, scrolls and draws it, the app reads its text
//! when told it changed and can reload it. Only the lines in view are laid
//! out, so the size of the text does not matter to a key press.

use std::sync::{Arc, Mutex, MutexGuard};

use tiny_skia::{LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

use super::edit::{pos, Cmd, Edit, Motion, Pos};
use super::element::{Color, Font, FontWeight, Radius};
use super::layout::RectF;
use super::markdown::{self, Block, Lead, Look, Mark};
use super::paint::fill_box;
use super::style::Inherit;
use super::text::{Placed, Run, TextEngine, TextSpec};

/// Lines around the first one in view that stay laid out.
const KEEP: usize = 300;
/// A task, in logical px: what its box is, what of it takes the click (a square
/// that starts in the padding of the field), what its line leaves to the next
/// one's, and where its text starts.
const TICK: f32 = 22.0;
const TICK_AT: f32 = 3.0;
const TICK_HIT: f32 = 45.0;
const TICK_SEAM: f32 = 3.0;
const TICK_TEXT: f32 = 37.0;

/// Colors of a text area (its text takes the element's).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AreaColors {
    pub dim: Color,
    pub accent: Color,
    pub on_accent: Color,
    /// Behind code.
    pub code: Color,
    pub selection: Color,
    /// Scroll indicator: track and thumb.
    pub bar: [Color; 2],
}

/// The `Area` of a text area, shared by the app and the engine.
#[derive(Clone)]
pub struct AreaRef(Arc<Mutex<Area>>);

impl AreaRef {
    pub fn new(text: &str) -> Self {
        Self(Arc::new(Mutex::new(Area::new(text))))
    }

    pub fn lock(&self) -> MutexGuard<'_, Area> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl std::hash::Hash for AreaRef {
    /// Which area it is and what it would draw.
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        (Arc::as_ptr(&self.0) as usize, self.lock().gen).hash(h);
    }
}

/// Everything the layout of every line depends on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Geo {
    w: f32,
    h: f32,
    size: f32,
    /// Device pixels per logical one.
    unit: f32,
    font: u8,
}

/// What else a line's rows depend on.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LineKey {
    block: Block,
    first: bool,
    /// The caret is on it: markers show (true: it is inside the list's).
    shown: Option<bool>,
}

struct Row {
    start: usize,
    end: usize,
    glyphs: Vec<Placed>,
}

pub struct Laid {
    key: LineKey,
    look: Look,
    rows: Vec<Row>,
    /// What it leaves over its rows, and under them.
    top: f32,
    foot: f32,
    row_h: f32,
    baseline: f32,
    size: f32,
    /// Where the marker and the text start.
    lead_x: f32,
    body_x: f32,
}

impl Laid {
    fn height(&self) -> f32 {
        self.top + self.rows.len() as f32 * self.row_h + self.foot
    }

    fn row_of(&self, byte: usize, upstream: bool) -> usize {
        let i = self.rows.iter().rposition(|r| r.start <= byte).unwrap_or(0);
        if upstream && i > 0 && self.rows[i].start == byte { i - 1 } else { i }
    }

    fn x_at(&self, row: usize, byte: usize) -> f32 {
        let mut before: Option<&Placed> = None;
        for g in &self.rows[row].glyphs {
            let (a, b) = (g.start as usize, g.end as usize);
            if (a..b).contains(&byte) {
                let f = (byte - a) as f32 / (b - a) as f32;
                return g.x + g.w * if g.rtl { 1.0 - f } else { f };
            }
            if b <= byte && before.is_none_or(|p| p.end < g.end) {
                before = Some(g);
            }
        }
        before.map_or(self.body_x, |g| if g.rtl { g.x } else { g.x + g.w })
    }

    /// The byte of row `row` nearest to `x`, and whether it is the end of a
    /// wrapped row.
    fn hit(&self, row: usize, x: f32) -> (usize, bool) {
        let r = &self.rows[row];
        let right = r.glyphs.iter().map(|g| g.x + g.w).fold(self.body_x, f32::max);
        if x >= right {
            return (r.end, row + 1 < self.rows.len());
        }
        let from = if self.look.lead == Lead::None { 0 } else { self.look.prefix };
        let mut best = (f32::INFINITY, from.max(r.start));
        for g in r.glyphs.iter().filter(|g| g.start as usize >= from) {
            let (a, b) = if g.rtl { (g.end, g.start) } else { (g.start, g.end) };
            for (byte, at) in [(a, g.x), (b, g.x + g.w)] {
                let d = (at - x).abs();
                // At the same place (hidden markers), the last one.
                if d <= best.0 + 0.05 {
                    best = (d, byte as usize);
                }
            }
        }
        (best.1, row + 1 < self.rows.len() && best.1 == r.end)
    }

    /// The box of a task, relative to the line.
    fn tick_box(&self, unit: f32) -> Option<RectF> {
        let Lead::Task(_) = self.look.lead else { return None };
        let side = (TICK * unit).round();
        Some(RectF::new((self.lead_x + TICK_AT * unit).round(), self.top + ((self.row_h - side) / 2.0).round(), side, side))
    }
}

/// How far a selection by dragging grows at a time.
#[derive(Clone, Copy, PartialEq)]
enum Grain {
    Char,
    Word,
    Line,
}

/// What a command leaves for the engine to do.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    pub changed: bool,
    pub copy: Option<String>,
    pub paste: bool,
}

pub struct Area {
    pub edit: Edit,
    /// Bumped by everything that changes its pixels but the focus.
    gen: u64,
    geo: Geo,
    /// First line in view and how much of it is above.
    top: usize,
    off: f32,
    /// Bring the caret into view on the next layout.
    follow: bool,
    focused: bool,
    /// Line whose markers show.
    shown: Option<usize>,
    blocks: Vec<Block>,
    blocks_rev: Option<u64>,
    drag: Option<(Grain, Pos, Pos)>,
}

impl Area {
    pub fn new(text: &str) -> Self {
        Self {
            edit: Edit::new(text),
            gen: 0,
            geo: Geo::default(),
            top: 0,
            off: 0.0,
            follow: false,
            focused: false,
            shown: None,
            blocks: Vec::new(),
            blocks_rev: None,
            drag: None,
        }
    }

    pub fn text(&self) -> String {
        self.edit.text()
    }

    /// The text changed outside; the caret stays on what it was on.
    pub fn reload(&mut self, text: &str) {
        self.edit.reload(text);
        self.gen += 1;
    }

    /// Select this part of a line and bring it into view.
    pub fn show(&mut self, line: usize, part: std::ops::Range<usize>) {
        self.edit.select(pos(line, part.start), pos(line, part.end));
        self.follow = true;
        self.gen += 1;
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    // --------------------------------------------------------------- layout

    /// Lay out what is in view of a `w`x`h` box; returns how far it can
    /// scroll and where it is.
    pub fn layout(&mut self, tx: &mut TextEngine, inh: &Inherit, unit: f32, w: f32, h: f32, focused: bool) -> (f32, f32) {
        let geo = Geo { w, h, size: inh.size, unit, font: inh.font as u8 };
        if geo != self.geo {
            for l in &mut self.edit.lines {
                l.laid = None;
                l.tall = 0.0;
            }
            // The text above may take another height now.
            self.off = 0.0;
            self.geo = geo;
        }
        if self.blocks_rev != Some(self.edit.rev()) {
            self.blocks_rev = Some(self.edit.rev());
            self.blocks.clear();
            let mut b = Block::None;
            for l in &self.edit.lines {
                b = markdown::block(b, &l.text);
                self.blocks.push(b);
            }
        }
        self.focused = focused;
        // Not while the button is down: the text would move under it.
        if self.drag.is_none() {
            self.shown = focused.then_some(self.edit.caret.line);
        }
        self.top = self.top.min(self.edit.lines.len() - 1);
        if std::mem::take(&mut self.follow) {
            self.bring_caret(tx);
        }
        self.settle(tx);
        let (top, keep) = (self.top, KEEP);
        for (i, l) in self.edit.lines.iter_mut().enumerate() {
            if i + keep < top || i > top + keep {
                l.laid = None;
            }
        }
        let heights = |r: std::ops::Range<usize>| r.map(|i| self.guess(i)).sum::<f32>();
        let above = heights(0..self.top);
        let max = (above + heights(self.top..self.edit.lines.len()) - h).max(0.0);
        (max, (above + self.off).min(max))
    }

    /// Height of a line that may not have been laid out.
    fn guess(&self, i: usize) -> f32 {
        let l = &self.edit.lines[i];
        if l.tall > 0.0 {
            return l.tall;
        }
        let row = row_height(self.geo.size);
        let chars_w = l.text.len() as f32 * self.geo.size * 0.42;
        row * (chars_w / self.geo.w.max(1.0)).ceil().max(1.0)
    }

    fn laid(&mut self, tx: &mut TextEngine, i: usize) -> &Laid {
        // While dragging the caret may be on another line already.
        let byte = if self.edit.caret.line == i { self.edit.caret.byte } else { usize::MAX };
        let caret = (self.shown == Some(i)).then_some(byte);
        let line = &mut self.edit.lines[i];
        let in_marker = |c: usize| markdown::list(&line.text).is_some_and(|(_, a, b)| c > a && c < b) || (c < 2 && line.text.starts_with('>'));
        let key = LineKey { block: self.blocks.get(i).copied().unwrap_or_default(), first: i == 0, shown: caret.map(in_marker) };
        if line.laid.as_ref().is_none_or(|l| l.key != key) {
            let laid = lay(tx, &self.geo, &line.text, key, caret);
            line.tall = laid.height();
            line.laid = Some(Box::new(laid));
        }
        line.laid.as_deref().expect("just laid out")
    }

    /// Bring `off` back inside the first line, and the end of the text to
    /// the end of the view.
    fn settle(&mut self, tx: &mut TextEngine) {
        let n = self.edit.lines.len();
        while self.off < 0.0 && self.top > 0 {
            self.top -= 1;
            self.off += self.laid(tx, self.top).height();
        }
        self.off = self.off.max(0.0);
        while self.top + 1 < n {
            let h = self.laid(tx, self.top).height();
            if self.off < h {
                break;
            }
            self.off -= h;
            self.top += 1;
        }
        let mut below = -self.off;
        for i in self.top..n {
            below += self.laid(tx, i).height();
            if below >= self.geo.h {
                return;
            }
        }
        // Room left under the last line.
        self.off -= self.geo.h - below;
        while self.off < 0.0 && self.top > 0 {
            self.top -= 1;
            self.off += self.laid(tx, self.top).height();
        }
        self.off = self.off.max(0.0);
    }

    fn bring_caret(&mut self, tx: &mut TextEngine) {
        let (p, up) = (self.edit.caret, self.edit.upstream);
        let l = self.laid(tx, p.line);
        let row = l.row_of(p.byte, up);
        // The space over a heading belongs to its first row, and the one under
        // a task to its last.
        let y0 = if row == 0 { 0.0 } else { l.top + row as f32 * l.row_h };
        let y1 = if row + 1 == l.rows.len() { l.height() } else { l.top + (row + 1) as f32 * l.row_h };
        if (p.line, y0) < (self.top, self.off) {
            (self.top, self.off) = (p.line, y0);
        } else if p.line - self.top > (self.geo.h / row_height(self.geo.size)) as usize {
            (self.top, self.off) = (p.line, y1 - self.geo.h);
        } else {
            let above: f32 = (self.top..p.line).map(|i| self.laid(tx, i).height()).sum();
            self.off += (above - self.off + y1 - self.geo.h).max(0.0);
        }
    }

    // -------------------------------------------------------------- pointer

    /// The position at `(x, y)` of the view.
    fn hit(&mut self, tx: &mut TextEngine, x: f32, y: f32) -> (Pos, bool) {
        let mut y = y + self.off;
        let last = self.edit.lines.len() - 1;
        let mut i = self.top;
        while i < last {
            let h = self.laid(tx, i).height();
            if y < h {
                break;
            }
            y -= h;
            i += 1;
        }
        let l = self.laid(tx, i);
        let row = (((y - l.top) / l.row_h).floor().max(0.0) as usize).min(l.rows.len() - 1);
        let (byte, up) = l.hit(row, x);
        (self.edit.clamp(pos(i, byte)), up)
    }

    /// The task whose box is at `(x, y)`.
    fn task_at(&mut self, tx: &mut TextEngine, x: f32, y: f32) -> Option<usize> {
        let unit = self.geo.unit;
        let mut at = -self.off;
        for i in self.top..self.edit.lines.len() {
            let l = self.laid(tx, i);
            let h = l.height();
            if y < at + h {
                let slack = (TICK_HIT - TICK) / 2.0 * unit;
                return l.tick_box(unit).filter(|b| b.inset(-slack, -slack, -slack, -slack).contains(x, y - at)).map(|_| i);
            }
            at += h;
        }
        None
    }

    /// The left button went down, for the `clicks`th time in a row. True if
    /// the text changed (a task was ticked).
    pub fn press(&mut self, tx: &mut TextEngine, x: f32, y: f32, clicks: u32, shift: bool) -> bool {
        self.gen += 1;
        if !shift {
            if let Some(line) = self.task_at(tx, x, y) {
                return self.tick(line);
            }
        }
        let (p, up) = self.hit(tx, x, y);
        let grain = match (clicks.max(1) - 1) % 3 {
            0 => Grain::Char,
            1 => Grain::Word,
            _ => Grain::Line,
        };
        if shift {
            let a = self.edit.anchor;
            self.edit.go(p, true);
            self.drag = Some((Grain::Char, a, a));
        } else {
            let (a, b) = self.grain(grain, p);
            self.edit.select(a, b);
            self.drag = Some((grain, a, b));
        }
        self.edit.upstream = up && self.edit.caret == p;
        false
    }

    fn grain(&self, grain: Grain, p: Pos) -> (Pos, Pos) {
        match grain {
            Grain::Char => (p, p),
            Grain::Word => self.edit.word_at(p),
            Grain::Line => self.edit.line_at(p),
        }
    }

    /// The pointer moved with the button down. Outside the box it scrolls;
    /// true while it should keep doing it.
    pub fn drag(&mut self, tx: &mut TextEngine, x: f32, y: f32) -> bool {
        let Some((grain, a, b)) = self.drag else { return false };
        let out = if y < 0.0 { y } else { (y - self.geo.h).max(0.0) };
        if out != 0.0 {
            self.off += (out * 0.4).clamp(-self.geo.size * 2.0, self.geo.size * 2.0);
            self.settle(tx);
        }
        let (p, up) = self.hit(tx, x, y.clamp(0.0, (self.geo.h - 1.0).max(0.0)));
        let (from, to) = self.grain(grain, p);
        if from < a {
            self.edit.select(b, from);
        } else {
            self.edit.select(a, to.max(b));
        }
        self.edit.upstream = up && self.edit.caret == p;
        self.gen += 1;
        out != 0.0
    }

    pub fn release(&mut self) {
        if self.drag.take().is_some() {
            self.gen += 1;
        }
    }

    pub fn wheel(&mut self, tx: &mut TextEngine, dy: f32) {
        if self.geo.h <= 0.0 {
            return;
        }
        let before = (self.top, self.off);
        self.off += dy;
        self.settle(tx);
        if (self.top, self.off) != before {
            self.gen += 1;
        }
    }

    // ------------------------------------------------------------- commands

    pub fn run(&mut self, tx: &mut TextEngine, cmd: Cmd) -> Outcome {
        let rev = self.edit.rev();
        let mut out = Outcome::default();
        self.drag = None;
        self.gen += 1;
        self.follow = !matches!(cmd, Cmd::Copy | Cmd::SelectAll);
        if !self.edit.apply(&cmd) {
            match cmd {
                Cmd::Move(to, select) => self.travel(tx, to, select),
                Cmd::Enter => self.enter(),
                Cmd::Tab => self.tab(),
                Cmd::Untab => self.shift_lines(false),
                Cmd::Copy | Cmd::Cut => {
                    // Without a selection, the whole line.
                    let whole = self.edit.selection().is_none();
                    let (a, b) = self.edit.line_at(self.edit.caret);
                    out.copy = Some(self.edit.selected().unwrap_or_else(|| self.edit.range(a, b) + "\n"));
                    if cmd == Cmd::Cut {
                        if whole {
                            let next = pos(a.line + 1, 0);
                            let (from, to) = if a.line + 1 < self.edit.lines.len() { (a, next) } else { (self.edit.left_of(a), b) };
                            self.edit.replace(from, to, "");
                        } else {
                            self.edit.insert("");
                        }
                    }
                }
                Cmd::Paste => out.paste = true,
                Cmd::Wrap(mark) => self.wrap(mark),
                Cmd::Link => self.link(),
                Cmd::Tick => {
                    self.tick(self.edit.caret.line);
                }
                _ => {}
            }
        }
        out.changed = self.edit.rev() != rev;
        out
    }

    fn travel(&mut self, tx: &mut TextEngine, to: Motion, select: bool) {
        let (p, up) = (self.edit.caret, self.edit.upstream);
        let page = ((self.geo.h / row_height(self.geo.size)) as i32 - 1).max(1);
        let rows = match to {
            Motion::Up => -1,
            Motion::Down => 1,
            Motion::PageUp => -page,
            Motion::PageDown => page,
            _ => 0,
        };
        let last = self.edit.lines.len() - 1;
        let l = self.laid(tx, p.line);
        let mut row = l.row_of(p.byte, up);
        if rows == 0 {
            let (start, end, wraps) = (l.rows[row].start, l.rows[row].end, row + 1 < l.rows.len());
            // Home goes to the text, and from there to the marker.
            let text = markdown::list(&self.edit.lines[p.line].text).map_or(0, |(_, _, body)| body);
            let home = if row == 0 && p.byte != text { text } else { start };
            let byte = if to == Motion::Home { home } else { end };
            self.edit.go(pos(p.line, byte), select);
            self.edit.upstream = to == Motion::RowEnd && wraps;
            return;
        }
        let x = self.edit.goal.unwrap_or_else(|| self.laid(tx, p.line).x_at(row, p.byte));
        let mut line = p.line;
        for _ in 0..rows.abs() {
            if rows < 0 {
                if row > 0 {
                    row -= 1;
                } else if line > 0 {
                    line -= 1;
                    row = self.laid(tx, line).rows.len() - 1;
                } else {
                    // Past the first row: its start.
                    self.edit.go(Pos::default(), select);
                    return;
                }
            } else if row + 1 < self.laid(tx, line).rows.len() {
                row += 1;
            } else if line < last {
                line += 1;
                row = 0;
            } else {
                self.edit.go(self.edit.end(), select);
                return;
            }
        }
        let (byte, up) = self.laid(tx, line).hit(row, x);
        self.edit.go(pos(line, byte), select);
        self.edit.upstream = up;
        self.edit.goal = Some(x);
    }

    fn enter(&mut self) {
        let e = &mut self.edit;
        let p = e.caret;
        let text = &e.lines[p.line].text;
        let code = matches!(self.blocks.get(p.line), Some(Block::Open | Block::Code));
        let list = if e.selection().is_none() && !code { markdown::continues(text, p.byte) } else { None };
        match list {
            Some(Ok(marker)) => e.insert(&format!("\n{marker}")),
            // Enter on an empty item: one level up, then out of the list.
            Some(Err(())) => {
                let (a, b) = e.line_at(p);
                if text.starts_with(['\t', ' ']) {
                    self.shift_lines(false);
                } else {
                    e.replace(a, b, "");
                }
            }
            None => {
                let from = e.selection().map_or(p, |(a, _)| a);
                let text = &e.lines[from.line].text;
                let indent = text.len() - text.trim_start_matches([' ', '\t']).len();
                let new = format!("\n{}", &text[..indent.min(from.byte)]);
                e.insert(&new);
            }
        }
    }

    fn tab(&mut self) {
        let e = &self.edit;
        let many = e.selection().is_some_and(|(a, b)| a.line != b.line);
        if many || markdown::list(&e.lines[e.caret.line].text).is_some() {
            self.shift_lines(true);
        } else {
            self.edit.insert("\t");
        }
    }

    /// Indent or unindent the lines of the selection.
    fn shift_lines(&mut self, right: bool) {
        let (mut caret, mut anchor) = (self.edit.caret, self.edit.anchor);
        let (a, b) = self.edit.selection().unwrap_or((caret, caret));
        // A selection up to the start of a line leaves that line alone.
        let last = if b.line > a.line && b.byte == 0 { b.line - 1 } else { b.line };
        self.edit.group(|e| {
            for i in a.line..=last {
                let text = &e.lines[i].text;
                let (cut, add) = if right {
                    (0, usize::from(!text.is_empty() || a.line == last))
                } else if text.starts_with('\t') {
                    (1, 0)
                } else {
                    (text.bytes().take(4).take_while(|b| *b == b' ').count(), 0)
                };
                if cut + add == 0 {
                    continue;
                }
                e.replace(pos(i, 0), pos(i, cut), &"\t"[..add]);
                for p in [&mut caret, &mut anchor] {
                    if p.line == i {
                        p.byte = (p.byte + add).saturating_sub(cut);
                    }
                }
            }
        });
        self.edit.select(anchor, caret);
    }

    fn wrap(&mut self, mark: &str) {
        let e = &mut self.edit;
        let n = mark.len();
        let sign = mark.as_bytes()[0];
        let signs = |t: &mut dyn Iterator<Item = u8>| t.take_while(|c| *c == sign).count();
        let around = |text: &str, a: usize, b: usize| {
            (signs(&mut text[..a].bytes().rev()), signs(&mut text[b..].bytes()))
        };
        // `***` is bold and italic.
        let has = |count: usize| if mark == "*" { count % 2 == 1 } else { count >= n };
        let (a, b) = match e.selection() {
            Some(s) => s,
            None => {
                let c = e.caret;
                let text = &e.lines[c.line].text;
                let (before, after) = around(text, c.byte, c.byte);
                if has(after) {
                    let opened = text[..c.byte].contains(mark);
                    if opened && !has(before) {
                        // Typed what goes in between: the second press leaves.
                        e.go(pos(c.line, c.byte + n), false);
                        return;
                    }
                    (c, c)
                } else {
                    let (a, b) = e.word_at(c);
                    let word = e.range(a, b);
                    if word.trim().is_empty() || word.bytes().all(|w| w == sign) { (c, c) } else { (a, b) }
                }
            }
        };
        if a.line != b.line {
            return;
        }
        let (before, after) = around(&e.lines[a.line].text, a.byte, b.byte);
        let wrapped = has(before.min(after));
        e.group(|e| {
            if wrapped {
                e.replace(b, pos(b.line, b.byte + n), "");
                e.replace(pos(a.line, a.byte - n), a, "");
            } else {
                e.replace(b, b, mark);
                e.replace(a, a, mark);
            }
        });
        let shift = |p: Pos| pos(p.line, if wrapped { p.byte - n } else { p.byte + n });
        self.edit.select(shift(a), shift(b));
    }

    /// `[selection](|)`; an address goes in the parentheses instead.
    fn link(&mut self) {
        let e = &mut self.edit;
        let (a, b) = e.selection().unwrap_or((e.caret, e.caret));
        if a.line != b.line {
            return;
        }
        // Again: from the name to the address, and from there out.
        if a == b {
            let after = &e.lines[a.line].text[a.byte..];
            let on = if after.starts_with("](") { 2 } else { usize::from(after.starts_with(')')) };
            if on > 0 {
                let out = pos(a.line, a.byte + on);
                return e.select(out, out);
            }
        }
        let text = e.range(a, b);
        let address = text.contains("://") && !text.contains(char::is_whitespace);
        let (name, to) = if address { ("", text.as_str()) } else { (text.as_str(), "") };
        let caret = pos(a.line, a.byte + if name.is_empty() { 1 } else { name.len() + 3 });
        let new = format!("[{name}]({to})");
        e.replace(a, b, &new);
        e.select(caret, caret);
    }

    /// Tick or untick a task; the caret stays.
    fn tick(&mut self, line: usize) -> bool {
        let e = &mut self.edit;
        let Some(at) = markdown::task_byte(&e.lines[line].text) else { return false };
        let new = if e.lines[line].text.as_bytes()[at] == b' ' { "x" } else { " " };
        let (caret, anchor) = (e.caret, e.anchor);
        e.replace(pos(line, at), pos(line, at + 1), new);
        e.select(anchor, caret);
        true
    }

    // ---------------------------------------------------------------- paint

    /// Draw the view into `pm`, a cleared pixmap of its size.
    pub fn paint(&mut self, tx: &mut TextEngine, text: Color, colors: &AreaColors, caret: bool, pm: &mut Pixmap) {
        let u = self.geo.unit;
        let selection = self.edit.selection();
        let caret = caret.then_some((self.edit.caret, self.edit.upstream));
        let w = self.geo.w;
        let mut y = -self.off;
        for i in self.top..self.edit.lines.len() {
            if y >= self.geo.h {
                break;
            }
            let last = i + 1 == self.edit.lines.len();
            let len = self.edit.lines[i].text.len();
            let l = self.laid(tx, i);
            let oy = y.round();
            let h = l.height();
            // Code blocks: one card over all their lines.
            if l.key.block != Block::None {
                let r = 8.0 * u;
                let (open, close) = (l.key.block == Block::Open, l.key.block == Block::Close || last);
                let radius = Radius { tl: if open { r } else { 0.0 }, tr: if open { r } else { 0.0 }, br: if close { r } else { 0.0 }, bl: if close { r } else { 0.0 } };
                fill_box(pm, RectF::new(0.0, oy, w, (y + h).round() - oy), radius, colors.code);
            }
            if let Lead::Quote = l.look.lead {
                fill_box(pm, RectF::new(0.0, oy, (3.0 * u).round(), h.round()), Radius::all(1.5 * u), colors.accent.alpha(0.6));
            }
            if l.look.rule {
                let line = u.round().max(1.0);
                fill_box(pm, RectF::new(0.0, oy + (h / 2.0).round(), w, line), Radius::default(), colors.dim.alpha(0.5));
            }
            for (r, row) in l.rows.iter().enumerate() {
                let ry = oy + l.top + r as f32 * l.row_h;
                if ry + l.row_h <= 0.0 {
                    continue;
                }
                // Behind the text: code, then the selection.
                if l.key.block == Block::None {
                    for (a, b) in ranges(row, &l.look, |m| m.code) {
                        // As wide as its letters, which have air of their own: past them it would
                        // be over the space that parts it from the next word.
                        let pad = (2.0 * u).round();
                        let r = RectF::new(a.round(), ry + pad, b.round() - a.round(), l.row_h - 2.0 * pad);
                        fill_box(pm, r, Radius::all(4.0 * u), colors.code);
                    }
                }
                if let Some((a, b)) = selection.filter(|(a, b)| a.line <= i && i <= b.line) {
                    let from = if a.line < i { 0 } else { a.byte };
                    let to = if b.line > i { len } else { b.byte };
                    if from <= row.end && to >= row.start && (from < row.end || b.line > i) && (to > row.start || row.start == 0) {
                        let x0 = if from <= row.start { if r == 0 && from == 0 { 0.0 } else { l.body_x } } else { l.x_at(r, from) };
                        let mut x1 = l.x_at(r, to.min(row.end));
                        // The line break it goes over.
                        if b.line > i && r + 1 == l.rows.len() {
                            x1 += break_width(l.size);
                        }
                        fill_box(pm, RectF::new(x0.round(), ry, (x1 - x0).max(0.0).round(), l.row_h), Radius::default(), colors.selection);
                    }
                }
                let base = (ry + l.baseline) as i32;
                let mut strike: Option<(f32, f32, Color)> = None;
                for g in &row.glyphs {
                    let at = l.look.spans.partition_point(|(r, _)| r.end <= g.start as usize);
                    let mark = l.look.spans.get(at).map_or_else(Mark::default, |(_, m)| *m);
                    let color = match mark.ink {
                        markdown::Ink::Text => text,
                        markdown::Ink::Dim => colors.dim,
                        markdown::Ink::Accent => colors.accent,
                    };
                    if let Some(ink) = &g.ink {
                        tx.draw_glyph(pm, ink, 0, base, color);
                    }
                    if mark.strike && !mark.hidden {
                        strike = Some(strike.map_or((g.x, g.x + g.w, color), |(a, b, c)| (a.min(g.x), b.max(g.x + g.w), c)));
                    } else if let Some(s) = strike.take() {
                        strike_line(pm, s, base, l.size, u);
                    }
                }
                if let Some(s) = strike {
                    strike_line(pm, s, base, l.size, u);
                }
            }
            match l.look.lead {
                Lead::Bullet => {
                    let d = (5.0 * u).round();
                    let r = RectF::new((l.lead_x + 5.0 * u).round(), oy + l.top + ((l.row_h - d) / 2.0).round(), d, d);
                    fill_box(pm, r, Radius::all(d / 2.0), colors.dim);
                }
                Lead::Task(done) => {
                    if let Some(b) = l.tick_box(u) {
                        paint_tick(pm, b.offset((0.0, oy)), done, colors, u);
                    }
                }
                _ => {}
            }
            if let Some((p, up)) = caret.filter(|(p, _)| p.line == i) {
                let r = l.row_of(p.byte, up);
                let cw = (1.5 * u).round().max(1.0);
                let ch = (l.size * 1.25).round();
                let x = l.x_at(r, p.byte).round().min(w - cw);
                let cy = oy + l.top + r as f32 * l.row_h + ((l.row_h - ch) / 2.0).round();
                fill_box(pm, RectF::new(x, cy, cw, ch), Radius::default(), colors.accent);
            }
            y += h;
        }
    }
}

fn row_height(size: f32) -> f32 {
    (size * 1.55).round()
}

/// Width of a selected line break.
fn break_width(size: f32) -> f32 {
    (size * 0.35).round()
}

/// `(from, to)` in x of the runs of a row whose mark is `f`.
fn ranges(row: &Row, look: &Look, f: impl Fn(&Mark) -> bool) -> Vec<(f32, f32)> {
    let mut out: Vec<(f32, f32)> = Vec::new();
    for (r, _) in look.spans.iter().filter(|(_, m)| f(m) && !m.hidden) {
        let mut at: Option<(f32, f32)> = None;
        for g in row.glyphs.iter().filter(|g| r.contains(&(g.start as usize))) {
            at = Some(at.map_or((g.x, g.x + g.w), |(a, b)| (a.min(g.x), b.max(g.x + g.w))));
        }
        // Next to the one before it: the same run (its markers).
        match (at, out.last_mut()) {
            (Some((a, b)), Some((_, end))) if (a - *end).abs() < 0.5 => *end = b,
            (Some(at), _) => out.push(at),
            _ => {}
        }
    }
    out
}

fn strike_line(pm: &mut Pixmap, (a, b, c): (f32, f32, Color), base: i32, size: f32, u: f32) {
    let h = u.round().max(1.0);
    fill_box(pm, RectF::new(a.round(), (base as f32 - size * 0.27).round(), (b - a).round(), h), Radius::default(), c);
}

fn paint_tick(pm: &mut Pixmap, b: RectF, done: bool, colors: &AreaColors, u: f32) {
    let radius = 7.0 * u;
    if !done {
        // A ring: the box minus its inside.
        let line = (1.5 * u).round().max(1.0);
        let half = line / 2.0;
        let inner = b.inset(half, half, half, half);
        if let Some(p) = super::paint::rrect(inner, Radius::all(radius - half)) {
            stroke(pm, &p, line, colors.dim);
        }
        return;
    }
    fill_box(pm, b, Radius::all(radius), colors.accent);
    let mut pb = PathBuilder::new();
    let at = |x: f32, y: f32| (b.x + b.w * x, b.y + b.h * y);
    let [(ax, ay), (bx, by), (cx, cy)] = [at(0.28, 0.52), at(0.44, 0.68), at(0.73, 0.35)];
    pb.move_to(ax, ay);
    pb.line_to(bx, by);
    pb.line_to(cx, cy);
    if let Some(p) = pb.finish() {
        stroke(pm, &p, 2.0 * u, colors.on_accent);
    }
}

fn stroke(pm: &mut Pixmap, path: &tiny_skia::Path, width: f32, c: Color) {
    let mut paint = Paint::default();
    paint.set_color_rgba8(c.r, c.g, c.b, c.a);
    paint.anti_alias = true;
    let stroke = Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
    pm.stroke_path(path, &paint, &stroke, Transform::identity(), None);
}

/// Rows of one line.
fn lay(tx: &mut TextEngine, geo: &Geo, text: &str, key: LineKey, caret: Option<usize>) -> Laid {
    // Inside the marker or not is all that matters of where the caret is.
    let mut look = markdown::look(text, key.block, caret);
    let u = geo.unit;
    let size = geo.size
        * match look.level {
            1 => 1.5,
            2 => 1.3,
            3 => 1.15,
            _ => 1.0,
        };
    let size = size.round();
    let row_h = row_height(size);
    let code = key.block != Block::None;
    let font = |m: &Mark| if m.code { Font::Mono } else { Font::Condensed };
    let spec = TextSpec {
        text: "",
        font: if code { Font::Mono } else { Font::Condensed },
        size: if code { mono(size) } else { size },
        weight: if look.level > 0 { FontWeight::Bold } else { FontWeight::Normal },
        wrap: false,
        ellipsize: super::element::Ellipsize::None,
    };
    let (up, down) = tx.ascent(&spec);
    let baseline = ((row_h - up - down) / 2.0 + up).round();
    // cosmic-text would take a stray CR as a line break.
    let shaped = text.replace('\r', " ");
    let runs = |from: usize, to: usize, measure: bool| -> Vec<Run> {
        look.spans
            .iter()
            .filter(|(r, _)| r.start < to && r.end > from)
            .map(|(r, m)| Run {
                range: r.start.max(from) - from..r.end.min(to) - from,
                font: font(m),
                size: if m.code { mono(size) } else { size },
                weight: if m.bold { FontWeight::Bold } else { FontWeight::Normal },
                italic: m.italic,
                hidden: m.hidden && !measure,
            })
            .collect()
    };
    let (mut lead_x, mut body_x) = (0.0, if code { 10.0 * u } else { 0.0 });
    let mut first: Vec<Placed> = Vec::new();
    if look.prefix > 0 {
        for (i, c) in text[..look.indent].bytes().enumerate() {
            let w = if c == b'\t' { 24.0 } else { 6.0 } * u;
            first.push(Placed { start: i as u32, end: i as u32 + 1, x: lead_x, w, rtl: false, ink: None });
            lead_x += w;
        }
        let drawn = |b: u32| look.spans.iter().any(|(r, m)| r.contains(&(b as usize)) && !m.hidden);
        let marker = tx.paragraph(&shaped[look.indent..look.prefix], &runs(look.indent, look.prefix, true), f32::MAX, lead_x);
        for mut g in marker.into_iter().flatten() {
            g.start += look.indent as u32;
            g.end += look.indent as u32;
            if !drawn(g.start) {
                g.ink = None;
            }
            first.push(g);
        }
        let raw = first.last().map_or(lead_x, |g| g.x + g.w);
        let task = text[look.indent..look.prefix].contains('[');
        let min = if task { TICK_TEXT } else if text.starts_with('>') { 14.0 } else { 18.0 };
        body_x = raw.max(lead_x + (min * u).round());
    }
    let width = geo.w - body_x - if code { 10.0 * u } else { 0.0 };
    let mut rows = if look.prefix < text.len() {
        tx.paragraph(&shaped[look.prefix..], &runs(look.prefix, text.len(), false), width, body_x)
    } else {
        vec![Vec::new()]
    };
    for g in rows.iter_mut().flatten() {
        g.start += look.prefix as u32;
        g.end += look.prefix as u32;
    }
    first.append(&mut rows[0]);
    rows[0] = first;
    let starts: Vec<usize> = rows.iter().enumerate().map(|(i, r)| if i == 0 { 0 } else { r.iter().map(|g| g.start).min().unwrap_or(0) as usize }).collect();
    let rows = rows
        .into_iter()
        .enumerate()
        .map(|(i, glyphs)| Row { start: starts[i], end: starts.get(i + 1).copied().unwrap_or(text.len()), glyphs })
        .collect();
    if code {
        look.lead = Lead::None;
    }
    let (top, foot) = match look.lead {
        // With one row it is as tall as what is clicked of it.
        Lead::Task(_) => {
            let air = ((TICK_HIT * u).round() - row_h).max(0.0);
            ((air / 2.0).floor(), (air / 2.0).ceil() + (TICK_SEAM * u).round())
        }
        _ if look.level > 0 && !key.first => ((geo.size * 0.5).round(), 0.0),
        _ => (0.0, 0.0),
    };
    Laid { key, look, rows, top, foot, row_h, baseline, size, lead_x, body_x }
}

/// The mono face runs wider and taller than the text's.
fn mono(size: f32) -> f32 {
    (size * 0.92).round()
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f32 = 300.0;
    const H: f32 = 120.0;

    struct Bench {
        tx: TextEngine,
        area: Area,
    }

    impl Bench {
        fn new(text: &str) -> Self {
            let mut b = Self { tx: TextEngine::new(), area: Area::new(text) };
            b.layout();
            b
        }
        fn layout(&mut self) -> (f32, f32) {
            self.area.layout(&mut self.tx, &Inherit { font: Font::Condensed, size: 15.0, ..Default::default() }, 1.0, W, H, true)
        }
        fn go(&mut self, to: Motion) -> Pos {
            self.area.run(&mut self.tx, Cmd::Move(to, false));
            self.layout();
            self.area.edit.caret
        }
        /// Where the caret is drawn: x and y in the view.
        fn caret(&mut self) -> (f32, f32) {
            let (p, up) = (self.area.edit.caret, self.area.edit.upstream);
            let above: f32 = (self.area.top..p.line).map(|i| self.area.laid(&mut self.tx, i).height()).sum();
            let off = self.area.off;
            let l = self.area.laid(&mut self.tx, p.line);
            let row = l.row_of(p.byte, up);
            (l.x_at(row, p.byte), above - off + l.top + row as f32 * l.row_h)
        }
    }

    #[test]
    fn marks_go_around_a_word_and_the_second_press_leaves_them() {
        let run = |text: &str, at: usize, does: &[Cmd]| {
            let mut b = Bench::new(text);
            b.area.edit.select(pos(0, at), pos(0, at));
            for cmd in does {
                b.area.run(&mut b.tx, cmd.clone());
            }
            let (e, c) = (&b.area.edit, b.area.edit.caret.byte);
            let line = &e.lines[0].text;
            format!("{}|{}", &line[..c], &line[c..])
        };
        let type_ = |t: &str| Cmd::Insert(t.into());
        for mark in ["**", "*", "~~", "`"] {
            // Written as in any editor: on, the word, off.
            let on = Cmd::Wrap(mark);
            assert_eq!(run("a ", 2, &[on.clone(), type_("b"), on.clone(), type_(" c")]), format!("a {mark}b{mark} c|"));
            assert_eq!(run("a ", 2, &[on.clone(), on.clone()]), "a |", "{mark}: nothing written");
            assert_eq!(run("a word", 3, std::slice::from_ref(&on)), format!("a {mark}word|{mark}"));
        }
        assert_eq!(run("a **word** b", 6, &[Cmd::Wrap("**")]), "a word| b");
        assert_eq!(run("see ", 4, &[Cmd::Link, type_("docs")]), "see [docs|]()");
        assert_eq!(run("https://a.mx", 0, &[Cmd::SelectAll, Cmd::Link]), "[|](https://a.mx)");
        assert_eq!(run("docs", 0, &[Cmd::SelectAll, Cmd::Link]), "[docs](|)");
        assert_eq!(run("", 0, &[Cmd::Link, type_("a"), Cmd::Link, type_("b"), Cmd::Link, type_(" c")]), "[a](b) c|");
    }

    /// The space after a piece of code is one: its box ends where its letters do.
    #[test]
    fn the_box_of_code_leaves_the_spaces_around_it() {
        let red = Color::hex(0xff0000);
        for text in ["see `sleep 10` and go", "`a` b", "it is (`ls`)", "x `W`"] {
            // (The caret is in another line, or the marks would be seen.)
            let mut b = Bench::new(&format!("{text}\nand"));
            b.area.edit.select(pos(1, 0), pos(1, 0));
            b.layout();
            let colors = AreaColors { code: red, dim: Color::TRANSPARENT, accent: Color::TRANSPARENT, on_accent: Color::TRANSPARENT, selection: Color::TRANSPARENT, bar: [Color::TRANSPARENT; 2] };
            let mut pm = Pixmap::new(W as u32, H as u32).unwrap();
            b.area.paint(&mut b.tx, Color::TRANSPARENT, &colors, false, &mut pm);
            let l = b.area.laid(&mut b.tx, 0);
            let y = (l.top + l.row_h / 2.0) as usize;
            let row = &pm.data()[y * W as usize * 4..][..W as usize * 4];
            let full: Vec<usize> = row.chunks_exact(4).enumerate().filter(|(_, p)| p[3] == 255).map(|(x, _)| x).collect();
            let (from, to) = (full[0] as f32, full[full.len() - 1] as f32 + 1.0);
            let ink = |c: &str| text.find(c).unwrap() as u32;
            let (open, close) = (ink("`"), text.rfind('`').unwrap() as u32);
            let of = |g: &&Placed| g.start > open && g.start < close;
            let first = l.rows[0].glyphs.iter().filter(of).map(|g| g.x).fold(f32::MAX, f32::min);
            let last = l.rows[0].glyphs.iter().filter(of).map(|g| g.x + g.w).fold(0.0, f32::max);
            assert!((from - first).abs() <= 0.5 && (to - last).abs() <= 0.5, "{text}: {from}..{to}, its letters {first}..{last}");
        }
    }

    #[test]
    fn rows_wrap_and_the_caret_walks_them() {
        let text = "Una línea bastante larga que no cabe en un solo renglón de trescientos píxeles, ni en dos";
        let mut b = Bench::new(&format!("{text}\ncorta"));
        let rows = b.area.laid(&mut b.tx, 0).rows.len();
        assert!(rows >= 2, "{rows}");
        // End of the first row stays on it; again goes nowhere.
        let end = b.go(Motion::RowEnd);
        assert!(b.area.edit.upstream && end.byte < text.len());
        assert_eq!(b.caret().1, 0.0);
        assert_eq!(b.go(Motion::Home), pos(0, 0));
        // Down by rows, then to the short line, and back to the same column.
        b.area.edit.go(pos(0, 20), false);
        let x = b.caret().0;
        for _ in 0..rows {
            b.go(Motion::Down);
        }
        assert_eq!(b.area.edit.caret, pos(1, 5));
        for _ in 0..rows {
            b.go(Motion::Up);
        }
        assert!((b.caret().0 - x).abs() < 4.0, "{} {x}", b.caret().0);
        assert_eq!(b.go(Motion::Up), pos(0, 0));
        assert_eq!(b.go(Motion::End), pos(1, 5));
        assert_eq!(b.go(Motion::Down), pos(1, 5));
    }

    #[test]
    fn every_position_is_where_a_click_puts_it() {
        let text = "a **negrita** y `código`\n- [ ] tarea con ñ\n# Título 😀\n\tcon tab";
        let mut b = Bench::new(text);
        // Unfocused markers are hidden; the lines with the caret show them.
        for line in 0..4 {
            b.area.edit.go(pos(line, 0), false);
            b.layout();
            let len = b.area.edit.lines[line].text.len();
            let from = b.area.laid(&mut b.tx, line).look.prefix;
            let mut p = pos(line, from);
            while p.byte < len {
                b.area.edit.go(p, false);
                b.layout();
                let (x, y) = b.caret();
                let (q, _) = b.area.hit(&mut b.tx, x, y + 10.0);
                assert_eq!(q, p, "{:?}", &b.area.edit.lines[line].text[..p.byte]);
                p = b.area.edit.right_of(p);
            }
        }
    }

    #[test]
    fn the_caret_stays_in_view() {
        let text: String = (0..4000).map(|i| format!("línea {i}\n")).collect();
        let mut b = Bench::new(&text);
        let (max, at) = b.layout();
        assert!(max > 80_000.0 && at == 0.0, "{max}");
        for to in [Motion::End, Motion::PageUp, Motion::PageUp, Motion::Up, Motion::Start, Motion::PageDown, Motion::PageDown, Motion::PageDown, Motion::Down] {
            b.go(to);
            let y = b.caret().1;
            assert!((0.0..=H - 23.0).contains(&y), "{to:?} {y}");
        }
        assert_eq!(b.area.edit.caret.line, 13);
        // Only what is near the view stays laid out.
        b.go(Motion::End);
        assert!(b.area.edit.lines.iter().filter(|l| l.laid.is_some()).count() <= 2 * KEEP);
        let (max, at) = b.layout();
        assert_eq!(max, at);
        // The wheel moves the view and not the caret, up to the ends.
        let caret = b.area.edit.caret;
        b.area.wheel(&mut b.tx, -48.0);
        let (_, up) = b.layout();
        assert_eq!((b.area.edit.caret, at - up), (caret, 48.0));
        b.area.wheel(&mut b.tx, 1e6);
        assert_eq!(b.layout().1, b.layout().0);
        b.area.wheel(&mut b.tx, -1e9);
        assert_eq!(b.layout().1, 0.0);
    }

    #[test]
    fn a_click_ticks_a_task() {
        let mut b = Bench::new("uno\n- [ ] dos");
        let caret = b.area.edit.caret;
        // All of its square, from the padding at its left.
        let (top, box_x) = (23.0, TICK_AT + TICK / 2.0);
        for (dx, dy, done) in [(0.0, 0.0, "x"), (-22.0, -22.0, " "), (22.0, 22.0, "x"), (0.0, 0.0, " ")] {
            assert!(b.area.press(&mut b.tx, box_x + dx, top + TICK_HIT / 2.0 + dy, 1, false), "{dx} {dy}");
            assert_eq!((b.area.text(), b.area.edit.caret), (format!("uno\n- [{done}] dos"), caret));
            assert!(!b.area.is_dragging());
        }
        // On its text it is a click like any other.
        assert!(!b.area.press(&mut b.tx, 48.0, 46.0, 1, false));
        assert_eq!(b.area.edit.caret.line, 1);
        b.area.release();
    }

    /// The next one is as far as in any list, and a long one grows by its rows.
    #[test]
    fn a_task_is_as_tall_as_what_is_clicked() {
        let mut b = Bench::new("- [ ] una\n- [x] una tarea bastante larga que no cabe en un solo renglón de trescientos\ntexto");
        let tall = |b: &mut Bench, i: usize| b.area.laid(&mut b.tx, i).height();
        assert_eq!((tall(&mut b, 0), tall(&mut b, 2)), (48.0, 23.0));
        assert_eq!(tall(&mut b, 1), 48.0 + 23.0 * (b.area.laid(&mut b.tx, 1).rows.len() - 1) as f32);
    }

    #[test]
    fn scrolls_while_a_selection_is_dragged_out() {
        let text: String = (0..50).map(|i| format!("línea {i}\n")).collect();
        let mut b = Bench::new(&text);
        b.area.press(&mut b.tx, 0.0, 5.0, 1, false);
        for _ in 0..40 {
            assert!(b.area.drag(&mut b.tx, 10.0, H + 30.0));
            b.layout();
        }
        assert!(b.area.edit.caret.line > 15, "{:?}", b.area.edit.caret);
        assert_eq!(b.area.edit.anchor, pos(0, 0));
        assert!(!b.area.drag(&mut b.tx, 10.0, 50.0));
    }

    #[test]
    #[ignore = "timing: --ignored --nocapture"]
    fn bench_typing_in_a_long_text() {
        let text: String = (0..10_000).map(|i| format!("- [ ] una **línea** número {i} con `código` y algo más de texto\n")).collect();
        let mut b = Bench::new(&text);
        b.go(Motion::End);
        for _ in 0..5000 {
            b.area.run(&mut b.tx, Cmd::Move(Motion::Up, false));
        }
        b.layout();
        let mut pm = Pixmap::new(W as u32, H as u32).unwrap();
        let colors = AreaColors { dim: Color::hex(0), accent: Color::hex(0), on_accent: Color::hex(0), code: Color::hex(0), selection: Color::hex(0), bar: [Color::hex(0); 2] };
        let t = std::time::Instant::now();
        for _ in 0..200 {
            b.area.run(&mut b.tx, Cmd::Insert("a".into()));
            b.layout();
            pm.data_mut().fill(0);
            b.area.paint(&mut b.tx, Color::hex(0), &colors, true, &mut pm);
        }
        println!("per key: {:?}", t.elapsed() / 200);
    }

    /// Anything pasted, any command and clicks everywhere, in any size.
    #[test]
    fn nothing_done_to_it_breaks_it() {
        use Motion as M;
        const ALL: &[M] = &[M::Left, M::Right, M::WordLeft, M::WordRight, M::Up, M::Down, M::Home, M::RowEnd, M::PageUp, M::PageDown, M::Start, M::End];
        let c = Color::hex(0x808080);
        let colors = AreaColors { dim: c, accent: c, on_accent: c, code: c, selection: c, bar: [c, c] };
        let mut r = crate::garbage::Rng::new(21);
        for _ in 0..12 {
            let mut b = Bench::new(&format!("# T\n- [ ] a **b**\n{}", crate::garbage::text(&mut r)));
            for _ in 0..120 {
                let cmd = match r.below(16) {
                    0..=4 => Cmd::Move(*r.pick(ALL), r.one_in(2)),
                    5 => Cmd::Erase { back: r.one_in(2), word: r.one_in(2) },
                    6 | 7 => Cmd::Insert((*r.pick(crate::garbage::TEXTS)).into()),
                    8 => Cmd::Enter,
                    9 => Cmd::Tab,
                    10 => Cmd::Untab,
                    11 => Cmd::Wrap(*r.pick(&["**", "`"])),
                    12 => Cmd::Tick,
                    13 => Cmd::Undo,
                    14 => Cmd::Redo,
                    _ => Cmd::Cut,
                };
                b.area.run(&mut b.tx, cmd);
                let size = |r: &mut crate::garbage::Rng| *r.pick(&[0.0, 1.0, 30.0, 300.0]);
                let (w, h) = (size(&mut r), size(&mut r));
                b.area.layout(&mut b.tx, &Inherit { font: Font::Condensed, size: 15.0, ..Default::default() }, 1.25, w, h, r.one_in(2));
                let mut at = || *r.pick(&[-900.0, 0.0, 7.5, 80.0, 290.0, 90_000.0]);
                let (x, y, x2, y2) = (at(), at(), at(), at());
                match r.below(4) {
                    0 => {
                        b.area.press(&mut b.tx, x, y, r.below(4) as u32, r.one_in(2));
                        b.area.drag(&mut b.tx, x2, y2);
                        b.area.release();
                    }
                    1 => b.area.wheel(&mut b.tx, y),
                    _ => {}
                }
                if r.one_in(6) {
                    b.area.paint(&mut b.tx, c, &colors, true, &mut Pixmap::new(300, 60).unwrap());
                }
            }
        }
    }
}
