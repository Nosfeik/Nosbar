//! The recordings: a page of the same window with a tile for each, the first
//! one to record another.

use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::app::{coming, Msg, Of, Reply, ShelfMsg, Studio};
use super::keys::{Action, CTRL, SHIFT};
use super::view::{action, clock, header, tag};
use crate::editor::view::{
    button, choice, choice_text, coming as comes, dim, fill, floating, glyph, hash_of, label, menu_item, named_button, scrim, strong, tile, Look,
    EDGE, HEADER, INNER,
};
use crate::editor::{app::WINDOW, thumbs};
use super::outgoing::{bytes, Order};
use crate::services::recorder::library::{self, Filter, Item, Since, Sort};
use crate::settings::tr;
use crate::ui::{self, Align, Edges, Effect, Element, KeyPress, Radius, Style, WindowAction};
use crate::views::notch::kit::{self, common, common_hover, ic, pane};

const PAD: f32 = 18.0;
const GAP: f32 = 14.0;
/// The least a tile takes.
const TILE: f32 = 230.0;
/// Under the picture: the name and what is said of it.
const TEXT: f32 = 60.0;
/// The search and the order; and under them the filters, or what is done with
/// the ones that are chosen.
const BAR: f32 = TOP + 46.0;
const TOP: f32 = 46.0;

/// What a window takes to be out of the screen, and some more.
const AWAY: std::time::Duration = std::time::Duration::from_millis(450);

const SORTS: [Sort; 4] = [Sort::Newest, Sort::Oldest, Sort::Name, Sort::Longest];

fn sort_name(s: Sort) -> &'static str {
    match s {
        Sort::Newest => tr("Recientes", "Newest"),
        Sort::Oldest => tr("Antiguas", "Oldest"),
        Sort::Name => tr("Nombre", "Name"),
        Sort::Longest => tr("Duración", "Length"),
    }
}

const SINCES: [Since; 4] = [Since::Ever, Since::Today, Since::Week, Since::Month];
const OUTS: [Option<bool>; 3] = [None, Some(true), Some(false)];

fn since_name(s: Since) -> &'static str {
    match s {
        Since::Ever => tr("Todas", "All"),
        Since::Today => tr("Hoy", "Today"),
        Since::Week => tr("Semana", "Week"),
        Since::Month => tr("Mes", "Month"),
    }
}

fn out_name(o: Option<bool>) -> &'static str {
    match o {
        None => tr("Todas", "All"),
        Some(true) => tr("Exportadas", "Exported"),
        Some(false) => tr("Sin exportar", "Not exported"),
    }
}

#[derive(Default)]
pub struct Shelf {
    /// None: being read.
    pub items: Option<Vec<Item>>,
    pub covers: HashMap<PathBuf, PathBuf>,
    query: String,
    sort: Sort,
    filter: Filter,
    sel: Option<PathBuf>,
    /// The ones that are chosen, to do something with all of them.
    marked: Vec<PathBuf>,
    /// Where a run of them starts, and what was chosen before it.
    anchor: Option<(PathBuf, Vec<PathBuf>)>,
    /// The name being written.
    naming: Option<(PathBuf, String)>,
    /// The one of a new folder.
    new_folder: String,
    deleting: Vec<PathBuf>,
    /// The trash did not take it: the question is if it goes for good.
    pub for_good: bool,
    /// Here to take one for the project that is open.
    pub adding: bool,
    over: Option<PathBuf>,
    pub dropping: bool,
    /// Tiles side by side in the last view, and how high one is.
    cols: Cell<usize>,
    cell: Cell<(f32, f32)>,
}

impl Shelf {
    fn shown(&self) -> Vec<&Item> {
        let mut v = library::search(self.items.as_deref().unwrap_or_default(), &self.query, self.sort);
        let now = chrono::Local::now();
        v.retain(|i| self.filter.takes(i, now));
        v
    }

    /// The chosen ones that are in view.
    pub fn marked(&self) -> Vec<&Item> {
        let mut v = self.shown();
        v.retain(|i| self.marked.contains(&i.dir));
        v
    }

    /// What is done is done to these: the chosen ones, or the picked one.
    pub fn chosen(&self) -> Vec<PathBuf> {
        let v: Vec<PathBuf> = self.marked().into_iter().map(|i| i.dir.clone()).collect();
        if v.is_empty() { self.picked().into_iter().collect() } else { v }
    }

    /// Choose one, or not any more.
    fn mark(&mut self, dir: &Path) {
        match self.marked.iter().position(|d| d == dir) {
            Some(i) => drop(self.marked.remove(i)),
            None => self.marked.push(dir.to_path_buf()),
        }
        self.anchor = Some((dir.to_path_buf(), self.marked.clone()));
        self.pick(dir);
    }

