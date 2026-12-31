//! Quick notes: the list with its search on the left, the open note on the
//! right. Notes save themselves (`services::notes`).

use std::ops::Range;
use std::sync::Arc;

use super::super::{Msg, State};
use super::kit::{self as k, g};
use super::list::{self, List, Shape};
use super::pieces::{self as p, size, Is, Over};
use super::Act as N;
use crate::services::notes::{self as svc, Id, Note};
use crate::settings::{self as cfg, tr};
use crate::ui::{self, tween, Align, AreaColors, AreaRef, Chord, Color, Edges, Element, Font, FontWeight, KeyPress, Radius, Screen, ScrollDir};

const SEARCH: &str = "notch/notes";
const TITLE: &str = "notch/notes/title";
const BODY: &str = "notch/notes/body";
const SAVE: &str = "notch/notes/save";
const FORGET: &str = "notch/notes/undo";

/// Without typing for this long, what changed is saved.
const SAVE_MS: u64 = 600;
pub const UNDO_MS: u64 = 7000;
/// Notes whose caret and undo history stay while the bar runs.
const RECENT: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Row {
    Note(Id),
    /// Make a note named like the query.
    Create,
}

struct Open {
    id: Id,
    area: AreaRef,
    title: String,
    /// The title was typed since it was last saved.
    retitled: bool,
    /// Never had a title: it takes its first line.
    draft: bool,
    dirty: bool,
    /// The text the service has.
    base: Arc<str>,
}

#[derive(Default)]
pub struct Model {
    query: String,
    notes: Vec<Note>,
    rows: Vec<Row>,
    list: List,
    open: Option<Open>,
    recent: Vec<(Id, AreaRef)>,
    /// Title of the note just deleted, and whether it can come back.
    deleted: String,
    can_undo: bool,
}

#[derive(Clone, Debug)]
pub enum Act {
    Row(usize),
    Wheel(ScrollDir),
    New,
    Title(String),
    /// Enter in the title.
    Titled,
    /// The text changed.
    Edited,
    Pin,
    Delete,
    Undelete,
}

fn msg(a: Act) -> Msg {
    Msg::Notch(N::Notes(a))
}

pub fn size(_st: &State, _screen: Screen) -> (f32, f32) {
    list::split_size()
}

/// The rows, in what the search leaves of the page.
fn shape() -> Shape {
    let head = ui::whole(size::MAIN) + ui::whole(size::BETWEEN);
    Shape { row: size::MAIN, gap: size::ROWS, view: list::split_size().1 - head - list::card_of(0.0) }
}

// ----------------------------------------------------------------- model

impl Model {
    fn note(&self, id: Id) -> Option<&Note> {
        self.notes.iter().find(|n| n.id == id)
    }

    /// The notes in order, and the rows of the query.
    fn refresh(&mut self) {
        self.notes = svc::list();
        self.notes.sort_by(|a, b| (b.pinned, b.modified).cmp(&(a.pinned, a.modified)).then_with(|| a.title.cmp(&b.title)));
        self.filter();
        // The open note keeps the highlight wherever it went.
        if let Some(i) = self.open.as_ref().and_then(|o| self.rows.iter().position(|r| *r == Row::Note(o.id))) {
            self.list.select(i, self.rows.len(), shape());
        }
    }

    fn filter(&mut self) {
        self.rows = rows(&self.notes, &self.query);
        self.list.select(self.list.sel, self.rows.len(), shape());
    }

    /// Row `i`, with its note in the editor.
    fn select(&mut self, i: usize) {
        self.list.select(i, self.rows.len(), shape());
        match self.rows.get(self.list.sel) {
            Some(Row::Note(id)) => self.show(*id),
            _ => self.leave(),
        }
    }

    fn show(&mut self, id: Id) {
        if self.open.as_ref().is_none_or(|o| o.id != id) {
            self.leave();
            let Some((title, base)) = self.note(id).map(|n| (n.title.clone(), n.text.clone())) else { return };
            let kept = self.recent.iter().position(|r| r.0 == id).map(|i| self.recent.remove(i).1);
            let area = kept.unwrap_or_else(|| AreaRef::new(&base));
            let mut a = area.lock();
            if a.text() != *base {
                a.reload(&base);
            }
            drop(a);
            self.open = Some(Open { id, area, title, retitled: false, draft: false, dirty: false, base });
        }
        // Where the query is, selected.
        let Some(o) = &self.open else { return };
        let words = svc::words(&self.query);
        let mut a = o.area.lock();
        let hit = words.iter().find_map(|w| a.edit.lines.iter().enumerate().find_map(|(i, l)| Some((i, svc::find(&l.text, w)?))));
        if let Some((line, r)) = hit {
            a.show(line, r);
        } else {
            // It is in its name, or nowhere: what an earlier letter selected goes.
            a.edit.deselect();
        }
    }

