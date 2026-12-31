//! The text of a field being edited: lines, caret, selection and undo. No
//! drawing and no keys; what depends on where rows wrap is in `textarea`.
//!
//! Positions are bytes inside a line, always on a grapheme boundary, so an
//! emoji with modifiers or a letter with combining accents is one step.

use std::collections::VecDeque;

use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

use super::textarea::Laid;

/// Undo steps kept, and the text they may hold.
const UNDO_STEPS: usize = 2000;
const UNDO_BYTES: usize = 8 << 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pos {
    pub line: usize,
    pub byte: usize,
}

pub fn pos(line: usize, byte: usize) -> Pos {
    Pos { line, byte }
}

/// A line without its line break, and its rows once they were needed.
#[derive(Default)]
pub struct Line {
    pub text: String,
    pub(super) laid: Option<Box<Laid>>,
    /// Height it had the last time it was laid out (0: never).
    pub(super) tall: f32,
}

impl Line {
    fn new(text: impl Into<String>) -> Self {
        Self { text: text.into(), laid: None, tall: 0.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
    /// Ends of the row.
    Home,
    RowEnd,
    PageUp,
    PageDown,
    /// Ends of the text.
    Start,
    End,
}

/// What a key asks of a text field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cmd {
    /// `true`: selecting.
    Move(Motion, bool),
    Erase { back: bool, word: bool },
    Insert(String),
    Enter,
    Tab,
    Untab,
    SelectAll,
    Undo,
    Redo,
    Copy,
    Cut,
    Paste,
    /// Marker around the selection or the word (`**`).
    Wrap(&'static str),
    /// A Markdown link of the selection.
    Link,
    /// Tick the task of the caret's line.
    Tick,
}

/// What a run of undo steps joins with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Join {
    Typing,
    Erasing,
    Never,
}

struct Step {
    at: Pos,
    old: String,
    new: String,
    /// Caret and anchor before.
    before: (Pos, Pos),
    after: (Pos, Pos),
    join: Join,
    /// Undone together with the step before it.
    chained: bool,
}

pub struct Edit {
    pub lines: Vec<Line>,
    pub caret: Pos,
    /// The other end of the selection (the caret's place without one).
    pub anchor: Pos,
    /// At a soft wrap the caret shows at the end of the upper row.
    pub upstream: bool,
    /// Column Up and Down keep, in pixels.
    pub goal: Option<f32>,
    undo: VecDeque<Step>,
    redo: Vec<Step>,
    undo_bytes: usize,
    /// The next edit may join the last undo step.
    joining: bool,
    /// The next recorded step belongs to the last one.
    chain: bool,
    /// Changes with the text.
    rev: u64,
    crlf: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Space,
    Word,
    Punct,
}

fn class(g: &str) -> Class {
    match g.chars().next() {
        Some(c) if c.is_whitespace() => Class::Space,
        Some(c) if c.is_alphanumeric() || c == '_' => Class::Word,
        _ => Class::Punct,
    }
}

/// Grapheme boundary before `byte` (0 stays).
pub fn prev(text: &str, byte: usize) -> usize {
    let mut c = GraphemeCursor::new(byte.min(text.len()), text.len(), true);
    c.prev_boundary(text, 0).ok().flatten().unwrap_or(0)
}

pub fn next(text: &str, byte: usize) -> usize {
    let mut c = GraphemeCursor::new(byte.min(text.len()), text.len(), true);
    c.next_boundary(text, 0).ok().flatten().unwrap_or(text.len())
}

/// `byte` moved back to a grapheme boundary.
fn snap(text: &str, byte: usize) -> usize {
    let mut byte = byte.min(text.len());
    while !text.is_char_boundary(byte) {
        byte -= 1;
    }
    let mut c = GraphemeCursor::new(byte, text.len(), true);
    if c.is_boundary(text, 0) == Ok(true) {
        byte
    } else {
        prev(text, byte)
    }
}

/// Text from outside as the field keeps it: `\n` breaks and no control
/// characters but tabs.
pub fn clean(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    if text.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        text.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect()
    } else {
        text
    }
}

impl Edit {
    pub fn new(text: &str) -> Self {
        let crlf = text.contains("\r\n");
        let lines = if crlf { split(&text.replace("\r\n", "\n")) } else { split(text) };
        Self {
            lines,
            caret: Pos::default(),
            anchor: Pos::default(),
            upstream: false,
            goal: None,
            undo: VecDeque::new(),
            redo: Vec::new(),
            undo_bytes: 0,
            joining: false,
            chain: false,
            rev: 0,
            crlf,
        }
    }

