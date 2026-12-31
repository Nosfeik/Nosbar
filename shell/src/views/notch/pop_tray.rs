//! Under the tray: the icons that don't fit or are kept away, the list to
//! pick them, and the menu of an icon.

use super::super::{Msg, State};
use super::kit::{self as k, g, vstr};
use super::pieces::{self as p, size, Is, Over};
use super::pour::{self, Mouth};
use super::{bar, bar_tray, pop, tray_drag, tray_own, Act as Notch, Pop, POP, ZONE};
use crate::services::tray;
use crate::settings::tr;
use crate::ui::{self, tween, Align, Edges, Element, FontWeight, KeyPress, Radius, Screen, Side, Transition};
use serde_json::Value;

pub(super) const CELL: f32 = size::LEAST;
const COLUMNS: usize = 5;
/// Rows of a menu and of the list; what a separator has over and under it,
/// besides what there is between two rows.
const ROW: f32 = size::LEAST;
const SEP: f32 = 2.0;
/// The name of a menu, with its buttons.
const HEAD: f32 = size::MAIN;
const LIST: f32 = 240.0;
/// Around the rows of the list.
const EDGE: f32 = 4.0;
const MENU: (f32, f32) = (190.0, 380.0);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Page {
    /// The icons that are not in the bar.
    #[default]
    Rest,
    /// Every icon, to choose where each one goes.
    Pick,
    Menu,
}

#[derive(Default)]
pub struct Model {
    page: Page,
    /// The one to open on.
    next: Option<Page>,
    /// Whose menu it shows, and whose was asked for.
    key: String,
    asked: Option<String>,
    /// Its icon is not in the bar: the menu goes back to the others.
    inside: bool,
    /// Submenus entered, the last one on screen.
    path: Vec<(i64, String)>,
    /// Entry the arrow keys are on.
    at: Option<i64>,
    /// The menu that is on its way back into its icon (`hung`).
    gone: Value,
}

impl Model {
    /// The menu of `key` comes if that is what a click on it does.
    pub fn expect(&mut self, key: &str) {
        self.asked = Some(key.to_owned());
    }
}

#[derive(Clone, Debug)]
pub enum Act {
    /// The menu of this icon (`Item::key`); closes it if it is open.
    Menu(String),
    /// Choose the icons of the bar.
    Edit,
    /// In the bar or behind the arrow, by `Item::app`.
    Hide(String, bool),
    Enter(i64),
    Click(i64),
    Back,
}

/// What the popup hangs from: the arrow or an icon (`bar::anchor`).
pub fn anchor(st: &State) -> String {
    let m = &st.notch.pop_tray;
    if m.page == Page::Menu && !m.inside { format!("tray-{}", m.key) } else { "tray".into() }
}

fn motion(t: Transition) -> Msg {
    Msg::Motion(POP, t.resize(super::frame::POP_CARD))
}
fn page_slide(from: Side) -> Msg {
    motion(Transition::slide(from).on(super::frame::POP_PAGE))
}

/// From a menu to its submenu, and back.
fn menu_slide(st: &State, from: Side) -> Msg {
    if hangs(st) { motion(Transition::slide(from).on(HUNG)) } else { page_slide(from) }
}

// ---------------------------------------------------------------- menu

/// The menu on screen, or the one that goes.
fn tree(st: &State) -> &Value {
    let m = &st.notch.pop_tray;
    if m.page != Page::Menu && !m.gone.is_null() { &m.gone } else { st.topic("tray_tree") }
}
/// The entries of the submenu on screen, and its own.
fn level(st: &State) -> &Value {
    let mut node = &tree(st)["root"];
    for (id, _) in &st.notch.pop_tray.path {
        node = k::items(&node["children"]).iter().find(|n| n["id"].as_i64() == Some(*id)).unwrap_or(node);
    }
    node
}
/// The submenus entered, in a menu that changed: Electron makes all of it
/// again with other ids, so by name too.
fn again(root: &Value, path: &[(i64, String)]) -> Vec<(i64, String)> {
    let mut node = root;
    path.iter()
        .map_while(|(id, name)| {
            let named = |n: &&Value| vstr(n, "label") == name && is_submenu(n);
            let list = k::items(&node["children"]);
            node = list.iter().filter(named).find(|n| n["id"].as_i64() == Some(*id)).or_else(|| list.iter().find(named))?;
            Some((node["id"].as_i64()?, name.clone()))
        })
        .collect()
}
/// What it shows: no hidden entries, and one separator only between two.
pub fn entries(node: &Value) -> Vec<&Value> {
    let mut out: Vec<&Value> = Vec::new();
    for n in k::items(&node["children"]).iter().filter(|n| n["visible"] != false) {
        if n["separator"] != true || out.last().is_some_and(|l| l["separator"] != true) {
            out.push(n);
        }
    }
    if out.last().is_some_and(|l| l["separator"] == true) {
        out.pop();
    }
    out
}
fn is_submenu(n: &Value) -> bool {
    n["submenu"] == true || !k::items(&n["children"]).is_empty()
}
fn usable(n: &Value) -> bool {
    n["separator"] != true && n["enabled"] != false
}
/// The label without its mnemonic: "_Quit" and "Save__as".
fn plain(label: &str) -> String {
    label.replace("__", "\0").replace('_', "").replace('\0', "_")
}

fn check(n: &Value) -> Element<Msg> {
    let checked = n["checked"] == true;
    let radio = vstr(n, "toggle") == "radio";
    let inside = match (checked, radio) {
        (false, _) => ui::row(vec![]),
        (_, true) => ui::row(vec![]).halign(Align::Center).valign(Align::Center).with(|s| {
            s.width = Some(6.0);
            s.height = Some(6.0);
            s.radius = Radius::all(3.0);
            s.background = Some(k::on_accent());
        }),
        _ => k::glyph(g::CHECK, 12.0).with(|s| s.color = Some(k::on_accent())),
    };
    ui::row(vec![inside.expand(true)]).halign(Align::Center).valign(Align::Center).with(|s| {
        s.width = Some(18.0);
        s.height = Some(18.0);
        s.radius = Radius::all(if radio { 9.0 } else { 5.0 });
        let glass = crate::theme::is_glass();
        s.border_width = if checked || glass { 0.0 } else { 2.0 };
        s.border_color = Some(p::dots());
        s.background = if checked { Some(k::accent()) } else { glass.then(k::thick) };
    })
}

