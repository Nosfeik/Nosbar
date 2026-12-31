//! Clipboard history: list on the left, preview on the right.

use std::sync::Arc;

use serde_json::Value;
use tiny_skia::Pixmap;

use super::super::{Msg, State};
use super::kit::{self as k, vbool, vnum, vstr};
use super::pieces::{self as p, size, Is, Over as On};
use super::{list, Act as Notch, Page, NOTCH};
use crate::services::clipboard::content::{color_values, Tone};
use crate::services::clipboard::detail::{self, Body, File, Line, Picture};
use crate::services::clipboard::{self, Filter};
use crate::settings::{self as cfg, tr};
use crate::theme;
use crate::ui::{
    self, Align, Chord, Color, Edges, Element, Ellipsize, Font, FontWeight, KeyPress, Pointer, PointerPhase, Radius,
    Screen, ScrollDir, Transition,
};

const FIELD: &str = "notch/clipboard";
const NAME: &str = "notch/clipboard/name";
/// Relative times grow old, and the trash forgets it was pressed once.
const T_NOW: &str = "notch/clipboard/now";
const T_CLEAR: &str = "notch/clipboard/clear";
/// The pointer stopped on its way to the preview.
const T_REST: &str = "notch/clipboard/rest";
const REST_MS: u64 = 120;

const VISIBLE: usize = list::SEEN;
/// The square at the start of a row.
const TILE: f32 = list::SQUARE;
const TILE_R: f32 = size::FACE_R;
/// How wide the preview is.
const PREVIEW: f32 = list::DETAIL - 2.0 * size::CARD_AIR;
const MS: u32 = 160;

mod g {
    pub use super::k::g::*;
    pub const OPEN: &str = "\u{e5de}";
    pub const CODE: &str = "\u{e1be}";
    pub const LINK_SIMPLE: &str = "\u{e2e6}";
    pub const FILE: &str = "\u{e230}";
    pub const FILES: &str = "\u{e710}";
    pub const FOLDER: &str = "\u{e24a}";
    pub const FILE_X: &str = "\u{e23c}";
    pub const IMAGE_BROKEN: &str = "\u{e7a8}";
    pub const PENCIL: &str = "\u{e3b4}";
}

/// What takes the place of the selected row.
#[derive(Default, PartialEq)]
enum Over {
    #[default]
    Nothing,
    /// Its actions, after a right click.
    Actions,
    /// The field for its name.
    Name(String),
}

#[derive(Default)]
pub struct Model {
    query: String,
    filter: Filter,
    /// The selected row and its entry.
    sel: usize,
    id: u64,
    /// First row on screen.
    top: usize,
    /// The arrows or the pointer chose the row: it stays on its entry when
    /// the list changes. Otherwise it goes to the latest copy.
    chosen: bool,
    /// Where the pointer rests. The page opens under it: only moving it
    /// from there selects.
    pointer: Option<(f32, f32)>,
    /// The row on screen under a pointer that goes to the preview.
    passing: Option<usize>,
    pressed: Option<u64>,
    over: Over,
    /// The trash was pressed once.
    clearing: bool,
}

#[derive(Clone, Debug)]
pub enum Act {
    Point(Pointer),
    Filter(Filter),
    Copy,
    CopyText(String),
    Open,
    Pin,
    Delete,
    Clear,
    Rename,
    Name(String),
    /// Save the name, or leave it as it was.
    Named(bool),
}

fn act(a: Act) -> Msg {
    Msg::Notch(Notch::Clipboard(a))
}

pub fn size(_st: &State, _screen: Screen) -> (f32, f32) {
    list::split_size()
}

// ---------------------------------------------------------------- state

fn items(st: &State) -> &[Value] {
    k::items(&st.topic("clipboard")["items"])
}
fn id_of(item: &Value) -> u64 {
    item["id"].as_u64().unwrap_or(0)
}
fn selected(st: &State) -> Option<&Value> {
    items(st).get(st.notch.clipboard.sel)
}
fn is_open(st: &State) -> bool {
    super::page(st) == Some(Page::Clipboard)
}
fn moves() -> Msg {
    Msg::Motion(NOTCH, Transition::fade().through().ms(MS))
}

/// Put the selection on row `i`, in view, and ask for its preview.
fn select(st: &mut State, i: usize) {
    let len = items(st).len();
    let i = i.min(len.saturating_sub(1));
    let id = items(st).get(i).map_or(0, id_of);
    let m = &mut st.notch.clipboard;
    m.top = m.top.clamp((i + 1).saturating_sub(VISIBLE), i).min(len.saturating_sub(VISIBLE));
    m.sel = i;
    if m.id != id {
        m.id = id;
        m.over = Over::Nothing;
        detail::show(Some(id).filter(|id| *id != 0));
    }
}

/// The row of the latest copy: pinned ones go before it.
fn latest(st: &State) -> usize {
    if !st.notch.clipboard.query.is_empty() {
        return 0;
    }
    items(st).iter().position(|i| !vbool(i, "pinned")).filter(|i| *i < VISIBLE).unwrap_or(0)
}

fn run(st: &State, verb: &str) -> Vec<Msg> {
    match selected(st) {
        Some(i) => vec![Msg::Run(vec!["clipboard".into(), verb.into(), id_of(i).to_string()])],
        None => Vec::new(),
    }
}
fn run_and_close(st: &State, verb: &str) -> Vec<Msg> {
    let mut out = run(st, verb);
    if !out.is_empty() {
        out.push(Msg::Close(NOTCH));
    }
    out
}

fn step(st: &mut State, by: isize) -> Vec<Msg> {
    let to = st.notch.clipboard.sel.saturating_add_signed(by);
    st.notch.clipboard.chosen = true;
    select(st, to);
    vec![moves()]
}

fn set_filter(st: &mut State, f: Filter) -> Vec<Msg> {
    let m = &mut st.notch.clipboard;
    m.filter = f;
    m.chosen = false;
    clipboard::search(&m.query, f);
    vec![moves()]
}

pub fn opened(st: &mut State) -> Vec<Msg> {
    st.notch.clipboard = Model::default();
    let i = latest(st);
    select(st, i);
    vec![Msg::Arm(T_NOW, 30_000)]
}

pub fn closed(st: &mut State) -> Vec<Msg> {
    let m = std::mem::take(&mut st.notch.clipboard);
    if !m.query.is_empty() || m.filter != Filter::All {
        clipboard::search("", Filter::All);
    }
    detail::show(None);
    vec![Msg::Disarm(T_NOW), Msg::Disarm(T_CLEAR), Msg::Disarm(T_REST)]
}