    /// Save what the open note has pending.
    fn save(&mut self) {
        let Some(o) = &mut self.open else { return };
        if std::mem::take(&mut o.dirty) {
            let text = o.area.lock().text();
            if *text != *o.base {
                if !svc::write(o.id, &text, o.base.clone()) {
                    // Deleted by someone else meanwhile: what is here stays.
                    let n = svc::create(&o.title);
                    o.id = n.id;
                    svc::write(n.id, &text, "".into());
                }
                o.base = text.into();
            }
        }
        if o.retitled && !o.title.trim().is_empty() {
            o.retitled = false;
            o.draft = false;
            svc::rename(o.id, &o.title);
        }
        self.sync();
    }

    /// Take the saved note as the service has it, without moving its row.
    fn sync(&mut self) {
        let Some(o) = &self.open else { return };
        if let (Some(now), Some(n)) = (svc::get(o.id), self.notes.iter_mut().find(|n| n.id == o.id)) {
            *n = now;
        }
    }

    /// Save and put away the open note; one left empty goes.
    fn leave(&mut self) {
        self.save();
        let Some(mut o) = self.open.take() else { return };
        if o.title.trim().is_empty() {
            o.title = first_line(&o.area);
            if !o.title.is_empty() {
                svc::rename(o.id, &o.title);
            } else if o.draft {
                svc::discard(o.id);
                self.notes.retain(|n| n.id != o.id);
                self.filter();
                return;
            }
        }
        if let (Some(now), Some(n)) = (svc::get(o.id), self.notes.iter_mut().find(|n| n.id == o.id)) {
            *n = now;
        }
        o.area.lock().edit.deselect();
        self.recent.retain(|r| r.0 != o.id);
        self.recent.push((o.id, o.area));
        if self.recent.len() > RECENT {
            self.recent.remove(0);
        }
    }

    /// A new note in the editor; without a title it is a draft.
    fn create(&mut self, title: &str) {
        self.leave();
        let n = svc::create(title);
        let id = n.id;
        if !title.trim().is_empty() {
            svc::write(id, "", "".into());
        }
        self.query.clear();
        self.open = Some(Open {
            id,
            area: AreaRef::new(""),
            title: if title.trim().is_empty() { String::new() } else { n.title },
            retitled: false,
            draft: title.trim().is_empty(),
            dirty: false,
            base: "".into(),
        });
        self.refresh();
    }

    fn set_query(&mut self, q: String) {
        self.query = q;
        self.filter();
        self.select(0);
    }
}

/// The first line with something, without its Markdown marks.
fn first_line(area: &AreaRef) -> String {
    let a = area.lock();
    a.edit.lines.iter().map(|l| plain(&l.text)).find(|t| !t.is_empty()).map(|t| t.chars().take(60).collect()).unwrap_or_default()
}

/// A line as it reads, without its marks.
fn plain(line: &str) -> String {
    let t = line.trim().trim_start_matches(['#', '>']).trim_start();
    let t = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).unwrap_or(t);
    let t = ["[ ] ", "[x] ", "[X] "].iter().find_map(|m| t.strip_prefix(m)).unwrap_or(t);
    if t.starts_with("```") || t.starts_with("---") { String::new() } else { t.replace("~~", "").replace(['*', '`'], "").trim().into() }
}

/// Rows of a query: every word in the title or the text, titles first.
fn rows(notes: &[Note], query: &str) -> Vec<Row> {
    let words = svc::words(query);
    if words.is_empty() {
        return notes.iter().map(|n| Row::Note(n.id)).collect();
    }
    let mut hits: Vec<(u8, Id)> = notes
        .iter()
        .filter_map(|n| {
            let found: Vec<_> = words.iter().map(|w| svc::find(&n.title, w)).collect();
            if found.iter().all(Option::is_some) {
                return Some((u8::from(found[0].as_ref().is_some_and(|r| r.start > 0)), n.id));
            }
            let all = words.iter().zip(&found).all(|(w, t)| t.is_some() || svc::find(&n.text, w).is_some());
            all.then_some((2, n.id))
        })
        .collect();
    hits.sort_by_key(|h| h.0);
    let mut out: Vec<Row> = hits.into_iter().map(|h| Row::Note(h.1)).collect();
    let same = |a: &str, b: &str| a.chars().flat_map(char::to_lowercase).eq(b.chars().flat_map(char::to_lowercase));
    if !notes.iter().any(|n| same(&n.title, &svc::file_name(query))) {
        out.push(Row::Create);
    }
    out
}