/// The mark of the keyboard: these keys are not the ones of `views::focus`,
/// but they look the same.
fn marked(mut e: Element<Msg>, on: bool) -> Element<Msg> {
    if on {
        super::super::focus::light(&mut e, &[], k::accent(), k::text(), k::bg());
    }
    e
}

/// The name of what can't be used, or is not shown. On glass the dim ink is nearly the first
/// one, so that it reads over anything: there it is told by how much there is of it.
fn away(name: Element<Msg>) -> Element<Msg> {
    let name = p::dimmed(name);
    if crate::theme::is_glass() { k::faint(name) } else { name }
}

fn entry_key(id: i64) -> String {
    format!("tray-entry-{id}")
}
/// `lead`: some entry of this menu has a box or an icon before its text.
fn entry(n: &Value, lead: bool, selected: bool) -> Element<Msg> {
    let id = n["id"].as_i64().unwrap_or(0);
    let on = usable(n);
    let mut cells = Vec::new();
    if lead {
        let mark = if vstr(n, "toggle").is_empty() { bar_tray::picture(n, 18.0) } else { Some(check(n)) };
        cells.push(ui::row(vec![mark.unwrap_or_else(|| ui::row(vec![])).expand(true)]).with(|s| {
            s.width = Some(20.0);
            s.opacity = if on { 1.0 } else { 0.5 };
        }));
    }
    let name = p::row_name(&plain(vstr(n, "label")));
    cells.push(if on { name } else { away(name) });
    // All of an entry that can't be used is paler, or its keys say more than its name.
    let aside = |e: Element<Msg>| if on { p::dimmed(e) } else { away(e) };
    if !vstr(n, "shortcut").is_empty() {
        let keys = aside(k::label(vstr(n, "shortcut"), size::SMALL, FontWeight::Normal));
        cells.push(keys.valign(Align::Center).with(|s| s.margin.left = 12.0));
    }
    if is_submenu(n) {
        cells.push(aside(k::glyph(g::CARET_RIGHT, 14.0)).with(|s| s.margin.left = 4.0));
    }
    let act = if is_submenu(n) { Act::Enter(id) } else { Act::Click(id) };
    let row = p::row(Over::Window, Is::Plain, ROW, cells, Msg::Notch(Notch::PopTray(act))).key(entry_key(id));
    if !on {
        let mut row = row;
        (row.on_click, row.hover, row.pressed) = (None, None, None);
        return row;
    }
    let row = row.with(|s| {
        if n["alert"] == true {
            s.color = Some(k::red());
        }
        if selected {
            s.fill(if crate::theme::is_glass() { k::here() } else { k::pane().into() });
        }
    });
    // Nobody knows here what it does: it may quit the app.
    let row = if is_submenu(n) { row } else { row.on_release() };
    marked(row, selected)
}
fn separator() -> Element<Msg> {
    k::hline().with(|s| s.margin = Edges::vh(SEP, size::ENDS))
}

/// The rows of a menu.
fn rows(st: &State) -> Vec<Element<Msg>> {
    let list = entries(level(st));
    let lead = list.iter().any(|n| !vstr(n, "toggle").is_empty() || !vstr(n, "dark").is_empty());
    let at = st.notch.pop_tray.at;
    let row = |n: &Value| if n["separator"] == true { separator() } else { entry(n, lead, at.is_some() && n["id"].as_i64() == at) };
    list.into_iter().map(row).collect()
}
/// The size they want.
fn rows_size(st: &State) -> (f32, f32) {
    let (list, rows) = (entries(level(st)), rows(st));
    let (mut w, mut h) = (MENU.0, list.len().saturating_sub(1) as f32 * ui::whole(size::ROWS));
    for (n, row) in list.into_iter().zip(rows) {
        if n["separator"] == true {
            h += 2.0 * ui::whole(SEP) + ui::whole(1.0);
        } else {
            h += ui::whole(ROW);
            w = w.max(natural(row).0);
        }
    }
    (w.min(MENU.1).ceil(), h)
}
fn natural(e: Element<Msg>) -> (f32, Element<Msg>) {
    super::super::settings::natural_width(e)
}

/// Whether a menu is on screen: its keys are its own (`key`).
pub fn in_menu(st: &State) -> bool {
    st.notch.pop_tray.page == Page::Menu
}
/// `Model::at` on the eye, over the entries.
const EYE: i64 = i64::MIN;
/// What the eye does, where there is one.
fn eye(st: &State) -> Option<(bool, Act)> {
    let m = &st.notch.pop_tray;
    let i = item(st, &m.key).filter(|_| m.path.is_empty() && bar_tray::pill())?;
    let hidden = bar_tray::hidden(i);
    Some((hidden, Act::Hide(vstr(i, "app").to_owned(), !hidden)))
}