    /// From where the last one was chosen to `dir`.
    fn mark_to(&mut self, dir: &Path) {
        let from = self.anchor.take().unwrap_or_else(|| (self.picked().unwrap_or_else(|| dir.to_path_buf()), self.marked.clone()));
        let dirs: Vec<PathBuf> = self.shown().iter().map(|i| i.dir.clone()).collect();
        let at = |d: &Path| dirs.iter().position(|x| x == d);
        if let (Some(a), Some(b)) = (at(&from.0).or(at(dir)), at(dir)) {
            self.marked = from.1.clone();
            for d in &dirs[a.min(b)..=a.max(b)] {
                if !self.marked.contains(d) {
                    self.marked.push(d.clone());
                }
            }
        }
        self.anchor = Some(from);
        self.pick(dir);
    }

    pub fn mark_picked(&mut self) {
        if let Some(d) = self.picked() {
            self.mark(&d);
        }
    }

    /// All of them; if they already are, none.
    pub fn mark_all(&mut self) {
        let all: Vec<PathBuf> = self.shown().iter().map(|i| i.dir.clone()).collect();
        self.marked = if self.marked().len() == all.len() { Vec::new() } else { all };
        self.anchor = None;
    }

    /// False: there was none.
    pub fn unmark(&mut self) -> bool {
        self.anchor = None;
        !std::mem::take(&mut self.marked).is_empty()
    }

    /// One is somewhere else, or nowhere.
    pub fn left(&mut self, dir: &Path) {
        self.marked.retain(|d| d != dir);
        self.anchor = None;
    }

    pub fn picked(&self) -> Option<PathBuf> {
        self.sel.clone().filter(|s| self.shown().iter().any(|i| i.dir == *s))
    }

    pub fn pick(&mut self, dir: &Path) {
        self.sel = Some(dir.to_path_buf());
    }

    /// The project that was open is the one picked when it comes back.
    pub fn note(&mut self, dir: &Path) {
        self.query.clear();
        self.unmark();
        self.pick(dir);
    }

    pub fn ask_delete(&mut self) {
        (self.deleting, self.for_good) = (self.chosen(), false);
        coming("confirm");
    }

    /// The trash did not take it.
    pub fn ask_for_good(&mut self, dir: PathBuf) {
        // One more of the same.
        if self.for_good && !self.deleting.is_empty() {
            return self.deleting.push(dir);
        }
        (self.deleting, self.for_good) = (vec![dir], true);
        coming("confirm");
    }

    /// The projects whose video shows something of `dirs`, but for themselves.
    fn used_by(&self, dirs: &[PathBuf]) -> Vec<&str> {
        self.items.iter().flatten().filter(|i| !dirs.contains(&i.dir) && i.uses.iter().any(|u| dirs.contains(u))).map(|i| i.name.as_str()).collect()
    }

    pub fn asking(&self) -> bool {
        !self.deleting.is_empty()
    }

    /// Start writing another name for the one picked; the field it is in.
    pub fn start_name(&mut self) -> Option<String> {
        let dir = self.picked()?;
        self.naming = Some((dir.clone(), library::name(&dir)));
        Some("st_name".into())
    }

    /// What was being looked for is forgotten. False: nothing was.
    pub fn forget(&mut self) -> bool {
        !std::mem::take(&mut self.query).is_empty()
    }

    /// The folders there are.
    fn groups(&self) -> Vec<String> {
        library::groups(self.items.as_deref().unwrap_or_default())
    }

    /// One thing less open.
    pub fn step_back(&mut self) -> bool {
        !std::mem::take(&mut self.deleting).is_empty() || self.naming.take().is_some()
    }

    /// Where the menu of the picked tile opens.
    pub fn place(&self, _w: f32) -> (f32, f32) {
        let i = self.sel.as_ref().and_then(|s| self.shown().iter().position(|i| i.dir == *s)).map_or(0, |i| i + 1);
        let (w, h) = self.cell.get();
        let cols = self.cols.get().max(1);
        (PAD + (i % cols) as f32 * (w + GAP) + 24.0, HEADER + BAR + (i / cols) as f32 * (h + GAP) + 60.0)
    }
}

impl Studio {
    /// Read the folder again, and make the pictures that are missing.
    pub(super) fn look_at_shelf(&mut self) {
        let have: Vec<PathBuf> = self.shelf.covers.keys().cloned().collect();
        self.looks.read();
        // The settings are this thread's: any other one has the defaults.
        let folder = library::folder();
        self.work(move |tell| {
            let items = library::list(&folder);
            let mut dirs: Vec<(SystemTime, PathBuf)> = items.iter().map(|i| (i.when, i.dir.clone())).collect();
            tell(Reply::Items(items));
            dirs.sort_by(|a, b| b.0.cmp(&a.0));
            for (_, d) in dirs.into_iter().filter(|d| !have.contains(&d.1)) {
                if let Some(c) = library::cover(&d) {
                    tell(Reply::Cover(d, c));
                }
            }
        });
    }

