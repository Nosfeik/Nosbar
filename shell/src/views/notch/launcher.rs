//! Apps: search field and list, by use and by name. The same field sums and
//! converts (`calc`), runs commands (`>`), searches the web (the last row),
//! finds an open window by its title and goes to the other pages, by name
//! or with the prefixes of `PAGES`.
//!
//! Enter opens (or goes to the window that is already there), Ctrl+Enter
//! asks for a new window, Right or the right button shows the app's actions
//! and pins it to the dock.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::{Msg, State};
use super::kit::{self as k, g, ic};
use super::pieces::{self as p, size, Is, Over};
use super::pour::{self, Mouth};
use super::{bar_vpn, emoji, list, page, Page, NOTCH};
use crate::services::apps::{self, How, Index};
use crate::services::calc::{self, Answer};
use crate::services::{gnome, tunnel};
use crate::settings as cfg;
use crate::ui::{self, tween, Align, Chord, Element, Font, FontWeight, KeyPress, Radius, Screen, ScrollDir};

const FIELD: &str = "notch/launcher";
const WIDTH: f32 = 488.0;
/// Rows in sight.
const SEEN: usize = 6;
const ICON: f32 = apps::ICON_PX;
/// Glides, in rows: of the highlight and of the list. And how much of the
/// highlight leaves its end to the arrow of the app.
const SEL: &str = "notch/launcher-sel";
const TOP: &str = "notch/launcher-top";
const CUT: &str = "notch/launcher-cut";
const GLIDE: u32 = 160;
/// And how far the actions of an app are out of its row, by its id.
const OUT: &str = "notch/launcher-out/";
/// The pointer that was already there when the list changed is not
/// choosing a row.
const STILL: Duration = Duration::from_millis(300);

const CALCULATOR: &str = "\u{e538}";
const TERMINAL: &str = "\u{e47e}";
const TERMINAL_WINDOW: &str = "\u{eae8}";

/// A page of the notch: its prefix (the ones Ambxst has), its glyph, its
/// name in Spanish and in English, and what else it is looked for as.
struct Place {
    page: Page,
    prefix: &'static str,
    glyph: &'static str,
    name: (&'static str, &'static str),
    more: &'static [&'static str],
}

const PAGES: &[Place] = &[
    Place { page: Page::Clipboard, prefix: "cc", glyph: ic::CLIPBOARD, name: ("Portapapeles", "Clipboard"), more: &["Copiar", "Paste"] },
    Place { page: Page::Emoji, prefix: "ee", glyph: ic::EMOJI, name: ("Emoji", "Emoji"), more: &["Emoticon"] },
    Place { page: Page::Wallpapers, prefix: "ww", glyph: ic::WALLPAPERS, name: ("Fondos", "Wallpapers"), more: &["Background"] },
    Place { page: Page::Notes, prefix: "nn", glyph: ic::NOTES, name: ("Notas", "Notes"), more: &[] },
    Place { page: Page::Kanban, prefix: "", glyph: ic::TASKS, name: ("Pendientes", "Tasks"), more: &["Kanban", "Todo", "Tareas"] },
    Place { page: Page::Metrics, prefix: "", glyph: ic::SYSTEM, name: ("Sistema", "System"), more: &["CPU", "RAM", "GPU", "Monitor"] },
    Place {
        page: Page::Rog,
        prefix: "",
        glyph: ic::ROG,
        name: ("ROG Control Center", "ROG Control Center"),
        more: &["Asus", "Ventiladores", "Fans", "Overdrive", "PPT", "MUX", "Límite de carga", "Charge limit"],
    },
    Place { page: Page::Keys, prefix: "", glyph: ic::SHORTCUTS, name: ("Atajos", "Shortcuts"), more: &["Teclas", "Keys", "Teclado", "Keyboard", "Hotkeys"] },
    Place { page: Page::Tools, prefix: "", glyph: ic::TOOLS, name: ("Herramientas", "Tools"), more: &["Screenshot", "Captura", "Grabar", "Record"] },
    Place {
        page: Page::Power,
        prefix: "",
        glyph: ic::SHUT_DOWN,
        name: ("Apagar", "Power"),
        more: &["Shut down", "Restart", "Reboot", "Reiniciar", "Suspend", "Suspender", "Log out", "Cerrar sesión", "Lock", "Bloquear"],
    },
];

/// The glyph and the name of a page, also of its tab on the dashboard.
pub fn place(page: Page) -> Option<(&'static str, &'static str)> {
    PAGES.iter().find(|p| p.page == page).map(|p| (p.glyph, cfg::tr(p.name.0, p.name.1)))
}

#[derive(Default)]
pub struct Model {
    query: String,
    rows: Vec<Row>,
    sel: usize,
    /// First row in sight.
    top: usize,
    /// The app (its id) whose actions are in the list.
    more: Option<String>,
    /// The app whose actions go back into its row (`pour`), and what they were.
    going: Option<(String, Vec<Row>)>,
    index: Option<Arc<Index>>,
    running: HashSet<String>,
    /// None: there is no dock.
    pinned: Option<HashSet<String>>,
    windows: Vec<Window>,
    /// The addresses of the VPN and the pinned target.
    pinboard: Vec<Pinned>,
    /// There is an ASUS laptop to control.
    rog: bool,
    /// The shortcuts can be read.
    keys: bool,
    /// The list changed under the pointer.
    changed: Option<Instant>,
}

impl Model {
    /// What an application says of itself, only if another one of the list
    /// has the same name.
    fn told_apart(&self, n: usize) -> &str {
        let Some(x) = &self.index else { return "" };
        let e = &x.apps[n].entry;
        let same = |r: &Row| matches!(r, Row::App(o) if *o != n && x.apps.get(*o).is_some_and(|o| o.entry.name.eq_ignore_ascii_case(&e.name)));
        let says = if e.comment.is_empty() { &e.generic } else { &e.comment };
        if self.rows.iter().any(same) { says } else { "" }
    }
}

/// An open window, and its application.
#[derive(Clone, Debug, PartialEq)]
struct Window {
    id: u64,
    app: String,
    title: String,
}

/// Something of the bar that is copied from here too.
#[derive(Clone, Debug, PartialEq)]
struct Pinned {
    glyph: &'static str,
    text: String,
    name: String,
    /// The interface of an address; None: it is the target.
    link: Option<String>,
}