/// The icon's name, or the submenu's, with the way back and the eye.
fn head(st: &State) -> Element<Msg> {
    let m = &st.notch.pop_tray;
    let deep = !m.path.is_empty();
    let button = |icon: &str, on: bool, tip: &'static str, act: Act| {
        marked(p::button(Over::Window, Is::Plain, icon, Msg::Notch(Notch::PopTray(act))).tooltip(tip), on)
    };
    let mut cells = Vec::new();
    let back = deep || m.inside && !hung(st);
    if back {
        cells.push(button(g::CARET_LEFT, false, tr("Atrás", "Back"), Act::Back).key("tray-back"));
    }
    let title = if deep { plain(vstr(level(st), "label")) } else { vstr(tree(st), "title").to_owned() };
    let eye = eye(st);
    // A long one is cut where the rows end, and not at the edge of the pane.
    let end = if eye.is_some() { 0.0 } else { size::ENDS };
    cells.push(p::row_name(&title).with(|s| (s.margin.left, s.margin.right) = (if back { 4.0 } else { size::ENDS }, end)));
    if let Some((hidden, act)) = eye {
        let on = m.at == Some(EYE);
        let e = if hidden {
            button(g::EYE, on, tr("Mostrar en la barra", "Show in the bar"), act)
        } else {
            button(g::EYE_SLASH, on, tr("Ocultar de la barra", "Hide from the bar"), act)
        };
        cells.push(e.key("tray-eye"));
    }
    ui::row(cells).spacing(size::BETWEEN).with(|s| s.height = Some(HEAD)).valign(Align::Start)
}
fn item<'a>(st: &'a State, key: &str) -> Option<&'a Value> {
    k::items(&st.topic("tray")["items"]).iter().find(|i| bar_tray::key(i) == key)
}

// ---------------------------------------------------------------- icons

pub fn choices(st: &State) -> Vec<&Value> {
    let mut seen = Vec::new();
    let all = k::items(&st.topic("tray")["items"]).iter();
    all.filter(|i| vstr(i, "status") != "Passive")
        .filter(|i| {
            let new = !seen.contains(&vstr(i, "app"));
            seen.push(vstr(i, "app"));
            new
        })
        .collect()
}

fn pick(st: &State) -> Element<Msg> {
    let rows = choices(st)
        .into_iter()
        .map(|i| {
            let shown = !bar_tray::hidden(i);
            let picture = bar_tray::picture(&i["icon"], bar_tray::ICON).unwrap_or_else(|| k::glyph(bar_tray::APP, bar_tray::ICON));
            let eye = k::glyph(if shown { g::EYE } else { g::EYE_SLASH }, size::ROW_ICON);
            // (Or on glass the ones that are away would have the strongest mark.)
            let eye = if shown { eye.with(|s| s.color = Some(bar::bare_tint())) } else { away(eye) };
            let name = p::row_name(vstr(i, "title"));
            let parts = vec![
                picture,
                if shown { name } else { away(name) },
                eye,
            ];
            let msg = Msg::Notch(Notch::PopTray(Act::Hide(vstr(i, "app").into(), shown)));
            p::row(Over::Card, Is::Plain, ROW, parts, msg).key(format!("tray-pick-{}", vstr(i, "app")))
        })
        .collect();
    p::card(EDGE, 0.0, vec![ui::column(rows).rows().spacing(size::ROWS)])
}

/// From a cell to the next.
fn step() -> f32 {
    ui::whole(CELL) + ui::whole(size::BETWEEN)
}
/// What `n` of them in a line take.
fn long(n: usize) -> f32 {
    (n as f32 * step() - ui::whole(size::BETWEEN)).max(0.0)
}
/// One of the cells, with its box.
fn cell(e: Element<Msg>) -> Element<Msg> {
    let fill = |c| ui::Style { background: Some(c), ..ui::Style::new() };
    e.hover(fill(p::raised())).pressed(fill(k::pane())).with(|s| {
        (s.width, s.height) = (Some(CELL), Some(CELL));
        s.radius = Radius::all(size::CELL_R);
        s.fill(if crate::theme::is_glass() { k::clear() } else { k::well() });
    })
}

/// On glass the menu of an icon of the popup comes out of that icon, and the others stay where
/// they are: a page of its own would be another place.
fn hung(st: &State) -> bool {
    crate::theme::is_glass() && st.notch.pop_tray.inside
}
fn hangs(st: &State) -> bool {
    hung(st) && in_menu(st)
}
/// How much of it is out.
fn poured(st: &State) -> f32 {
    if !crate::theme::is_glass() {
        return 0.0;
    }
    let t = pour::open(&format!("{}/tray-menu", k::FOLDS), hangs(st));
    if st.notch.pop_tray.page == Page::Pick { 0.0 } else { t }
}
/// It goes back into its icon.
fn unhang(st: &mut State) -> Vec<Msg> {
    let gone = st.topic("tray_tree").clone();
    tray::menu_close();
    let m = &mut st.notch.pop_tray;
    (m.gone, m.page, m.at) = (gone, Page::Rest, None);
    pour::fades(POP)
}
/// An icon of the popup was picked up.
pub(super) fn lifted(st: &mut State) -> Vec<Msg> {
    if hangs(st) { unhang(st) } else { Vec::new() }
}

/// What hangs from an icon: under which one, how much of it, how wide the popup is and how
/// tall it is with what there is over it.
struct Drop {
    n: usize,
    t: f32,
    wide: f32,
    tall: f32,
}
fn grid(st: &State) -> (f32, f32) {
    let n = cells(st).max(tray_drag::cells(st));
    (long(n.min(COLUMNS)), long(n.div_ceil(COLUMNS)))
}
fn dropped(st: &State, screen: Screen) -> Option<Drop> {
    let t = poured(st);
    // (Each of its rows is measured: not again in every frame of its way. Asked for as it sets
    // off too, or its first frames would have the size of the last one there was.)
    let (wide, tall) = (t > 0.0 || hangs(st)).then(|| bar::once("tray/menu-size", || menu_size(st)))?;
    let n = bar_tray::split(st).1.iter().position(|i| bar_tray::key(i) == st.notch.pop_tray.key).filter(|_| t > 0.0)?;
    let (w, h) = grid(st);
    let (air, gap) = (2.0 * ui::whole(EDGE), ui::whole(size::BETWEEN));
    let wide = w + (w.max(wide + air) - w) * t.min(1.0);
    Some(Drop { n, t, wide, tall: (tall + air).min(room(screen) - h - gap).max(0.0) + gap })
}