pub fn update(st: &mut State, a: Act) -> Vec<Msg> {
    match a {
        Act::Point(p) => point(st, p),
        Act::Filter(f) => {
            // The one that is on turns off.
            let f = if st.notch.clipboard.filter == f { Filter::All } else { f };
            set_filter(st, f)
        }
        Act::Copy => run_and_close(st, "copy"),
        Act::CopyText(t) => {
            vec![Msg::Run(vec!["clipboard".into(), "copy-text".into(), t]), Msg::Close(NOTCH)]
        }
        Act::Open => run_and_close(st, "open"),
        Act::Pin => {
            st.notch.clipboard.chosen = true;
            st.notch.clipboard.over = Over::Nothing;
            run(st, "pin")
        }
        Act::Delete => {
            st.notch.clipboard.chosen = true;
            run(st, "delete")
        }
        Act::Clear if !clearable(st) => Vec::new(),
        Act::Clear => {
            let sure = std::mem::replace(&mut st.notch.clipboard.clearing, true);
            if !sure {
                return vec![moves(), Msg::Arm(T_CLEAR, 3000)];
            }
            st.notch.clipboard.clearing = false;
            st.notch.clipboard.chosen = false;
            vec![Msg::Disarm(T_CLEAR), Msg::Run(vec!["clipboard".into(), "clear".into()])]
        }
        Act::Rename => {
            let Some(item) = selected(st) else { return Vec::new() };
            let name = vstr(item, "name").to_owned();
            st.notch.clipboard.chosen = true;
            st.notch.clipboard.over = Over::Name(name);
            vec![moves(), Msg::Focus(NAME, true)]
        }
        Act::Name(t) => {
            if let Over::Name(name) = &mut st.notch.clipboard.over {
                *name = t;
            }
            Vec::new()
        }
        Act::Named(keep) => {
            let mut out = vec![moves(), Msg::Focus(FIELD, false)];
            if let (Over::Name(name), true) = (std::mem::take(&mut st.notch.clipboard.over), keep) {
                let id = st.notch.clipboard.id.to_string();
                out.push(Msg::Run(vec!["clipboard".into(), "name".into(), id, name]));
            }
            out
        }
    }
}

/// There is something "delete all" would take: pinned entries stay.
fn clearable(st: &State) -> bool {
    items(st).iter().any(|i| !vbool(i, "pinned"))
}

/// The pointer over the list, which is one surface: hovering selects, a
/// click pastes and the wheel scrolls under it. What is between two rows is
/// of the one above.
fn point(st: &mut State, p: Pointer) -> Vec<Msg> {
    let at = |st: &State| {
        let row = p.y / p.h.max(1.0) * list::tall(VISIBLE) / list::step();
        let i = st.notch.clipboard.top + row.max(0.0) as usize;
        (p.y >= 0.0 && p.y < p.h && i < items(st).len()).then_some(i)
    };
    match p.phase {
        PointerPhase::Move => {
            let (x, y) = *st.notch.clipboard.pointer.get_or_insert((p.x, p.y));
            let (dx, dy) = (p.x - x, p.y - y);
            if dx.abs() + dy.abs() < 4.0 || st.notch.clipboard.over != Over::Nothing {
                return Vec::new();
            }
            st.notch.clipboard.pointer = Some((p.x, p.y));
            // On its way to the buttons of the preview it crosses other rows.
            if dx > dy.abs() * 0.5 {
                let row = at(st).map(|i| i - st.notch.clipboard.top);
                st.notch.clipboard.passing = row;
                return vec![Msg::Arm(T_REST, REST_MS)];
            }
            match at(st) {
                Some(i) if i != st.notch.clipboard.sel => {
                    st.notch.clipboard.chosen = true;
                    select(st, i);
                    vec![moves()]
                }
                _ => Vec::new(),
            }
        }
        PointerPhase::Leave => vec![Msg::Disarm(T_REST)],
        PointerPhase::Down if matches!(p.button, 1 | 3) => {
            let Some(i) = at(st) else { return Vec::new() };
            let was = std::mem::take(&mut st.notch.clipboard.over);
            st.notch.clipboard.chosen = true;
            select(st, i);
            let m = &mut st.notch.clipboard;
            if p.button == 3 {
                m.over = Over::Actions;
            } else if was == Over::Nothing {
                m.pressed = Some(m.id);
            }
            let mut out = vec![moves(), Msg::Disarm(T_REST)];
            if matches!(was, Over::Name(_)) {
                out.push(Msg::Focus(FIELD, false));
            }
            out
        }
        PointerPhase::Up if p.button == 1 => {
            let pressed = st.notch.clipboard.pressed.take();
            let over = at(st).and_then(|i| items(st).get(i)).map(id_of);
            if pressed.is_some() && pressed == over { run_and_close(st, "paste") } else { Vec::new() }
        }
        PointerPhase::Scroll(dir) => {
            let last = items(st).len().saturating_sub(VISIBLE);
            let m = &mut st.notch.clipboard;
            let top = if dir == ScrollDir::Up { m.top.saturating_sub(1) } else { (m.top + 1).min(last) };
            if top == m.top {
                return Vec::new();
            }
            m.top = top;
            m.chosen = true;
            let i = at(st).unwrap_or(st.notch.clipboard.sel);
            select(st, i);
            vec![moves()]
        }
        _ => Vec::new(),
    }
}

/// None = not handled (Escape then closes).
pub fn key(st: &mut State, key: &KeyPress) -> Option<Vec<Msg>> {
    const FILTERS: [Filter; 4] = [Filter::All, Filter::Text, Filter::Images, Filter::Pinned];
    let turn = |st: &State, by: usize| {
        let now = FILTERS.iter().position(|f| *f == st.notch.clipboard.filter).unwrap_or(0);
        FILTERS[(now + by) % FILTERS.len()]
    };
    Some(match key {
        // What narrows the list goes first, then the notch.
        KeyPress::Escape if !st.notch.clipboard.query.is_empty() || st.notch.clipboard.filter != Filter::All => {
            st.notch.clipboard.query.clear();
            set_filter(st, Filter::All)
        }
        KeyPress::Down => step(st, 1),
        KeyPress::Up => step(st, -1),
        KeyPress::Delete => update(st, Act::Delete),
        KeyPress::Tab => {
            let f = turn(st, 1);
            set_filter(st, f)
        }
        KeyPress::BackTab => {
            let f = turn(st, FILTERS.len() - 1);
            set_filter(st, f)
        }
        _ => return None,
    })
}