/// What `query` finds of it: whole words go first, the start of one last.
fn pinned(all: &[Pinned], query: &str) -> (Vec<Row>, Vec<Row>) {
    let query = query.trim().to_lowercase();
    let (mut first, mut last) = (Vec::new(), Vec::new());
    for (i, p) in all.iter().enumerate() {
        let words = if p.link.is_some() { ["vpn", "ip", &p.name] } else { ["target", "objetivo", &p.name] };
        if words.iter().any(|w| w.eq_ignore_ascii_case(&query)) {
            first.push(Row::Copy(i));
        } else if query.len() > 1 && words.iter().chain([&p.text.as_str()]).any(|w| w.to_lowercase().starts_with(&query)) {
            last.push(Row::Copy(i));
        }
    }
    (first, last)
}

/// What can be done with an application.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Do {
    /// Place in its own actions.
    Own(usize),
    NewWindow,
    Pin(bool),
}

#[derive(Clone, Debug, PartialEq)]
enum Row {
    /// Place in `Index::apps`.
    App(usize),
    Action(usize, Do),
    /// Place in `Model::windows`, and its app in `Index::apps`.
    Window(usize, Option<usize>),
    Answer(Answer),
    /// Place in `Model::pinboard`.
    Copy(usize),
    /// Place in `PAGES`.
    Page(usize),
    Run { line: String, terminal: bool },
    Web { uri: String, name: String, site: String },
}

#[derive(Clone, Debug)]
pub enum Act {
    /// Open the row, `true`: in a new window.
    Go(usize, bool),
    /// Show or hide the actions of the app in the row.
    More(usize),
    Hover(usize),
    Wheel(ScrollDir),
}

fn msg(a: Act) -> Msg {
    Msg::Notch(super::Act::Launcher(a))
}

// ---------------------------------------------------------------- the list