    pub fn text(&self) -> String {
        let sep = if self.crlf { "\r\n" } else { "\n" };
        let mut out = String::with_capacity(self.lines.iter().map(|l| l.text.len() + sep.len()).sum());
        for (i, l) in self.lines.iter().enumerate() {
            if i > 0 {
                out.push_str(sep);
            }
            out.push_str(&l.text);
        }
        out
    }

    pub fn rev(&self) -> u64 {
        self.rev
    }

    pub fn end(&self) -> Pos {
        let line = self.lines.len() - 1;
        pos(line, self.lines[line].text.len())
    }

    pub fn clamp(&self, p: Pos) -> Pos {
        let line = p.line.min(self.lines.len() - 1);
        pos(line, snap(&self.lines[line].text, if p.line > line { usize::MAX } else { p.byte }))
    }

    // ------------------------------------------------------------ selection

    /// The selected range in order, if there is one.
    pub fn selection(&self) -> Option<(Pos, Pos)> {
        (self.caret != self.anchor).then(|| (self.caret.min(self.anchor), self.caret.max(self.anchor)))
    }

    pub fn range(&self, from: Pos, to: Pos) -> String {
        if from.line == to.line {
            return self.lines[from.line].text[from.byte..to.byte].to_owned();
        }
        let mut out = self.lines[from.line].text[from.byte..].to_owned();
        for l in &self.lines[from.line + 1..to.line] {
            out.push('\n');
            out.push_str(&l.text);
        }
        out.push('\n');
        out.push_str(&self.lines[to.line].text[..to.byte]);
        out
    }

    pub fn selected(&self) -> Option<String> {
        self.selection().map(|(a, b)| self.range(a, b))
    }

    /// Put the caret at `p`; `select` keeps the anchor where it is.
    pub fn go(&mut self, p: Pos, select: bool) {
        self.caret = self.clamp(p);
        if !select {
            self.anchor = self.caret;
        }
        self.upstream = false;
        self.goal = None;
        self.joining = false;
    }

    pub fn select(&mut self, from: Pos, to: Pos) {
        self.go(from, false);
        self.go(to, true);
    }

    /// Nothing selected, with the caret where it is.
    pub fn deselect(&mut self) {
        self.go(self.caret, false);
    }

    pub fn select_all(&mut self) {
        self.select(Pos::default(), self.end());
    }

    // ------------------------------------------------------------- movement

    pub fn left_of(&self, p: Pos) -> Pos {
        if p.byte > 0 {
            pos(p.line, prev(&self.lines[p.line].text, p.byte))
        } else if p.line > 0 {
            pos(p.line - 1, self.lines[p.line - 1].text.len())
        } else {
            p
        }
    }

    pub fn right_of(&self, p: Pos) -> Pos {
        let text = &self.lines[p.line].text;
        if p.byte < text.len() {
            pos(p.line, next(text, p.byte))
        } else if p.line + 1 < self.lines.len() {
            pos(p.line + 1, 0)
        } else {
            p
        }
    }

    /// Start of the word at or before `p`; the end of the line before from
    /// the start of one.
    pub fn word_left(&self, p: Pos) -> Pos {
        if p.byte == 0 {
            return self.left_of(p);
        }
        let head = &self.lines[p.line].text[..p.byte];
        let mut at = p.byte;
        let mut kind = Class::Space;
        for (i, g) in head.grapheme_indices(true).rev() {
            let c = class(g);
            if kind == Class::Space {
                kind = c;
            } else if c != kind {
                break;
            }
            at = i;
        }
        pos(p.line, at)
    }

    pub fn word_right(&self, p: Pos) -> Pos {
        let text = &self.lines[p.line].text;
        if p.byte >= text.len() {
            return self.right_of(p);
        }
        let mut kind = Class::Space;
        for (i, g) in text[p.byte..].grapheme_indices(true) {
            let c = class(g);
            if kind == Class::Space {
                kind = c;
            } else if c != kind {
                return pos(p.line, p.byte + i);
            }
        }
        pos(p.line, text.len())
    }