    /// The recording picked in the library, once more.
    pub(super) fn copy_picked(&mut self) {
        if let Some(d) = self.shelf.picked() {
            self.write();
            self.work(move |tell| tell(Reply::Imported(library::duplicate(&d))));
        }
    }

    /// The recordings, in front of the project.
    pub(super) fn shelve(&mut self) {
        self.shelf.adding = false;
        self.write();
        self.library = true;
        self.looks.open = false;
        if let Some(d) = self.dir.clone() {
            // It may not look like it did.
            self.shelf.covers.remove(&d);
            self.shelf.pick(&d);
        }
        self.look_at_shelf();
        self.effects_push(Effect::WindowsChanged);
    }

    /// The same, to take one of them for the project.
    pub(super) fn shelve_to_add(&mut self) {
        self.shelve();
        self.shelf.adding = self.dir.is_some();
    }

    fn open_dir(&mut self, dir: PathBuf) {
        if self.dir.as_ref() == Some(&dir) {
            self.library = false;
            return;
        }
        self.shelf.pick(&dir);
        self.work(move |tell| {
            let p = library::read(&dir);
            tell(Reply::Opened(dir, Box::new(p)));
        });
    }

    pub(super) fn open_picked(&mut self) {
        if let Some(d) = self.shelf.picked() {
            self.open_dir(d);
        }
    }

    pub(super) fn add_picked(&mut self) {
        if let Some(d) = self.shelf.picked() {
            self.work(move |tell| tell(Reply::Clips(library::clips(&d))));
        }
    }

    /// The bar's own capture bar, for a video; this window out of the way
    /// first: what is chosen from is a picture of the screen.
    pub(super) fn record(&mut self) {
        let ask = |words: &[&str]| crate::ipc::try_daemon(&words.iter().map(|w| w.to_string()).collect::<Vec<_>>());
        if ask(&["rec", "status"]).is_none() {
            return self.say(tr("La barra no está abierta", "The bar isn't running"), true);
        }
        self.effects_push(Effect::Window { window: WINDOW, action: WindowAction::Minimize });
        self.work(move |tell| {
            std::thread::sleep(AWAY);
            tell(Reply::Recording(ask(&["screenshot", "bar", "video"]).map_or(Ok(()), |r| r.map(drop))));
        });
    }

    pub(super) fn on_shelf(&mut self, m: ShelfMsg) {
        match m {
            ShelfMsg::Query(q) => self.shelf.query = q,
            ShelfMsg::Sort(s) => self.shelf.sort = s,
            ShelfMsg::Name(n) => {
                if let Some(x) = &mut self.shelf.naming {
                    x.1 = n;
                }
            }
            ShelfMsg::NameDone => {
                if let Some((dir, name)) = self.shelf.naming.take() {
                    let of = dir.clone();
                    self.write();
                    let root = library::folder();
                    self.work(move |tell| tell(Reply::Renamed(of, library::rename(&root, &dir, &name))));
                }
            }
            ShelfMsg::Open(d) => {
                self.shelf.naming = None;
                let mods = ui::pressed_mods();
                if self.shelf.adding {
                    self.on_shelf(ShelfMsg::Add(d));
                } else if mods & SHIFT != 0 {
                    self.shelf.mark_to(&d);
                } else if mods & CTRL != 0 || !self.shelf.marked().is_empty() {
                    self.shelf.mark(&d);
                } else {
                    self.open_dir(d);
                }
            }
            ShelfMsg::Add(d) => {
                self.shelf.pick(&d);
                self.add_picked();
            }
            ShelfMsg::MenuOf(d) => {
                // The menu of one of the chosen ones is of them all.
                if !self.shelf.marked.contains(&d) {
                    self.shelf.unmark();
                }
                self.shelf.pick(&d);
                self.menu = Some(super::app::Menu { of: Of::Tile, at: self.under_press() });
                coming("menu");
            }
            ShelfMsg::Mark(d) => self.shelf.mark(&d),
            ShelfMsg::Unmark => {
                self.shelf.unmark();
            }
            ShelfMsg::Since(s) => self.shelf.filter.since = s,
            ShelfMsg::Out(o) => self.shelf.filter.out = o,
            ShelfMsg::Groups => {
                self.menu = Some(super::app::Menu { of: Of::Groups, at: self.under_press() });
                coming("menu");
            }
            ShelfMsg::Group(g) => (self.shelf.filter.group, self.menu) = (g, None),
            ShelfMsg::Folder(n) => self.shelf.new_folder = n,
            ShelfMsg::MoveNew => {
                let to = self.shelf.new_folder.trim().to_owned();
                if !to.is_empty() {
                    self.move_chosen(to);
                }
            }
            ShelfMsg::MoveTo(g) => self.move_chosen(g),
            ShelfMsg::Delete => {
                let (dirs, for_good) = (std::mem::take(&mut self.shelf.deleting), self.shelf.for_good);
                if !dirs.is_empty() {
                    self.work(move |tell| {
                        for d in dirs {
                            let gone = if for_good { library::erase(&d) } else { library::discard(&d) };
                            tell(Reply::Deleted(d, gone.map_err(|e| (for_good, e))));
                        }
                    });
                }
            }
            ShelfMsg::Keep => self.shelf.deleting.clear(),
            ShelfMsg::Hover(d, on) => {
                if on {
                    self.shelf.over = Some(d);
                } else if self.shelf.over.as_ref() == Some(&d) {
                    self.shelf.over = None;
                }
            }
        }
    }