/// What a row says of the text: around the first word found, or its start
/// without the `title` the row already has.
fn snippet(note: &Note, title: &str, words: &[Vec<char>]) -> (String, Option<Range<usize>>) {
    let hit = words.iter().find_map(|w| {
        note.text.lines().find_map(|l| {
            let l = plain(l);
            svc::find(&l, w).map(|r| (l, r))
        })
    });
    if let Some((line, r)) = hit {
        // A few characters before it, from the start of a word.
        let from = line[..r.start].char_indices().rev().nth(16).map_or(0, |(i, _)| i);
        let from = if from == 0 { 0 } else { line[from..r.start].find(' ').map_or(from, |i| from + i + 1) };
        let head = if from > 0 { "…" } else { "" };
        let text: String = head.chars().chain(line[from..].chars().take(120)).collect();
        let shift = |b: usize| b - from + head.len();
        let r = shift(r.start)..shift(r.end).min(text.len());
        return (text, Some(r));
    }
    // Not Obsidian's properties.
    let text = note.text.strip_prefix("---\n").and_then(|t| t.split_once("\n---\n")).map_or(&*note.text, |t| t.1);
    let mut out = String::new();
    for l in text.lines().map(plain).filter(|l| !l.is_empty() && l != title) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(l.chars().take(100));
        if out.len() > 100 {
            break;
        }
    }
    (out, None)
}

/// When it changed, as short as it can be told.
fn when(ms: u64, now: chrono::DateTime<chrono::Local>) -> String {
    use chrono::{Datelike, TimeZone};
    let Some(t) = chrono::Local.timestamp_millis_opt(ms as i64).single() else { return String::new() };
    let days = (now.date_naive() - t.date_naive()).num_days();
    let fmt = match days {
        ..=0 if cfg::with(|s| s.clock_shows_12h(false)) => "%-I:%M %p",
        ..=0 => "%H:%M",
        1 => return tr("ayer", "yesterday").into(),
        2..=6 => "%a",
        _ if t.year() == now.year() => crate::i18n::short_date(),
        _ => crate::i18n::short_date_and_year(),
    };
    cfg::format_clock(fmt, &t).unwrap_or_default()
}

// ---------------------------------------------------------------- events

pub fn opened(st: &mut State) -> Vec<Msg> {
    let m = &mut st.notch.notes;
    svc::open();
    tween::forget("notch/notes");
    m.query.clear();
    m.can_undo = false;
    let last = m.recent.last().map(|r| r.0);
    m.refresh();
    let i = m.rows.iter().position(|r| Some(*r) == last.map(Row::Note)).unwrap_or(0);
    m.select(i);
    vec![Msg::Focus(SEARCH, false)]
}

pub fn closed(st: &mut State) -> Vec<Msg> {
    st.notch.notes.leave();
    svc::close();
    vec![Msg::Disarm(SAVE), Msg::Disarm(FORGET)]
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    let m = &mut st.notch.notes;
    match act {
        Act::Row(i) => {
            if m.rows.get(i) == Some(&Row::Create) {
                return create(m);
            }
            m.select(i);
            return enter(m);
        }
        Act::Wheel(dir) => m.list.wheel(dir, m.rows.len(), shape()),
        Act::New => {
            // What was typed in the search names it.
            if m.rows.contains(&Row::Create) {
                return create(m);
            }
            m.create("");
            return vec![Msg::Focus(BODY, false)];
        }
        Act::Title(t) => {
            if let Some(o) = &mut m.open {
                (o.title, o.retitled) = (t, true);
                return vec![Msg::Arm(SAVE, SAVE_MS)];
            }
        }
        Act::Titled => {
            m.save();
            // It may have got another: taken, or not good for a file.
            let title = m.open.as_ref().and_then(|o| m.note(o.id)).map(|n| n.title.clone());
            if let (Some(o), Some(title)) = (m.open.as_mut().filter(|o| !o.draft), title) {
                o.title = title;
            }
            return enter(m);
        }
        Act::Edited => {
            if let Some(o) = &mut m.open {
                o.dirty = true;
                return vec![Msg::Arm(SAVE, SAVE_MS)];
            }
        }
        Act::Pin => {
            let Some(o) = &m.open else { return Vec::new() };
            let on = m.note(o.id).is_some_and(|n| n.pinned);
            svc::pin(o.id, !on);
            m.refresh();
        }
        Act::Delete => {
            let Some(id) = m.open.as_ref().map(|o| o.id) else { return Vec::new() };
            let i = m.list.sel;
            m.leave();
            m.recent.retain(|r| r.0 != id);
            // An empty draft is gone already.
            if let Some(n) = svc::get(id) {
                m.deleted = n.title;
                m.can_undo = true;
                svc::delete(id);
            }
            m.refresh();
            m.select(i);
            return vec![Msg::Focus(SEARCH, false), Msg::Arm(FORGET, UNDO_MS)];
        }
        Act::Undelete => {
            if std::mem::take(&mut m.can_undo) {
                if let Some(n) = svc::undelete() {
                    m.leave();
                    m.refresh();
                    if let Some(i) = m.rows.iter().position(|r| *r == Row::Note(n.id)) {
                        m.select(i);
                    }
                }
            }
        }
    }
    Vec::new()
}