/// The icons behind the arrow, and a last cell to choose them.
fn rest(st: &State, screen: Screen) -> Element<Msg> {
    let (_, rest) = bar_tray::split(st);
    let drop = dropped(st, screen);
    // They stay under the middle of the popup, that grows to both sides.
    let left = drop.as_ref().map_or(0.0, |d| ui::whole((d.wide - grid(st).0) * 0.5));
    // Each one glides to its cell when another comes or goes.
    let put = |e: Element<Msg>, n: usize, name: &str, ms: u32| {
        let at = |axis: &str, i: usize| tween::value(&format!("{POP}/tray/{name}/{axis}"), i as f32 * step(), ms);
        let (x, y) = (at("x", n % COLUMNS) + left, at("y", n / COLUMNS));
        let y = y + drop.as_ref().filter(|d| n / COLUMNS > d.n / COLUMNS).map_or(0.0, |d| d.t * d.tall);
        e.halign(Align::Start).valign(Align::Start).with(|s| (s.margin.left, s.margin.top) = (x, y))
    };
    let mut cells = Vec::new();
    if bar_tray::pill() {
        let edit = cell(p::lesser(Over::Window, PENCIL, Msg::Notch(Notch::PopTray(Act::Edit))));
        cells.push(put(edit.tooltip(tr("Elegir íconos", "Choose icons")).key("tray-edit"), rest.len(), "edit", k::MS));
    }
    for (n, i) in rest.iter().enumerate() {
        let (id, name) = (bar_tray::key(i), cell_key(&bar_tray::key(i)));
        cells.push(if tray_drag::out(st, &id) {
            let hole = tray_drag::hole(st, CELL, name).with(|s| s.radius = Radius::all(size::CELL_R));
            put(hole, n, &id, 0)
        } else {
            let face = cell(bar_tray::icon(i, CELL, name));
            let face = if hangs(st) && st.notch.pop_tray.key == id { face.with(|s| s.fill(k::here())) } else { face };
            put(tray_drag::grip(st, face, i, screen, false), n, &id, k::MS)
        });
    }
    let (w, h) = size(st, screen);
    if let Some(Drop { n, t, wide, tall }) = drop {
        let gap = ui::whole(size::BETWEEN);
        let mouth = Mouth { at: (left + (n % COLUMNS) as f32 * step() + CELL * 0.5) / wide, wide: CELL / wide };
        let menu = p::card(EDGE, 0.0, vec![menu(st).expand(true)]).key(HUNG).expand(true);
        let menu = ui::column(vec![menu]).with(|s| s.padding.top = gap);
        let out = pour::pour(t, tall, gap, mouth, vec![menu]);
        cells.push(out.valign(Align::Start).with(|s| s.margin.top = (n / COLUMNS) as f32 * step() + ui::whole(CELL)));
    }
    let grid = tray_drag::hold(st, ui::overlay(cells)).key(GRID).with(|s| (s.width, s.height) = (Some(w), Some(h)));
    grid.on_hover(|_| tray_drag::act(tray_drag::Act::Inside))
}
pub(super) const GRID: &str = "tray-rest";
/// The menu under its icon: its submenus slide in it.
const HUNG: &str = "tray-hung";
pub(super) fn cell_key(id: &str) -> String {
    format!("{GRID}-{id}")
}
/// How many there are.
pub(super) fn cells(st: &State) -> usize {
    bar_tray::split(st).1.len() + usize::from(bar_tray::pill())
}
/// They are on screen.
pub(super) fn on_rest(st: &State) -> bool {
    pop(st) == Some(Pop::Tray) && st.notch.pop_tray.page == Page::Rest
}
/// Bring them, for one that is on its way there.
pub(super) fn show_rest(st: &mut State) -> Vec<Msg> {
    if hangs(st) {
        return unhang(st);
    }
    if in_menu(st) && pop(st) == Some(Pop::Tray) {
        return leave_icon(st, Page::Rest);
    }
    show(st, Page::Rest, page_slide(Side::Left))
}
const PENCIL: &str = "\u{e3b4}";

// ---------------------------------------------------------------- page

fn room(screen: Screen) -> f32 {
    (screen.height as f32 - ZONE - 40.0).max(200.0)
}

/// The one of the menu, whole.
fn menu_size(st: &State) -> (f32, f32) {
    let (w, h) = rows_size(st);
    // (With an eye at its end, or with the room there is after it.)
    let head = natural(head(st)).0 + if eye(st).is_some() { 24.0 } else { 24.0 - size::ENDS };
    (w.max(head.min(MENU.1)), h + ui::whole(HEAD) + ui::whole(size::BETWEEN))
}
/// Its name and its rows.
fn menu(st: &State) -> Element<Msg> {
    let depth = st.notch.pop_tray.path.last().map_or(0, |p| p.0);
    let list = ui::scroll(format!("tray-menu-{depth}"), ui::column(rows(st)).rows().spacing(size::ROWS)).expand(true);
    ui::column(vec![head(st), list]).spacing(size::BETWEEN)
}

pub fn size(st: &State, screen: Screen) -> (f32, f32) {
    match st.notch.pop_tray.page {
        Page::Menu if !hung(st) => {
            let (w, h) = menu_size(st);
            (w, h.min(room(screen)))
        }
        Page::Rest | Page::Menu => {
            let (w, h) = grid(st);
            dropped(st, screen).map_or((w, h), |d| (d.wide, h + d.t * d.tall))
        }
        Page::Pick => {
            let (n, gap) = (choices(st).len().max(1) as f32, ui::whole(size::ROWS));
            (LIST, (n * (ui::whole(ROW) + gap) - gap + 2.0 * ui::whole(EDGE)).min(room(screen)))
        }
    }
}