    /// Below where the pointer went down.
    fn under_press(&self) -> (f32, f32) {
        let (k, at) = (self.ui.get(), ui::pressed_at());
        (at.0 / k, at.1 / k + 8.0)
    }

    /// Where the chosen ones can go, by the picked one.
    pub(super) fn ask_where(&mut self) {
        self.shelf.new_folder.clear();
        self.menu = Some(super::app::Menu { of: Of::MoveTo, at: self.shelf.place(0.0) });
        coming("menu");
    }

    fn move_chosen(&mut self, to: String) {
        self.menu = None;
        self.write();
        let (root, dirs) = (library::folder(), self.shelf.chosen());
        self.work(move |tell| {
            for d in dirs {
                let new = library::move_to(&root, &d, &to);
                tell(Reply::Renamed(d, new));
            }
        });
    }

    pub(super) fn export_chosen(&mut self) {
        let one = |dir: PathBuf| Order { dir, p: None, format: "" };
        self.export_many(self.shelf.chosen().into_iter().map(one).collect());
    }

    /// The arrows walk the tiles, and choose the ones they go over.
    pub(super) fn shelf_key(&mut self, key: KeyPress, mark: bool) {
        if self.shelf.asking() {
            return;
        }
        let dirs: Vec<PathBuf> = self.shelf.shown().iter().map(|i| i.dir.clone()).collect();
        let now = self.shelf.sel.as_ref().and_then(|s| dirs.iter().position(|d| d == s));
        let cols = self.shelf.cols.get().max(1);
        let to = match (key, now) {
            (KeyPress::Enter, _) if self.shelf.adding => return self.add_picked(),
            (KeyPress::Enter, _) => return self.open_picked(),
            (KeyPress::Left, Some(i)) => i.checked_sub(1),
            (KeyPress::Right, Some(i)) => Some(i + 1),
            (KeyPress::Up, Some(i)) => i.checked_sub(cols),
            // Down from a row that is longer than the last: the last one.
            (KeyPress::Down, Some(i)) => Some(if i + cols < dirs.len() { i + cols } else { i.max(dirs.len().saturating_sub(1)) }),
            (KeyPress::Left | KeyPress::Right | KeyPress::Up | KeyPress::Down, None) => Some(0),
            _ => return,
        };
        if let Some((i, d)) = to.and_then(|i| dirs.get(i).map(|d| (i, d))) {
            if mark {
                self.shelf.mark_to(d);
            } else {
                self.shelf.pick(d);
            }
            let (_, h) = self.shelf.cell.get();
            let row = ((i + 1) / cols) as f32;
            let from = row * (h + GAP);
            let view = self.screen.get().height as f32 - HEADER - BAR - EDGE;
            self.effects_push(Effect::Reveal { window: WINDOW.into(), scroll: "st_shelf".into(), from, to: from + h + 2.0 * GAP, view });
        }
    }
}

/// When it was, as short as it can be said.
fn when(t: SystemTime, now: chrono::DateTime<chrono::Local>) -> String {
    use chrono::{Datelike, Timelike};
    let t: chrono::DateTime<chrono::Local> = t.into();
    if t.date_naive() == now.date_naive() {
        return crate::settings::day_time(t.hour(), t.minute());
    }
    crate::settings::format_clock(if t.year() == now.year() { crate::i18n::short_date() } else { crate::i18n::short_date_and_year() }, &t).unwrap_or_default()
}