/// A note named like the query.
fn create(m: &mut Model) -> Vec<Msg> {
    let title = std::mem::take(&mut m.query);
    m.create(&title);
    vec![Msg::Focus(BODY, false)]
}

/// To the text of the open note.
fn enter(m: &mut Model) -> Vec<Msg> {
    let Some(o) = &m.open else { return Vec::new() };
    // What the search selected would go with the first key.
    o.area.lock().edit.deselect();
    vec![Msg::Focus(BODY, false)]
}

/// Keys the focused field had no use for: those of the search and the
/// title are in `chord`.
pub fn key(_st: &mut State, _key: &KeyPress) -> Option<Vec<Msg>> {
    None
}

pub fn chord(st: &mut State, c: Chord) -> Option<Vec<Msg>> {
    const PAGE_UP: u32 = 0xff55;
    const PAGE_DOWN: u32 = 0xff56;
    let m = &mut st.notch.notes;
    let editing = matches!(c.field, Some(TITLE | BODY));
    if c.ctrl('n') {
        return Some(update(st, Act::New));
    }
    if c.ctrl('f') {
        return Some(vec![Msg::Focus(SEARCH, true)]);
    }
    // Ctrl+Shift+P.
    if c.mods & 0x4d == 0x05 && matches!(c.sym, 0x50 | 0x70) {
        return Some(update(st, Act::Pin));
    }
    if c.sym == Chord::F2 && m.open.is_some() {
        return Some(vec![Msg::Focus(TITLE, true)]);
    }
    if *c.key == KeyPress::Escape {
        if editing {
            return Some(vec![Msg::Focus(SEARCH, false)]);
        }
        if !m.query.is_empty() {
            m.set_query(String::new());
            return Some(Vec::new());
        }
        return None;
    }
    if c.field == Some(TITLE) {
        return matches!(c.key, KeyPress::Down | KeyPress::Tab).then(|| update(st, Act::Titled));
    }
    if editing {
        return None;
    }
    let page = shape().page() as isize;
    let by = match (c.key, c.sym) {
        (KeyPress::Up, _) => -1,
        (KeyPress::Down, _) => 1,
        (_, PAGE_UP) => -page,
        (_, PAGE_DOWN) => page,
        (KeyPress::Tab, _) => return Some(enter(m)),
        (_, Chord::DELETE) if m.query.is_empty() => return Some(update(st, Act::Delete)),
        _ if c.ctrl('z') && m.can_undo && m.query.is_empty() => return Some(update(st, Act::Undelete)),
        _ => return None,
    };
    let to = m.list.moved(by, m.rows.len());
    m.select(to);
    Some(Vec::new())
}

pub fn typed(st: &mut State, text: String) -> Vec<Msg> {
    st.notch.notes.set_query(text);
    Vec::new()
}

pub fn submit(st: &mut State) -> Vec<Msg> {
    let m = &mut st.notch.notes;
    match m.rows.get(m.list.sel) {
        Some(Row::Create) => create(m),
        Some(Row::Note(_)) => enter(m),
        None => update(st, Act::New),
    }
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    if name != "notes" || super::page(st) != Some(super::Page::Notes) {
        return Vec::new();
    }
    let m = &mut st.notch.notes;
    m.refresh();
    match &mut m.open {
        None => {
            // First reading of the folder: nothing was typed yet.
            let i = m.list.sel;
            m.select(i);
        }
        Some(o) => match m.notes.iter().find(|n| n.id == o.id) {
            Some(n) => {
                if n.text != o.base && !o.dirty {
                    o.area.lock().reload(&n.text);
                    o.base = n.text.clone();
                }
                if !o.retitled && !o.draft {
                    o.title = n.title.clone();
                }
            }
            None if !o.dirty => {
                m.open = None;
                let i = m.list.sel;
                m.select(i);
            }
            None => {}
        },
    }
    Vec::new()
}

pub fn timer(st: &mut State, id: &'static str) -> Vec<Msg> {
    let m = &mut st.notch.notes;
    match id {
        SAVE => m.save(),
        FORGET => m.can_undo = false,
        _ => {}
    }
    Vec::new()
}