/// `github.com/x`, `10.10.11.5:8080`, `localhost:3000`, `https://…`.
fn address(text: &str) -> Option<String> {
    let has_scheme = ["http://", "https://", "file://"].iter().any(|s| text.starts_with(s) && text.len() > s.len());
    if text.contains(char::is_whitespace) || text.len() > 2000 {
        return None;
    }
    if has_scheme {
        return Some(text.into());
    }
    let host = text.split(['/', '?', '#']).next()?;
    let (name, port) = host.split_once(':').map_or((host, None), |(n, p)| (n, Some(p)));
    if port.is_some_and(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let parts: Vec<&str> = name.split('.').collect();
    let word = |p: &&str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let ip = parts.len() == 4 && parts.iter().all(|p| p.parse::<u8>().is_ok());
    let last = parts.last()?;
    let site = parts.len() > 1 && parts.iter().all(word) && last.len() > 1 && last.bytes().all(|b| b.is_ascii_alphabetic());
    let local = ip || (name == "localhost" && (port.is_some() || text.len() > name.len()));
    // A lab machine rarely has a certificate.
    local.then(|| format!("http://{text}")).or_else(|| site.then(|| format!("https://{text}")))
}

/// `text` as part of a link.
fn escaped(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            b' ' => "+".into(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

fn web(text: &str) -> Row {
    if let Some(uri) = address(text) {
        return Row::Web { uri, name: text.into(), site: String::new() };
    }
    let engine = cfg::with(|s| s.s("notch.web_search"));
    let engine = if engine.trim().is_empty() { cfg::DEFAULT_SEARCH } else { engine.trim() };
    let site = engine.split("//").nth(1).unwrap_or(engine).split('/').next().unwrap_or("").trim_start_matches("www.");
    Row::Web { uri: format!("{engine}{}", escaped(text)), name: text.into(), site: site.into() }
}

/// The windows of the `wm` topic, where one of them can be brought forward.
fn windows(st: &State) -> Vec<Window> {
    if !gnome::serves("ventana") {
        return Vec::new();
    }
    k::items(&st.topic("wm")["workspaces"])
        .iter()
        .flat_map(|w| k::items(&w["apps"]))
        .filter_map(|w| Some(Window { id: w["window"].as_u64()?, app: k::vstr(w, "class").into(), title: k::vstr(w, "title").into() }))
        .collect()
}

/// The windows whose title has the text. The only one of an app that is
/// already in the list is not there twice: the app goes to it.
fn open_windows(index: Option<&Index>, windows: &[Window], apps: &[(i32, usize)], query: &str) -> Vec<(i32, Row)> {
    let find = |id: &str| index?.apps.iter().position(|a| a.entry.id.trim_end_matches(".desktop") == id);
    let alone = |app: &str| windows.iter().filter(|w| w.app == app).count() == 1;
    windows
        .iter()
        .enumerate()
        .filter_map(|(i, w)| {
            let score = apps::name_score(&w.title, query)?;
            let app = find(&w.app);
            let listed = app.is_some_and(|a| apps.iter().any(|(_, n)| *n == a));
            (!(listed && alone(&w.app))).then_some((score - 30, Row::Window(i, app)))
        })
        .collect()
}

fn find(index: Option<&Index>, windows: &[Window], query: &str) -> Vec<Row> {
    let query = query.trim();
    if let Some(line) = query.strip_prefix('>') {
        let line = line.trim().to_string();
        if line.is_empty() {
            return Vec::new();
        }
        return vec![Row::Run { line: line.clone(), terminal: false }, Row::Run { line, terminal: true }];
    }
    let apps = index.map(|i| apps::search(i, query)).unwrap_or_default();
    if query.is_empty() {
        return apps.into_iter().map(|(_, i)| Row::App(i)).collect();
    }
    let mut others: Vec<(i32, Row)> = PAGES
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            if p.prefix == query {
                return Some((i32::MAX, Row::Page(i)));
            }
            let own = [p.name.0, p.name.1].into_iter().filter_map(|n| apps::name_score(n, query)).max();
            let more = p.more.iter().filter_map(|n| apps::name_score(n, query)).max().map(|s| s - 60);
            Some((own.max(more).filter(|_| query.len() > 1)?, Row::Page(i)))
        })
        .collect();
    if query.len() > 1 {
        others.extend(open_windows(index, windows, &apps, query));
    }
    others.sort_by_key(|p| std::cmp::Reverse(p.0));
    let mut out: Vec<Row> = calc::answer(query).map(Row::Answer).into_iter().collect();
    let mut others = others.into_iter().peekable();
    for (score, i) in apps {
        // Apps first among equals.
        while let Some((_, r)) = others.next_if(|p| p.0 > score) {
            out.push(r);
        }
        out.push(Row::App(i));
    }
    out.extend(others.map(|(_, r)| r));
    out.push(web(query));
    out
}

impl Model {
    fn app(&self, row: usize) -> Option<&apps::App> {
        match (self.rows.get(row)?, self.index.as_ref()) {
            (Row::App(i) | Row::Action(i, _), Some(index)) => index.apps.get(*i),
            _ => None,
        }
    }

    /// What the right button shows for the app of a row.
    fn actions(&self, row: usize) -> Vec<Do> {
        let Some(e) = self.app(row).map(|a| &a.entry) else { return Vec::new() };
        let mut out: Vec<Do> = (0..e.actions.len()).map(Do::Own).collect();
        if self.running.contains(&e.id) && !e.actions.iter().any(|a| another(a)) {
            out.insert(0, Do::NewWindow);
        }
        out.extend(self.pinned.as_ref().map(|p| Do::Pin(!p.contains(&e.id))));
        out
    }

    fn search(&mut self) {
        self.rows = find(self.index.as_deref(), &self.windows, &self.query);
        if !self.rog {
            self.rows.retain(|r| !matches!(r, Row::Page(i) if PAGES[*i].page == Page::Rog));
        }
        if !self.keys {
            self.rows.retain(|r| !matches!(r, Row::Page(i) if PAGES[*i].page == Page::Keys));
        }
        let (first, last) = pinned(&self.pinboard, &self.query);
        // The web is always the last one.
        self.rows.splice(self.rows.len().saturating_sub(1).., last.into_iter().chain(self.rows.last().cloned()).collect::<Vec<_>>());
        self.rows.splice(..0, first);
        (self.sel, self.top, self.more, self.going) = (0, 0, None, None);
        self.changed = Some(Instant::now());
    }

    /// The applications changed: the same text again, and the same row.
    fn again(&mut self) {
        let id = self.app(self.sel).map(|a| a.entry.id.clone());
        let more = self.more.clone();
        self.index = apps::index();
        self.running = apps::running();
        self.pinned = apps::pinned();
        let going = self.going.take();
        self.search();
        self.going = going;
        let same = (0..self.rows.len()).find(|&i| id.is_some() && self.app(i).map(|a| &a.entry.id) == id.as_ref());
        if let Some(i) = same {
            if more == id {
                self.toggle_more(i);
            }
            self.select(i);
        }
    }

    /// Select and scroll just enough to see it whole.
    fn select(&mut self, row: usize) {
        self.sel = row.min(self.rows.len().saturating_sub(1));
        self.top = self.top.clamp((self.sel + 1).saturating_sub(SEEN), self.sel);
    }

    /// The row has an arrow at its end: its app has more to do.
    fn unfolds(&self, row: usize) -> bool {
        matches!(self.rows.get(row), Some(Row::App(_))) && !self.actions(row).is_empty()
    }

    fn step(&mut self, by: isize) {
        self.changed = Some(Instant::now());
        self.select(self.sel.saturating_add_signed(by));
    }

    fn toggle_more(&mut self, row: usize) {
        let app = match self.rows.get(row) {
            Some(Row::App(i) | Row::Action(i, _)) => *i,
            _ => return,
        };
        let was = self.more.take();
        let (gone, rows) = std::mem::take(&mut self.rows).into_iter().partition(|r| matches!(r, Row::Action(..)));
        self.rows = rows;
        self.going = was.clone().map(|id| (id, gone));
        let Some(at) = self.rows.iter().position(|r| *r == Row::App(app)) else { return };
        let Some(id) = self.app(at).map(|a| a.entry.id.clone()) else { return };
        let actions = self.actions(at);
        if was.as_ref() == Some(&id) || actions.is_empty() {
            return self.select(at);
        }
        // From where it is, if it was on its way back.
        if self.going.as_ref().is_some_and(|(of, _)| *of == id) {
            self.going = None;
        }
        let out = format!("{OUT}{id}");
        let at_now = tween::shown(&out).unwrap_or(0.0);
        tween::glide(&out, at_now, at_now, 0);
        self.more = Some(id);
        let many = actions.len();
        self.rows.splice(at + 1..at + 1, actions.into_iter().map(|a| Row::Action(app, a)));
        // As many of them in sight as fit under their app.
        self.select(at + many);
        self.top = self.top.min(at);
        self.sel = at + 1;
        self.changed = Some(Instant::now());
    }

    /// Where the actions of an app are in the list, how many, and how much of them is out: the
    /// ones that are open, which are rows of it, and the ones that go, which are not any more.
    fn out(&self) -> (Option<Out>, Option<Out>) {
        let of = |id: &str, on: bool| pour::open(&format!("{OUT}{id}"), on);
        let open = self.unfolded().zip(self.more.as_ref()).map(|(at, id)| {
            let n = self.rows.iter().filter(|r| matches!(r, Row::Action(..))).count();
            Out { at, n, t: of(id, true) }
        });
        let going = self.going.as_ref().and_then(|(id, rows)| {
            let at = (0..self.rows.len()).find(|&i| self.app(i).is_some_and(|a| a.entry.id == *id) && matches!(self.rows[i], Row::App(_)))?;
            Some(Out { at, n: rows.len(), t: of(id, false) }).filter(|o| o.t > 0.0)
        });
        (open, going)
    }

    /// The app whose actions are in the list.
    fn unfolded(&self) -> Option<usize> {
        let first = self.rows.iter().position(|r| matches!(r, Row::Action(..)))?;
        first.checked_sub(1)
    }

    fn wheel(&mut self, dir: ScrollDir) {
        let last = self.rows.len().saturating_sub(SEEN);
        self.top = match dir {
            ScrollDir::Up => self.top.saturating_sub(1),
            ScrollDir::Down => (self.top + 1).min(last),
        };
    }
}

fn off_thread(f: impl FnOnce() -> Result<(), String> + Send + 'static) {
    std::thread::spawn(move || {
        if let Err(e) = f() {
            eprintln!("nosbar: {e}");
        }
    });
}
/// Leave the notch and do `f` off the UI thread.
fn leave(f: impl FnOnce() -> Result<(), String> + Send + 'static) -> Vec<Msg> {
    off_thread(f);
    vec![Msg::Close(NOTCH)]
}

fn go(st: &mut State, row: usize, other: bool) -> Vec<Msg> {
    let m = &mut st.notch.launcher;
    let id = m.app(row).map(|a| a.entry.id.clone());
    match (m.rows.get(row).cloned(), id) {
        (Some(Row::App(_)), Some(id)) => {
            let how = if other { How::NewWindow } else { How::Open };
            leave(move || apps::open(&id, &how))
        }
        (Some(Row::Action(_, Do::Own(n))), Some(id)) => {
            let Some(action) = m.app(row).and_then(|a| a.entry.actions.get(n)).map(|a| a.id.clone()) else {
                return Vec::new();
            };
            leave(move || apps::open(&id, &How::Action(action)))
        }
        (Some(Row::Action(_, Do::NewWindow)), Some(id)) => leave(move || apps::open(&id, &How::NewWindow)),
        (Some(Row::Action(_, Do::Pin(on))), Some(id)) => {
            // The topic of the dock brings the change back.
            m.toggle_more(row);
            off_thread(move || apps::pin(&id, on));
            Vec::new()
        }
        (Some(Row::Window(n, _)), _) => {
            let id = m.windows[n].id;
            leave(move || gnome::call("ventana", serde_json::json!({"id": id})).map(drop))
        }
        (Some(Row::Answer(a)), _) => leave(move || apps::copy(&a.plain)),
        (Some(Row::Copy(i)), _) => {
            let link = m.pinboard[i].link.clone();
            leave(move || if link.is_some() { tunnel::copy_address(link.as_deref()) } else { tunnel::command(&["copy"]) })
        }
        (Some(Row::Page(p)), _) => vec![to_page(st, PAGES[p].page)],
        (Some(Row::Run { line, terminal }), _) => leave(move || apps::run(&line, terminal || other)),
        (Some(Row::Web { uri, .. }), _) => leave(move || apps::browse(&uri)),
        _ => Vec::new(),
    }
}

fn to_page(st: &mut State, p: Page) -> Msg {
    if p == Page::Emoji {
        emoji::from_launcher(st);
    }
    Msg::Notch(super::Act::Open(p))
}

// ---------------------------------------------------------------- page

/// The actions of an app on their way out of its row, or back: `n` of them under row `at`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Out {
    at: usize,
    n: usize,
    t: f32,
}
impl Out {
    /// How many rows less than when it is whole.
    fn lacks(&self) -> f32 {
        (1.0 - self.t).max(0.0) * self.n as f32
    }
    fn has(&self) -> f32 {
        self.t * self.n as f32
    }
}