fn recording(st: &Studio, i: &Item, w: f32, h: f32) -> Element<Msg> {
    let k = st.ui.get();
    let sh = &st.shelf;
    let id = hash_of(&i.dir);
    let on = sh.sel.as_ref() == Some(&i.dir);
    let over = sh.over.as_ref() == Some(&i.dir);
    let cover = sh.covers.get(&i.dir);
    let picture = match cover {
        Some(c) => {
            let p = c.clone();
            let gen = hash_of((c, thumbs::ready(c), k.to_bits()));
            tile(gen, INNER - 2.0, k, move |w, h| thumbs::get(&p, w, h).map(|pm| (*pm).clone()))
        }
        None => ui::row(vec![glyph(ic::VIDEO_FILE, 34.0).expand(true).with(|s| s.color = Some(kit::text3()))]).halign(Align::Fill).valign(Align::Fill),
    };
    let marked = sh.marked.contains(&i.dir);
    let mut layers = vec![picture, tag(&clock(i.len as f64, false)).halign(Align::End).valign(Align::End).with(|s| s.margin = Edges::all(7.0))];
    if over {
        let chip = |icon: &str, msg: Msg, key: &str, tip: &str| {
            ui::row(vec![glyph(icon, 16.0).expand(true)])
                .with(|s| {
                    s.width = Some(30.0);
                    s.height = Some(30.0);
                    s.radius = Radius::all(12.0);
                    s.background = Some(ui::Color::rgba(0, 0, 0, 160));
                    s.color = Some(ui::Color::rgb(255, 255, 255));
                })
                .hover(Style { background: Some(kit::accent()), color: Some(kit::on_accent()), ..Style::new() })
                .on_click(msg)
                .key(format!("{key}_{id:x}"))
                .tooltip(tip)
        };
        let mut v = Vec::new();
        if st.dir.is_some() {
            v.push(chip(ic::CLIP_ADD, Msg::Shelf(ShelfMsg::Add(i.dir.clone())), "st_t_add", Action::AddOpen.name()));
        }
        v.push(chip(ic::MORE, Msg::Shelf(ShelfMsg::MenuOf(i.dir.clone())), "st_t_more", tr("Más", "More")));
        layers.push(ui::row(v).spacing(6.0).halign(Align::End).valign(Align::Start).with(|s| s.margin = Edges::all(7.0)));
    }
    if marked || over && !sh.adding {
        let (ink, back) = if marked { (kit::on_accent(), kit::accent()) } else { (ui::Color::rgb(255, 255, 255), ui::Color::rgba(0, 0, 0, 160)) };
        let check = ui::row(vec![glyph(ic::CHECK, 16.0).expand(true).with(|s| s.opacity = if marked { 1.0 } else { 0.55 })])
            .halign(Align::Start)
            .valign(Align::Start)
            .with(|s| {
                s.width = Some(30.0);
                s.height = Some(30.0);
                s.margin = Edges::all(7.0);
                s.radius = Radius::all(12.0);
                s.background = Some(back);
                s.color = Some(ink);
            })
            .on_click(Msg::Shelf(ShelfMsg::Mark(i.dir.clone())))
            .key(format!("st_t_mark_{id:x}"))
            .tooltip(st.keys.tip(Action::Mark));
        layers.push(check);
    }
    let picture = ui::overlay(layers).halign(Align::Fill).with(|s| {
        s.height = Some(h - TEXT);
        s.radius = Radius::all(INNER - 2.0);
        s.background = Some(common());
    });
    let name = match &sh.naming {
        Some((d, n)) if *d == i.dir => ui::input("st_name", n.clone(), "", |s| Msg::Shelf(ShelfMsg::Name(s)), Some(Msg::Shelf(ShelfMsg::NameDone)))
            .halign(Align::Fill)
            .with(|s| {
                s.height = Some(24.0);
                s.padding = Edges::vh(0.0, 6.0);
                s.radius = Radius::all(8.0);
                s.background = Some(common());
            }),
        _ => strong(label(i.name.clone(), kit::BODY)).with(|s| s.height = Some(24.0)),
    };
    let mut said = vec![dim(label(when(i.when, chrono::Local::now()), 12.0)).valign(Align::Center)];
    if i.sound {
        said.push(dim(glyph(ic::VOLUME, 13.0)));
    }
    if i.camera {
        said.push(dim(glyph(ic::WEBCAM, 13.0)));
    }
    if i.out.is_some() {
        said.push(dim(glyph(ic::EXPORTED, 13.0)).tooltip(tr("Exportada", "Exported")));
    }
    said.push(ui::spacer());
    said.push(dim(label(bytes(i.size), 12.0)).valign(Align::Center));
    let below = ui::column(vec![name, ui::row(said).spacing(7.0).halign(Align::Fill).with(|s| s.height = Some(18.0))]).halign(Align::Fill).with(|s| s.padding = Edges::trbl(5.0, 6.0, 0.0, 6.0));
    let of = i.dir.clone();
    ui::column(vec![picture, below])
        .with(|s| {
            s.width = Some(w);
            s.height = Some(h);
            s.radius = Radius::all(INNER + 2.0);
            s.padding = Edges::all(4.0);
            s.background = Some(if marked { pane().mix(kit::accent(), 0.84) } else if on { common() } else { pane() });
            s.border_width = if on { 2.0 } else { 0.0 };
            s.border_color = Some(kit::accent());
            s.padding = Edges::all(if on { 2.0 } else { 4.0 });
        })
        .hover(fill(common()))
        .on_click(Msg::Shelf(ShelfMsg::Open(i.dir.clone())))
        .on_right_click(Msg::Shelf(ShelfMsg::MenuOf(i.dir.clone())))
        .on_hover(move |o| Msg::Shelf(ShelfMsg::Hover(of.clone(), o)))
        .key(format!("st_t_{id:x}"))
}