// ------------------------------------------------------------------ view

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    let m = &st.notch.notes;
    let new = list::beside(p::button(Over::Window, Is::Plain, g::PLUS, msg(Act::New))).tooltip(tr("Nota nueva", "New note"));
    let head = ui::row(vec![list::field(SEARCH, &m.query, g::MAGNIFIER).expand(true), new]).spacing(size::BETWEEN);
    let right = match &m.open {
        Some(o) => editor(m, o),
        // Like the clipboard when it has nothing.
        None if m.rows.is_empty() && m.query.is_empty() => k::empty(k::ic::NOTES, tr("Sin notas", "No notes")),
        None => k::empty(k::ic::NOTES, ""),
    };
    let right = k::of("notch/notes/page", m.open.as_ref().map(|o| o.id), right);
    list::split(vec![head, notes(m).expand(true)], p::card(size::CARD_AIR, 0.0, vec![right.expand(true)]))
}

fn notes(m: &Model) -> Element<Msg> {
    // The note just deleted takes the foot of the list for a while.
    let foot = tween::value("notch/notes/foot", if m.can_undo { 1.0 } else { 0.0 }, k::MS);
    let all = shape();
    let shape = Shape { view: all.view - foot * (ui::whole(size::MAIN) + ui::whole(size::BETWEEN)), ..all };
    let words = svc::words(&m.query);
    let now = chrono::Local::now();
    let rows = m.list.view("notch/notes", m.rows.len(), shape, k::accent(), |d| msg(Act::Wheel(d)), |i, cover| row(m, i, cover, &words, now));
    let mut col = vec![list::card(rows).with(|s| s.height = Some(list::card_of(shape.view)))];
    if foot > 0.0 {
        col.push(gone(&m.deleted));
    }
    // What does not fit yet stays under the edge.
    ui::scroll("notch/notes/col", ui::column(col).spacing(size::BETWEEN)).on_scroll(|d| msg(Act::Wheel(d)))
}

/// The note that was just deleted, and what brings it back.
fn gone(title: &str) -> Element<Msg> {
    let says = k::label(title, size::NAME, FontWeight::Normal).valign(Align::Center).expand(true);
    let name = ui::row(vec![p::dimmed(k::glyph(g::TRASH, size::ROW_ICON)), says]).spacing(size::CHANNEL).with(|s| {
        s.height = Some(size::MAIN);
        s.padding = Edges::vh(0.0, size::ALONE);
        s.fill(k::groove(k::pane()));
    });
    let undo = p::cell(Over::Window, Is::Plain, size::MAIN, g::UNDO, msg(Act::Undelete)).tooltip(tr("Deshacer", "Undo"));
    let corners = |out: f32, seam: f32| (Radius { tl: out, bl: out, tr: seam, br: seam }, Radius { tl: seam, bl: seam, tr: out, br: out });
    let (first, last) = corners(size::CARD_R, size::SEAM_R);
    ui::row(vec![name.expand(true).with(|s| s.radius = first), undo.with(|s| s.radius = last)]).spacing(size::SEAM)
}

fn row(m: &Model, i: usize, cover: f32, words: &[Vec<char>], now: chrono::DateTime<chrono::Local>) -> Element<Msg> {
    let line2 = |e| list::second(e, cover);
    let (title, sub, icon) = match m.rows[i] {
        Row::Create => {
            let title = list::name(m.query.trim());
            (title, line2(k::label(tr("Nota nueva", "New note"), size::SMALL, FontWeight::Normal)), Some(g::PLUS))
        }
        Row::Note(id) => {
            let Some(n) = m.note(id) else { return ui::spacer() };
            let open = m.open.as_ref().filter(|o| o.id == id);
            let title = match open {
                Some(o) if o.title.trim().is_empty() => Some(first_line(&o.area)).filter(|t| !t.is_empty()).unwrap_or_else(untitled),
                Some(o) => o.title.clone(),
                None => n.title.clone(),
            };
            let hit = words.iter().find_map(|w| svc::find(&title, w));
            let (text, at) = snippet(n, &title, words);
            let time = line2(k::label(when(n.modified, now), size::SMALL, FontWeight::Normal));
            let mut sub = vec![time];
            if !text.is_empty() {
                sub.push(line2(list::marked(&text, at, size::SMALL, FontWeight::Normal, cover)).expand(true));
            }
            (list::marked(&title, hit, size::NAME, FontWeight::Bold, cover), ui::row(sub).spacing(8.0), n.pinned.then_some(g::PUSH_PIN))
        }
    };
    let mut cols = vec![list::says(title, Some(sub))];
    if let Some(icon) = icon {
        cols.push(line2(k::glyph(icon, 16.0)));
    }
    list::boxed(list::row(cols), cover, msg(Act::Row(i)))
}

fn untitled() -> String {
    tr("Sin título", "Untitled").into()
}