pub fn size(st: &State, _screen: Screen) -> (f32, f32) {
    // The page goes at its own pace to the rows there will be; and what goes back into its row
    // has its room until it is there, or the last rows would be cut.
    let m = &st.notch.launcher;
    let rows = m.rows.len().min(SEEN);
    let left = m.going.as_ref().filter(|_| crate::theme::is_glass()).and_then(|_| m.out().1).map_or(0.0, |o| o.has());
    let more = (m.rows.len() as f32 + left).min(SEEN as f32) - rows as f32;
    let list = if rows == 0 { 0.0 } else { ui::whole(size::BETWEEN) + list::card_of(list::tall(rows) + more * list::step()) };
    (WIDTH, ui::whole(size::MAIN) + list)
}

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    let m = &st.notch.launcher;
    let mut parts = vec![list::field(FIELD, &m.query, g::MAGNIFIER)];
    if !m.rows.is_empty() {
        parts.push(list::card(rows(m)).expand(true));
    }
    ui::column(parts).spacing(size::BETWEEN)
}

fn rows(m: &Model) -> Element<Msg> {
    let top = m.top as f32;
    let shift = tween::value(TOP, top, GLIDE);
    let sel = tween::value(SEL, m.sel as f32, GLIDE);
    let (open, going) = if crate::theme::is_glass() { m.out() } else { (None, None) };
    let pours = open.filter(|o| o.t < 1.0);
    if pours.is_some() || going.is_some() {
        return poured(m, (shift, sel), open, going);
    }
    // Only what is in sight, now and at the end of the glide.
    let first = shift.min(top) as usize;
    let last = ((shift.max(top)).ceil() as usize + SEEN).min(m.rows.len());
    let first = first.min(last);
    let all = (first..last).map(|i| row(m, i, &m.rows[i], (1.0 - (sel - i as f32).abs()).clamp(0.0, 1.0))).collect();
    let at = |e: Element<Msg>, row: f32| e.valign(Align::Start).with(|s| s.margin.top = (row - shift) * list::step());
    ui::scroll("notch/launcher-list", ui::overlay(vec![at(mark(m), sel), at(ui::column(all).spacing(size::ROWS), first as f32)]))
        .on_scroll(|d| msg(Act::Wheel(d)))
}
/// The box of the selection.
fn mark(m: &Model) -> Element<Msg> {
    // The arrow of the app is a cell of the same box, and brings its own fill.
    let cut = tween::value(CUT, f32::from(u8::from(m.unfolds(m.sel))), GLIDE);
    p::cursor().with(|s| {
        s.height = Some(size::MAIN);
        s.margin.right = cut * (size::LEAST + size::SEAM);
        let end = size::SEAM_R + (1.0 - cut) * (size::BOX_R - size::SEAM_R);
        (s.radius.tr, s.radius.br) = (end, end);
    })
}
/// The list while the actions of an app come out of the arrow of its row, or go back: what is
/// under them makes room.
fn poured(m: &Model, (shift, sel): (f32, f32), open: Option<Out>, going: Option<Out>) -> Element<Msg> {
    let step = list::step();
    let is_of = |o: &Out, i: usize| (o.at + 1..=o.at + o.n).contains(&i);
    // Where row `i` is, in rows. The ones of an app are out as far as they are.
    let place = |i: usize| {
        let mut y = i as f32;
        if let Some(o) = &open {
            y = if is_of(o, i) { o.at as f32 + 1.0 + (i - o.at - 1) as f32 * o.t } else if i > o.at { y - o.lacks() } else { y };
        }
        y + going.as_ref().filter(|o| i > o.at).map_or(0.0, |o| o.has())
    };
    let at = |e: Element<Msg>, y: f32| e.valign(Align::Start).with(|s| s.margin.top = (y - shift) * step);
    let last = m.rows.len().saturating_sub(1);
    let (a, b) = ((sel.max(0.0) as usize).min(last), (sel.max(0.0).ceil() as usize).min(last));
    // From one of the actions that go to the row they go back to: it was where it is seen.
    let back = going.as_ref().is_some_and(|o| m.sel <= o.at && open.is_none());
    let mut all = vec![at(mark(m), if back { sel } else { place(a) + (place(b) - place(a)) * sel.fract() })];
    // It is not over the rows that take the place of the actions: they are under it.
    let cover = |i: usize| if back && i > m.sel { 0.0 } else { (1.0 - (sel - i as f32).abs()).clamp(0.0, 1.0) };
    let seen = |y: f32| y > shift - 1.0 && y < shift + SEEN as f32;
    all.extend((0..m.rows.len()).filter(|&i| !open.as_ref().is_some_and(|o| is_of(o, i)) && seen(place(i))).map(|i| at(row(m, i, &m.rows[i], cover(i)), place(i))));
    let gap = ui::whole(size::ROWS);
    // The arrow is at the end of the row.
    let mouth = Mouth::before(0.0, size::LEAST, WIDTH - 2.0 * list::AIR);
    let block = |o: &Out, rows: Vec<Element<Msg>>| {
        let rows = rows.into_iter().map(|e| ui::column(vec![e]).with(|s| s.padding.top = gap)).collect();
        let under = place(o.at) * step + ui::whole(size::MAIN);
        pour::pour(o.t, step, gap, mouth, rows).valign(Align::Start).with(|s| s.margin.top = under - shift * step)
    };
    if let Some(o) = &open {
        all.push(block(o, (o.at + 1..=o.at + o.n).map(|i| row(m, i, &m.rows[i], cover(i))).collect()));
    }
    if let (Some(o), Some((_, rows))) = (&going, &m.going) {
        // They do nothing any more.
        all.push(block(o, rows.iter().map(|r| row(m, usize::MAX, r, 0.0)).collect()).untouched());
    }
    ui::scroll("notch/launcher-list", ui::overlay(all)).on_scroll(|d| msg(Act::Wheel(d)))
}