/// The first tile: another recording.
fn new_one(st: &Studio, w: f32, h: f32) -> Element<Msg> {
    let dot = ui::row(vec![glyph(ic::RECORD, 30.0).expand(true)]).halign(Align::Center).with(|s| {
        s.width = Some(64.0);
        s.height = Some(64.0);
        s.radius = Radius::all(24.0);
        s.background = Some(kit::alarm());
        s.color = Some(kit::bg());
    });
    let name = strong(label(Action::New.name(), kit::TITLE)).halign(Align::Center);
    let inside = ui::column(vec![dot, name]).spacing(12.0).halign(Align::Center).valign(Align::Center).expand(true);
    ui::column(vec![inside])
        .with(|s| {
            s.width = Some(w);
            s.height = Some(h);
            s.radius = Radius::all(INNER + 2.0);
            s.fill(kit::well());
        })
        .hover(fill(common()))
        .pressed(fill(common_hover()))
        .on_click(Msg::Do(Action::New))
        .key("st_new")
        .tooltip(st.keys.says(Action::New))
}

fn bar(st: &Studio, w: f32) -> Element<Msg> {
    let sh = &st.shelf;
    let mut input = ui::input("st_search", sh.query.clone(), tr("Buscar", "Search"), |s| Msg::Shelf(ShelfMsg::Query(s)), Some(Msg::Nothing));
    if let ui::Kind::Input { autofocus, .. } = &mut input.kind {
        *autofocus = false;
    }
    let search = ui::row(vec![dim(glyph("\u{e30c}", 16.0)), input.expand(true).valign(Align::Center)]).spacing(9.0).valign(Align::Center).with(|s| {
        s.width = Some((w * 0.3).clamp(170.0, 320.0));
        s.height = Some(36.0);
        s.padding = Edges::vh(0.0, 13.0);
        s.radius = Radius::all(14.0);
        s.fill(kit::well());
    });
    let on = SORTS.iter().position(|s| *s == sh.sort);
    let cells = SORTS.iter().map(|s| (choice_text(sort_name(*s)), "", Msg::Shelf(ShelfMsg::Sort(*s)))).collect();
    let a = Action::Import;
    let wide = w > 760.0;
    let import = if wide {
        named_button(a.icon(), a.name(), 36.0, Look::Raised, Some(Msg::Do(a)), "st_import", &st.keys.says(a))
    } else {
        action(st, a, 36.0, Look::Raised)
    };
    let mut order = vec![choice("st_sort", 340.0, 36.0, cells, on)];
    if wide {
        order.insert(0, dim(glyph(ic::SORT, 16.0)).valign(Align::Center));
    }
    ui::row(vec![search, ui::spacer(), ui::row(order).spacing(9.0), import]).spacing(8.0).halign(Align::Fill).valign(Align::Start).with(|s| {
        s.height = Some(TOP);
        s.padding = Edges::trbl(2.0, PAD, 0.0, PAD);
    })
}

/// How many there are and what they take.
fn total(items: &[&Item]) -> Element<Msg> {
    let said = format!("{}  ·  {}", items.len(), bytes(items.iter().map(|i| i.size).sum()));
    ui::row(vec![dim(glyph(ic::WEIGHT, 15.0)), dim(label(said, 13.0)).valign(Align::Center)]).spacing(7.0).valign(Align::Center).key("st_total")
}