fn editor(m: &Model, o: &Open) -> Element<Msg> {
    let pinned = m.note(o.id).is_some_and(|n| n.pinned);
    let title = ui::input(TITLE, &o.title, tr("Sin título", "Untitled"), |t| msg(Act::Title(t)), Some(msg(Act::Titled)))
        .with(|s| {
            s.font = Some(Font::Condensed);
            s.font_size = Some(21.0);
            s.font_weight = Some(FontWeight::Bold);
            s.color = Some(k::text());
            s.margin.left = size::GAP;
        })
        .valign(Align::Center)
        .expand(true);
    let pin = list::pin(&format!("notch/notes/pin-{}", o.id), pinned, msg(Act::Pin));
    let trash = p::lesser(Over::Card, g::TRASH, msg(Act::Delete)).tooltip(tr("Eliminar", "Delete"));
    let head = ui::row(vec![title, pin, trash]).spacing(size::BETWEEN).with(|s| s.height = Some(size::MAIN));
    let colors = AreaColors {
        dim: p::dim(),
        accent: k::accent(),
        on_accent: k::on_accent(),
        code: k::common(),
        selection: k::accent().alpha(0.32),
        bar: [Color::TRANSPARENT, p::dots()],
    };
    let body = ui::text_area(BODY, &o.area, colors, msg(Act::Edited)).with(|s| {
        s.font_size = Some(16.0);
        s.color = Some(k::text());
        s.padding = Edges { top: size::GAP, left: size::GAP, right: size::GAP, bottom: 0.0 };
    });
    ui::column(vec![head, body]).spacing(size::SEAM)
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::{Page, NOTCH};
    use super::*;
    use crate::services::notes::TestDir;
    use crate::ui::KeyPress as K;

    fn page() -> State {
        let mut st = super::super::super::ShellApp::new().st;
        st.open.insert(NOTCH);
        st.notch.page = Some(Page::Notes);
        opened(&mut st);
        st
    }
    fn press(st: &mut State, field: &str, key: K, sym: u32, mods: u16) -> Option<Vec<Msg>> {
        chord(st, Chord { key: &key, sym, mods, field: Some(field), end: true })
    }
    fn write(st: &mut State, text: &str) {
        let area = st.notch.notes.open.as_ref().unwrap().area.clone();
        area.lock().edit.insert(text);
        update(st, Act::Edited);
    }
    fn titles(st: &State) -> Vec<String> {
        let m = &st.notch.notes;
        let name = |r: &Row| match r {
            Row::Note(id) => m.note(*id).unwrap().title.clone(),
            Row::Create => "+".into(),
        };
        m.rows.iter().map(name).collect()
    }
    fn open(st: &State) -> &Open {
        st.notch.notes.open.as_ref().expect("a note is open")
    }

    #[test]
    fn write_save_search_and_delete() {
        let d = TestDir::new("page");
        let mut st = page();
        assert!(titles(&st).is_empty());
        // Enter with a new name makes it, with its file.
        typed(&mut st, "Compras".into());
        assert_eq!(titles(&st), ["+"]);
        submit(&mut st);
        write(&mut st, "- [ ] café\n");
        timer(&mut st, SAVE);
        d.sync();
        assert_eq!(d.get("Compras.md").unwrap(), "- [ ] café\n");
        // A draft takes its first line when it is left.
        press(&mut st, BODY, K::Down, 0x6e, 0x04);
        assert!(open(&st).draft);
        write(&mut st, "# Ideas para el blog\nnada");
        press(&mut st, BODY, K::Escape, 0, 0);
        typed(&mut st, "cafe".into());
        d.sync();
        assert_eq!(d.names(), ["Compras.md", "Ideas para el blog.md"]);
        // Found by its text; the name is free, so it can also be made.
        assert_eq!((titles(&st), open(&st).title.as_str()), (vec!["Compras".to_owned(), "+".into()], "Compras"));
        assert_eq!(open(&st).area.lock().edit.selected().as_deref(), Some("café"));
        // More letters that are only in its name: nothing of the text is left selected.
        for (query, there) in [("c", Some("c")), ("compras", None), ("cafe", Some("café"))] {
            typed(&mut st, query.into());
            assert_eq!(open(&st).area.lock().edit.selected().as_deref(), there, "{query}");
        }
        // Going in to write does not leave it selected.
        submit(&mut st);
        assert_eq!(open(&st).area.lock().edit.selected(), None);
        // Escape: the query, then the notch.
        assert!(press(&mut st, SEARCH, K::Escape, 0, 0).is_some());
        assert_eq!(titles(&st).len(), 2);
        assert!(press(&mut st, SEARCH, K::Escape, 0, 0).is_none());
        // A deleted draft is called what it says.
        update(&mut st, Act::New);
        write(&mut st, "Algo\nmás");
        update(&mut st, Act::Delete);
        assert_eq!(st.notch.notes.deleted, "Algo");
        // Delete and back.
        let gone = open(&st).title.clone();
        press(&mut st, SEARCH, K::Other, Chord::DELETE, 0);
        d.sync();
        assert_eq!(d.names().len(), 1);
        press(&mut st, SEARCH, K::Other, 0x7a, 0x04);
        d.sync();
        assert_eq!((d.names().len(), open(&st).title.clone()), (2, gone));
        // An empty draft leaves nothing.
        update(&mut st, Act::New);
        assert_eq!(titles(&st).len(), 3);
        closed(&mut st);
        d.sync();
        assert_eq!((d.names().len(), svc::list().len()), (2, 2));
    }

    #[test]
    fn renaming_and_changes_from_outside() {
        let d = TestDir::new("page2");
        d.put("Uno.md", "a");
        d.load();
        let mut st = page();
        update(&mut st, Act::Title("Dos".into()));
        update(&mut st, Act::Titled);
        d.sync();
        assert_eq!(d.names(), ["Dos.md"]);
        update(&mut st, Act::Title("a/b".into()));
        update(&mut st, Act::Titled);
        assert_eq!(open(&st).title, "a-b");
        update(&mut st, Act::Title("Dos".into()));
        update(&mut st, Act::Titled);
        d.sync();
        d.put("Dos.md", "desde fuera");
        d.load();
        topic(&mut st, "notes");
        assert_eq!(open(&st).area.lock().text(), "desde fuera");
        // With something half written, that stays, and the other apart.
        write(&mut st, "yo ");
        d.put("Dos.md", "otra vez");
        d.load();
        topic(&mut st, "notes");
        timer(&mut st, SAVE);
        d.sync();
        assert!(d.get("Dos.md").unwrap().contains("yo "));
        assert_eq!(d.names().len(), 2);
        topic(&mut st, "notes");
        assert_eq!((titles(&st).len(), open(&st).title.as_str()), (2, "Dos"));
        // Deleted outside with something half written: it is made again.
        write(&mut st, "más");
        std::fs::remove_file(std::env::temp_dir().join(format!("nosbar-notes-{}-page2/Dos.md", std::process::id()))).unwrap();
        d.load();
        topic(&mut st, "notes");
        timer(&mut st, SAVE);
        d.sync();
        assert!(d.get("Dos.md").unwrap().contains("más"));
    }

    #[test]
    fn rows_of_a_query() {
        let note = |id, title: &str, text: &str| Note { id, title: title.into(), text: text.into(), modified: 0, pinned: false };
        let l = [note(1, "Red", "nave en el puerto"), note(2, "El Puerto", ""), note(3, "Puertos", "x")];
        assert_eq!(rows(&l, "puerto"), [Row::Note(3), Row::Note(2), Row::Note(1), Row::Create]);
        assert_eq!(rows(&l, "PUERTOS "), [Row::Note(3)]);
        assert_eq!(rows(&l, "red nave"), [Row::Note(1), Row::Create]);
        assert_eq!(rows(&l, "zz"), [Row::Create]);
        let words = svc::words("puerto");
        assert_eq!(snippet(&l[0], &l[0].title, &words), ("nave en el puerto".into(), Some(11..17)));
        let long = note(4, "", "# Título\n- una línea con muchísimas palabras antes del puerto y después");
        let (t, at) = snippet(&long, &long.title, &words);
        assert!(t.starts_with('…') && &t[at.unwrap()] == "puerto", "{t}");
        assert_eq!(snippet(&long, &long.title, &[]).0, "Título una línea con muchísimas palabras antes del puerto y después");
        // An untitled note shows its first line as the title: not twice.
        assert_eq!(snippet(&long, "Título", &[]).0, "una línea con muchísimas palabras antes del puerto y después");
        let vault = note(5, "", "---\ntags: x\n---\nhola **tú**");
        assert_eq!(snippet(&vault, &vault.title, &[]).0, "hola tú");
        assert_eq!(plain("- [x] hecho"), "hecho");
        assert_eq!(plain("```rust"), "");
    }

    /// PNGs of the page: `NOSBAR_SHOTS=<dir>`, with `--ignored`.
    #[test]
    #[ignore]
    fn shots() {
        let Some(out) = std::env::var_os("NOSBAR_SHOTS").map(std::path::PathBuf::from) else { return };
        let d = TestDir::new("shots");
        d.put("Viaje a la playa.md", "# Viaje a la playa\n\nYa están los **boletos** en `viaje.pdf`, falta *reservar* el hotel.\n\n- [x] Pedir los días\n- [x] Revisar la tienda de campaña\n- [ ] Comprar el bloqueador\n- [ ] Copiar las fotos a `/media/usb`\n\n## Horarios\n\n1. `09:30` sale el camión de la central\n2. `14:00` ya se puede entrar al cuarto\n\n```\nrsync -a fotos/ copia/fotos\n```\n\n> El hotel guarda las maletas.\n\n- Comida\n  - Fruta y agua\n");
        d.put("Compras.md", "- [ ] Café\n- [ ] Tortillas\n- [x] Leche");
        d.put("Ideas para el blog.md", "Una entrada sobre el viaje, con las fotos del hotel.");
        d.put("Horario.md", "Lunes natación, martes descanso");
        d.put("Comandos de Arch.md", "`pacman -Qdt` para ver huérfanos");
        d.put("Libros.md", "Moby-Dick\nDon Quijote de la Mancha");
        d.put("Regalos.md", "Una bufanda");
        let l = d.load();
        svc::pin(l.iter().find(|n| n.title.starts_with("Viaje")).unwrap().id, true);
        let mut st = page();
        ui::transition::set_motion(ui::transition::Motion::Off);
        let light = std::env::var_os("NOSBAR_LIGHT").is_some();
        if light {
            crate::theme::set(crate::theme::Theme::Light);
        }
        let shot = |st: &State, name: &str| {
            let e = super::super::frame::view(st, Screen { width: 1000, height: 480 });
            let e = ui::column(vec![e]).with(|s| s.background = Some(Color::hex(if light { 0xc8ccd4 } else { 0x3a3f4a })));
            let name = format!("{name}-{}.png", if light { "light" } else { "dark" });
            ui::render_to_png_scaled(e, 1000, 480, ui::scale::Scale::new(1.5), None, &out.join(name)).unwrap();
        };
        shot(&st, "notes");
        typed(&mut st, "hotel".into());
        shot(&st, "notes-search");
        typed(&mut st, "nada de esto".into());
        shot(&st, "notes-create");
        typed(&mut st, "".into());
        st.notch.notes.select(3);
        update(&mut st, Act::Delete);
        shot(&st, "notes-undo");
    }

    #[test]
    fn any_note_has_its_row() {
        let mut r = crate::garbage::Rng::new(3);
        for i in 0..1500 {
            let text = [crate::garbage::text(&mut r), "é palabra\n".into(), crate::garbage::text(&mut r)].concat();
            let note = Note { id: 1, title: text.chars().take(9).collect(), text: text.as_str().into(), modified: 0, pinned: false };
            // Looked for by a piece of itself, or by anything.
            let from = text.char_indices().map(|(i, _)| i).nth(r.below(text.chars().count())).unwrap_or(0);
            let query: String = if i % 2 == 0 { text[from..].chars().take(5).collect() } else { crate::garbage::text(&mut r) };
            let (shown, hit) = snippet(&note, &note.title, &svc::words(&query));
            assert!(hit.is_none_or(|h| shown.get(h).is_some()), "{query:?} in {text:.80?}");
            rows(std::slice::from_ref(&note), &query);
            svc::file_name(&text);
        }
    }

    /// Its states for `pages_glass`.
    pub fn in_glass() -> Vec<(String, super::super::super::ShellApp)> {
        // One for all the times it is asked for: a folder is of one test at a time.
        thread_local!(static DIR: std::cell::OnceCell<&'static TestDir> = const { std::cell::OnceCell::new() });
        let d = DIR.with(|d| *d.get_or_init(|| Box::leak(Box::new(TestDir::new("glass")))));
        d.put("Trip to the beach.md", "# Trip to the beach\n\nThe **tickets** are in `trip.pdf`, the *booking* of the hotel is missing.\n\n- [x] Pack the tent\n- [ ] Book the hotel\n\n> Ask for the spare keys\n\n```js\nwindow.print(() => {});\n```\n\n[map](https://example.com)");
        d.put("Groceries.md", "- [ ] Coffee\n- [ ] Tortillas\n- [x] Milk");
        d.put("Ideas for the blog.md", "A post about the trip.");
        d.put("Books.md", "Moby-Dick");
        let l = d.load();
        svc::pin(l.iter().find(|n| n.title.starts_with("Trip")).unwrap().id, true);
        let app = |f: fn(&mut State)| {
            let mut app = super::super::super::ShellApp::new();
            app.st.open.insert(NOTCH);
            app.st.notch.page = Some(Page::Notes);
            opened(&mut app.st);
            f(&mut app.st);
            app
        };
        vec![
            ("notes-list".into(), app(|_| ())),
            ("notes-note".into(), app(|st| st.notch.notes.select(1))),
            ("notes-search".into(), app(|st| drop(typed(st, "hotel".into())))),
            ("notes-create".into(), app(|st| drop(typed(st, "nothing of this".into())))),
            ("notes-undo".into(), app(|st| {
                st.notch.notes.select(2);
                update(st, Act::Delete);
            })),
        ]
    }
}