/// A glyph where the apps have their icon.
fn tile(glyph: &str, cover: f32) -> Element<Msg> {
    list::square(glyph, k::accent_ink(), cover)
}

/// The icon of an app, or a square with a window for one that has none.
pub fn icon(file: Option<&str>, cover: f32) -> Element<Msg> {
    let Some(file) = file else { return tile(g::APP_WINDOW, cover) };
    let gen = {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut h = DefaultHasher::new();
        file.hash(&mut h);
        h.finish()
    };
    let file = file.to_owned();
    ui::canvas(gen, move |w, _| apps::icon_image(&file, w).map(|p| (*p).clone())).expand(false).valign(Align::Center).with(|s| {
        s.width = Some(ICON);
        s.height = Some(ICON);
    })
}

/// Row `i`, with `cover` of it under the box of the selection.
fn row(m: &Model, i: usize, r: &Row, cover: f32) -> Element<Msg> {
    let second = move |e: Element<Msg>| list::second(e, cover);
    let small = move |t: &str| second(k::label(t, size::SMALL, FontWeight::Normal));
    let texts = |name: &str, detail: &str| list::says(list::name(name), (!detail.is_empty()).then(|| small(detail)));
    let copies = || second(k::glyph(g::COPY, size::ROW_ICON));
    let dot = || {
        ui::row(vec![]).valign(Align::Center).with(|s| {
            s.width = Some(6.0);
            s.height = Some(6.0);
            s.radius = Radius::all(3.0);
            s.background = Some(k::accent());
        })
    };
    let mut arrow = None;
    let parts = match r {
        Row::App(n) => {
            let Some(app) = m.index.as_ref().and_then(|x| x.apps.get(*n)) else { return ui::spacer() };
            let e = &app.entry;
            let mut parts = vec![icon(app.icon.as_deref(), cover), texts(&e.name, m.told_apart(*n))];
            if m.running.contains(&e.id) {
                parts.push(dot());
            }
            if cover > 0.0 && m.unfolds(i) {
                let open = k::open(&format!("notch/launcher-more/{}", e.id), m.more.as_ref() == Some(&e.id));
                let caret = ui::rotated_text(g::CARET_RIGHT, 90.0 * open).with(|s| {
                    (s.font, s.font_size) = (Some(Font::Phosphor), Some(18.0));
                    (s.color, s.raw_color) = (Some(p::dim_raised()), true);
                });
                arrow = Some(p::faced(Over::Card, Is::Plain, caret, msg(Act::More(i))).with(|s| (s.width, s.opacity) = (Some(size::LEAST), cover)));
            }
            parts
        }
        Row::Action(n, a) => {
            let (glyph, name) = match a {
                // Anything an app may call its own: only the words say it, but for its new window.
                Do::Own(a) => {
                    let own = m.index.as_ref().and_then(|x| x.apps.get(*n)?.entry.actions.get(*a));
                    (if own.is_some_and(another) { ic::NEW_WINDOW } else { "" }, own.map_or("", |a| &*a.name))
                }
                Do::NewWindow => (ic::NEW_WINDOW, cfg::tr("Ventana nueva", "New window")),
                Do::Pin(true) => (ic::DOCK_PIN, cfg::tr("Fijar en el dock", "Pin to dock")),
                Do::Pin(false) => (ic::DOCK_UNPIN, cfg::tr("Quitar del dock", "Unpin from dock")),
            };
            let mark = if glyph.is_empty() { ui::spacer() } else { list::second(k::glyph(glyph, size::ROW_ICON).halign(Align::Center).valign(Align::Center), 1.0) };
            let name = k::label(name, size::NAME, FontWeight::Medium).valign(Align::Center).expand(true);
            vec![mark.expand(false).with(|s| s.width = Some(ICON)), name]
        }
        Row::Window(n, app) => {
            let Some(w) = m.windows.get(*n) else { return ui::spacer() };
            let app = app.and_then(|a| m.index.as_ref()?.apps.get(a));
            let name = app.map_or("", |a| &a.entry.name);
            vec![icon(app.and_then(|a| a.icon.as_deref()), cover), texts(&w.title, if name == w.title { "" } else { name }), dot()]
        }
        Row::Answer(a) => {
            let shown = k::label(&*a.shown, size::NOTE, FontWeight::Bold);
            vec![tile(CALCULATOR, cover), list::says(shown, Some(small(&a.sum))), copies()]
        }
        Row::Copy(p) => {
            let Some(p) = m.pinboard.get(*p) else { return ui::spacer() };
            vec![tile(p.glyph, cover), texts(&p.text, &p.name), copies()]
        }
        Row::Page(p) => {
            let p = &PAGES[*p];
            vec![tile(p.glyph, cover), texts(cfg::tr(p.name.0, p.name.1), "")]
        }
        Row::Run { line, terminal } => {
            let glyph = if *terminal { TERMINAL_WINDOW } else { TERMINAL };
            vec![tile(glyph, cover), texts(line, if *terminal { cfg::tr("En la terminal", "In terminal") } else { "" })]
        }
        Row::Web { name, site, .. } => {
            vec![tile(if site.is_empty() { g::LINK } else { ic::WEB_SEARCH }, cover), texts(name, site)]
        }
    };
    // The box of the selection goes under the row: the pointer selects as it
    // moves, and one that was just there shows nothing.
    let e = list::row(parts).on_click(msg(Act::Go(i, false)));
    let e = p::joined(arrow.is_some(), std::iter::once(e).chain(arrow).collect());
    e.on_hover(move |over| if over { msg(Act::Hover(i)) } else { Msg::Many(Vec::new()) }).on_right_click(msg(Act::More(i)))
}