    /// The word (or run of spaces or signs) at `p`: a double click.
    pub fn word_at(&self, p: Pos) -> (Pos, Pos) {
        let text = &self.lines[p.line].text;
        let all: Vec<(usize, Class)> = text.grapheme_indices(true).map(|(i, g)| (i, class(g))).collect();
        let Some(mut i) = all.iter().rposition(|(b, _)| *b <= p.byte) else { return (p, p) };
        // Between a word and a space: the word.
        if p.byte > 0 && i > 0 && all[i].0 == p.byte && all[i].1 == Class::Space {
            i -= 1;
        }
        let kind = all[i].1;
        let from = all[..i].iter().rposition(|(_, c)| *c != kind).map_or(0, |j| all[j + 1].0);
        let to = all[i..].iter().find(|(_, c)| *c != kind).map_or(text.len(), |(b, _)| *b);
        (pos(p.line, from), pos(p.line, to))
    }

    pub fn line_at(&self, p: Pos) -> (Pos, Pos) {
        (pos(p.line, 0), pos(p.line, self.lines[p.line].text.len()))
    }

    // ---------------------------------------------------------------- edits

    /// Run a command that needs no layout. False if it is not one of them
    /// (Up, Enter, the clipboard).
    pub fn apply(&mut self, cmd: &Cmd) -> bool {
        match cmd {
            Cmd::Move(to, select) => {
                let at = match (to, self.selection()) {
                    // Out of a selection by its side.
                    (Motion::Left, Some((a, _))) if !select => a,
                    (Motion::Right, Some((_, b))) if !select => b,
                    (Motion::Left, _) => self.left_of(self.caret),
                    (Motion::Right, _) => self.right_of(self.caret),
                    (Motion::WordLeft, _) => self.word_left(self.caret),
                    (Motion::WordRight, _) => self.word_right(self.caret),
                    (Motion::Start, _) => Pos::default(),
                    (Motion::End, _) => self.end(),
                    _ => return false,
                };
                self.go(at, *select);
            }
            Cmd::Erase { back, word } => self.erase(*back, *word),
            Cmd::Insert(t) => self.insert(t),
            Cmd::SelectAll => self.select_all(),
            Cmd::Undo => {
                self.undo();
            }
            Cmd::Redo => {
                self.redo();
            }
            _ => return false,
        }
        true
    }

    /// Swap `from..to` for `new` in the lines; where it ends.
    fn splice(&mut self, from: Pos, to: Pos, new: &str) -> Pos {
        self.rev += 1;
        if from.line == to.line && !new.contains('\n') {
            let l = &mut self.lines[from.line];
            l.text.replace_range(from.byte..to.byte, new);
            l.laid = None;
            return pos(from.line, from.byte + new.len());
        }
        let tail = self.lines[to.line].text[to.byte..].to_owned();
        let mut first = std::mem::take(&mut self.lines[from.line].text);
        first.truncate(from.byte);
        let mut fresh: Vec<Line> = new.split('\n').map(Line::new).collect();
        fresh[0].text.insert_str(0, &first);
        let last = fresh.len() - 1;
        let end = pos(from.line + last, fresh[last].text.len());
        fresh[last].text.push_str(&tail);
        self.lines.splice(from.line..=to.line, fresh);
        end
    }

    /// Swap `from..to` for `new` (already clean), remembering how to undo it.
    /// The caret ends after it.
    pub fn replace(&mut self, from: Pos, to: Pos, new: &str) {
        self.change(from, to, new, Join::Never);
    }

    fn change(&mut self, from: Pos, to: Pos, new: &str, join: Join) {
        let old = self.range(from, to);
        if old == new {
            self.go(to, false);
            return;
        }
        let before = (self.caret, self.anchor);
        let end = self.splice(from, to, new);
        let joining = std::mem::take(&mut self.joining);
        self.go(end, false);
        self.redo.clear();
        self.undo_bytes += old.len() + new.len();
        let chained = std::mem::take(&mut self.chain);
        match self.undo.back_mut() {
            // Letter after letter: one step per word.
            Some(s)
                if joining
                    && join == Join::Typing
                    && s.join == join
                    && old.is_empty()
                    && s.after.0 == from
                    && !(s.new.ends_with(char::is_whitespace) && !new.starts_with(char::is_whitespace)) =>
            {
                s.new.push_str(new);
                s.after = (end, end);
            }
            Some(s) if joining && join == Join::Erasing && s.join == join && s.at == to => {
                s.old.insert_str(0, &old);
                s.at = from;
                s.after = (end, end);
            }
            Some(s) if joining && join == Join::Erasing && s.join == join && s.at == from => {
                s.old.push_str(&old);
                s.after = (end, end);
            }
            _ => self.undo.push_back(Step { at: from, old, new: new.to_owned(), before, after: (end, end), join, chained }),
        }
        self.joining = join != Join::Never;
        while self.undo.len() > UNDO_STEPS || (self.undo_bytes > UNDO_BYTES && self.undo.len() > 1) {
            if let Some(s) = self.undo.pop_front() {
                self.undo_bytes -= s.old.len() + s.new.len();
            }
        }
    }