pub fn view(st: &State, screen: Screen) -> Element<Msg> {
    match st.notch.pop_tray.page {
        Page::Menu if !hung(st) => menu(st),
        Page::Rest | Page::Menu => rest(st, screen),
        Page::Pick => {
            // Whatever hung from an icon is gone by the time they are back.
            poured(st);
            ui::scroll("tray-pick", pick(st))
        }
    }
}

pub fn opened(st: &mut State) -> Vec<Msg> {
    let first = first(st);
    let m = &mut st.notch.pop_tray;
    m.page = m.next.take().unwrap_or(first);
    Vec::new()
}
/// What the arrow opens.
fn first(st: &State) -> Page {
    if bar_tray::split(st).1.is_empty() { Page::Pick } else { Page::Rest }
}

/// It hangs from an icon of the bar and not from the arrow.
pub fn on_icon(st: &State) -> bool {
    pop(st) == Some(Pop::Tray) && anchor(st) != "tray"
}
/// The arrow, with the menu of an icon open: it moves over.
pub fn arrow(st: &mut State) -> Vec<Msg> {
    let page = first(st);
    leave_icon(st, page)
}
fn leave_icon(st: &mut State, page: Page) -> Vec<Msg> {
    tray::menu_close();
    st.notch.pop_tray.page = page;
    vec![motion(Transition::fade())]
}

pub fn closed(st: &mut State) -> Vec<Msg> {
    let m = &mut st.notch.pop_tray;
    if m.page == Page::Menu {
        tray::menu_close();
    }
    tray_drag::popup_closed(st)
}

/// Show a page: in the popup if it is already there, or opening it.
fn show(st: &mut State, page: Page, t: Msg) -> Vec<Msg> {
    if pop(st) == Some(Pop::Tray) {
        // From one icon's menu to another's: it moves over.
        st.notch.pop_tray.page = page;
        return vec![t];
    }
    st.notch.pop_tray.next = Some(page);
    super::update(st, Notch::Pop(Pop::Tray))
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    if let Act::Menu(key) = &act {
        if let Some(out) = tray_own::flip(st, key) {
            return out;
        }
    }
    let (open, on_icon, hangs) = (pop(st) == Some(Pop::Tray), on_icon(st), hangs(st));
    let m = &mut st.notch.pop_tray;
    match act {
        Act::Menu(key) if open && m.page == Page::Menu && m.key == key => if hangs { unhang(st) } else { vec![Msg::Close(POP)] },
        Act::Menu(key) => {
            m.asked = Some(key.clone());
            tray::menu_open(key);
            Vec::new()
        }
        Act::Edit if open && m.page == Page::Pick => vec![Msg::Close(POP)],
        Act::Edit if on_icon => leave_icon(st, Page::Pick),
        Act::Edit if hangs => {
            tray::menu_close();
            show(st, Page::Pick, page_slide(Side::Right))
        }
        Act::Edit => show(st, Page::Pick, page_slide(Side::Right)),
        Act::Hide(app, hide) => {
            let menu = m.page == Page::Menu;
            let mut out = vec![bar_tray::hide(&app, hide)];
            // Its icon goes elsewhere, and the menu hangs from it.
            if menu {
                out.push(Msg::Close(POP));
            }
            out
        }
        Act::Enter(id) => {
            m.at = None;
            let name = k::items(&level(st)["children"]).iter().find(|n| n["id"].as_i64() == Some(id)).map(|n| vstr(n, "label").to_owned());
            st.notch.pop_tray.path.push((id, name.unwrap_or_default()));
            tray::menu_enter(id as i32);
            vec![menu_slide(st, Side::Right)]
        }
        Act::Click(id) => {
            // A box stays open to see it change and to change another.
            let node = entries(level(st)).into_iter().find(|n| n["id"].as_i64() == Some(id));
            let stays = node.is_some_and(|n| !vstr(n, "toggle").is_empty());
            tray::menu_click(id as i32, !stays);
            if stays { Vec::new() } else { vec![Msg::Close(POP)] }
        }
        Act::Back => back(st),
    }
}

fn back(st: &mut State) -> Vec<Msg> {
    let m = &mut st.notch.pop_tray;
    if m.path.pop().is_none() {
        if !m.inside {
            return vec![Msg::Close(POP)];
        }
        if hangs(st) {
            return unhang(st);
        }
        tray::menu_close();
        let m = &mut st.notch.pop_tray;
        (m.page, m.at) = (Page::Rest, None);
        return vec![page_slide(Side::Left)];
    }
    st.notch.pop_tray.at = None;
    vec![menu_slide(st, Side::Left)]
}

/// None = not handled (Escape then closes).
pub fn key(st: &mut State, key: &KeyPress) -> Option<Vec<Msg>> {
    if st.notch.pop_tray.page != Page::Menu {
        return None;
    }
    let mut list: Vec<(i64, bool)> =
        entries(level(st)).into_iter().filter(|n| usable(n)).map(|n| (n["id"].as_i64().unwrap_or(0), is_submenu(n))).collect();
    let hide = eye(st).map(|e| e.1);
    list.extend(hide.is_some().then_some((EYE, false)));
    let m = &mut st.notch.pop_tray;
    let at = m.at.and_then(|id| list.iter().position(|(i, _)| *i == id));
    let step = |d: usize| list.get(at.map_or(if d == 1 { 0 } else { list.len().saturating_sub(1) }, |i| (i + d) % list.len())).map(|n| n.0);
    let here = at.map(|i| list[i]);
    let space = matches!(key, KeyPress::Char(c) if c == " ");
    if let Some(hide) = hide.filter(|_| m.at == Some(EYE) && (space || *key == KeyPress::Enter)) {
        return Some(update(st, hide));
    }
    match key {
        KeyPress::Down | KeyPress::Tab => m.at = step(1),
        KeyPress::Up | KeyPress::BackTab => m.at = step(list.len().saturating_sub(1)),
        KeyPress::Enter => return here.map(|(id, sub)| update(st, if sub { Act::Enter(id) } else { Act::Click(id) })),
        _ if space => return here.map(|(id, sub)| update(st, if sub { Act::Enter(id) } else { Act::Click(id) })),
        KeyPress::Right => return here.filter(|n| n.1).map(|(id, _)| update(st, Act::Enter(id))),
        KeyPress::Left | KeyPress::Escape if !m.path.is_empty() || m.inside => return Some(back(st)),
        _ => return None,
    }
    // A menu that does not fit goes with it.
    Some(m.at.filter(|id| *id != EYE).map(|id| Msg::IntoView(POP, entry_key(id))).into_iter().collect())
}