/// What is seen; with some of them chosen, what can be done with them.
fn below(st: &Studio, w: f32) -> Element<Msg> {
    let sh = &st.shelf;
    let marked = sh.marked();
    let mut v = Vec::new();
    if let (Some(b), Some(j)) = (&st.batch, &st.exporting) {
        v.push(strong(label(format!("{}/{}", b.at + 1, b.of), kit::BODY)).valign(Align::Center));
        v.push(dim(label(b.name.clone(), 13.0)).valign(Align::Center));
        v.push(ui::spacer());
        v.push(super::view::working(j.done, 240.0, 36.0, Msg::ExportStop, "st_batch_stop"));
    } else if marked.is_empty() {
        let since = SINCES.iter().map(|s| (choice_text(since_name(*s)), "", Msg::Shelf(ShelfMsg::Since(*s)))).collect();
        let out = OUTS.iter().map(|o| (choice_text(out_name(*o)), "", Msg::Shelf(ShelfMsg::Out(*o)))).collect();
        let icon = |i: &str| dim(glyph(i, 16.0)).valign(Align::Center);
        v.push(icon(ic::DATE));
        v.push(choice("st_since", 260.0, 36.0, since, SINCES.iter().position(|s| *s == sh.filter.since)));
        v.push(icon(ic::EXPORTED).with(|s| s.margin.left = 8.0));
        v.push(choice("st_outs", 300.0, 36.0, out, OUTS.iter().position(|o| *o == sh.filter.out)));
        if !sh.groups().is_empty() || sh.filter.group.is_some() {
            let (name, look) = match &sh.filter.group {
                None => (tr("Carpetas", "Folders").to_owned(), Look::Raised),
                Some(g) => (group_name(g), Look::On),
            };
            v.push(named_button(ic::FOLDER, &name, 36.0, look, Some(Msg::Shelf(ShelfMsg::Groups)), "st_groups", ""));
        }
        v.push(ui::spacer());
        if w > 900.0 {
            v.push(total(&sh.shown()));
        }
    } else {
        v.push(button("\u{e4f6}", 36.0, Look::Raised, Some(Msg::Shelf(ShelfMsg::Unmark)), "st_unmark", &format!("{}  Esc", tr("Quitar la selección", "Clear the selection"))));
        v.push(total(&marked));
        v.push(ui::spacer());
        for a in [Action::MarkAll, Action::Export, Action::MoveTo, Action::Delete] {
            let e = if w > 900.0 { named_button(a.icon(), a.name(), 36.0, Look::Raised, st.can(a).then_some(Msg::Do(a)), &format!("st_do_{}", a.id()), &st.keys.says(a)) } else { action(st, a, 36.0, Look::Raised) };
            v.push(if a == Action::Delete { e.on_release() } else { e });
        }
    }
    ui::row(v).spacing(8.0).valign(Align::Start).halign(Align::Fill).with(|s| {
        s.height = Some(BAR - TOP);
        s.padding = Edges::trbl(0.0, PAD, 10.0, PAD);
    })
}

fn group_name(g: &str) -> String {
    if g.is_empty() { tr("Sin carpeta", "No folder").into() } else { g.into() }
}

/// The folders there are, to see the ones of one or to put some there.
pub fn folders(st: &Studio, to_move: bool) -> Vec<Element<Msg>> {
    let sh = &st.shelf;
    let mut v = Vec::new();
    let mut all = sh.groups();
    if to_move {
        let input = ui::input("st_folder", sh.new_folder.clone(), tr("Carpeta nueva", "New folder"), |s| Msg::Shelf(ShelfMsg::Folder(s)), Some(Msg::Shelf(ShelfMsg::MoveNew)));
        v.push(ui::row(vec![dim(glyph(ic::MOVE_TO, 17.0)), input.expand(true).valign(Align::Center)]).spacing(12.0).valign(Align::Center).halign(Align::Fill).with(|s| {
            s.height = Some(36.0);
            s.padding = Edges::vh(0.0, 10.0);
            s.radius = Radius::all(12.0);
            s.background = Some(common());
        }));
        if !all.is_empty() {
            all.push(String::new());
        }
    } else {
        v.push(menu_item(if sh.filter.group.is_none() { ic::CHECK } else { ic::LIBRARY }, tr("Todas", "All"), "", Some(Msg::Shelf(ShelfMsg::Group(None))), "st_g_all"));
        all.push(String::new());
    }
    for (n, g) in all.into_iter().enumerate() {
        let on = !to_move && sh.filter.group.as_ref() == Some(&g);
        let count = sh.items.iter().flatten().filter(|i| i.group == g).count().to_string();
        let msg = Msg::Shelf(if to_move { ShelfMsg::MoveTo(g.clone()) } else { ShelfMsg::Group(Some(g.clone())) });
        v.push(menu_item(if on { ic::CHECK } else if g.is_empty() { ic::LIBRARY } else { ic::FOLDER }, &group_name(&g), &count, Some(msg), &format!("st_g_{n}")));
    }
    v
}