    /// Several `replace` undone at once.
    pub fn group(&mut self, f: impl FnOnce(&mut Self)) {
        let mark = self.undo.len();
        f(self);
        for s in self.undo.iter_mut().skip(mark + 1) {
            s.chained = true;
        }
    }

    /// Typed or pasted text over the selection.
    pub fn insert(&mut self, text: &str) {
        let (from, to) = self.selection().unwrap_or((self.caret, self.caret));
        let typed = from == to && text != "\n" && next(text, 0) == text.len();
        self.change(from, to, text, if typed { Join::Typing } else { Join::Never });
    }

    /// Backspace and Delete, of a character or up to a word's end.
    pub fn erase(&mut self, back: bool, word: bool) {
        let (from, to, join) = match self.selection() {
            Some((a, b)) => (a, b, Join::Never),
            None => {
                let p = self.caret;
                let q = match (back, word) {
                    (true, false) => self.left_of(p),
                    (true, true) => self.word_left(p),
                    (false, false) => self.right_of(p),
                    (false, true) => self.word_right(p),
                };
                (p.min(q), p.max(q), if word { Join::Never } else { Join::Erasing })
            }
        };
        if from != to {
            self.change(from, to, "", join);
        }
    }

    pub fn undo(&mut self) -> bool {
        let mut any = false;
        while let Some(s) = self.undo.pop_back() {
            self.undo_bytes -= s.old.len() + s.new.len();
            let end = end_of(s.at, &s.new);
            self.splice(s.at, end, &s.old);
            self.go(s.before.1, false);
            self.go(s.before.0, true);
            let chained = s.chained;
            self.redo.push(s);
            any = true;
            if !chained {
                break;
            }
        }
        any
    }

    pub fn redo(&mut self) -> bool {
        let mut any = false;
        while let Some(s) = self.redo.pop() {
            let end = end_of(s.at, &s.old);
            self.splice(s.at, end, &s.new);
            self.go(s.after.1, false);
            self.go(s.after.0, true);
            self.undo_bytes += s.old.len() + s.new.len();
            self.undo.push_back(s);
            any = true;
            if !self.redo.last().is_some_and(|s| s.chained) {
                break;
            }
        }
        any
    }

    /// The text changed somewhere else (the file on disk): only what is
    /// different changes, so the caret stays on what it was on, and undo
    /// brings the old one back.
    pub fn reload(&mut self, text: &str) {
        self.crlf = text.contains("\r\n");
        let new = if self.crlf { text.replace("\r\n", "\n") } else { text.to_owned() };
        let new: Vec<&str> = new.split('\n').collect();
        let same = |a: &Line, b: &&str| a.text == **b;
        let head = self.lines.iter().zip(&new).take_while(|(a, b)| same(a, b)).count();
        if head == self.lines.len() && head == new.len() {
            return;
        }
        let room = self.lines.len().min(new.len()) - head;
        let tail = self.lines.iter().rev().zip(new.iter().rev()).take(room).take_while(|(a, b)| same(a, b)).count();
        let (old_end, new_end) = (self.lines.len() - tail, new.len() - tail);
        // Whole lines, with the break that goes with them.
        let (from, to, body) = if head < old_end && head < new_end {
            (pos(head, 0), pos(old_end - 1, self.lines[old_end - 1].text.len()), new[head..new_end].join("\n"))
        } else if tail > 0 {
            let body: String = new[head..new_end].iter().flat_map(|l| [*l, "\n"]).collect();
            (pos(head, 0), pos(old_end, 0), body)
        } else {
            let at = pos(head - 1, self.lines[head - 1].text.len());
            let body: String = new[head..new_end].iter().flat_map(|l| ["\n", *l]).collect();
            (at, self.end(), body)
        };
        let moved = |p: Pos| {
            if p <= from {
                p
            } else if p.line >= old_end {
                pos(p.line - old_end + new_end, p.byte)
            } else {
                pos(p.line.min(new_end.max(1) - 1), p.byte)
            }
        };
        let (caret, anchor) = (moved(self.caret), moved(self.anchor));
        self.replace(from, to, &body);
        self.go(anchor, false);
        self.go(caret, true);
    }
}