// ---------------------------------------------------------------- events

/// An app's own way to open another window.
fn another(a: &apps::Action) -> bool {
    a.id.replace(['-', '_'], "").eq_ignore_ascii_case("newwindow")
}

/// Without a glide: another list.
fn jump(m: &Model) {
    for (key, at) in [(SEL, m.sel as f32), (TOP, m.top as f32), (CUT, f32::from(u8::from(m.unfolds(m.sel))))] {
        tween::glide(key, at, at, 0);
    }
}

pub fn opened(st: &mut State) -> Vec<Msg> {
    let windows = windows(st);
    let links = bar_vpn::links(st).iter().map(|l| {
        let name = k::vstr(l, "name").to_owned();
        Pinned { glyph: bar_vpn::SHIELD, text: k::vstr(l, "address").into(), link: Some(name.clone()), name }
    });
    let target = Some(bar_vpn::target(st)).filter(|t| !t.is_empty());
    let target = target.map(|t| Pinned { glyph: bar_vpn::CROSSHAIR, text: t.into(), name: "Target".into(), link: None });
    let pinboard = links.chain(target).collect();
    let rog = super::rog::available(st);
    let keys = super::keys::available(st);
    let m = &mut st.notch.launcher;
    m.rog = rog;
    m.keys = keys;
    m.query.clear();
    m.index = apps::index();
    m.running = apps::running();
    m.pinned = apps::pinned();
    m.windows = windows;
    m.pinboard = pinboard;
    m.search();
    jump(m);
    Vec::new()
}

pub fn closed(_st: &mut State) -> Vec<Msg> {
    Vec::new()
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    let m = &mut st.notch.launcher;
    match act {
        Act::Go(row, other) => return go(st, row, other),
        Act::More(row) => {
            m.toggle_more(row);
            // The pointer is still on the app: so is the highlight, with its
            // arrow, and another click folds it again.
            if let Some(at) = m.more.as_ref().and_then(|_| m.unfolded()) {
                m.sel = at;
            }
            return pour::fades(NOTCH);
        }
        Act::Hover(row) => {
            if m.changed.is_none_or(|t| t.elapsed() > STILL) && row < m.rows.len() {
                m.sel = row;
            }
        }
        Act::Wheel(d) => m.wheel(d),
    }
    Vec::new()
}

/// Escape goes back a step: the actions, the text, the notch.
pub fn key(st: &mut State, key: &KeyPress) -> Option<Vec<Msg>> {
    let m = &mut st.notch.launcher;
    match key {
        KeyPress::Escape if m.more.is_some() => m.toggle_more(m.sel),
        KeyPress::Escape if !m.query.is_empty() => return Some(typed(st, String::new())),
        _ => return None,
    }
    Some(Vec::new())
}

/// The keys of the list, before the search field gets them.
pub fn chord(st: &mut State, c: Chord) -> Option<Vec<Msg>> {
    let (key, mods) = (c.key, c.mods);
    const CTRL: u16 = 0x04;
    let m = &mut st.notch.launcher;
    let has_actions = !m.actions(m.sel).is_empty();
    match key {
        KeyPress::Down | KeyPress::Tab => m.step(1),
        KeyPress::Up | KeyPress::BackTab => m.step(-1),
        KeyPress::PageDown => m.step(SEEN as isize),
        KeyPress::PageUp => m.step(-(SEEN as isize)),
        KeyPress::Home if m.query.is_empty() => m.step(isize::MIN),
        KeyPress::End if m.query.is_empty() => m.step(isize::MAX),
        KeyPress::Right if c.end && m.more.is_none() && has_actions => m.toggle_more(m.sel),
        KeyPress::Left if m.more.is_some() => m.toggle_more(m.sel),
        KeyPress::Enter => return Some(go(st, st.notch.launcher.sel, mods & CTRL != 0)),
        _ => return None,
    }
    Some(Vec::new())
}

pub fn typed(st: &mut State, text: String) -> Vec<Msg> {
    // "cc " goes to the clipboard, and what follows is for its field.
    if let Some((word, rest)) = text.split_once(' ') {
        if let Some(p) = PAGES.iter().find(|p| !p.prefix.is_empty() && p.prefix == word) {
            let mut out = vec![to_page(st, p.page)];
            let field = match p.page {
                Page::Clipboard => "notch/clipboard",
                Page::Emoji => "notch/emoji",
                Page::Wallpapers => "notch/wallpapers",
                _ => "notch/notes",
            };
            if !rest.is_empty() {
                out.push(Msg::Input(field, rest.into()));
            }
            return out;
        }
    }
    let m = &mut st.notch.launcher;
    m.query = text;
    m.search();
    jump(m);
    Vec::new()
}