/// Keys the search field or the lists' own shortcuts would take first.
pub fn chord(st: &mut State, c: Chord) -> Option<Vec<Msg>> {
    match c.key {
        KeyPress::Escape if matches!(st.notch.clipboard.over, Over::Name(_)) => Some(update(st, Act::Named(false))),
        KeyPress::Escape if st.notch.clipboard.over == Over::Actions => {
            st.notch.clipboard.over = Over::Nothing;
            Some(vec![moves()])
        }
        // The name has the keys while it is written.
        _ if c.field == Some(NAME) => None,
        _ if c.sym == Chord::F2 => Some(update(st, Act::Rename)),
        _ if c.ctrl('c') => Some(update(st, Act::Copy)),
        _ if c.ctrl('p') => Some(update(st, Act::Pin)),
        KeyPress::PageUp => Some(step(st, -(VISIBLE as isize))),
        KeyPress::PageDown => Some(step(st, VISIBLE as isize)),
        _ => None,
    }
}

pub fn typed(st: &mut State, text: String) -> Vec<Msg> {
    let m = &mut st.notch.clipboard;
    m.query = text;
    m.chosen = false;
    clipboard::search(&m.query, m.filter);
    Vec::new()
}

pub fn submit(st: &mut State) -> Vec<Msg> {
    run_and_close(st, "paste")
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    if name != "clipboard" || !is_open(st) {
        return Vec::new();
    }
    let m = &st.notch.clipboard;
    let i = if m.chosen {
        // A deleted entry leaves its place to the next one.
        items(st).iter().position(|i| id_of(i) == m.id).unwrap_or(m.sel)
    } else {
        latest(st)
    };
    if !st.notch.clipboard.chosen {
        st.notch.clipboard.top = 0;
    }
    select(st, i);
    vec![moves()]
}

pub fn timer(st: &mut State, id: &'static str) -> Vec<Msg> {
    match id {
        // Nothing to change: the page is viewed again after any timer.
        T_NOW if is_open(st) => vec![Msg::Arm(T_NOW, 30_000)],
        T_CLEAR => {
            st.notch.clipboard.clearing = false;
            vec![moves()]
        }
        T_REST if is_open(st) => {
            let Some(row) = st.notch.clipboard.passing.take() else { return Vec::new() };
            st.notch.clipboard.chosen = true;
            let i = st.notch.clipboard.top + row;
            select(st, i);
            vec![moves()]
        }
        _ => Vec::new(),
    }
}

// ---------------------------------------------------------------- view

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    let m = &st.notch.clipboard;
    let head = ui::row(vec![list::field(FIELD, &m.query, k::g::MAGNIFIER).expand(true), trash(st)]).spacing(size::BETWEEN);
    let left = |rows: Element<Msg>| vec![head, filters(m), list::card(rows).expand(true)];
    let card = |parts: Vec<Element<Msg>>| p::card(size::CARD_AIR, size::BETWEEN, parts);
    let Some(item) = selected(st) else {
        let (icon, what) = if m.query.is_empty() && m.filter == Filter::All {
            (k::ic::CLIPBOARD, tr("Nada copiado", "Nothing copied"))
        } else {
            (k::g::MAGNIFIER, tr("Sin resultados", "No results"))
        };
        return list::split(left(ui::spacer()), card(vec![k::empty(icon, what)]));
    };
    let detail = detail::shown();
    // Named by what they show: one is gone before the next one comes.
    let shown = detail.map(|d| preview(&d).transition(format!("clip-body-{}", d.id)));
    let right = card(vec![
        ui::column(vec![shown.unwrap_or_else(ui::spacer).expand(true)]).expand(true),
        facts(item).transition(format!("clip-facts-{}", id_of(item))),
    ]);
    list::split(left(rows(st)), right)
}

/// The kinds, one at a time; again on the one in use, all of them.
fn filters(m: &Model) -> Element<Msg> {
    const KINDS: [(Filter, &str, &str, &str); 3] =
        [(Filter::Text, k::g::TEXT_T, "Texto", "Text"), (Filter::Images, k::g::IMAGE, "Imágenes", "Images"), (Filter::Pinned, k::g::PUSH_PIN, "Fijados", "Pinned")];
    let cell = |(f, icon, es, en): (Filter, &'static str, &'static str, &'static str)| p::Cell {
        key: format!("clip-filter-{en}"),
        icon: Some(icon),
        name: tr(es, en).into(),
        msg: act(Act::Filter(f)),
    };
    p::cells(On::Window, "notch/clip-filter", KINDS.iter().position(|k| k.0 == m.filter), true, KINDS.map(cell).into())
}

/// "Delete all": it asks before.
fn trash(st: &State) -> Element<Msg> {
    let m = &st.notch.clipboard;
    let says = if m.clearing { tr("¿Borrar todo?", "Delete all?") } else { tr("Borrar todo", "Delete all") };
    let e = match (m.clearing, clearable(st)) {
        (false, true) => p::lesser(On::Window, k::g::TRASH, act(Act::Clear)),
        (false, false) => p::button(On::Window, Is::Unable, k::g::TRASH, act(Act::Clear)),
        (true, _) => {
            // On glass it is what it is at rest, and the engine makes it more of it.
            let own = k::under_pointer(k::geled(k::alarm()));
            let red = |a| if theme::is_glass() { own.clone() } else { ui::Style { background: Some(k::red().alpha(a)), ..ui::Style::new() } };
            let sure = p::button(On::Window, Is::Plain, k::g::TRASH, act(Act::Clear)).on_release();
            sure.hover(red(0.9)).pressed(red(0.8)).with(|s| {
                s.fill(k::geled(k::alarm()));
                s.color = Some(k::bg());
            })
        }
    };
    list::beside(e).tooltip(says)
}

fn rows(st: &State) -> Element<Msg> {
    let m = &st.notch.clipboard;
    let over = selected(st).filter(|_| m.over != Over::Nothing && (m.top..m.top + VISIBLE).contains(&m.sel));
    let y = m.sel.saturating_sub(m.top) as f32 * list::step();
    let rows = items(st).iter().enumerate().skip(m.top).take(VISIBLE);
    // The one whose place is taken by what is done to it keeps only its room.
    let gone = |i: usize| over.is_some() && i == m.sel;
    let rows = rows.map(|(i, item)| row(item, i == m.sel).with(|s| if gone(i) { s.opacity = 0.0 })).collect();
    let mut layers = Vec::new();
    if over.is_none() {
        let mark = p::cursor().with(|s| (s.height, s.margin.top) = (Some(size::MAIN), y));
        layers.push(mark.valign(Align::Start).transition_under("clip-sel".to_string()));
    }
    layers.push(ui::column(rows).spacing(size::ROWS).valign(Align::Start));
    let rows = ui::overlay(layers).on_pointer(|p| act(Act::Point(p))).valign(Align::Start).with(|s| s.height = Some(list::tall(VISIBLE)));
    let tools = over.map(|item| instead(m, item).halign(Align::Fill).valign(Align::Start).with(|s| s.margin.top = y));
    // Always one over the other: the pointer that is still on the row does not
    // light a cell that is not under it.
    ui::overlay(std::iter::once(rows).chain(tools).collect())
}