pub fn view(st: &Studio, w: f32, h: f32) -> Element<Msg> {
    let room = w - 2.0 * PAD;
    let cols = (((room + GAP) / (TILE + GAP)).floor() as usize).max(1);
    // On whole pixels, all the same.
    let k = st.ui.get();
    let cw = ((room - GAP * (cols - 1) as f32) / cols as f32 * k).floor() / k;
    let ch = (cw * 0.6).round() + TEXT;
    st.shelf.cols.set(cols);
    st.shelf.cell.set((cw, ch));
    st.lane_w.set(room);
    let mut cells = vec![new_one(st, cw, ch)];
    cells.extend(st.shelf.shown().into_iter().map(|i| recording(st, i, cw, ch)));
    let mut rows = Vec::new();
    let mut it = cells.into_iter().peekable();
    while it.peek().is_some() {
        rows.push(ui::row(it.by_ref().take(cols).collect()).spacing(GAP));
    }
    let list = ui::column(rows).spacing(GAP).with(|s| s.padding = Edges::trbl(0.0, PAD, PAD, PAD));
    let list = ui::scroll("st_shelf", list).expand(true).halign(Align::Fill).valign(Align::Fill).with(|s| s.height = Some(h - HEADER - BAR));
    let start = match st.dir {
        Some(_) => vec![button("\u{e058}", 34.0, Look::Ghost, Some(Msg::Do(Action::Library)), "st_back", &format!("{}  Esc", tr("Volver", "Back")))],
        None => Vec::new(),
    };
    ui::column(vec![header(st, start, Vec::new(), w - 380.0), bar(st, w), below(st, w), list]).halign(Align::Fill).valign(Align::Fill)
}

pub fn question(st: &Studio) -> Option<Element<Msg>> {
    let dirs = &st.shelf.deleting;
    let dir = dirs.first()?;
    let b = |name: &str, look, msg, key: &str| named_button("", name, 40.0, look, Some(msg), key, "").expand(true).halign(Align::Fill);
    let name = library::name(dir);
    let name = if dirs.len() > 1 { dirs.len().to_string() } else { name };
    let ask = if dirs.len() > 1 {
        if st.shelf.for_good { tr("¿Borrar {} grabaciones para siempre?", "Delete {} recordings permanently?") } else { tr("¿Borrar {} grabaciones?", "Delete {} recordings?") }
    } else if st.shelf.for_good { tr("¿Borrar “{}” para siempre?", "Delete “{}” permanently?") } else { tr("¿Borrar “{}”?", "Delete “{}”?") };
    let title = ui::text_with(ask.replace("{}", &name), ui::Ellipsize::Middle, false, None).halign(Align::Center).with(|s| {
        s.font_size = Some(kit::TITLE);
        s.font_weight = Some(ui::FontWeight::Bold);
        s.max_width = Some(330.0);
    });
    let mut head = vec![title];
    // Without it they have a hole.
    let used = st.shelf.used_by(dirs);
    if !used.is_empty() {
        const FEW: usize = 3;
        let names: Vec<String> = used.iter().take(FEW).map(|n| format!("“{n}”")).collect();
        let more = if used.len() > FEW { format!(" +{}", used.len() - FEW) } else { String::new() };
        let used = ui::text_with(format!("{} {}{more}", if dirs.len() > 1 { tr("Las usa", "Used by") } else { tr("La usa", "Used by") }, names.join(", ")), ui::Ellipsize::End, true, None).halign(Align::Center).with(|s| {
            s.max_width = Some(320.0);
            s.color = Some(kit::red());
        });
        head.push(used.key("st_used_by"));
    }
    let card = ui::column(vec![
        ui::column(head).spacing(8.0).halign(Align::Center),
        ui::row(vec![
            b(tr("Cancelar", "Cancel"), Look::Raised, Msg::Shelf(ShelfMsg::Keep), "st_keep"),
            b(Action::Delete.name(), Look::Raised, Msg::Shelf(ShelfMsg::Delete), "st_delete_yes").on_release().with(|s| {
                s.background = Some(kit::alarm());
                s.color = Some(kit::bg());
            }),
        ])
        .spacing(8.0)
        .homogeneous(true)
        .halign(Align::Fill),
    ])
    .spacing(18.0);
    let card = floating(card, kit::PAD, kit::RADIUS).halign(Align::Center).valign(Align::Center).key("st_question").with(|s| {
        s.width = Some(360.0);
        s.padding.top = 20.0;
    });
    Some(comes(scrim(Msg::Shelf(ShelfMsg::Keep), card), "confirm", false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn dates_are_as_short_as_they_can() {
        let at = |y, m, d, h| chrono::Local.with_ymd_and_hms(y, m, d, h, 5, 0).unwrap();
        let now = at(2026, 12, 25, 20);
        assert_eq!(when(at(2026, 12, 25, 9).into(), now), "09:05");
        assert!(when(at(2026, 3, 2, 9).into(), now).to_lowercase().starts_with("mar 2"));
        assert!(when(at(2024, 3, 2, 9).into(), now).ends_with(" 2024"));
    }
}