pub fn submit(st: &mut State) -> Vec<Msg> {
    go(st, st.notch.launcher.sel, false)
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    if name == "launcher" && page(st) == Some(Page::Launcher) {
        let m = &mut st.notch.launcher;
        m.again();
        jump(m);
    }
    Vec::new()
}

pub fn timer(_st: &mut State, _id: &'static str) -> Vec<Msg> {
    Vec::new()
}

/// For the pictures: the rows with an icon of ours or of the font, `from` the
/// first one in sight.
#[cfg(test)]
pub(super) fn every_kind(st: &mut State, from: usize) {
    let app = apps::App::new(apps::Entry { id: "a.desktop".into(), name: "Navegador".into(), ..Default::default() });
    let run = |terminal| Row::Run { line: "ls -la ~/src".into(), terminal };
    let web = |name: &str, site: &str| Row::Web { uri: String::new(), name: name.into(), site: site.into() };
    let mut rows = vec![Row::App(0), Row::Action(0, Do::NewWindow), Row::Action(0, Do::Pin(true)), Row::Action(0, Do::Pin(false))];
    rows.extend([run(false), run(true), web("receta de mole", "Google"), web("github.com", "")]);
    rows.extend((0..PAGES.len()).map(Row::Page));
    let m = &mut st.notch.launcher;
    m.index = Some(Arc::new(Index { apps: vec![app], ..Default::default() }));
    (m.rows, m.sel, m.top) = (rows, from, from);
}