/// The selected row while it shows its actions or takes a name: cells of one
/// box, the first with what it is.
fn instead(m: &Model, item: &Value) -> Element<Msg> {
    let cell = |icon: &str, name: &str, a: Act| p::cell(On::Card, Is::Plain, size::MAIN, icon, act(a)).tooltip(name);
    let mut head = vec![icon_of(item, true)];
    let mut cells = Vec::new();
    if let Over::Name(name) = &m.over {
        let field = ui::input(NAME, name, "", |t| act(Act::Name(t)), Some(act(Act::Named(true)))).with(|s| {
            s.font = Some(Font::Condensed);
            s.font_size = Some(size::NAME);
            s.font_weight = Some(FontWeight::Bold);
        });
        head.push(field.valign(Align::Center).expand(true));
        cells.push(cell(k::g::CHECK, tr("Guardar", "Save"), Act::Named(true)));
        cells.push(cell(k::g::X, tr("Cancelar", "Cancel"), Act::Named(false)));
    } else {
        let (pin, says) = if vbool(item, "pinned") { (g::PUSH_PIN_SLASH, tr("Soltar", "Unpin")) } else { (g::PUSH_PIN, tr("Fijar", "Pin")) };
        cells.push(cell(g::COPY, tr("Copiar", "Copy"), Act::Copy));
        if opens(item) {
            cells.push(cell(g::OPEN, tr("Abrir", "Open"), Act::Open));
        }
        cells.push(cell(pin, says, Act::Pin));
        cells.push(cell(g::PENCIL, tr("Nombrar", "Name"), Act::Rename));
        cells.push(cell(g::TRASH, tr("Borrar", "Delete"), Act::Delete).on_release());
        if cells.len() > 4 {
            // All of them, and what it is.
            cells = cells.into_iter().map(|e| e.with(|s| s.width = Some(size::LEAST))).collect();
        }
    }
    let mut first = p::cursor();
    if let ui::Kind::Overlay { children } = &mut first.kind {
        children.push(list::row(head));
    }
    p::joined(true, std::iter::once(first).chain(cells).collect())
}

/// It is something an application opens.
fn opens(item: &Value) -> bool {
    matches!(vstr(item, "type"), "image" | "link" | "files")
}

/// The picture at the start of a row.
fn icon_of(item: &Value, on: bool) -> Element<Msg> {
    let tile = |icon: &str| list::square(icon, k::text(), f32::from(u8::from(on)));
    let tile_bg = if on && !theme::is_glass() { k::bg() } else { k::common() };
    match vstr(item, "type") {
        "image" => ui::image(vstr(item, "thumb"), true).valign(Align::Center).with(|s| {
            s.width = Some(TILE);
            s.height = Some(TILE);
            s.radius = Radius::all(TILE_R);
            s.background = Some(tile_bg);
        }),
        "color" => {
            let c = |i: usize| item["color"][i].as_u64().unwrap_or(255) as u8;
            ui::row(vec![]).valign(Align::Center).with(|s| {
                s.width = Some(TILE);
                s.height = Some(TILE);
                s.radius = Radius::all(TILE_R);
                s.background = Some(Color { r: c(0), g: c(1), b: c(2), a: c(3) });
                s.border_width = 1.0;
                s.border_color = Some(k::line());
            })
        }
        "link" => tile(site(vstr(item, "domain"))),
        "files" if item["files"] == 1 => tile(file_glyph(vstr(item, "preview"))),
        "files" => tile(g::FILES),
        "code" => tile(g::CODE),
        _ => tile(g::TEXT_T),
    }
}

fn row(item: &Value, on: bool) -> Element<Msg> {
    let icon = icon_of(item, on);
    let title = match vstr(item, "type") {
        _ if item["name"].is_string() => vstr(item, "name").to_owned(),
        "image" => tr("Imagen", "Image").into(),
        "link" => match item["title"].as_str() {
            Some(t) => t.to_owned(),
            None => clipboard::content::readable_url(vstr(item, "preview")),
        },
        _ => vstr(item, "preview").to_owned(),
    };
    let mut under: Vec<String> = ago(vnum(item, "at") as i64).into_iter().collect();
    match vstr(item, "type") {
        "image" => under.push(format!("{}×{}", item["w"], item["h"])),
        "link" if item["title"].is_string() => under.push(vstr(item, "domain").into()),
        "files" if item["files"].as_u64() > Some(1) => under.push(files_count(item)),
        "text" | "code" if item["lines"].as_u64() > Some(1) => under.push(lines_count(item)),
        _ => {}
    }
    let name = list::name(title).with(|s| {
        if vbool(item, "mono") && item["type"] != "link" && item["name"].is_null() {
            s.font = Some(Font::Mono);
            s.font_size = Some(13.0);
        }
    });
    let under = list::second(k::label(under.join(" · "), size::SMALL, FontWeight::Normal), f32::from(u8::from(on)));
    let mut parts = vec![icon, list::says(name, Some(under))];
    if vbool(item, "pinned") {
        parts.push(k::glyph(g::PUSH_PIN, 14.0).with(|s| (s.color, s.raw_color) = (Some(k::accent_ink()), true)));
    }
    list::row(parts).transition(format!("clip-{}", id_of(item)))
}

fn counted(item: &Value, key: &str, es: (&'static str, &'static str), en: (&'static str, &'static str)) -> String {
    crate::i18n::count(item[key].as_u64().unwrap_or(0) as usize, es, en)
}
fn lines_count(item: &Value) -> String {
    counted(item, "lines", ("línea", "líneas"), ("line", "lines"))
}
fn files_count(item: &Value) -> String {
    counted(item, "files", ("archivo", "archivos"), ("file", "files"))
}