pub fn typed(_st: &mut State, _text: String) -> Vec<Msg> {
    Vec::new()
}

pub fn submit(_st: &mut State) -> Vec<Msg> {
    Vec::new()
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    let open = pop(st) == Some(Pop::Tray);
    match name {
        // No icons, no popup: and the last one behind the arrow may leave.
        "tray" if open && choices(st).is_empty() => vec![Msg::Close(POP)],
        "tray" if open => vec![motion(Transition::fade().ms(160).yielding())],
        "tray_tree" => {
            let menu = open && st.notch.pop_tray.page == Page::Menu;
            let key = vstr(st.topic("tray_tree"), "key").to_owned();
            if key.is_empty() {
                // Its program is gone.
                return if menu { vec![Msg::Close(POP)] } else { Vec::new() };
            }
            if st.notch.pop_tray.asked.as_ref() != Some(&key) {
                // It changed while it is open.
                let path = again(&st.topic("tray_tree")["root"], &st.notch.pop_tray.path);
                st.notch.pop_tray.path = path;
                return if menu { vec![motion(Transition::fade().ms(160).yielding())] } else { Vec::new() };
            }
            // From the popup, the bar it hangs from says which icons it has.
            let inside = || !bar_tray::split(st).0.iter().any(|i| bar_tray::key(i) == key);
            let inside = if open { bar::on_output(&st.notch.pop_out, inside) } else { inside() };
            let m = &mut st.notch.pop_tray;
            m.asked = None;
            m.key = key;
            m.inside = inside;
            m.path.clear();
            m.at = None;
            m.gone = Value::Null;
            if open && hung(st) && inside {
                // Out of its icon, or from the one of another.
                let other = std::mem::replace(&mut st.notch.pop_tray.page, Page::Menu) != Page::Rest;
                return if other { vec![motion(Transition::fade())] } else { pour::fades(POP) };
            }
            show(st, Page::Menu, if inside { page_slide(Side::Right) } else { motion(Transition::fade()) })
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_arrow_takes_over_from_the_menu_of_an_icon() {
        let mut app = crate::views::ShellApp::new();
        let st = &mut app.st;
        let icon = |n: usize| json!({"service": format!(":1.{n}"), "path": "/a", "app": n.to_string(), "title": "App", "status": "Active"});
        // One more than what fits is behind the arrow.
        st.topics.insert("tray", json!({"items": (0..7).map(icon).collect::<Vec<_>>()}));
        st.open.insert(POP);
        st.notch.pop = Some(Pop::Tray);
        let menu = |st: &mut State, inside: bool| {
            let m = &mut st.notch.pop_tray;
            (m.page, m.key, m.inside) = (Page::Menu, ":1.3/a".into(), inside);
        };
        let stays = |out: &[Msg]| !out.iter().any(|m| matches!(m, Msg::Close(_)));
        menu(st, false);
        assert!(stays(&super::super::update(st, Notch::Pop(Pop::Tray))) && st.notch.pop_tray.page == Page::Rest);
        menu(st, false);
        assert!(stays(&update(st, Act::Edit)) && st.notch.pop_tray.page == Page::Pick);
        // What hangs from the arrow closes with it.
        menu(st, true);
        assert!(!stays(&super::super::update(st, Notch::Pop(Pop::Tray))));
    }

    /// An entry may quit the app: it can be slid off. A submenu only opens.
    #[test]
    fn an_entry_waits_for_the_release_and_a_submenu_does_not() {
        let acts = |sub: bool| {
            let n = json!({"id": 4, "label": "Quit", "enabled": true, "submenu": sub, "children": []});
            let e = entry(&n, false, false);
            assert!(e.on_click.is_some());
            ui::acts_on(&e, "tray-entry-4", 1)
        };
        assert_eq!((acts(false), acts(true)), (ui::Acts::Release, ui::Acts::Press));
    }

    /// On glass what can't be used, or is not in the bar, is paler: all that is said of it.
    #[test]
    fn what_is_away_is_pale_to_its_end() {
        use crate::settings::{self as cfg, Settings};
        use crate::theme::{self, Palette};
        theme::scoped_palette(Some(Palette::Glass));
        let seen = |on: bool| {
            let n = json!({"id": 4, "label": "Quit", "enabled": on, "submenu": true, "shortcut": "Ctrl+Q", "children": []});
            let all: Vec<f32> = ui::marks(&entry(&n, false, false), 300.0, ROW).into_iter().map(|m| m.2).collect();
            assert_eq!(all.len(), 3, "a name, its keys and a caret");
            (all.iter().copied().fold(0.0, f32::max), all.iter().copied().fold(1.0, f32::min))
        };
        assert!(seen(true) == (1.0, 1.0) && seen(false).0 < 0.9);
        let mut s = Settings::builtin();
        s.set_cli("notch.tray_hidden", "away").unwrap();
        cfg::install(s);
        let mut app = crate::views::ShellApp::new();
        let st = &mut app.st;
        let icon = |app: &str| json!({"service": app, "path": "/a", "app": app, "title": app, "status": "Active", "icon": {}});
        st.topics.insert("tray", json!({"items": [icon("away"), icon("here")]}));
        st.notch.pop_tray.page = Page::Pick;
        let all = ui::marks(&view(st, Screen { width: 1920, height: 1200 }), LIST, 600.0);
        let of = |what: &str| all.iter().find(|m| m.0 == what).unwrap().2;
        assert_eq!((of("away"), of("here"), of(g::EYE)), (of(g::EYE_SLASH), 1.0, 1.0));
        assert!(of(g::EYE_SLASH) < 0.9);
        cfg::install(Settings::builtin());
        theme::scoped_palette(None);
    }

    /// The name of a submenu that is too long is cut where its rows end.
    #[test]
    fn a_long_name_ends_where_the_rows_do() {
        let mut app = crate::views::ShellApp::new();
        let st = &mut app.st;
        let long = "All of the accounts that nobody has opened in a very long time and are not from here";
        let root = json!({"children": [{"id": 5, "label": long, "submenu": true, "children": [{"id": 6, "label": "One", "submenu": true, "children": []}]}]});
        st.topics.insert("tray_tree", json!({"key": "k", "title": "App", "root": root, "seq": 1}));
        (st.notch.pop_tray.page, st.notch.pop_tray.path) = (Page::Menu, vec![(5, long.into())]);
        let screen = Screen { width: 1920, height: 1200 };
        let (w, h) = size(st, screen);
        let ends = |what: &str| ui::texts(&view(st, screen), w, h).into_iter().find(|t| t.0 == what).map(|t| t.1 .0 + t.1 .2).unwrap();
        assert_eq!(w, MENU.1);
        // (It ends with the last letter that fits.)
        assert!((0.0..10.0).contains(&(ends(g::CARET_RIGHT) - ends(long))), "{} {} in {w}", ends(long), ends(g::CARET_RIGHT));
    }

    /// The arrow keys take a menu that does not fit with them.
    #[test]
    fn a_long_menu_goes_with_the_keys() {
        use crate::settings::{self as cfg, Settings};
        use crate::ui::{App, Effect};
        let mut s = Settings::builtin();
        for (k, v) in [("notch.enabled", "on"), ("bar.position", "top")] {
            s.set_cli(k, v).unwrap();
        }
        cfg::install(s);
        let mut app = crate::views::ShellApp::new();
        super::super::pop_shots::sample(&mut app);
        let list: Vec<Value> = (1..=60).map(|i| json!({"id": i, "label": format!("Server {i}")})).collect();
        let st = &mut app.st;
        st.topics.insert("tray_tree", json!({"key": "k", "title": "App", "root": {"children": list}, "seq": 1}));
        st.open.insert(POP);
        st.notch.pop = Some(Pop::Tray);
        (st.notch.pop_tray.page, st.notch.pop_tray.at) = (Page::Menu, Some(59));
        let out = key(st, &KeyPress::Down).unwrap();
        assert!(matches!(&out[..], [Msg::IntoView(POP, id)] if *id == entry_key(60)));
        let fx: Vec<Effect> = out.into_iter().flat_map(|m| app.update(m)).collect();
        assert!(fx.iter().any(|f| matches!(f, Effect::Reveal { to, view, .. } if to > view)));
        cfg::install(Settings::builtin());
    }

    #[test]
    fn a_submenu_is_found_again_in_a_new_menu() {
        let sub = |id: i64, label: &str, children: Value| json!({"id": id, "label": label, "submenu": true, "children": children});
        let path = [(5, "Theme".to_owned()), (6, "Color".to_owned())];
        let root = json!({"children": [sub(5, "Theme", json!([sub(6, "Color", json!([]))]))]});
        assert_eq!(again(&root, &path), path);
        // Other ids, and one of them now belongs to something else.
        let root = json!({"children": [sub(5, "Language", json!([])), sub(9, "Theme", json!([sub(12, "Color", json!([]))]))]});
        assert_eq!(again(&root, &path), [(9, "Theme".to_owned()), (12, "Color".to_owned())]);
        let root = json!({"children": [sub(9, "Theme", json!([]))]});
        assert_eq!(again(&root, &path), [(9, "Theme".to_owned())]);
    }

    /// Each page takes what it says, on any screen, and the mark of the
    /// keyboard moves nothing.
    #[test]
    fn every_page_is_as_big_as_what_it_has() {
        use crate::settings::{self as cfg, Settings};
        use crate::ui::scale::{viewing, Scale};
        let mut s = Settings::builtin();
        s.set_cli("notch.enabled", "on").unwrap();
        s.set_cli("bar.position", "top").unwrap();
        s.set_cli("notch.tray_hidden", "steam|blueman|easyeffects").unwrap();
        cfg::install(s);
        let screen = Screen { width: 1920, height: 1200 };
        for scale in [1.0, 1.25, 4.0 / 3.0, 1.5, 1.6] {
            viewing(Scale::output(scale), || {
                let mut app = crate::views::ShellApp::new();
                super::super::pop_shots::sample(&mut app);
                let st = &mut app.st;
                let fits = |st: &State| {
                    let (w, h) = size(st, screen);
                    let own = ui::size_of(&view(st, screen), w, 4096.0);
                    assert!((own.1 - h).abs() < 0.5 && own.0 <= w + 0.5, "{own:?} in {w}x{h} at {scale:.2}, {:?}", st.notch.pop_tray.page);
                    (w, h)
                };
                let m = &mut st.notch.pop_tray;
                m.page = Page::Rest;
                assert_eq!(cells(st), 4);
                fits(st);
                st.notch.pop_tray.page = Page::Pick;
                fits(st);
                st.notch.pop_tray.page = Page::Menu;
                let (rest, texts) = (fits(st), ui::texts(&view(st, screen), 300.0, 600.0));
                for _ in 0..3 {
                    key(st, &KeyPress::Down);
                    assert_eq!((fits(st), ui::texts(&view(st, screen), 300.0, 600.0)), (rest, texts.clone()));
                }
                // And it says where it is, without the accent of what is chosen.
                let list = rows(st);
                let at = list.iter().filter(|e| !e.style.shadows.is_empty()).count();
                assert!(at == 1 && list.iter().all(|e| e.style.background != Some(k::accent())));
            });
        }
        cfg::install(Settings::builtin());
    }

    /// On glass the menu of an icon of the popup hangs from that icon: the others stay, the
    /// popup is as big as both, and Escape or another click put it back.
    #[test]
    fn on_glass_a_menu_comes_out_of_its_icon() {
        use crate::settings::{self as cfg, Settings};
        use crate::theme::{self, Palette};
        let mut s = Settings::builtin();
        for (k, v) in [("notch.enabled", "on"), ("bar.position", "top"), ("notch.tray_hidden", "steam|blueman|easyeffects")] {
            s.set_cli(k, v).unwrap();
        }
        cfg::install(s);
        let mut app = crate::views::ShellApp::new();
        super::super::pop_shots::sample(&mut app);
        let st = &mut app.st;
        st.open.insert(POP);
        st.notch.pop = Some(Pop::Tray);
        let key = bar_tray::key(bar_tray::split(st).1[0]).to_owned();
        st.topics.get_mut("tray_tree").unwrap()["key"] = json!(key);
        let screen = Screen { width: 1920, height: 1200 };
        let words = |st: &State| tween::at_rest(|| ui::texts(&view(st, screen), 600.0, 1100.0).into_iter().map(|t| t.0).collect::<Vec<_>>());
        for palette in [Palette::Glass, Palette::Nosbar] {
            theme::scoped_palette(Some(palette));
            st.notch.pop_tray = Model::default();
            let (small, icons) = (tween::at_rest(|| size(st, screen)), words(st));
            st.notch.pop_tray.asked = Some(key.clone());
            assert!(topic(st, "tray_tree").iter().all(|m| palette == Palette::Nosbar || !matches!(m, Msg::Close(_))));
            assert!(in_menu(st) && st.notch.pop_tray.inside);
            let big = tween::at_rest(|| size(st, screen));
            let own = tween::at_rest(|| ui::size_of(&view(st, screen), big.0, 4096.0));
            assert!((own.1 - big.1).abs() < 0.5 && own.0 <= big.0 + 0.5, "{own:?} in {big:?}");
            let with = words(st);
            assert!(with.len() > icons.len() && big.1 > small.1);
            let there = |key: &str| tween::at_rest(|| ui::locate(&view(st, screen), big.0, big.1, key)).is_some();
            assert_eq!((there(GRID), there("tray-back")), if palette == Palette::Glass { (true, false) } else { (false, true) });
            // With another click it goes back: only the ink closes all of it.
            let out = update(st, Act::Menu(key.clone()));
            assert_eq!(out.iter().any(|m| matches!(m, Msg::Close(_))), palette == Palette::Nosbar);
            if palette == Palette::Glass {
                assert_eq!((tween::at_rest(|| size(st, screen)), words(st)), (small, icons));
                topic(st, "tray_tree");
                st.notch.pop_tray.asked = Some(key.clone());
                topic(st, "tray_tree");
                assert!(self::key(st, &KeyPress::Escape).is_some() && on_rest(st));
            }
        }
        theme::scoped_palette(None);
        cfg::install(Settings::builtin());
    }

    /// What an app gives as its picture takes the room of a glyph of ours, also as the drawing of
    /// one ink that it is on glass: the names of the list begin at the same place.
    #[test]
    fn the_names_to_choose_from_are_in_line() {
        use crate::theme::{self, Palette};
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/tray-mark.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([220, 220, 220, 255])).save(&file).unwrap();
        let mut app = crate::views::ShellApp::new();
        let st = &mut app.st;
        let icon = |app: &str, icon: Value| json!({"service": app, "path": "/a", "app": app, "title": app, "status": "Active", "icon": icon});
        let glyph = json!({"glyph": g::EYE, "own": "ours"});
        st.topics.insert("tray", json!({"items": [icon("theirs", json!({"dark": file, "light": file})), icon("ours", glyph)]}));
        st.notch.pop_tray.page = Page::Pick;
        for palette in [Palette::Nosbar, Palette::Glass] {
            theme::scoped_palette(Some(palette));
            let said = ui::texts(&view(st, Screen { width: 1920, height: 1200 }), 300.0, 600.0);
            theme::scoped_palette(None);
            let at = |name: &str| said.iter().find(|t| t.0 == name).map(|t| t.1 .0).unwrap();
            assert_eq!(at("theirs"), at("ours"), "{palette:?} {said:?}");
        }
    }

    /// The bar kept an icon behind the arrow for lack of room: its menu goes
    /// where the icon was, and back to it.
    #[test]
    fn the_menu_of_an_icon_in_the_popup_stays_there() {
        use crate::settings::{self as cfg, Settings};
        let mut s = Settings::builtin();
        s.set_cli("notch.enabled", "on").unwrap();
        s.set_cli("bar.position", "top").unwrap();
        cfg::install(s);
        let mut app = crate::views::ShellApp::new();
        super::super::pop_shots::sample(&mut app);
        let st = &mut app.st;
        for (tucked, inside) in [(true, true), (false, false)] {
            bar::on_output("tray-test", || bar_tray::tuck(tucked));
            (st.notch.pop, st.notch.pop_out) = (Some(Pop::Tray), "tray-test".into());
            st.open.insert(POP);
            let key = bar_tray::key(&k::items(&st.topic("tray")["items"])[1]).to_owned();
            st.topics.get_mut("tray_tree").unwrap()["key"] = json!(key);
            (st.notch.pop_tray.page, st.notch.pop_tray.asked) = (Page::Rest, Some(key));
            topic(st, "tray_tree");
            assert_eq!((st.notch.pop_tray.page, st.notch.pop_tray.inside), (Page::Menu, inside), "tucked: {tucked}");
            assert_eq!(anchor(st) == "tray", inside);
        }
        cfg::install(Settings::builtin());
    }
}