/// For the measures: a full list of apps that have something else to do.
#[cfg(test)]
pub(super) fn six_apps(st: &mut State) {
    let app = |i: usize| apps::App::new(apps::Entry { id: format!("{i}.desktop"), name: format!("App {i}"), ..Default::default() });
    let m = &mut st.notch.launcher;
    m.index = Some(Arc::new(Index { apps: (0..6).map(app).collect(), ..Default::default() }));
    m.pinned = Some(HashSet::new());
    (m.rows, m.sel, m.top) = ((0..6).map(Row::App).collect(), 0, 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        for (text, uri) in [
            ("github.com/x", "https://github.com/x"),
            ("http://a", "http://a"),
            ("10.10.11.5", "http://10.10.11.5"),
            ("10.10.11.5:8080/login?a=b", "http://10.10.11.5:8080/login?a=b"),
            ("localhost:3000", "http://localhost:3000"),
            ("sub.example.co.uk", "https://sub.example.co.uk"),
        ] {
            assert_eq!(address(text).as_deref(), Some(uri), "{text}");
        }
        for text in ["firefox", "localhost", "3.14", "a b.com", "1.2.3", "main.c", "x.y:z", "http://", "...", "300.1.1.1"] {
            assert_eq!(address(text), None, "{text}");
        }
        assert_eq!(escaped("¿qué es c++?"), "%C2%BFqu%C3%A9+es+c%2B%2B%3F");
    }

    #[test]
    fn what_the_field_understands() {
        let of = |q: &str| find(None, &[], q);
        assert!(of("").is_empty() && of(">").is_empty());
        assert!(matches!(&of("> ls -la")[..], [Row::Run { line, terminal: false }, Row::Run { terminal: true, .. }] if line == "ls -la"));
        assert!(matches!(&of("2+2")[..], [Row::Answer(a), Row::Web { .. }] if a.plain == "4"));
        let page = |r: &Row| match r {
            Row::Page(p) => Some(PAGES[*p].page),
            _ => None,
        };
        for (text, p) in [("cc", Page::Clipboard), ("portapapeles", Page::Clipboard), ("emo", Page::Emoji), ("reboot", Page::Power)] {
            assert_eq!(page(&of(text)[0]), Some(p), "{text}");
        }
        assert!(matches!(&of("cats & dogs")[..], [Row::Web { uri, name, .. }] if uri.ends_with("cats+%26+dogs") && name == "cats & dogs"));
    }

    #[test]
    fn the_address_and_the_target_are_copied_from_here() {
        let one = |text: &str, name: &str, link: Option<&str>| Pinned { glyph: "", text: text.into(), name: name.into(), link: link.map(Into::into) };
        let mut m = Model { pinboard: vec![one("10.10.14.7", "tun0", Some("tun0")), one("box.htb", "Target", None)], ..Model::default() };
        let mut of = |q: &str| {
            m.query = q.into();
            m.search();
            let at: Vec<_> = m.rows.iter().enumerate().filter_map(|(i, r)| if let Row::Copy(n) = r { Some((i, *n)) } else { None }).collect();
            assert!(q.is_empty() || matches!(m.rows.last(), Some(Row::Web { .. } | Row::Run { .. })), "{q}");
            at
        };
        for q in ["vpn", "IP", "tun0 "] {
            assert_eq!(of(q), [(0, 0)], "{q}");
        }
        assert_eq!((of("target"), of("objetivo")), (vec![(0, 1)], vec![(0, 1)]));
        // The start of a word, or what it is: after everything else.
        assert_eq!((of("targ").len(), of("10.10").len(), of("box").len()), (1, 1, 1));
        assert!(of("").is_empty() && of("t").is_empty() && of(">vpn").is_empty() && of("firefox").is_empty());
    }

    #[test]
    fn open_windows_by_their_title() {
        let app = |name: &str| {
            apps::App::new(apps::Entry { id: format!("{name}.desktop"), name: name.into(), ..Default::default() })
        };
        let index = Index { apps: vec![app("kitty"), app("Burp Suite")], ..Default::default() };
        let window = |id: u64, app: &str, title: &str| Window { id, app: app.into(), title: title.into() };
        let open = [window(1, "kitty", "nmap 10.10.11.5"), window(2, "kitty", "kitty"), window(3, "Burp Suite", "Burp Suite - proyecto")];
        let of = |q: &str| find(Some(&index), &open, q).into_iter().filter(|r| !matches!(r, Row::Web { .. })).collect::<Vec<_>>();
        assert_eq!(of("nmap"), [Row::Window(0, Some(0))]);
        // The app goes to its only window; with two, each has its row.
        assert_eq!(of("burp"), [Row::App(1)]);
        assert_eq!(of("proyecto"), [Row::Window(2, Some(1))]);
        assert_eq!(of("kitty"), [Row::App(0), Row::Window(1, Some(0))]);
        assert!(!of("n").iter().any(|r| matches!(r, Row::Window(..))), "one letter is in every title");
    }

    #[test]
    fn every_app_can_be_pinned_and_opened_again() {
        let entry = |id: &str, actions: &[&str]| {
            apps::App::new(apps::Entry {
                id: id.into(),
                name: id.into(),
                actions: actions.iter().map(|a| apps::Action { id: (*a).into(), name: (*a).into(), exec: String::new() }).collect(),
                ..Default::default()
            })
        };
        let index = Index { apps: vec![entry("a", &[]), entry("b", &["new-window"])], ..Default::default() };
        let mut m = Model { index: Some(Arc::new(index)), rows: vec![Row::App(0), Row::App(1)], ..Model::default() };
        // No dock and nothing running: nothing to show.
        assert!(m.actions(0).is_empty());
        m.pinned = Some(["b".to_owned()].into());
        m.running = ["a".to_owned(), "b".to_owned()].into();
        assert_eq!(m.actions(0), [Do::NewWindow, Do::Pin(true)]);
        assert_eq!(m.actions(1), [Do::Own(0), Do::Pin(false)]);
        assert!(m.unfolds(0) && m.unfolds(1));
        m.toggle_more(0);
        assert_eq!((m.rows.len(), m.sel, m.unfolded()), (4, 1, Some(0)));
        m.toggle_more(1);
        assert_eq!((m.rows.len(), m.sel, m.unfolded()), (2, 0, None));
    }

    /// With the keys the highlight goes to the first action; with the pointer it
    /// stays under it, where the arrow is.
    #[test]
    fn a_click_on_the_arrow_leaves_the_highlight_on_the_app() {
        let mut st = super::super::super::ShellApp::new().st;
        six_apps(&mut st);
        update(&mut st, Act::More(2));
        let m = &st.notch.launcher;
        assert_eq!((m.rows.len(), m.sel, m.unfolded()), (7, 2, Some(2)));
        update(&mut st, Act::More(2));
        let m = &st.notch.launcher;
        assert_eq!((m.rows.len(), m.sel, m.more.is_none()), (6, 2, true));
    }

    /// On glass the actions come out of the arrow and go back into it: the rows there are in the
    /// list are the same at once, and what is drawn of them follows. In ink they are just there.
    #[test]
    fn the_actions_pour_out_of_their_row() {
        use crate::theme::{scoped_palette, Palette};
        let mut st = super::super::super::ShellApp::new().st;
        six_apps(&mut st);
        let texts = |st: &State| {
            let (w, h) = size(st, st.screen);
            ui::texts(&view(st, st.screen), w, h).into_iter().map(|t| t.0).collect::<Vec<_>>()
        };
        scoped_palette(Some(Palette::Glass));
        let pins = |t: &[String]| t.iter().any(|t| t == cfg::tr("Fijar en el dock", "Pin to dock"));
        for (act, open) in [(2, true), (2, false), (2, true), (4, true)] {
            update(&mut st, Act::More(act));
            let m = &st.notch.launcher;
            assert_eq!(m.out().0.is_some(), open);
            assert_eq!(m.rows.iter().filter(|r| matches!(r, Row::Action(..))).count(), usize::from(open), "one at a time");
            let now = tween::at_rest(|| texts(&st));
            assert_eq!(pins(&now), open, "{now:?}");
        }
        // What goes has its room until it is back, and then the page is as it was.
        let t0 = std::time::Instant::now();
        let at = |ms: u64| ui::transition::set_now(Some(t0 + Duration::from_millis(ms)));
        at(0);
        let few = &mut super::super::super::ShellApp::new().st;
        six_apps(few);
        few.notch.launcher.rows.truncate(2);
        let small = size(few, few.screen).1;
        update(few, Act::More(0));
        for ms in (0..1000).step_by(8) {
            at(ms);
            let _ = view(few, few.screen);
        }
        let big = size(few, few.screen).1;
        update(few, Act::More(0));
        let (mut last, mut steps) = (big, 0);
        for ms in (1000..2000).step_by(8) {
            at(ms);
            let now = size(few, few.screen).1;
            assert!(now <= last + 0.01 && now >= small - 0.01, "{ms}: {last} {now}");
            steps += u32::from(now < last);
            last = now;
        }
        assert!(big > small && last == small && (steps > 5 || ui::transition::motion() != ui::transition::Motion::Full), "{small} {big} {last} in {steps}");
        ui::transition::set_now(None);
        // The one that goes is no row any more, nor does it do anything.
        let m = &st.notch.launcher;
        assert!(m.going.as_ref().is_some_and(|(id, rows)| id == "2.desktop" && rows.len() == 1));
        scoped_palette(None);
        let s = &mut st;
        update(s, Act::More(5));
        assert!(s.notch.launcher.rows.len() == 7);
    }

    fn list(heights: &[Row]) -> Model {
        Model { rows: heights.to_vec(), ..Model::default() }
    }

    #[test]
    fn the_selection_stays_in_sight() {
        let mut m = list(&vec![Row::App(0); 20]);
        m.step(-1);
        assert_eq!((m.sel, m.top), (0, 0));
        m.step(6);
        assert_eq!((m.sel, m.top), (6, 1));
        m.step(isize::MAX);
        assert_eq!((m.sel, m.top), (19, 14));
        m.step(-5);
        assert_eq!((m.sel, m.top), (14, 14));
        m.step(-1);
        assert_eq!((m.sel, m.top), (13, 13));
        m.step(isize::MIN);
        assert_eq!((m.sel, m.top), (0, 0));
        for _ in 0..30 {
            m.wheel(ScrollDir::Down);
        }
        assert_eq!((m.sel, m.top), (0, 14), "the wheel leaves the selection where it was");
        // Nothing to move over.
        let mut m = list(&[]);
        m.step(1);
        m.wheel(ScrollDir::Down);
        assert_eq!((m.sel, m.top), (0, 0));
    }
}