/// "2 min ago"; None for the pins of when no date was kept.
fn ago(at: i64) -> Option<String> {
    let now = chrono::Local::now();
    if at <= 0 {
        return None;
    }
    let then = chrono::DateTime::from_timestamp(at, 0)?.with_timezone(&chrono::Local);
    let mins = (now.timestamp() - at) / 60;
    let days = (now.date_naive() - then.date_naive()).num_days();
    Some(match (mins, days) {
        (..=0, _) => tr("Ahora", "Just now").into(),
        (1..=59, _) => tr("hace {} min", "{} min ago").replace("{}", &mins.to_string()),
        (_, 0) => tr("hace {} h", "{} h ago").replace("{}", &(mins / 60).to_string()),
        (_, 1) => tr("Ayer", "Yesterday").into(),
        _ => day(&then),
    })
}
fn day(t: &chrono::DateTime<chrono::Local>) -> String {
    cfg::format_clock(tr("%-d de %B de %Y", "%B %-d, %Y"), t).unwrap_or_default()
}

/// The logo of the sites Phosphor has, or a link.
fn site(domain: &str) -> &'static str {
    const SITES: [(&str, &str); 20] = [
        ("github.com", "\u{e576}"),
        ("gitlab.com", "\u{e694}"),
        ("youtube.com", "\u{e4fc}"),
        ("youtu.be", "\u{e4fc}"),
        ("reddit.com", "\u{e59c}"),
        ("spotify.com", "\u{e66e}"),
        ("google.com", "\u{e292}"),
        ("x.com", "\u{e4bc}"),
        ("twitter.com", "\u{e4bc}"),
        ("linkedin.com", "\u{e2ee}"),
        ("discord.com", "\u{e61a}"),
        ("discord.gg", "\u{e61a}"),
        ("t.me", "\u{e5bc}"),
        ("stackoverflow.com", "\u{eb78}"),
        ("twitch.tv", "\u{e5ce}"),
        ("instagram.com", "\u{e2d0}"),
        ("facebook.com", "\u{e226}"),
        ("whatsapp.com", "\u{e5d0}"),
        ("tiktok.com", "\u{eaf2}"),
        ("figma.com", "\u{e22e}"),
    ];
    let is = |s: &str| domain.strip_suffix(s).is_some_and(|sub| sub.is_empty() || sub.ends_with('.'));
    SITES.iter().find(|(s, _)| is(s)).map_or(g::LINK_SIMPLE, |(_, icon)| icon)
}

fn file_glyph(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "avif" | "heic" | "bmp" => "\u{ea24}",
        "pdf" => "\u{e702}",
        "zip" | "7z" | "rar" | "tar" | "gz" | "xz" | "zst" | "apk" | "jar" => "\u{e958}",
        "mp4" | "mkv" | "webm" | "mov" | "avi" => "\u{ea22}",
        "mp3" | "flac" | "ogg" | "opus" | "wav" | "m4a" => "\u{ea20}",
        "doc" | "docx" | "odt" => "\u{eb1e}",
        "xls" | "xlsx" | "ods" => "\u{eb22}",
        "ppt" | "pptx" | "odp" => "\u{eb20}",
        "csv" => "\u{eb1c}",
        "md" => "\u{ed50}",
        "txt" | "log" => "\u{e23a}",
        "rs" | "py" | "js" | "ts" | "jsx" | "tsx" | "c" | "h" | "cpp" | "java" | "kt" | "go" | "sh" | "json" | "xml"
        | "html" | "css" | "toml" | "yml" | "yaml" | "sql" | "smali" => "\u{e914}",
        _ => g::FILE,
    }
}

// ---------------------------------------------------------------- preview

fn preview(d: &detail::Detail) -> Element<Msg> {
    // What is read has the air of a page, and what is a picture fills its card.
    let scroll = |body: Element<Msg>| scroll_of(d.id, body.with(|s| s.padding = Edges::vh(size::GAP, size::AIR)));
    match &d.body {
        Body::Text(t) => {
            let text = ui::text_with(t, Ellipsize::None, true, None).halign(Align::Start);
            scroll(ui::column(vec![text]).valign(Align::Start))
        }
        Body::Code(lines) => scroll(code(lines)),
        Body::Link { title, domain, url } => link(title.as_deref(), domain, url),
        Body::Color(c) => color(*c),
        Body::Files(files) => scroll_of(d.id, ui::column(files.iter().enumerate().map(|(i, f)| file(d.gen, i, f)).collect())),
        Body::Image(Some(pic)) => picture(d.gen, pic.clone()).on_click(act(Act::Open)),
        Body::Image(None) => p::dimmed(k::glyph(g::IMAGE_BROKEN, 48.0)),
    }
}

/// A place in the scroll of its own for every entry.
fn scroll_of(id: u64, body: Element<Msg>) -> Element<Msg> {
    ui::scroll_bar(format!("clip-body-{id}"), body, Color::TRANSPARENT, p::dots()).with(|s| s.padding.right = size::AIR)
}

fn code(lines: &[Line]) -> Element<Msg> {
    let color = |t: Tone| match t {
        Tone::Plain => k::text(),
        Tone::Word => k::pink(),
        Tone::Quoted => k::green(),
        Tone::Number => k::yellow(),
        Tone::Comment => p::dim(),
    };
    let line = |l: &Line| {
        ui::row(l.iter().map(|(t, s)| ui::text(s).with(|st| st.color = Some(color(*t)))).collect())
            .with(|s| s.height = Some(18.0))
    };
    ui::column(lines.iter().map(line).collect()).valign(Align::Start).with(|s| {
        s.font = Some(Font::Mono);
        s.font_size = Some(13.0);
    })
}

fn link(title: Option<&str>, domain: &str, url: &str) -> Element<Msg> {
    let logo = ui::row(vec![k::glyph(site(domain), 28.0).expand(true)]).valign(Align::Center).with(|s| {
        (s.width, s.height) = (Some(56.0), Some(56.0));
        s.radius = Radius::all(size::BOX_R);
        s.background = Some(k::common());
        (s.color, s.raw_color) = (Some(k::accent_ink()), true);
    });
    let mut names = vec![k::label(title.unwrap_or(domain), size::TITLE, FontWeight::Bold)];
    if title.is_some() {
        names.push(p::dimmed(k::label(domain, size::SAYS, FontWeight::Normal)));
    }
    let names = ui::column(names).spacing(2.0).valign(Align::Center).expand(true);
    let address = ui::text_with(url, Ellipsize::None, true, None).halign(Align::Start).with(|s| {
        s.font = Some(Font::Mono);
        s.font_size = Some(13.0);
    });
    // It is only read: no box around it.
    ui::column(vec![ui::row(vec![logo, names]).spacing(16.0), address])
        .spacing(16.0)
        .valign(Align::Center)
        .with(|s| s.padding = Edges::vh(size::GAP, size::AIR))
}