fn split(text: &str) -> Vec<Line> {
    text.split('\n').map(Line::new).collect()
}

/// Where `text` ends when it starts at `at`.
fn end_of(at: Pos, text: &str) -> Pos {
    match text.rfind('\n') {
        Some(i) => pos(at.line + text.matches('\n').count(), text.len() - i - 1),
        None => pos(at.line, at.byte + text.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(e: &mut Edit, text: &str) {
        for c in text.chars() {
            e.insert(&c.to_string());
        }
    }

    #[test]
    fn typing_breaking_and_joining_lines() {
        let mut e = Edit::new("");
        typed(&mut e, "hola");
        e.insert("\n");
        typed(&mut e, "ñandú 😀");
        assert_eq!(e.text(), "hola\nñandú 😀");
        assert_eq!(e.caret, e.end());
        e.go(pos(1, 0), false);
        e.erase(true, false);
        assert_eq!(e.text(), "holañandú 😀");
        assert_eq!(e.caret, pos(0, 4));
        e.erase(false, false);
        assert_eq!(e.text(), "holaandú 😀");
        // A selection over several lines goes away at once.
        let mut e = Edit::new("uno\ndos\ntres\ncuatro");
        e.select(pos(0, 1), pos(2, 2));
        assert_eq!(e.selected().unwrap(), "no\ndos\ntr");
        e.insert("X\nY");
        assert_eq!(e.text(), "uX\nYes\ncuatro");
        assert_eq!(e.caret, pos(1, 1));
        e.undo();
        assert_eq!(e.text(), "uno\ndos\ntres\ncuatro");
        assert_eq!(e.selected().unwrap(), "no\ndos\ntr");
    }

    #[test]
    fn graphemes_are_one_step() {
        // A family, a flag, e + combining acute, a skin tone.
        for g in ["👨‍👩‍👧", "🇲🇽", "e\u{301}", "👍🏽", "ñ"] {
            let mut e = Edit::new(&format!("a{g}b"));
            e.go(pos(0, 1), false);
            e.go(e.right_of(e.caret), false);
            assert_eq!(e.caret, pos(0, 1 + g.len()), "{g}");
            assert_eq!(e.left_of(e.caret), pos(0, 1), "{g}");
            e.erase(true, false);
            assert_eq!(e.text(), "ab", "{g}");
            // Never in the middle of one.
            let e = Edit::new(g);
            for b in 1..g.len() {
                assert_eq!(e.clamp(pos(0, b)), pos(0, 0), "{g} {b}");
            }
        }
    }

    #[test]
    fn words() {
        let e = Edit::new("nmap -sV  10.0.0.1/24, año_nuevo\nfin");
        let mut p = Pos::default();
        let mut stops = Vec::new();
        while p != e.end() {
            p = e.word_right(p);
            stops.push(e.range(Pos::default(), p));
        }
        assert_eq!(stops[..3], ["nmap", "nmap -", "nmap -sV"]);
        assert_eq!(stops[stops.len() - 3..], ["nmap -sV  10.0.0.1/24, año_nuevo", "nmap -sV  10.0.0.1/24, año_nuevo\n", "nmap -sV  10.0.0.1/24, año_nuevo\nfin"]);
        assert_eq!(e.word_left(pos(1, 3)), pos(1, 0));
        assert_eq!(e.word_left(pos(1, 0)), pos(0, 33));
        assert_eq!(e.word_left(pos(0, 33)), pos(0, 23));
        // A double click takes the whole word, also from its very end.
        let word = |b| {
            let (a, z) = e.word_at(pos(0, b));
            e.range(a, z)
        };
        assert_eq!([word(0), word(2), word(4), word(6)], ["nmap", "nmap", "nmap", "sV"]);
        assert_eq!(word(9), "  ");
        assert_eq!(Edit::new("").word_at(Pos::default()), (Pos::default(), Pos::default()));
    }

    #[test]
    fn undo_goes_word_by_word_and_redo_comes_back() {
        let mut e = Edit::new("");
        typed(&mut e, "hola qué tal");
        let steps: Vec<String> = std::iter::from_fn(|| e.undo().then(|| e.text())).collect();
        assert_eq!(steps, ["hola qué ", "hola ", ""]);
        while e.redo() {}
        assert_eq!(e.text(), "hola qué tal");
        // Erasing in a row is one step, and a new edit forgets the redo.
        for _ in 0..4 {
            e.erase(true, false);
        }
        assert_eq!(e.text(), "hola qué");
        e.undo();
        assert_eq!(e.text(), "hola qué tal");
        e.go(pos(0, 0), false);
        e.insert("¡");
        assert!(!e.redo());
        // Moving between letters splits them.
        e.go(e.end(), false);
        e.insert("a");
        e.go(e.end(), false);
        e.insert("b");
        e.undo();
        assert_eq!(e.text(), "¡hola qué tala");
        // Several changes made as one.
        e.group(|e| {
            e.replace(pos(0, 0), pos(0, 0), "1");
            e.replace(pos(0, 0), pos(0, 0), "2");
            e.replace(pos(0, 0), pos(0, 0), "3");
        });
        assert_eq!(e.text(), "321¡hola qué tala");
        e.undo();
        assert_eq!(e.text(), "¡hola qué tala");
        e.redo();
        assert_eq!(e.text(), "321¡hola qué tala");
    }

    #[test]
    fn reload_keeps_the_caret_on_its_text() {
        let base = "uno\ndos\ntres\ncuatro";
        for (new, at, want) in [
            ("cero\nuno\ndos\ntres\ncuatro", pos(2, 2), pos(3, 2)),
            ("uno\ntres\ncuatro", pos(2, 2), pos(1, 2)),
            ("uno\ndos\ntres\ncuatro\ncinco", pos(3, 6), pos(3, 6)),
            ("uno\ndos", pos(0, 1), pos(0, 1)),
            ("uno\ndos", pos(3, 1), pos(1, 1)),
            ("uno\nDOS\nDOS\ntres\ncuatro", pos(3, 1), pos(4, 1)),
            ("", pos(3, 1), pos(0, 0)),
            ("x", pos(0, 0), pos(0, 0)),
        ] {
            let mut e = Edit::new(base);
            e.go(at, false);
            e.reload(new);
            assert_eq!(e.text(), new);
            assert_eq!(e.caret, want, "{new:?}");
            e.undo();
            assert_eq!(e.text(), base, "{new:?}");
        }
        let mut e = Edit::new(base);
        let rev = e.rev();
        e.reload(base);
        assert_eq!(e.rev(), rev);
        let mut e = Edit::new("");
        e.reload("a\nb");
        assert_eq!(e.text(), "a\nb");
    }

    #[test]
    fn line_endings_and_control_characters() {
        let mut e = Edit::new("a\r\nb");
        e.go(e.end(), false);
        e.insert("\n");
        assert_eq!(e.text(), "a\r\nb\r\n");
        assert_eq!(clean("a\r\nb\rc\t\u{1b}[0m\0"), "a\nb\nc\t[0m");
    }

    /// Random edits against a plain string, and all the way back.
    #[test]
    fn random_edits_match_a_plain_string() {
        let mut seed = 7u64;
        let mut rnd = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        let offset = |e: &Edit, p: Pos| e.lines[..p.line].iter().map(|l| l.text.len() + 1).sum::<usize>() + p.byte;
        let start = "uno\n\ndós 😀\n- [ ] tres";
        let mut e = Edit::new(start);
        let mut plain = start.to_owned();
        for _ in 0..UNDO_STEPS {
            let any = |e: &Edit, r: &mut dyn FnMut(usize) -> usize| {
                let line = r(e.lines.len());
                e.clamp(pos(line, r(e.lines[line].text.len() + 1)))
            };
            let (a, b) = (any(&e, &mut rnd), any(&e, &mut rnd));
            let (a, b) = if rnd(3) == 0 { (a.min(b), a.max(b)) } else { (a, a) };
            let new = ["", "x", "é", "\n", "a\nb", "😀", "\n\n"][rnd(7)];
            plain.replace_range(offset(&e, a)..offset(&e, b), new);
            e.select(a, b);
            e.insert(new);
            assert_eq!(e.text(), plain);
        }
        while e.undo() {}
        assert_eq!(e.text(), start);
        while e.redo() {}
        assert_eq!(e.text(), plain);
    }
}