fn color(rgba: [u8; 4]) -> Element<Msg> {
    let [r, g, b, a] = rgba;
    let gen = 0xc0_1050 << 32 | u64::from(u32::from_be_bytes(rgba));
    let sample = ui::canvas(gen, move |w, h| {
        let mut pm = Pixmap::new(w, h)?;
        let place = place(w, h, size::BOX_R * w as f32 / PREVIEW);
        if a < 255 {
            detail::checkers(&mut pm, place.checkers);
        }
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(r, g, b, a);
        pm.fill_rect(tiny_skia::Rect::from_xywh(0.0, 0.0, w as f32, h as f32)?, &paint, tiny_skia::Transform::identity(), None);
        detail::round(&mut pm, place.radius);
        Some(pm)
    });
    let value = |v: String| {
        let text = ui::text_with(v.clone(), Ellipsize::End, false, None).halign(Align::Start).valign(Align::Center).expand(true).with(|s| {
            s.font = Some(Font::Mono);
            s.font_size = Some(13.0);
        });
        let copy = k::glyph(g::COPY, 18.0).with(|s| (s.color, s.raw_color) = (Some(p::dim_raised()), true));
        p::boxed(On::Card, Is::Plain, size::MAIN, vec![text, copy], act(Act::CopyText(v))).expand(true).tooltip(tr("Copiar", "Copy"))
    };
    let [hex, rgb, hsl] = color_values(rgba).map(value);
    // Each as long as what it says, more or less.
    let fixed = |e: Element<Msg>, wide: f32| e.expand(false).with(|s| s.width = Some(wide));
    let row = ui::row(vec![fixed(hex, 131.0), fixed(rgb, 206.0), hsl]).spacing(size::BETWEEN);
    ui::column(vec![sample, row]).spacing(size::BETWEEN)
}

fn file(gen: u64, i: usize, f: &File) -> Element<Msg> {
    let icon = match &f.picture {
        Some(pic) => {
            let pic = pic.clone();
            ui::canvas((0xc11c << 40) | (gen << 8) | i as u64, move |w, h| {
                pic.paint_small(place(w, h, TILE_R * w as f32 / TILE))
            })
            .expand(false)
            .valign(Align::Center)
            .with(|s| {
                s.width = Some(TILE);
                s.height = Some(TILE);
            })
        }
        None if f.bytes.is_none() => list::square(g::FILE_X, p::dim(), 0.0),
        None if f.dir => list::square(g::FOLDER, k::accent_ink(), 0.0),
        None => list::square(file_glyph(&f.name), k::text(), 0.0),
    };
    let name = list::name(&f.name);
    let name = if f.bytes.is_none() { p::dimmed(name) } else { name };
    let mut parts = vec![icon, list::says(name, Some(p::dimmed(k::label(&f.folder, size::SMALL, FontWeight::Normal))))];
    if let Some(b) = f.bytes.filter(|_| !f.dir) {
        parts.push(p::dimmed(k::label(weight(b), size::SMALL, FontWeight::Normal)).valign(Align::Center));
    }
    ui::row(parts).spacing(size::CHANNEL).with(|s| (s.height, s.padding.left) = (Some(size::MAIN), size::AIR))
}

fn place(w: u32, h: u32, radius: f32) -> detail::Place {
    let c = |c: Color| tiny_skia::ColorU8::from_rgba(c.r, c.g, c.b, 255);
    detail::Place { w, h, radius, checkers: [c(k::pane()), c(k::common())] }
}

/// The preview of a picture.
fn picture(gen: u64, pic: Arc<Picture>) -> Element<Msg> {
    ui::canvas((0xc11b << 40) | gen, move |w, h| pic.paint(place(w, h, size::BOX_R * w as f32 / PREVIEW)))
}

// ---------------------------------------------------------------- facts

/// Below the preview: how big it is and when it was copied, and what to do
/// with it.
fn facts(item: &Value) -> Element<Msg> {
    let mut facts = vec![weight(vnum(item, "bytes") as u64)];
    match vstr(item, "type") {
        "image" => facts.push(format!("{}×{}", item["w"], item["h"])),
        "files" if item["files"] != 1 => facts.push(files_count(item)),
        _ if item["lines"].as_u64() > Some(1) => facts.push(lines_count(item)),
        _ => {}
    }
    let at = vnum(item, "at") as i64;
    if let Some(t) = chrono::DateTime::from_timestamp(at, 0).filter(|_| at > 0) {
        let t = t.with_timezone(&chrono::Local);
        let clock = cfg::with(|s| s.clock_format());
        facts.push(format!("{} {}", day(&t), cfg::format_clock(&clock, &t).unwrap_or_default()));
    }
    let button = |icon: &str, name: &str, a: Act| p::lesser(On::Card, icon, act(a)).tooltip(name);
    let pin = list::pin(&format!("notch/clip/pin-{}", id_of(item)), vbool(item, "pinned"), act(Act::Pin));
    let says = k::label(facts.join(" · "), size::NAME, FontWeight::Normal).valign(Align::Center).expand(true);
    ui::row(vec![
        p::dimmed(says).with(|s| s.padding.left = 6.0),
        // Always there: the rest keep their place, and the hover its button.
        button(g::OPEN, tr("Abrir", "Open"), Act::Open).visible(opens(item)),
        button(g::COPY, tr("Copiar", "Copy"), Act::Copy),
        pin,
        button(g::TRASH, tr("Borrar", "Delete"), Act::Delete).on_release(),
    ])
    .spacing(size::BETWEEN)
    .with(|s| s.height = Some(size::MAIN))
}

/// "195.7 KB".
fn weight(bytes: u64) -> String {
    let mut v = bytes as f64;
    let mut unit = "B";
    for next in ["KB", "MB", "GB", "TB"] {
        if v < 1024.0 {
            break;
        }
        (v, unit) = (v / 1024.0, next);
    }
    if unit == "B" { format!("{bytes} B") } else { format!("{v:.1} {unit}") }
}

/// For the pictures: what a right click on the row where you are shows.
#[cfg(test)]
pub(super) fn actions(st: &mut State) {
    st.notch.clipboard.over = Over::Actions;
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::super::ShellApp;
    use super::*;
    use serde_json::json;

    fn app(items: Vec<Value>) -> ShellApp {
        let mut app = ShellApp::new();
        app.st.topics.insert("clipboard", json!({"count": items.len(), "items": items}));
        app.st.open.insert(NOTCH);
        app.st.notch.page = Some(Page::Clipboard);
        opened(&mut app.st);
        app
    }
    fn entry(id: u64, pinned: bool) -> Value {
        json!({"id": id, "type": "text", "preview": "x", "pinned": pinned})
    }
    fn at(app: &ShellApp) -> (u64, usize, usize) {
        let m = &app.st.notch.clipboard;
        (m.id, m.sel, m.top)
    }
    fn ran(out: &[Msg]) -> Vec<String> {
        out.iter().filter_map(|m| if let Msg::Run(w) = m { Some(w.join(" ")) } else { None }).collect()
    }

    #[test]
    fn it_opens_on_the_latest_copy_after_the_pins() {
        let mut a = app(vec![entry(7, true), entry(9, false), entry(8, false)]);
        assert_eq!(at(&a), (9, 1, 0));
        assert_eq!(ran(&submit(&mut a.st)), ["clipboard paste 9"]);
        // Something else copied while it is open: it follows...
        a.st.topics.insert("clipboard", json!({"items": [entry(7, true), entry(10, false), entry(9, false)]}));
        topic(&mut a.st, "clipboard");
        assert_eq!(at(&a).0, 10);
        // ...unless a row was chosen.
        key(&mut a.st, &KeyPress::Down);
        a.st.topics.insert("clipboard", json!({"items": [entry(7, true), entry(11, false), entry(10, false), entry(9, false)]}));
        topic(&mut a.st, "clipboard");
        assert_eq!(at(&a), (9, 3, 0));
    }

    #[test]
    fn escape_clears_the_search_and_the_filter_first() {
        let mut app = app(vec![entry(1, false), entry(2, false)]);
        let st = &mut app.st;
        typed(st, "2".into());
        set_filter(st, Filter::Images);
        assert!(key(st, &KeyPress::Escape).is_some());
        assert!(st.notch.clipboard.query.is_empty() && st.notch.clipboard.filter == Filter::All);
        assert!(key(st, &KeyPress::Escape).is_none());
    }

    #[test]
    fn the_selection_stays_in_view_and_survives_a_delete() {
        let mut a = app((0..20).map(|i| entry(100 - i, false)).collect());
        for _ in 0..9 {
            key(&mut a.st, &KeyPress::Down);
        }
        assert_eq!(at(&a), (91, 9, 3));
        let out = key(&mut a.st, &KeyPress::Delete).unwrap();
        assert_eq!(ran(&out), ["clipboard delete 91"]);
        let left = (0..20).filter(|i| *i != 9).map(|i| entry(100 - i, false)).collect::<Vec<_>>();
        a.st.topics.insert("clipboard", json!({"items": left}));
        topic(&mut a.st, "clipboard");
        assert_eq!(at(&a), (90, 9, 3));
        let page = Chord { key: &KeyPress::PageDown, sym: 0xff56, mods: 0x10, field: Some(FIELD), end: true };
        chord(&mut a.st, page);
        chord(&mut a.st, page);
        assert_eq!(at(&a), (81, 18, 12));
    }

    #[test]
    fn a_pointer_at_rest_does_not_choose() {
        let mut a = app((0..8).map(|i| entry(100 - i, false)).collect());
        let p = |phase, y| Pointer { phase, x: 10.0, y, w: 334.0, h: list::tall(VISIBLE), button: 1, mods: 0 };
        point(&mut a.st, p(PointerPhase::Move, 200.0));
        point(&mut a.st, p(PointerPhase::Move, 201.0));
        assert_eq!(at(&a).1, 0);
        point(&mut a.st, p(PointerPhase::Move, 210.0));
        assert_eq!(at(&a).1, 4);
        // Released on another row: not a click.
        point(&mut a.st, p(PointerPhase::Down, 210.0));
        assert!(point(&mut a.st, p(PointerPhase::Up, 20.0)).is_empty());
        point(&mut a.st, p(PointerPhase::Down, 210.0));
        assert_eq!(ran(&point(&mut a.st, p(PointerPhase::Up, 211.0))), ["clipboard paste 96"]);
    }

    #[test]
    fn the_way_to_the_preview_does_not_choose() {
        let mut a = app((0..8).map(|i| entry(100 - i, false)).collect());
        let p = |x, y| Pointer { phase: PointerPhase::Move, x, y, w: 334.0, h: list::tall(VISIBLE), button: 0, mods: 0 };
        for y in [10.0, 60.0] {
            point(&mut a.st, p(100.0, y));
        }
        assert_eq!(at(&a).1, 1);
        // To the right and down, over the rows below.
        for i in 1..5 {
            point(&mut a.st, p(100.0 + 50.0 * i as f32, 60.0 + 40.0 * i as f32));
        }
        assert_eq!(at(&a).1, 1);
        // Stopped there: that row it is.
        timer(&mut a.st, T_REST);
        assert_eq!(at(&a).1, 4);
    }

    #[test]
    fn a_right_click_shows_the_actions_and_a_name_can_be_given() {
        let mut a = app((0..8).map(|i| entry(100 - i, false)).collect());
        let p = |phase, y, button| Pointer { phase, x: 10.0, y, w: 334.0, h: list::tall(VISIBLE), button, mods: 0 };
        point(&mut a.st, p(PointerPhase::Down, 110.0, 3));
        assert_eq!((at(&a).1, a.st.notch.clipboard.over == Over::Actions), (2, true));
        // The pointer goes over other rows and it stays; a click there only closes it.
        point(&mut a.st, p(PointerPhase::Move, 110.0, 0));
        point(&mut a.st, p(PointerPhase::Move, 310.0, 0));
        assert_eq!(at(&a).1, 2);
        point(&mut a.st, p(PointerPhase::Down, 310.0, 1));
        assert!(point(&mut a.st, p(PointerPhase::Up, 310.0, 1)).is_empty());
        assert_eq!((at(&a).1, a.st.notch.clipboard.over == Over::Nothing), (6, true));
        update(&mut a.st, Act::Rename);
        update(&mut a.st, Act::Name("la de la casa".into()));
        assert_eq!(ran(&update(&mut a.st, Act::Named(true))), ["clipboard name 94 la de la casa"]);
        update(&mut a.st, Act::Rename);
        assert!(ran(&update(&mut a.st, Act::Named(false))).is_empty());
    }

    #[test]
    fn delete_all_asks_first_and_needs_something_to_delete() {
        let mut a = app(vec![entry(1, true)]);
        assert!(update(&mut a.st, Act::Clear).is_empty());
        let mut a = app(vec![entry(1, true), entry(2, false)]);
        assert!(ran(&update(&mut a.st, Act::Clear)).is_empty());
        timer(&mut a.st, T_CLEAR);
        assert!(ran(&update(&mut a.st, Act::Clear)).is_empty());
        assert_eq!(ran(&update(&mut a.st, Act::Clear)), ["clipboard clear"]);
    }

    #[test]
    fn sites_and_sizes() {
        assert_eq!(site("gist.github.com"), site("github.com"));
        assert_eq!(site("notgithub.com"), g::LINK_SIMPLE);
        assert_eq!((weight(12), weight(200_397)), ("12 B".into(), "195.7 KB".into()));
    }

    /// Layout and paint of the heaviest previews, and reading a full history:
    /// `scripts/dev/cargo-prueba test clipboard_cost -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn clipboard_cost() {
        let lines: String = (0..2000).map(|i| format!("    let x{i} = foo(\"a\", {i}); // {i}\n")).collect();
        let prose = "Una frase cualquiera, que se repite muchas veces. ".repeat(4000);
        let short: String = lines.lines().take(20).collect::<Vec<_>>().join("\n");
        for (name, body) in [
            ("cold", scroll_of(1, code(&detail::code(&short)))),
            ("code", scroll_of(1, code(&detail::code(&lines)))),
            ("code again", scroll_of(1, code(&detail::code(&lines)))),
            ("prose", preview(&detail::Detail { id: 1, gen: 1, body: Body::Text(clipboard::content::cut(&prose, 200, 2000)) })),
        ] {
            let el = ui::column(vec![body.expand(true)]);
            let t0 = std::time::Instant::now();
            ui::render_pixmap_scaled(el, 575, 330, ui::scale::Scale::new(1.5)).unwrap();
            println!("{name} {:?}", t0.elapsed());
        }
        let mut a = app((0..500).map(|i| {
            let mut e = entry(i + 1, false);
            e["preview"] = "x".repeat(140).into();
            e
        }).collect());
        let text = a.st.topics["clipboard"].to_string();
        let t0 = std::time::Instant::now();
        let v: Value = serde_json::from_str(&text).unwrap();
        println!("parse {} KB {:?}", text.len() / 1024, t0.elapsed());
        a.st.topics.insert("clipboard", v);
        for _ in 0..2 {
            let t0 = std::time::Instant::now();
            let el = view(&a.st, Screen { width: 1920, height: 1080 });
            println!("view {:?}", t0.elapsed());
            ui::render_pixmap_scaled(el, 936, 440, ui::scale::Scale::new(1.5)).unwrap();
            println!("view+layout+paint {:?}", t0.elapsed());
        }
    }

    /// Every kind of entry in both themes, to look at:
    /// `CLIP_SHOTS=dir scripts/dev/cargo-prueba test clipboard_shots -- --ignored --test-threads 1`.
    #[test]
    #[ignore]
    fn clipboard_shots() {
        use crate::theme::{self, Theme};
        let dir = std::path::PathBuf::from(std::env::var("CLIP_SHOTS").unwrap());
        std::env::set_var("XDG_RUNTIME_DIR", dir.join("run"));
        std::env::set_var("XDG_CACHE_HOME", dir.join("cache"));
        let wall = dir.join("a.png");
        let logo = dir.join("b.png");
        let files = format!("file://{0}/a.png\nfile://{0}/una%20carta.pdf\nfile://{0}/run\nfile://{0}/x.zip\n", dir.display());
        let topic = clipboard::tests::sample(&[&wall, &logo], &files);
        let screen = Screen { width: 1920, height: 1080 };
        for (name, th) in [("oscuro", Theme::Dark), ("claro", Theme::Light)] {
            theme::set(th);
            let mut a = app(topic["items"].as_array().unwrap().clone());
            for i in 0..k::items(&topic["items"]).len() {
                a.st.notch.clipboard.chosen = true;
                select(&mut a.st, i);
                let id = a.st.notch.clipboard.id;
                while detail::shown().is_none_or(|d| d.id != id) {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                let kind = vstr(selected(&a.st).unwrap(), "type").to_owned();
                let t0 = std::time::Instant::now();
                let el = super::super::view(&a.st, NOTCH, screen).unwrap();
                let path = dir.join(format!("{name}-{i}-{kind}.png"));
                ui::render_to_png_scaled(el, 1040, 520, ui::scale::Scale::new(1.25), None, &path).unwrap();
                println!("{name} {i} {kind} {:?}", t0.elapsed());
            }
        }
    }

    /// What is chosen in that one is read again, for there is one detail for the whole shell.
    pub fn show(a: &mut ShellApp) {
        let (id, sel) = (a.st.notch.clipboard.id, a.st.notch.clipboard.sel);
        if a.st.notch.clipboard.over != Over::Nothing || id == 0 {
            return;
        }
        a.st.notch.clipboard.id = 0;
        select(&mut a.st, sel);
        let t0 = std::time::Instant::now();
        while detail::shown().is_none_or(|d| d.id != id) && t0.elapsed().as_secs() < 3 {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// Its states for `pages_glass`.
    pub fn in_glass() -> Vec<(String, ShellApp)> {
        let dir = std::path::PathBuf::from(std::env::var("NOSBAR_SHOTS").unwrap()).join("clip");
        std::fs::create_dir_all(dir.join("run")).unwrap();
        std::env::set_var("XDG_RUNTIME_DIR", dir.join("run"));
        std::env::set_var("XDG_CACHE_HOME", dir.join("cache"));
        let papers = std::path::PathBuf::from(std::env::var("NOSBAR_PAPERS").unwrap());
        let files = format!("file://{0}/cover.png\nfile://{0}/una%20carta.pdf\nfile://{0}\nfile://{0}/x.zip\n", papers.display());
        static TOPIC: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
        let topic = TOPIC.get_or_init(|| clipboard::tests::sample(&[&papers.join("cover.png")], &files));
        let all = topic["items"].as_array().unwrap();
        let mut out = Vec::new();
        for i in 0..all.len() {
            let mut a = app(all.clone());
            a.st.notch.clipboard.chosen = true;
            select(&mut a.st, i);
            let kind = vstr(selected(&a.st).unwrap(), "type").to_owned();
            if i == 1 {
                let mut menu = app(all.clone());
                select(&mut menu.st, i);
                actions(&mut menu.st);
                out.push(("clipboard-menu".into(), menu));
            }
            out.push((format!("clipboard-{i}-{kind}"), a));
        }
        out.push(("clipboard-none".into(), app(Vec::new())));
        out
    }
}
