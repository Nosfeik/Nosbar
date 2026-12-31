//! Dashboard: wallpapers and colors. The grid of the folder with its buttons
//! (search, another one, how a new one comes in, `entrance`, and the folder),
//! and what it is seen with: the theme, the palette and the accent. Beside the
//! bar these unfold under the grid; under a bar on top they are at its left.
//! The search opens where the title is, with the filter by color in the place
//! of the accents; typing opens it too, and Escape closes it.
//!
//! The grid builds only the rows on screen (`top` is the first one, and the
//! way there glides), so a folder of thousands costs the same as one of ten.
//! Its pictures come from `tiles`.

mod tiles;

use std::cell::Cell;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::super::{entrance, Msg, State};
use super::pieces::{self as p, size, Is, Over};
use super::widgets::draw;
use super::frame::{self, Room};
use super::kit as k;
use crate::settings::{self as cfg, tr, Settings, Val};
use crate::theme::{self as t, Pair, Palette};
use crate::ui::{self, tween, Align, Color, Edges, Element, KeyPress, Pointer, PointerPhase, Radius, Screen, ScrollDir};

/// Between two pictures.
const GAP: f32 = size::GAP;
/// How many there are in a line, and how tall one is for its width: under a bar
/// on top, and beside one that stands.
const TOP: (usize, f32) = (3, 107.0 / 179.0);
const TALL: (usize, f32) = (2, 157.0 / 275.0);
/// From the edges of a picture to what is over it.
const INSIDE: f32 = 8.0;
/// The ghost of the one in use, with its circle.
const USED: f32 = 37.0;
/// The scroll bar's width, and its distance to the grid.
const BAR: f32 = 3.0;
const BAR_GAP: f32 = 4.0;
/// The names at the left of a control, from where they start.
const NAMES: f32 = 74.0;
const NAMES_AT: f32 = 5.0;
/// The three themes beside the bar, without their names.
const THEMES: f32 = 208.0;
/// Under a bar on top: how tall an accent is, and the name of the page.
const ACCENT_TOP: f32 = 54.0;
const TITLE_TOP: f32 = 30.0;

const FIELD: &str = "notch/wallpapers";
const SCROLL: &str = "notch/wall/top";

const HALF: &str = "\u{e18c}";
/// `State::ui`: the transition under the pointer.
const HOVERED: &str = "notch/entrance";
/// How long a transition takes.
const TIME: p::Track = p::Track::new().reads(p::READS);

/// The card of the pictures, or of the transitions, without its air. Beside a
/// bar that stands, over what unfolds, folded, and with the heading in it.
fn grid_room(room: Room) -> (f32, f32) {
    let air = 2.0 * size::CARD_AIR;
    if room.upright {
        let under = size::MAIN + air + size::GAP;
        (room.size.0 - air, room.size.1 - under - air - size::MAIN - size::GAP)
    } else {
        (room.corner.0 - air, room.size.1 - room.corner.1 - air)
    }
}

/// What the colors take over the theme once they are unfolded.
fn fold(room: Room) -> f32 {
    LINES + lines_tall(palette_lines(beside_name(room.size.0, size::CARD_AIR), &every_palette()).len(), size::MAIN) + 2.0 * size::GAP
}
/// Two lines of accents.
const LINES: f32 = 2.0 * size::MAIN + size::BETWEEN;

/// The grid: how many pictures, and their size.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Mesh {
    columns: usize,
    /// Whole rows on screen.
    rows: usize,
    tile: (f32, f32),
    /// Between two rows.
    gap: f32,
}

impl Mesh {
    /// `n` pictures in that room. As many as fit, about as tall for their width
    /// as they were drawn; when all of them do with room to spare they are
    /// bigger, and take it.
    fn of((w, h): (f32, f32), n: usize, (columns, ratio): (usize, f32)) -> Self {
        let part = |long: f32, n: usize| (((long + GAP) / n as f32).floor() - GAP).max(1.0);
        let (wide, tall) = (|columns| part(w, columns), |rows| part(h, rows));
        let rows = (((h + GAP) / (wide(columns) * ratio + GAP)).round() as usize).max(1);
        let of = |columns, rows| Self { columns, rows, tile: (wide(columns), tall(rows)), gap: GAP };
        if n == 0 || n >= columns * rows {
            return of(columns, rows);
        }
        let fits = |c: usize| Some((c, n.div_ceil(c))).filter(|(_, r)| *r <= rows);
        // As a screen is, and with no place empty.
        let off = |(c, r): (usize, usize)| (wide(c) / tall(r) * 9.0 / 16.0).ln().abs() + 0.5 * (c * r - n) as f32 / (c * r) as f32;
        let (c, r) = (1..=columns).filter_map(fits).min_by(|a, b| off(*a).total_cmp(&off(*b))).unwrap_or((columns, rows));
        of(c, r)
    }
    /// The one of the folder in `room`, `open`: with the colors unfolded.
    fn folder(room: Room, n: usize, open: bool) -> Self {
        let ((w, h), upright) = (grid_room(room), room.upright);
        let look = if upright { TALL } else { TOP };
        let whole = Self::of((w, h), n, look);
        if !(open && upright) {
            return whole;
        }
        let fold = fold(room);
        let less = Self::of((w, h - fold), n, look);
        // The same pictures when they fit, which are there already.
        let gap = (h - fold - less.rows as f32 * whole.tile.1) / less.rows.saturating_sub(1).max(1) as f32;
        let same = less.columns == whole.columns && less.rows > 1 && (gap - GAP).abs() <= 2.0;
        if same { Self { tile: whole.tile, gap: gap.floor(), ..less } } else { less }
    }
    fn now(st: &State) -> Self {
        Self::folder(frame::room(), items(st).count(), st.notch.wallpapers.unfolded())
    }
    /// For what is asked before the page is drawn.
    fn ahead(st: &State, screen: Screen) -> Self {
        Self::folder(frame::room_of(st, screen), items(st).count(), st.notch.wallpapers.unfolded())
    }
    fn pitch(&self) -> f32 {
        self.tile.1 + self.gap
    }
    fn last_top(&self, n: usize) -> usize {
        n.div_ceil(self.columns).saturating_sub(self.rows)
    }
    /// The first row, with the one of tile `i` in the middle.
    fn around(&self, i: usize, n: usize) -> usize {
        (i / self.columns).saturating_sub((self.rows - 1) / 2).min(self.last_top(n))
    }
}

#[derive(Default)]
pub struct Model {
    /// The search is open, in the place of the title.
    finding: bool,
    /// The accents and the palettes are unfolded, beside the bar.
    open: bool,
    query: String,
    /// Only the ones of this dominant color (`settings::ACCENTS`).
    color: Option<&'static str>,
    /// The one on screen.
    mesh: Cell<Mesh>,
    /// Selected tile and first row, in the filtered list.
    sel: usize,
    top: usize,
    /// The keyboard was used since the page opened: its place shows.
    keys: bool,
    /// Tile under the pointer.
    over: Option<usize>,
    /// The wallpaper in use the last time: the grid goes to a new one.
    active: String,
    /// The transitions instead of the folder.
    entrance: bool,
    /// Their time in the hand: how far from its ghost it was taken.
    held: Option<f32>,
    /// The pictures it would open with are wanted now (`ahead`).
    ahead: Cell<bool>,
}

impl Model {
    /// The search has their place.
    fn unfolded(&self) -> bool {
        self.open && !self.finding
    }
}

#[derive(Clone, Debug)]
pub enum Act {
    Scroll(ScrollDir),
    Over(usize, bool),
    Find(bool),
    Color(Option<&'static str>),
    Set(String),
    /// The accents and the palettes.
    Unfold(bool),
    Entrance(bool),
    /// Over how long a transition takes.
    Time(Pointer),
}

fn act(a: Act) -> Msg {
    Msg::Notch(super::Act::Wallpapers(a))
}

pub fn size(st: &State, screen: Screen) -> (f32, f32) {
    frame::room_of(st, screen).size
}

// ---------------------------------------------------------------- the notch's accent

/// `notch.accent` as colors, for the dark and the light theme.
pub fn accent(name: &str, st: &State) -> (u32, u32) {
    let found = match name {
        "system" => st.topic("color_scheme")["accent"].as_str().and_then(t::notch_palette),
        "wallpaper" => wallpaper_color(st),
        _ => t::notch_palette(name),
    };
    found.or_else(|| t::notch_palette("blue")).unwrap_or_default()
}

/// The accent these settings ask for: the palette's own, or `notch.accent`.
pub fn accent_with(palette: Palette, get: impl Fn(&str) -> String, st: &State) -> Pair {
    match palette.hue(&get("notch.palette_accent")) {
        Some(own) => own.color,
        None => accent(&get("notch.accent"), st),
    }
}

/// The accents to pick from: the setting they are for, the one in use, and
/// the name and the colors of each. The palette's, if it has its own.
pub fn accents_of(s: &Settings, st: &State) -> (&'static str, String, Vec<(&'static str, Pair)>) {
    let palette = s.palette();
    let now = palette.hue(&s.s("notch.palette_accent")).map(|h| h.name);
    match now {
        Some(now) => ("notch.palette_accent", now.to_owned(), palette.tones().accents.iter().map(|h| (h.name, h.color)).collect()),
        None => ("notch.accent", s.s("notch.accent"), cfg::NOTCH_ACCENTS.iter().map(|n| (*n, accent(n, st))).collect()),
    }
}

/// The same as `accent` in a process without the bar's topics (the editor), which `ask`s
/// for the one it needs.
pub fn accent_outside(name: &str, ask: impl Fn(&'static str) -> Option<Value>) -> (u32, u32) {
    let mut st = super::super::ShellApp::new().st;
    let from = match name {
        "system" => Some("color_scheme"),
        "wallpaper" => Some("wallpaper_accent"),
        _ => None,
    };
    st.topics.extend(from.and_then(|t| Some((t, ask(t)?))));
    accent(name, &st)
}

/// The wallpaper's own color, as light or dark as each theme needs.
fn wallpaper_color(st: &State) -> Option<(u32, u32)> {
    let known = |v: &Value, name: &str, rgb: &str| Some((v[name].as_str()?.to_owned(), cfg::parse_hex(v[rgb].as_str()?)?));
    let (name, rgb) = known(st.topic("wallpaper_accent"), "accent", "color")
        .or_else(|| items(st).find(|i| i["active"] == true).and_then(|i| known(i, "color", "rgb")))?;
    if name == "mono" {
        return t::notch_palette("mono");
    }
    Some(t::notch_tuned([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8]))
}

/// One of the bar's accents (`dominant`) as one of GNOME's.
fn gnome_name(accent: &str) -> &'static str {
    match accent {
        "magenta" => "pink",
        "mono" => "slate",
        a => cfg::NOTCH_ACCENTS.iter().find(|n| **n == a).copied().unwrap_or("blue"),
    }
}

/// The accent GNOME's apps should take, if they go along (`notch.accent_apps`).
pub fn apps_accent(s: &Settings, st: &State) -> Option<&'static str> {
    if !s.b("notch.accent_apps") {
        return None;
    }
    let own = s.palette().hue(&s.s("notch.palette_accent"));
    match s.s("notch.accent").as_str() {
        // It is GNOME's to choose, also while the palette has another.
        "system" => None,
        _ if own.is_some() => own.map(|h| h.gnome),
        "wallpaper" => st.topic("wallpaper_accent")["accent"].as_str().map(gnome_name),
        name => Some(gnome_name(name)),
    }
}

pub fn accent_label(name: &str) -> &'static str {
    match name {
        "system" => tr("El de GNOME", "Same as GNOME"),
        "wallpaper" => tr("Del fondo", "From wallpaper"),
        // The ones of a theme of the person's (`theme::Hue::ORDER`).
        "first" => tr("Acento", "Accent"),
        "second" => tr("Segundo", "Second"),
        "third" => tr("Tercero", "Third"),
        "fourth" => tr("Cuarto", "Fourth"),
        "fifth" => tr("Quinto", "Fifth"),
        "sixth" => tr("Sexto", "Sixth"),
        "mono" => tr("Monocromo", "Monochrome"),
        "blue" => tr("Azul", "Blue"),
        "teal" => tr("Turquesa", "Teal"),
        "green" => tr("Verde", "Green"),
        "yellow" => tr("Amarillo", "Yellow"),
        "orange" => tr("Naranja", "Orange"),
        "red" => tr("Rojo", "Red"),
        "pink" | "magenta" => tr("Rosa", "Pink"),
        "purple" => tr("Morado", "Purple"),
        _ => tr("Pizarra", "Slate"),
    }
}

// ---------------------------------------------------------------- the list

fn items(st: &State) -> impl Iterator<Item = &Value> {
    let rows = st.topic("wallpapers")["rows"].as_array().map(Vec::as_slice).unwrap_or_default();
    rows.iter().filter_map(Value::as_array).flatten().filter(|i| i["broken"] != true)
}

/// File name without its extension, as it is searched and shown.
fn name(item: &Value) -> &str {
    let n = item["name"].as_str().unwrap_or("");
    n.rsplit_once('.').map_or(n, |(stem, _)| stem)
}

/// What the search and the color leave.
fn shown(st: &State) -> Vec<&Value> {
    let m = &st.notch.wallpapers;
    let q = m.query.trim().to_lowercase();
    items(st)
        .filter(|i| m.color.is_none_or(|c| i["color"] == c))
        .filter(|i| q.is_empty() || name(i).to_lowercase().contains(&q))
        .collect()
}

/// The colors there are in the folder, in the palette's order.
fn colors(st: &State) -> Vec<&'static str> {
    let has: std::collections::HashSet<&str> = items(st).filter_map(|i| i["color"].as_str()).collect();
    cfg::ACCENTS.iter().copied().filter(|a| has.contains(a)).collect()
}

/// Select a tile and bring its row on screen.
fn select(m: &mut Model, i: usize, n: usize) {
    m.sel = i.min(n.saturating_sub(1));
    let mesh = m.mesh.get();
    let row = m.sel / mesh.columns;
    m.top = m.top.clamp((row + 1).saturating_sub(mesh.rows), row).min(mesh.last_top(n));
}

/// Back to the wallpaper in use (or the first one) after the list changes.
fn go_to_active(st: &mut State) {
    let (i, n) = {
        let list = shown(st);
        (list.iter().position(|i| i["active"] == true).unwrap_or(0), list.len())
    };
    let m = &mut st.notch.wallpapers;
    m.over = None;
    m.top = m.mesh.get().around(i, n);
    select(m, i, n);
}

// ---------------------------------------------------------------- view

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    page(st, crate::services::gnome::offers("fondo.entrada"))
}

/// `moves`: somebody has the transitions.
fn page(st: &State, moves: bool) -> Element<Msg> {
    let (room, m) = (frame::room(), &st.notch.wallpapers);
    m.mesh.set(Mesh::now(st));
    if frame::upright() {
        // What is unfolded comes out from behind the row of the theme, and the
        // grid leaves it the room.
        let taken = tween::value("notch/wall/fold", if m.unfolded() { fold(room) } else { 0.0 }, k::MS);
        let head = ui::row(vec![k::of("notch/wall/title", title_id(m), title(m)).expand(true), ui::row(buttons(m, moves)).spacing(size::BETWEEN)]);
        let head = head.spacing(size::BETWEEN).with(|s| s.height = Some(size::MAIN));
        let (w, h) = grid_room(room);
        let grid = p::card(size::CARD_AIR, size::GAP, vec![head, shows(st, (w, h - taken))]);
        return ui::column(vec![grid.expand(true), under(st, taken, room)]).spacing(size::GAP);
    }
    let grid = p::card(size::CARD_AIR, 0.0, vec![shows(st, grid_room(room))]);
    let tabs = ui::spacer().expand(false).with(|s| s.height = Some(room.corner.1));
    let right = ui::column(vec![tabs, grid.expand(true)]).with(|s| s.width = Some(room.corner.0));
    let (wide, tall) = (room.size.0 - room.corner.0 - size::GAP, room.size.1);
    ui::row(vec![beside(st, moves, (wide, tall)), right]).spacing(size::GAP)
}

/// The folder in that room, or the transitions.
fn shows(st: &State, (w, h): (f32, f32)) -> Element<Msg> {
    let m = &st.notch.wallpapers;
    let e = if m.entrance { cfg::with(|s| entrances(st, s, (w, h))) } else { k::of("notch/wall/grid", m.color, grid(st, (w, h))) };
    k::of("notch/wall/page", m.entrance, e).valign(Align::Start).with(|s| s.height = Some(h))
}

/// Which `title` it is.
fn title_id(m: &Model) -> (bool, bool) {
    (m.finding, m.entrance)
}
/// The name of the page, or what is written to look for one.
fn title(m: &Model) -> Element<Msg> {
    let name = |text: &str| k::label(text, size::TITLE, ui::FontWeight::Bold).valign(Align::Center).expand(true);
    match (m.entrance, m.finding) {
        (true, _) => {
            let back = p::button(Over::Card, Is::Plain, k::g::ARROW_LEFT, act(Act::Entrance(false))).tooltip(tr("Volver", "Back")).key("back");
            ui::row(vec![back, name(tr("Transición", "Transition"))]).spacing(size::AIR)
        }
        (_, true) => field(m),
        _ => name(tr("Fondos", "Wallpapers")).with(|s| s.margin.left = size::AIR),
    }
}

fn field(m: &Model) -> Element<Msg> {
    let field = ui::input(FIELD, &m.query, "", |t| Msg::Input(FIELD, t), Some(Msg::Submit(FIELD))).valign(Align::Center).expand(true).with(|s| {
        s.font = Some(ui::Font::Condensed);
        s.font_size = Some(size::SAYS);
        s.color = Some(k::text());
    });
    ui::row(vec![p::dimmed(k::glyph(k::g::MAGNIFIER, 19.0)), field]).spacing(size::AIR).with(|s| {
        s.height = Some(size::MAIN);
        s.radius = Radius::all(size::BOX_R);
        s.padding = Edges::vh(0.0, size::ALONE);
        s.fill(k::groove(k::common()));
    })
}

/// One of the buttons of the page: its glyph, and its name at the left of the
/// grid.
struct Tool {
    key: &'static str,
    icon: &'static str,
    name: &'static str,
    on: bool,
    msg: Msg,
}

/// Search, another one, how it comes in and the folder.
fn tools(m: &Model, moves: bool) -> Vec<Tool> {
    let rotate = cfg::with(|s| s.b("wallpaper.rotate"));
    let (look, name) = if m.finding { (k::g::X, tr("Cerrar", "Close")) } else { (k::g::MAGNIFIER, tr("Buscar", "Search")) };
    let mut all = vec![
        Tool { key: "notch/wall/find", icon: look, name, on: false, msg: act(Act::Find(!m.finding)) },
        // Lit while they change by themselves, which a right click does.
        Tool {
            key: "notch/wall/random",
            icon: k::ic::WALLPAPER_RANDOM,
            name: if rotate { tr("Rotación", "Slideshow") } else { tr("Al azar", "Random") },
            on: rotate,
            msg: run(&["wallpaper", "random"]),
        },
    ];
    if moves {
        let (key, icon) = ("notch/wall/entrance", k::ic::WALLPAPER_TRANSITION);
        all.push(Tool { key, icon, name: tr("Transición", "Transition"), on: m.entrance, msg: act(Act::Entrance(!m.entrance)) });
    }
    all.push(Tool { key: "notch/wall/folder", icon: k::ic::FOLDER_PICTURES, name: tr("Carpeta", "Folder"), on: false, msg: run(&["settings", "open", "wallpaper"]) });
    all
}

fn buttons(m: &Model, moves: bool) -> Vec<Element<Msg>> {
    let upright = frame::upright();
    let one = |t: Tool| {
        let is = Is::on(&format!("{}/on", t.key), t.on);
        let e = if upright { p::button(Over::Card, is, t.icon, t.msg).tooltip(t.name) } else { p::named(Over::Card, is, Some(t.icon), t.name, t.msg) };
        let e = if t.key == "notch/wall/random" { e.on_right_click(Msg::Setting("wallpaper.rotate", Val::Bool(!t.on))) } else { e };
        e.key(t.key)
    };
    tools(m, moves).into_iter().map(one).collect()
}

fn run(words: &[&str]) -> Msg {
    Msg::Run(words.iter().map(|w| (*w).to_owned()).collect())
}

/// Dark, light and by itself. `text`: with their names.
fn themes(text: bool, tall: f32) -> Element<Msg> {
    let set = |key: &'static str, v: &str| Msg::Setting(key, Val::Str(v.into()));
    let auto = cfg::with(Settings::theme_auto) != "off";
    let fixed = |v: &str| Msg::Many(vec![set("bar.theme_auto", "off"), set("bar.theme", v)]);
    // With hours of its own it is by itself too, and stays with them.
    let sun = if auto { Msg::Many(Vec::new()) } else { set("bar.theme_auto", "sun") };
    let cell = |key: &str, icon, name: &str, msg| p::Cell { key: format!("notch/wall/theme/{key}"), icon: Some(icon), name: name.into(), msg };
    let all = vec![
        cell("dark", k::g::MOON, tr("Oscuro", "Dark"), fixed("dark")),
        cell("light", k::g::SUN, tr("Claro", "Light"), fixed("light")),
        cell("auto", HALF, tr("Automático", "Automatic"), sun),
    ];
    let now = if auto { 2 } else { usize::from(t::is_light()) };
    p::cells_of(Over::Card, "notch/wall/theme", Some(now), text, tall, all)
}

thread_local! {
    /// The theme that was in use when the page was opened.
    static WORN: std::cell::Cell<Option<Palette>> = const { std::cell::Cell::new(None) };
}
/// Every theme there is, whichever is in use: from any of them one can go to any other. With
/// so many that the one in use could be under what is seen of them, it comes before the other
/// ones of the person: as the page opens, and it does not move while another is chosen.
fn every_palette() -> Vec<Palette> {
    const SEEN: usize = 6;
    let own = t::store::list().into_iter().filter(|(_, l)| l.is_ok()).filter_map(|(slug, _)| Palette::parse(slug));
    let mut all: Vec<Palette> = Palette::ALL.iter().copied().chain(own).collect();
    if let Some(at) = WORN.get().and_then(|w| all.iter().position(|p| *p == w)).filter(|at| *at >= SEEN) {
        all[Palette::ALL.len()..=at].rotate_right(1);
    }
    all
}
/// How many of them go in each line of `wide`, for their names to be read: in as many lines
/// as it takes.
fn palette_lines(wide: f32, all: &[Palette]) -> Vec<usize> {
    // A name that is longer than this is cut.
    const MOST: f32 = 104.0;
    let name = |p: &Palette| ui::measure(k::label(p.label(), size::NAME, ui::FontWeight::Bold), 400.0).0.min(MOST);
    let cell = all.iter().map(name).fold(0.0, f32::max) + 12.0 + 2.0;
    let fits = ((wide + size::BETWEEN) / (cell.max(size::LEAST) + size::BETWEEN)).floor().max(1.0) as usize;
    let lines = all.len().div_ceil(fits);
    (0..lines).map(|i| all.len() / lines + usize::from(i < all.len() % lines)).collect()
}
fn lines_tall(lines: usize, tall: f32) -> f32 {
    lines as f32 * (tall + size::BETWEEN) - size::BETWEEN
}
fn palettes(wide: f32, tall: f32) -> Element<Msg> {
    let cell = |p: &Palette| p::Cell {
        key: format!("notch/wall/palette/{}", p.as_str()),
        icon: None,
        name: p.label(),
        msg: Msg::Setting("notch.palette", Val::Str(p.as_str().into())),
    };
    let all = every_palette();
    let mut left = &all[..];
    let lines = palette_lines(wide, &all).into_iter().enumerate().map(|(i, n)| {
        let (some, rest) = left.split_at(n);
        left = rest;
        let glide = if i == 0 { "notch/wall/palette".to_owned() } else { format!("notch/wall/palette-{i}") };
        p::cells_of(Over::Card, &glide, some.iter().position(|p| *p == t::palette()), true, tall, some.iter().map(cell).collect())
    });
    ui::column(lines.collect()).spacing(size::BETWEEN)
}
/// What a control has beside its name, in a card as wide as `w` with so much around.
fn beside_name(w: f32, air: f32) -> f32 {
    w - 2.0 * air - NAMES_AT - NAMES - size::AIR
}

/// The drawing of an accent that is not only a color.
fn accent_icon(name: &str) -> Option<&'static str> {
    match name {
        "system" => Some(k::g::DESKTOP),
        "wallpaper" => Some(k::g::IMAGE),
        _ => None,
    }
}

/// `all` in two lines of `tall`: their place is the same however many they are.
fn swatches(all: Vec<Element<Msg>>, tall: f32) -> Element<Msg> {
    let columns = all.len().div_ceil(2).max(3);
    let mut all = all.into_iter().map(|e| e.expand(true).with(|s| s.height = Some(tall))).peekable();
    let mut lines = Vec::new();
    while all.peek().is_some() {
        let mut line: Vec<_> = all.by_ref().take(columns).collect();
        line.extend((line.len()..columns).map(|_| ui::spacer()));
        lines.push(ui::row(line).spacing(size::BETWEEN).homogeneous(true));
    }
    if lines.len() == 1 {
        // In the middle, where its name is.
        lines.insert(0, ui::spacer());
        lines.push(ui::spacer());
    }
    ui::column(lines).spacing(size::BETWEEN).valign(Align::Start).with(|s| s.height = Some(2.0 * tall + size::BETWEEN))
}

/// The accents of the notch.
fn accents(st: &State) -> Vec<Element<Msg>> {
    let (key, now, all) = cfg::with(|s| accents_of(s, st));
    let one = |(name, color): (&'static str, Pair)| {
        let msg = Msg::Setting(key, Val::Str(name.into()));
        p::swatch(themed(color), name == now, accent_icon(name), msg).key(format!("notch/wall/accent/{name}")).tooltip(accent_label(name))
    };
    all.into_iter().map(one).collect()
}

/// The colors there are in the folder, to see only the ones of one. None if
/// there is nothing to choose.
fn filter(st: &State) -> Option<Vec<Element<Msg>>> {
    let m = &st.notch.wallpapers;
    let one = |c: &'static str| {
        // The color the images have, whatever the theme: not the accent.
        let hue = t::notch_palette(gnome_name(c)).filter(|_| c != "mono").map_or(0x8e929c, |p| p.0);
        let on = m.color == Some(c);
        // Once more, all of them again.
        let (to, name) = if on { (None, tr("Todos", "All")) } else { (Some(c), accent_label(c)) };
        p::swatch(Color::hex(hue), on, None, act(Act::Color(to))).key(format!("notch/wall/color/{c}")).tooltip(name)
    };
    let colors = colors(st);
    (colors.len() > 1).then(|| colors.into_iter().map(one).collect())
}

/// A control with its name at the left.
fn labelled(name: &str, control: Element<Msg>) -> Element<Msg> {
    let name = k::label(name, size::NAME, ui::FontWeight::Bold).valign(Align::Center).with(|s| {
        s.width = Some(NAMES);
        s.margin.left = NAMES_AT;
    });
    ui::row(vec![name, control.expand(true)]).spacing(size::AIR)
}

/// The card under the grid beside the bar: the theme and the accent in use,
/// which unfolds the rest over them, `taken` px of it. While it looks for one,
/// the colors to look for.
fn under(st: &State, taken: f32, room: Room) -> Element<Msg> {
    let m = &st.notch.wallpapers;
    let row = |e: Vec<Element<Msg>>| ui::row(e).spacing(size::BETWEEN).with(|s| s.height = Some(size::MAIN));
    let line = match m.finding.then(|| filter(st)).flatten() {
        Some(colors) => row(colors.into_iter().map(|e| e.expand(true)).collect()).homogeneous(true),
        None => row(vec![themes(false, size::MAIN).with(|s| s.width = Some(THEMES)), accent_now(st).expand(true)]),
    };
    let mut parts = vec![k::of("notch/wall/line", m.finding, line).valign(Align::End)];
    if taken > 0.0 {
        let (fold, wide) = (fold(room), beside_name(room.size.0, size::CARD_AIR));
        let more = ui::column(vec![
            labelled(tr("Acento", "Accent"), swatches(accents(st), size::MAIN)),
            labelled(tr("Colores", "Colors"), palettes(wide, size::MAIN)),
        ]);
        let more = more.spacing(size::GAP).valign(Align::Start).with(|s| {
            s.height = Some(fold - size::GAP);
            // Whole past the edge, which cuts it.
            s.margin.bottom = taken - (fold - size::GAP);
            s.opacity = (taken / fold).powi(2);
        });
        parts.insert(0, ui::overlay(vec![more]).clipped().with(|s| s.height = Some(taken)));
    }
    p::card(size::CARD_AIR, 0.0, parts)
}

/// The accent in use, which unfolds the others.
fn accent_now(st: &State) -> Element<Msg> {
    let (_, now, all) = cfg::with(|s| accents_of(s, st));
    let open = st.notch.wallpapers.unfolded();
    let color = all.iter().find(|(name, _)| *name == now).map_or(k::accent(), |(_, c)| themed(*c));
    let glyph = accent_icon(&now).map(|i| k::glyph(i, 13.0).expand(true).with(|s| (s.color, s.raw_color) = (Some(p::on_swatch(color)), true)));
    let disc = ui::row(glyph.into_iter().collect()).valign(Align::Center).with(|s| {
        (s.width, s.height) = (Some(DISC), Some(DISC));
        (s.radius, s.background) = (Radius::all(DISC / 2.0), Some(color));
    });
    let caret = k::caret(k::open("notch/wall/caret", open)).with(|s| (s.color, s.raw_color) = (Some(p::dim_raised()), true));
    p::boxed(Over::Card, Is::Plain, size::MAIN, vec![disc, p::row_name(accent_label(&now)), caret], act(Act::Unfold(!open))).key("notch/wall/accents")
}
const DISC: f32 = 24.0;

fn themed((dark, light): (u32, u32)) -> Color {
    Color::hex(if t::is_light() { light } else { dark })
}

/// The card at the left of the grid, under a bar on top: all there is to choose.
fn beside(st: &State, moves: bool, (w, h): (f32, f32)) -> Element<Msg> {
    let m = &st.notch.wallpapers;
    // What leaves at least the usual gap between two of them.
    let wide = beside_name(w, size::CARD_ROOMY);
    let lines = palette_lines(wide, &every_palette()).len();
    let left = |tall: f32, accent: f32| h - 2.0 * size::CARD_ROOMY - TITLE_TOP - size::BETWEEN - 4.0 * size::BETWEEN - 2.0 * tall - 2.0 * accent;
    // The field and the arrow back are taller than the name: with little left over to go between
    // the lines, the name has more room of its own, or they would be over the buttons.
    const TALLER: f32 = size::MAIN - 2.0 - TITLE_TOP;
    let more = |over: f32| ((TALLER + size::BETWEEN - (over + 5.0 * size::BETWEEN) / 4.0) * 4.0 / 3.0).clamp(0.0, TALLER);
    let spare = |tall: f32, accent: f32| Some(left(tall, accent) - lines_tall(lines, tall)).filter(|over| *over >= more(*over) - 0.5);
    let (tall, accent, over) = match spare(size::TILE, ACCENT_TOP) {
        Some(over) => (size::TILE, ACCENT_TOP, Some(over)),
        None => (size::MAIN, size::MAIN, spare(size::MAIN, size::MAIN)),
    };
    // With more themes than there is room for, their lines scroll.
    let palettes = if over.is_some() {
        palettes(wide, tall).with(|s| s.height = Some(lines_tall(lines, tall)))
    } else {
        ui::scroll("notch-wall-palettes", palettes(wide, tall)).with(|s| s.height = Some((left(tall, accent) - TALLER).max(tall)))
    };
    let titled = TITLE_TOP + over.map_or(TALLER, more);
    // And nothing moves as one of them comes.
    let name = k::of("notch/wall/title", title_id(m), title(m));
    let name = if m.finding || m.entrance {
        name.valign(Align::Start).with(|s| (s.margin.top, s.margin.bottom, s.height) = (-2.0, titled + 2.0 - size::MAIN, Some(size::MAIN)))
    } else {
        name.with(|s| s.margin.left = NAMES_AT)
    };
    let name = ui::overlay(vec![name]).with(|s| s.height = Some(titled));
    let tools = buttons(m, moves).into_iter().map(|e| e.with(|s| (s.height, s.padding, s.min_width) = (Some(tall), Edges::vh(0.0, 4.0), None)));
    let tools = ui::row(tools.collect()).spacing(size::BETWEEN).homogeneous(true).with(|s| s.height = Some(tall));
    let set = |name: &str, e: Element<Msg>| labelled(name, e.with(|s| s.height = Some(tall)));
    let colors = match m.finding.then(|| filter(st)).flatten() {
        Some(all) => labelled(tr("Filtro", "Filter"), swatches(all, accent)),
        None => labelled(tr("Acento", "Accent"), swatches(accents(st), accent)),
    };
    // Three names, if the longest one has room.
    let third = (wide - 2.0 * size::BETWEEN) / 3.0;
    let named = ui::measure(k::label(tr("Automático", "Automatic"), size::NAME, ui::FontWeight::Bold), 400.0).0 + size::ICON + 8.0 + 12.0 + 2.0 <= third;
    let rows = [name, tools, set(tr("Tema", "Theme"), themes(named, tall)), labelled(tr("Colores", "Colors"), palettes), k::of("notch/wall/line", m.finding, colors)];
    // What is left over goes between them.
    let mut parts = Vec::new();
    for e in rows {
        if !parts.is_empty() {
            parts.push(ui::spacer());
        }
        parts.push(e);
    }
    p::card(size::CARD_ROOMY, 0.0, parts).with(|s| (s.width, s.height) = (Some(w), Some(h)))
}

/// Where a picture comes from: its thumbnail, and the file of the wallpaper for
/// one that is bigger than that.
fn source(item: &Value) -> tiles::Source {
    let path = |key: &str| PathBuf::from(item[key].as_str().unwrap_or(""));
    tiles::Source { thumb: path("thumb"), whole: path("path") }
}

/// The grid, `h` tall now: less than the room of `mesh` while something folds.
fn grid(st: &State, (w, h): (f32, f32)) -> Element<Msg> {
    let m = &st.notch.wallpapers;
    let list = shown(st);
    let mesh = m.mesh.get();
    let (columns, pitch) = (mesh.columns, mesh.pitch());
    if list.is_empty() {
        tiles::keep(&[]);
        let text = match (st.topic("wallpapers")["count"].as_u64(), m.query.is_empty() && m.color.is_none()) {
            (None, _) => return ui::spacer(),
            (_, true) => tr("Sin imágenes", "No images"),
            _ => tr("Sin resultados", "No results"),
        };
        return k::empty(k::g::IMAGE, text);
    }
    // A shorter list than a moment ago: never past its end.
    let offset = tween::value(SCROLL, m.top as f32 * pitch, k::MS).min(mesh.last_top(list.len()) as f32 * pitch);
    let first = (offset / pitch).floor().max(0.0) as usize;
    // One more while it moves, and the ones that something folding uncovers.
    let last = ((offset + h) / pitch).ceil() as usize;
    let rows: Vec<usize> = (first..last.max(first + 1)).filter(|r| r * columns < list.len()).collect();
    let kept = first * columns..(last.max(first + mesh.rows + 1) * columns).min(list.len());
    let thumbs: Vec<&Path> = list[kept.clone()].iter().filter_map(|i| i["thumb"].as_str()).filter(|t| !t.is_empty()).map(Path::new).collect();
    tiles::keep(&thumbs);
    if thumbs.len() < kept.len() {
        let bare = list[kept].iter().filter(|i| i["thumb"] == "").filter_map(|i| i["path"].as_str());
        crate::services::wallpaper::first(bare.map(Into::into).collect());
    }
    let body = ui::column(
        rows.iter()
            .map(|r| {
                let from = r * columns;
                let cells = (from..(from + columns).min(list.len())).map(|i| tile(m, list[i], i, mesh.tile)).collect();
                ui::row(cells).spacing(GAP).with(|s| s.height = Some(mesh.tile.1))
            })
            .collect(),
    )
    .spacing(mesh.gap)
    .with(|s| s.margin.top = first as f32 * pitch - offset);
    // Rounded up to whole pixels the tiles may take a bit more: not cut.
    let area = ui::scroll("notch/wall/grid", body).on_scroll(|d| act(Act::Scroll(d))).with(|s| {
        (s.margin.right, s.margin.bottom) = (-GAP / 2.0, -GAP / 2.0);
    });
    let total = list.len().div_ceil(columns) as f32 * pitch - mesh.gap;
    ui::overlay([Some(area), bar(offset, total, h)].into_iter().flatten().collect()).halign(Align::Start).valign(Align::Start).with(|s| {
        s.width = Some(w);
        s.height = Some(h);
    })
}

/// Where what shows `h` of `total` is, in the air of its card: only if there is
/// more.
pub fn bar(offset: f32, total: f32, h: f32) -> Option<Element<Msg>> {
    // (What is under a row is no more.)
    let over = total - h;
    let thumb = || {
        let len = (h * h / total).clamp(24.0_f32.min(h), h);
        ui::row(vec![]).halign(Align::End).valign(Align::Start).with(|s| {
            (s.width, s.height) = (Some(BAR), Some(len));
            s.margin = Edges { top: (h - len) * (offset / over).clamp(0.0, 1.0), right: -BAR_GAP - BAR, ..Edges::ZERO };
            s.radius = Radius::all(BAR / 2.0);
            s.background = Some(p::dots());
        })
    };
    (over > 2.0).then(|| thumb().untouched())
}

/// All of the element it is over.
fn filling(e: Element<Msg>, corner: f32) -> Element<Msg> {
    e.halign(Align::Fill).valign(Align::Fill).with(|s| s.radius = Radius::all(corner))
}

/// What the picture of the one in use has in its corner, `size` big.
pub fn ghost(size: f32, seen: f32) -> Option<Element<Msg>> {
    let e = || {
        ui::row(vec![p::ghost((size * 0.6).round()).expand(true)]).halign(Align::End).valign(Align::Start).with(|s| {
            (s.width, s.height) = (Some(size), Some(size));
            s.margin = Edges { top: INSIDE, right: INSIDE, ..Edges::ZERO };
            s.radius = Radius::all(size / 2.0);
            s.background = Some(k::bg());
            s.opacity = seen;
        })
    };
    (seen > 0.0).then(e)
}

/// The name of a picture `wide`, over it.
pub fn name_tag(name: &str, wide: f32, seen: f32) -> Option<Element<Msg>> {
    let e = || {
        let word = k::label(name, size::SMALL, ui::FontWeight::Bold).valign(Align::Center);
        ui::row(vec![word]).halign(Align::Start).valign(Align::End).with(|s| {
            s.margin = Edges::all(INSIDE);
            s.padding = Edges::vh(0.0, size::AIR);
            s.height = Some(28.0);
            s.max_width = Some(wide - 2.0 * INSIDE);
            s.radius = Radius::all(size::BOX_R - INSIDE + size::SEAM);
            s.background = Some(k::bg().alpha(0.85));
            s.opacity = seen;
        })
    };
    (seen > 0.0).then(e)
}

/// The keyboard is on it.
pub fn mark(corner: f32, seen: f32) -> Option<Element<Msg>> {
    let e = || {
        filling(ui::row(vec![]), corner).with(|s| {
            s.border_width = 3.0;
            s.border_color = Some(k::accent());
            s.opacity = seen;
        })
    };
    (seen > 0.0).then(e)
}

/// A dark picture on its card, or a light one on a light one, has an edge too.
pub fn edge(corner: f32) -> Element<Msg> {
    filling(ui::row(vec![]), corner).with(|s| {
        s.border_width = EDGE;
        s.border_color = Some(p::raised());
    })
}
const EDGE: f32 = 1.5;

fn tile(m: &Model, item: &Value, i: usize, (w, h): (f32, f32)) -> Element<Msg> {
    let path = item["path"].as_str().unwrap_or("").to_owned();
    let (mut layers, mut whole) = (Vec::new(), false);
    match item["thumb"].as_str().filter(|t| !t.is_empty()) {
        Some(thumb) => {
            let from = source(item);
            let shown = tween::value(&format!("notch/wall/tile/{thumb}"), f32::from(u8::from(tiles::ready(&from.thumb))), k::MS);
            // Once it is all there its edge is in it, and nothing under it: the
            // grid is painted anew in every frame it moves.
            whole = shown >= 1.0;
            let ring = whole.then(|| (ui::scale::global().px(EDGE), p::raised()));
            let gen = draw::gen((tiles::gen(&from.thumb), ring.map(|(line, c)| (line.to_bits(), c))));
            let draw = move |px, py| {
                let mut pm = tiles::draw(&from, px, py, size::BOX_R / w)?;
                if let Some((line, c)) = ring {
                    tiles::ring(&mut pm, line, size::BOX_R / w * px as f32, c);
                }
                Some(pm)
            };
            layers.push(filling(ui::canvas(gen, draw), size::BOX_R).with(|s| s.opacity = shown.max(0.01)));
        }
        None => layers.push(k::glyph(k::g::IMAGE, 24.0).with(|s| s.color = Some(p::dots()))),
    }
    if !whole {
        layers.push(edge(size::BOX_R));
    }
    let lit = |what: &str, on: bool| k::lit(&format!("notch/wall/{what}/{}", item["name"].as_str().unwrap_or("")), on);
    let picked = lit("sel", m.keys && m.sel == i);
    let named = lit("over", m.over == Some(i) || m.keys && m.sel == i && m.over.is_none());
    layers.extend(mark(size::BOX_R, picked));
    layers.extend(ghost(USED, lit("used", item["active"] == true)));
    layers.extend(name_tag(name(item), w, named));
    ui::overlay(layers)
        .with(|s| {
            (s.width, s.height) = (Some(w), Some(h));
            s.radius = Radius::all(size::BOX_R);
            s.background = (!whole).then(k::common);
        })
        .on_hover(move |on| act(Act::Over(i, on)))
        .on_click(act(Act::Set(path)))
        .key(format!("notch/wall/{}", item["name"].as_str().unwrap_or("")))
}

// ---------------------------------------------------------------- how a new one comes in

/// The transitions in that room, under a line of controls.
fn stage((w, h): (f32, f32), upright: bool) -> entrance::Tiles {
    let h = h - size::MAIN - size::GAP;
    let tile = |columns: usize| {
        let lines = entrance::COUNT.div_ceil(columns) as f32;
        (((w + GAP) / columns as f32).floor() - GAP, ((h + GAP) / lines).floor() - GAP)
    };
    // The ones that look most like a screen.
    let off = |c: &usize| (tile(*c).0 / tile(*c).1.max(1.0) * 9.0 / 16.0).ln().abs();
    let columns = (3..=if upright { 4 } else { 5 }).min_by(|a, b| off(a).total_cmp(&off(b))).unwrap_or(3);
    entrance::Tiles { columns, gap: GAP, size: tile(columns), corner: size::BOX_R }
}
/// Where they are, folded or not.
fn stage_now(m: &Model) -> entrance::Tiles {
    let upright = frame::upright();
    let (w, h) = grid_room(frame::room());
    stage((w, h - if upright && m.unfolded() { fold(frame::room()) } else { 0.0 }), upright)
}

fn entrances(st: &State, s: &Settings, (w, h): (f32, f32)) -> Element<Msg> {
    let way = if entrance::has_side(s) { Some(entrance::SIDES) } else { entrance::has_from(s).then_some(entrance::FROMS) };
    let ways = way.map(|(key, all)| {
        let now = s.s(key);
        let one = |&(value, icon, es, en): &entrance::Way| p::Cell {
            key: format!("notch/entrance/way/{value}"),
            icon: Some(icon),
            name: tr(es, en).into(),
            msg: Msg::Setting(key, Val::Str(value.into())),
        };
        let wide = all.len() as f32 * (size::MAIN + size::BETWEEN) - size::BETWEEN;
        let sel = all.iter().position(|w| w.0 == now);
        (wide, p::cells(Over::Card, &format!("notch/wall/way/{key}"), sel, false, all.iter().map(one).collect()))
    });
    let need = ways.as_ref().map_or(0.0, |(wide, _)| wide + size::BETWEEN);
    // The time makes room for the directions, not at a jump, and they come in
    // once it is out of their place.
    let room = tween::value("notch/wall/room", need, k::MS);
    let (at, says) = entrance::span(s);
    let timed = entrance::has_time(s);
    let level = p::level(p::Level {
        icon: Some(p::level_icon(k::g::CLOCK)),
        value: timed.then_some(at),
        says: if timed { &says } else { "–" },
        id: "notch/entrance/time",
        ..p::Level::new(TIME)
    });
    let level = level.key("notch/entrance/time").tooltip(tr("Duración", "Duration")).halign(Align::Start).with(|s| s.width = Some(w - room));
    let level = if timed { level.on_pointer(|p| act(Act::Time(p))) } else { level };
    let ways = ways.map(|(wide, e)| {
        let clear = 1.0 - ((need - room) / size::BETWEEN).clamp(0.0, 1.0);
        e.halign(Align::End).with(|s| (s.width, s.opacity) = (Some(wide), clear))
    });
    let line = ui::overlay(std::iter::once(level).chain(ways).collect()).with(|s| s.height = Some(size::MAIN));
    let m = &st.notch.wallpapers;
    let tiles = entrance::tiles(st, s, super::NOTCH, HOVERED, m.keys, stage_now(m));
    // What folds under them covers them while it opens.
    let tiles = ui::overlay(vec![tiles.valign(Align::Start)]).clipped().with(|s| s.height = Some((h - size::MAIN - size::GAP).max(0.0)));
    ui::column(vec![line, tiles]).spacing(size::GAP)
}

/// The pointer on it: the ghost goes with it, or to where it presses.
fn time(m: &mut Model, p: Pointer) -> Vec<Msg> {
    let now = cfg::with(|s| entrance::span(s).0);
    let at = TIME.at(&p);
    let to = match p.phase {
        PointerPhase::Down if p.button == 1 => {
            let by = if at.on_ghost(now) { now - at.value } else { 0.0 };
            m.held = Some(by);
            at.value + by
        }
        PointerPhase::Move => match m.held {
            Some(by) => at.value + by,
            None => return Vec::new(),
        },
        PointerPhase::Up => {
            m.held = None;
            return Vec::new();
        }
        PointerPhase::Scroll(d) => return entrance::sooner(d == ScrollDir::Down).into_iter().collect(),
        _ => return Vec::new(),
    };
    entrance::take(to).into_iter().collect()
}

// ---------------------------------------------------------------- what it does

pub fn opened(st: &mut State) -> Vec<Msg> {
    st.notch.wallpapers = Model::default();
    st.notch.wallpapers.mesh.set(Mesh::ahead(st, st.screen));
    go_to_active(st);
    tween::forget("notch/wall");
    // A theme somebody put there meanwhile is one of the row too.
    t::store::refresh();
    WORN.set(Some(t::palette()));
    // New files in the folder.
    vec![run(&["wallpaper", "list"])]
}

/// Another page of the dashboard is open and at rest: what this one would
/// wait for while it slides in.
pub fn prepare(st: &State) -> Vec<Msg> {
    st.notch.wallpapers.ahead.set(true);
    if st.topic("wallpapers").is_null() { vec![run(&["wallpaper", "list"])] } else { Vec::new() }
}

/// Asks for the pictures of the tiles it would open with. From the view of
/// the other page: there the scale is its monitor's.
pub fn ahead(st: &State, screen: Screen) {
    let wanted = &st.notch.wallpapers.ahead;
    let list: Vec<&Value> = if wanted.get() { items(st).collect() } else { return };
    if list.is_empty() || super::page(st) == Some(super::Page::Wallpapers) {
        return;
    }
    let mesh = Mesh::ahead(st, screen);
    let active = list.iter().position(|i| i["active"] == true).unwrap_or(0);
    let first = mesh.around(active, list.len()) * mesh.columns;
    let tiles = &list[first..(first + mesh.rows * mesh.columns).min(list.len())];
    let thumbs: Vec<&Path> = tiles.iter().filter_map(|i| i["thumb"].as_str()).filter(|t| !t.is_empty()).map(Path::new).collect();
    tiles::keep(&thumbs);
    let px = |v: f32| ui::scale::global().px(v).round() as u32;
    for item in tiles.iter().filter(|i| i["thumb"] != "") {
        tiles::ask(&source(item), px(mesh.tile.0), px(mesh.tile.1), size::BOX_R / mesh.tile.0);
    }
    // The ones without a thumbnail yet: the list comes again with them.
    wanted.set(thumbs.len() < tiles.len());
}

/// The pictures of the tiles stay: the page comes back whole, without
/// painting itself again as each one arrives while it slides in.
pub fn closed(_st: &mut State) -> Vec<Msg> {
    crate::services::wallpaper::expect(None);
    Vec::new()
}

/// That one may be chosen in a moment.
fn expect(st: &State, i: usize) {
    if let Some(path) = shown(st).get(i).and_then(|w| w["path"].as_str()) {
        crate::services::wallpaper::expect(Some(path));
    }
}

/// Open the search, or close it with what it left out.
fn find(st: &mut State, on: bool) -> Vec<Msg> {
    let m = &mut st.notch.wallpapers;
    (m.finding, m.entrance) = (on, false);
    if on {
        return vec![Msg::Focus(FIELD, false)];
    }
    m.color = None;
    m.query.clear();
    go_to_active(st);
    Vec::new()
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    match act {
        Act::Scroll(d) => {
            let n = shown(st).len();
            let m = &mut st.notch.wallpapers;
            let last = m.mesh.get().last_top(n);
            let top = m.top.min(last);
            m.top = if d == ScrollDir::Up { top.saturating_sub(1) } else { (top + 1).min(last) };
            m.over = None;
            Vec::new()
        }
        Act::Over(i, on) => {
            let m = &mut st.notch.wallpapers;
            if on {
                m.over = Some(i);
                expect(st, i);
            } else if m.over == Some(i) {
                m.over = None;
            }
            Vec::new()
        }
        Act::Find(on) => find(st, on),
        Act::Unfold(on) => {
            st.notch.wallpapers.open = on;
            Vec::new()
        }
        Act::Color(c) => {
            st.notch.wallpapers.color = c;
            go_to_active(st);
            Vec::new()
        }
        Act::Set(path) => {
            let i = shown(st).iter().position(|i| i["path"] == path.as_str());
            if let Some(i) = i {
                st.notch.wallpapers.sel = i;
            }
            vec![run(&["wallpaper", "file", &path])]
        }
        Act::Entrance(on) => {
            let m = &mut st.notch.wallpapers;
            (m.entrance, m.keys, m.held) = (on, false, None);
            st.ui.remove(HOVERED);
            Vec::new()
        }
        Act::Time(p) => time(&mut st.notch.wallpapers, p),
    }
}

/// None = not handled (Escape then closes, and past the first picture or the
/// last one the arrows go on to the next tab).
pub fn key(st: &mut State, key: &KeyPress) -> Option<Vec<Msg>> {
    if let KeyPress::Char(c) = key {
        // The search has no field until it opens: what is typed opens it, and
        // what comes before it is drawn goes after.
        if st.notch.wallpapers.query.is_empty() && c.trim().is_empty() {
            return None;
        }
        let out = find(st, true);
        let text = format!("{}{c}", st.notch.wallpapers.query);
        typed(st, text);
        return Some(out);
    }
    if st.notch.wallpapers.entrance {
        if *key == KeyPress::Escape {
            return Some(update(st, Act::Entrance(false)));
        }
        let to = cfg::with(|s| entrance::key(s, key, stage_now(&st.notch.wallpapers).columns));
        st.notch.wallpapers.keys |= to.is_some();
        return to.map(|m| vec![m]);
    }
    let n = shown(st).len();
    let m = &mut st.notch.wallpapers;
    let columns = m.mesh.get().columns;
    let to = match key {
        KeyPress::Left | KeyPress::BackTab if m.sel == 0 => return None,
        KeyPress::Right | KeyPress::Tab if m.sel + 1 >= n => return None,
        KeyPress::Left | KeyPress::BackTab => m.sel.saturating_sub(1),
        KeyPress::Right | KeyPress::Tab => m.sel + 1,
        KeyPress::Up if m.sel >= columns => m.sel - columns,
        KeyPress::Up => m.sel,
        KeyPress::Down => m.sel + columns,
        KeyPress::Enter => return Some(submit(st)),
        // What narrows the grid goes first, then the notch.
        KeyPress::Escape if m.finding => return Some(find(st, false)),
        _ => return None,
    };
    (m.over, m.keys) = (None, true);
    select(m, to, n);
    let sel = m.sel;
    expect(st, sel);
    Some(Vec::new())
}

pub fn typed(st: &mut State, text: String) -> Vec<Msg> {
    let m = &mut st.notch.wallpapers;
    (m.finding, m.entrance) = (true, false);
    m.query = text;
    go_to_active(st);
    Vec::new()
}

pub fn submit(st: &mut State) -> Vec<Msg> {
    let path = shown(st).get(st.notch.wallpapers.sel).and_then(|i| i["path"].as_str()).map(str::to_owned);
    path.map(|p| vec![run(&["wallpaper", "file", &p])]).unwrap_or_default()
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    if name == "wallpapers" {
        // How many there are says how big they are.
        st.notch.wallpapers.mesh.set(Mesh::ahead(st, st.screen));
        let list = shown(st);
        let n = list.len();
        let i = list.iter().position(|i| i["active"] == true);
        let active = i.and_then(|i| list[i]["path"].as_str()).unwrap_or("").to_owned();
        let m = &mut st.notch.wallpapers;
        let sel = m.sel;
        if m.active.is_empty() && (sel, m.top) == (0, 0) {
            // As if the page opened with the list.
            m.top = i.map_or(0, |i| m.mesh.get().around(i, n));
        }
        match i {
            // Another wallpaper, or the first list: go to it.
            Some(i) if active != m.active => {
                m.active = active;
                select(m, i, n);
            }
            // The folder changed: the selection stays on a tile there is.
            _ if sel >= n => select(m, sel, n),
            _ => m.top = m.top.min(m.mesh.get().last_top(n)),
        }
    }
    Vec::new()
}

#[cfg(test)]
pub mod tests {
    use super::super::super::ShellApp;
    use super::*;
    use serde_json::json;

    /// The rooms of the design: 600x717 beside the bar with the tabs over the
    /// page, 1128x436 under one on top with them at its upper right.
    const DESIGN: (Room, Room) = (
        Room { size: (578.0, 637.0), corner: (0.0, 0.0), upright: true },
        Room { size: (1104.0, 414.0), corner: (574.0, 56.0), upright: false },
    );

    fn list(items: &[(&str, &str, bool)]) -> Value {
        let cells: Vec<Value> = items
            .iter()
            .enumerate()
            .map(|(i, (name, color, active))| {
                json!({"index": i, "name": name, "path": format!("/w/{name}"), "thumb": "", "color": color, "active": active})
            })
            .collect();
        json!({"count": cells.len(), "rows": cells.chunks(3).map(|c| Value::Array(c.to_vec())).collect::<Vec<_>>()})
    }

    /// Twenty images, the 15th in use.
    fn app() -> ShellApp {
        let mut app = ShellApp::new();
        app.st.screen = SCREEN;
        let names: Vec<String> = (0..20).map(|i| format!("Foto {i:02}.jpg")).collect();
        let all: Vec<_> = names.iter().enumerate().map(|(i, n)| (n.as_str(), if i % 4 == 0 { "blue" } else { "mono" }, i == 14)).collect();
        app.st.topics.insert("wallpapers", list(&all));
        opened(&mut app.st);
        app
    }

    #[test]
    fn the_editor_asks_the_bar_for_its_accent() {
        let bar = |topic: &str| match topic {
            "color_scheme" => Some(json!({"scheme": "dark", "accent": "red"})),
            _ => Some(json!({"accent": "mono", "color": "#808080"})),
        };
        assert_eq!(Some(accent_outside("system", bar)), t::notch_palette("red"));
        assert_eq!(Some(accent_outside("wallpaper", bar)), t::notch_palette("mono"));
        assert_eq!(Some(accent_outside("pink", |_| panic!("no need to ask"))), t::notch_palette("pink"));
        // Nobody answers.
        assert_eq!(Some(accent_outside("system", |_| None)), t::notch_palette("blue"));
    }

    #[test]
    fn it_opens_on_the_wallpaper_in_use() {
        let app = app();
        let m = &app.st.notch.wallpapers;
        // Row 4 of 7, the second one of the three on screen.
        assert_eq!((m.sel, m.top), (14, 3));
        assert!(!m.keys, "and no mark of the keyboard until it is used");
    }

    #[test]
    fn arrows_move_and_bring_the_row_on_screen() {
        let mut app = app();
        let st = &mut app.st;
        for (k, sel, top) in [
            (KeyPress::Down, 17, 3),
            (KeyPress::Down, 19, 4),
            (KeyPress::Right, 19, 4),
            (KeyPress::Up, 16, 4),
            (KeyPress::Up, 13, 4),
            (KeyPress::Up, 10, 3),
            (KeyPress::Left, 9, 3),
            (KeyPress::Tab, 10, 3),
            (KeyPress::Up, 7, 2),
            (KeyPress::BackTab, 6, 2),
        ] {
            // Past the last one it is the tabs' (`frame::rail_key`).
            let ends = st.notch.wallpapers.sel == 19 && k == KeyPress::Right;
            assert_eq!(key(st, &k).is_none(), ends);
            assert_eq!((st.notch.wallpapers.sel, st.notch.wallpapers.top), (sel, top), "{k:?}");
        }
        assert!(st.notch.wallpapers.keys && key(st, &KeyPress::Escape).is_none());
        let out = key(st, &KeyPress::Enter).unwrap();
        assert!(matches!(&out[..], [Msg::Run(w)] if w[..] == ["wallpaper", "file", "/w/Foto 06.jpg"]), "{out:?}");
    }

    #[test]
    fn search_and_color_narrow_the_grid() {
        let mut app = app();
        let st = &mut app.st;
        typed(st, "foto 1".into());
        assert_eq!(shown(st).len(), 10);
        update(st, Act::Color(Some("blue")));
        assert_eq!(shown(st).iter().map(|i| name(i)).collect::<Vec<_>>(), ["Foto 12", "Foto 16"]);
        assert_eq!((st.notch.wallpapers.sel, st.notch.wallpapers.top), (0, 0));
        typed(st, "nada".into());
        assert!(shown(st).is_empty() && submit(st).is_empty());
        // The arrows don't leave the empty grid.
        key(st, &KeyPress::Down);
        assert_eq!(st.notch.wallpapers.sel, 0);
        assert_eq!(colors(st), ["mono", "blue"]);
        // Escape brings the whole folder back, on the one in use.
        assert!(key(st, &KeyPress::Escape).is_some());
        assert_eq!((shown(st).len(), st.notch.wallpapers.sel), (items(st).count(), 14));
        assert!(!st.notch.wallpapers.finding && key(st, &KeyPress::Escape).is_none());
    }

    #[test]
    fn typing_opens_the_search_and_the_colors_take_the_place_of_the_accents() {
        let mut app = app();
        let st = &mut app.st;
        let has = |st: &State, key: &str| ui::locate(&view(st, SCREEN), SHEET.0, SHEET.1, key).is_some();
        assert!(has(st, "notch/wall/accent/blue") && !has(st, "notch/wall/color/blue"));
        assert!(key(st, &KeyPress::Char(" ".into())).is_none());
        // The first letters come before there is a field.
        let out = key(st, &KeyPress::Char("f".into())).unwrap();
        assert!(matches!(&out[..], [Msg::Focus(FIELD, false)]), "{out:?}");
        key(st, &KeyPress::Char("ó".into()));
        assert_eq!((st.notch.wallpapers.query.as_str(), st.notch.wallpapers.finding), ("fó", true));
        assert!(!has(st, "notch/wall/accent/blue") && has(st, "notch/wall/color/blue"));
        // Its button closes it with what it left out, like Escape.
        update(st, Act::Color(Some("blue")));
        update(st, Act::Find(false));
        assert_eq!((shown(st).len(), st.notch.wallpapers.color, st.notch.wallpapers.finding), (20, None, false));
    }

    /// The room of the page before it is on any screen.
    const SHEET: (f32, f32) = DESIGN.1.size;
    const SCREEN: Screen = Screen { width: 1600, height: 1000 };

    fn find<'a>(el: &'a Element<Msg>, key: &str) -> Option<&'a Element<Msg>> {
        if el.key.as_deref() == Some(key) {
            return Some(el);
        }
        (0..ui::child_count(el)).find_map(|i| find(ui::child_at(el, i)?, key))
    }
    fn keys(el: &Element<Msg>, out: &mut Vec<String>) {
        out.extend(el.key.as_ref().filter(|_| el.on_click.is_some()).map(|k| k.to_string()));
        (0..ui::child_count(el)).filter_map(|i| ui::child_at(el, i)).for_each(|c| keys(c, out));
    }
    fn says(m: &Option<Msg>) -> String {
        format!("{:?}", m.as_ref().expect("a message"))
    }

    #[test]
    fn every_button_does_what_it_did() {
        t::scoped(Some((t::Theme::Dark, t::ColorStyle::default())));
        let mut s = Settings::builtin();
        cfg::install(s.clone());
        let app = app();
        let click = |key: &str| says(&find(&page(&app.st, true), key).unwrap().on_click);
        assert_eq!(click("notch/wall/random"), format!("{:?}", run(&["wallpaper", "random"])));
        assert_eq!(click("notch/wall/folder"), format!("{:?}", run(&["settings", "open", "wallpaper"])));
        assert!(click("notch/wall/entrance").contains("Entrance(true)") && click("notch/wall/find").contains("Find(true)"));
        assert!(click("notch/wall/accent/teal").contains(r#"Setting("notch.accent", Str("teal"))"#));
        assert!(click("notch/wall/Foto 13.jpg").contains(r#"Set("/w/Foto 13.jpg")"#));
        assert!(find(&page(&app.st, false), "notch/wall/entrance").is_none(), "nobody has them");
        // The slideshow is in the right click of another one, which it lights.
        let turns = || says(&find(&page(&app.st, true), "notch/wall/random").unwrap().on_right_click);
        assert!(turns().contains(r#"Setting("wallpaper.rotate", Bool(true))"#));
        s.set("wallpaper.rotate", Val::Bool(true)).unwrap();
        cfg::install(s.clone());
        assert!(turns().contains("Bool(false)"));
        // Each theme is a click away, whichever it is now.
        let fixed = |v: &str| format!(r#"Many([Setting("bar.theme_auto", Str("off")), Setting("bar.theme", Str("{v}"))])"#);
        for theme in [t::Theme::Dark, t::Theme::Light] {
            t::scoped(Some((theme, t::ColorStyle::default())));
            for v in ["dark", "light"] {
                assert_eq!(click(&format!("notch/wall/theme/{v}")), fixed(v));
            }
            assert_eq!(click("notch/wall/theme/auto"), r#"Setting("bar.theme_auto", Str("sun"))"#);
        }
        // By its hours it is by itself already: they are not lost.
        for auto in ["sun", "schedule"] {
            s.set("bar.theme_auto", Val::Str(auto.into())).unwrap();
            cfg::install(s.clone());
            assert_eq!((click("notch/wall/theme/auto").as_str(), click("notch/wall/theme/dark")), ("Many([])", fixed("dark")), "{auto}");
        }
        t::scoped(None);
        cfg::install(Settings::builtin());
    }

    /// What can be pressed is whole in the page, over nothing else and never
    /// small.
    fn tidy(page: impl Fn() -> Element<Msg>, (w, h): (f32, f32), what: &str) {
        let (_, tall) = ui::measure(page(), w);
        assert!(tall <= h + 0.5, "{what}: {tall} in {h}");
        let mut all = Vec::new();
        keys(&page(), &mut all);
        let of: Vec<_> = all.iter().map(|k| (k, ui::locate(&page(), w, h, k).unwrap())).collect();
        for (i, (k, a)) in of.iter().enumerate() {
            assert!(a.0 >= -0.5 && a.1 >= -0.5 && a.0 + a.2 <= w + 0.5 && a.1 + a.3 <= h + 0.5, "{what}: {k} at {a:?}");
            assert!(a.2.min(a.3) >= size::LEAST, "{what}: {k} is {a:?}");
            for (other, b) in &of[i + 1..] {
                let (x, y) = ((b.0 - a.0 - a.2).max(a.0 - b.0 - b.2), (b.1 - a.1 - a.3).max(a.1 - b.1 - b.3));
                assert!(x.max(y) >= size::BETWEEN - 1.0, "{what}: {k} {a:?} and {other} {b:?}");
            }
        }
    }

    #[test]
    fn everything_fits_and_nothing_is_over_something_else() {
        let mut app = app();
        // Every color there is.
        let names: Vec<String> = (0..40).map(|i| format!("Foto {i:02} con un nombre muy largo que no cabe.jpg")).collect();
        let all: Vec<_> = names.iter().enumerate().map(|(i, n)| (n.as_str(), cfg::ACCENTS[i % 9], i == 0)).collect();
        app.st.topics.insert("wallpapers", list(&all));
        for (lang, palette) in [("es", "nosbar"), ("en", "midnight")] {
            let mut s = Settings::builtin();
            s.set("general.language", Val::Str(lang.into())).unwrap();
            s.set("notch.palette", Val::Str(palette.into())).unwrap();
            s.set(entrance::KIND, Val::Str("wipe".into())).unwrap();
            cfg::install(s.clone());
            for tall in [None, Some(1280), Some(768), Some(720)] {
                let size = stand(&mut app.st, &mut s, tall);
                opened(&mut app.st);
                for (finding, open) in [(false, false), (true, false), (false, true), (true, true)] {
                    tween::forget("notch");
                    (app.st.notch.wallpapers.finding, app.st.notch.wallpapers.open) = (finding, open);
                    let what = format!("{lang} {size:?} {finding} {open}");
                    tidy(|| page(&app.st, true), size, &what);
                    // The pictures take all of their card, and are as a screen is.
                    let mesh = app.st.notch.wallpapers.mesh.get();
                    let (w, h) = grid_room(frame::room());
                    let h = if tall.is_some() && open && !finding { h - fold(frame::room()) } else { h };
                    let (gw, gh) = (mesh.columns as f32 * (mesh.tile.0 + GAP) - GAP, mesh.rows as f32 * mesh.pitch() - mesh.gap);
                    assert!((0.0..3.0).contains(&(w - gw)) && (0.0..4.0).contains(&(h - gh)), "{what}: {mesh:?} in {w}x{h}");
                    assert!((1.5..2.4).contains(&(mesh.tile.0 / mesh.tile.1)), "{what}: {mesh:?}");
                }
                (app.st.notch.wallpapers.finding, app.st.notch.wallpapers.entrance) = (false, true);
                for (kind, open) in [("wipe", false), ("circle", false), ("fade", true), ("none", false)] {
                    s.set(entrance::KIND, Val::Str(kind.into())).unwrap();
                    cfg::install(s.clone());
                    tween::forget("notch");
                    app.st.notch.wallpapers.open = open;
                    tidy(|| page(&app.st, true), size, &format!("{lang} {size:?} {kind}"));
                }
            }
        }
        stand(&mut app.st, &mut Settings::builtin(), None);
        cfg::install(Settings::builtin());
    }

    /// With some themes of the person's, their names take a line more: the arrow back and the field
    /// were over the buttons under them.
    #[test]
    fn with_many_themes_nothing_is_over_the_buttons() {
        fn scrolls(el: &Element<Msg>) -> bool {
            matches!(&el.kind, ui::Kind::Scroll { key, .. } if key.as_ref() == "notch-wall-palettes") || (0..ui::child_count(el)).any(|i| ui::child_at(el, i).is_some_and(scrolls))
        }
        let mut app = app();
        let _here = t::store::tests::Here::new("fondos-many");
        for n in 1..=12 {
            t::store::create(t::store::tests::skin(&format!("Un tema {n}"), 0x10141a, 0x7cc4a1)).unwrap();
            t::store::refresh();
            for lang in ["es", "en"] {
                let mut s = Settings::builtin();
                s.set("general.language", Val::Str(lang.into())).unwrap();
                let size = stand(&mut app.st, &mut s, None);
                for (finding, entrance) in [(false, false), (true, false), (false, true)] {
                    tween::forget("notch");
                    (app.st.notch.wallpapers.finding, app.st.notch.wallpapers.entrance) = (finding, entrance);
                    let (page, what) = (|| page(&app.st, true), format!("{lang} {n} {finding} {entrance}"));
                    let at = |key: &str| ui::locate(&page(), size.0, size.1, key).unwrap_or_else(|| panic!("{what}: no {key}"));
                    // (The field is as tall as the arrow, and in its place.)
                    if entrance {
                        let (back, first) = (at("back"), at("notch/wall/find").1);
                        assert!(first - back.1 - back.3 >= size::BETWEEN - 1.0, "{what}: {back:?}, and the buttons start at {first}");
                    }
                    // (What scrolls is over what is after it, and is not seen there.)
                    if scrolls(&page()) {
                        assert!(n > 3, "{what}: they scroll");
                    } else {
                        tidy(page, size, &what);
                    }
                }
            }
        }
        (app.st.notch.wallpapers.finding, app.st.notch.wallpapers.entrance) = (false, false);
        stand(&mut app.st, &mut Settings::builtin(), None);
        cfg::install(Settings::builtin());
    }

    /// The sizes of the design, in logical px.
    #[test]
    fn it_measures_what_was_drawn() {
        let mut app = app();
        let mut s = Settings::builtin();
        let top: &[(&str, (f32, f32))] = &[
            ("find", (119.2, 51.2)), ("random", (119.2, 51.2)), ("entrance", (119.2, 51.2)), ("folder", (119.2, 51.2)),
            ("theme/dark", (131.8, 51.2)), ("theme/auto", (131.8, 51.2)), ("palette/nosbar", (131.8, 51.2)), ("palette/midnight", (131.8, 51.2)), ("palette/glass", (131.8, 51.2)),
            ("accent/system", (62.6, 54.4)), ("accent/slate", (62.6, 54.4)), ("Foto 13.jpg", (179.8, 107.2)),
        ];
        let side: &[(&str, (f32, f32))] = &[
            ("find", (48.0, 48.0)), ("random", (48.0, 48.0)), ("entrance", (48.0, 48.0)), ("folder", (48.0, 48.0)), ("Foto 13.jpg", (275.6, 156.8)),
            ("theme/dark", (65.0, 48.0)), ("theme/auto", (65.0, 48.0)), ("accents", (344.8, 48.0)),
        ];
        let unfolded: &[(&str, (f32, f32))] = &[
            ("accent/system", (73.2, 48.0)), ("accent/slate", (73.2, 48.0)), ("palette/nosbar", (152.9, 48.0)), ("palette/midnight", (152.9, 48.0)), ("palette/glass", (152.9, 48.0)),
            ("Foto 13.jpg", (275.6, 156.0)), ("accents", (344.8, 48.0)),
        ];
        for (tall, open, all) in [(None, false, top), (Some(1280), false, side), (Some(1280), true, unfolded)] {
            let (w, h) = stand(&mut app.st, &mut s, tall);
            opened(&mut app.st);
            app.st.notch.wallpapers.open = open;
            tween::forget("notch");
            for (key, (dw, dh)) in all {
                let (_, _, kw, kh) = ui::locate(&page(&app.st, true), w, h, &format!("notch/wall/{key}")).unwrap_or_else(|| panic!("no {key}"));
                assert!((kw - dw).abs() <= 2.0 && (kh - dh).abs() <= 1.0, "{key}: {kw}x{kh}, drawn {dw}x{dh}");
            }
        }
        stand(&mut app.st, &mut s, None);
        cfg::install(Settings::builtin());
    }

    /// With a few pictures in the folder they are bigger: no empty half.
    #[test]
    fn a_few_pictures_take_all_of_the_card() {
        for (room, look) in [(grid_room(DESIGN.0), TALL), (grid_room(DESIGN.1), TOP)] {
            let full = Mesh::of(room, 100, look);
            let shape = |n: usize| Mesh::of(room, n, look);
            for n in 1..=full.rows * full.columns + 1 {
                let m = shape(n);
                assert!(m.columns * m.rows >= n.min(full.rows * full.columns), "{n}: {m:?}");
                // At most a place without its picture, or two of nine.
                assert!(m.columns * m.rows < n + 2 + usize::from(n > 6), "{n}: {m:?}");
                assert!(m.rows as f32 * m.pitch() - GAP > room.1 - 4.0, "{n}: {m:?} in {room:?}");
            }
            assert_eq!((shape(0), shape(full.rows * full.columns)), (full, full));
        }
        let beside = |n: usize| { let m = Mesh::of(grid_room(DESIGN.0), n, TALL); (m.columns, m.rows) };
        assert_eq!([1, 2, 3, 4, 5, 6, 7].map(beside), [(1, 1), (1, 2), (2, 2), (2, 2), (2, 3), (2, 3), (2, 3)]);
    }

    /// The pictures don't change of size when the colors unfold: they are not
    /// read again.
    #[test]
    fn unfolding_the_colors_keeps_the_pictures() {
        let of = |open| Mesh::folder(DESIGN.0, 20, open);
        let (folded, open) = (of(false), of(true));
        assert_eq!((folded.tile, folded.rows, open.rows), (open.tile, 3, 2));
        let mut app = app();
        let mut s = Settings::builtin();
        let (w, h) = stand(&mut app.st, &mut s, Some(1280));
        opened(&mut app.st);
        let there = |st: &State, key: &str| ui::locate(&page(st, true), w, h, key);
        let (row, first) = (there(&app.st, "notch/wall/accents").unwrap(), there(&app.st, "notch/wall/find"));
        assert!(there(&app.st, "notch/wall/accent/teal").is_none());
        tween::forget("notch");
        assert!(says(&find(&page(&app.st, true), "notch/wall/accents").unwrap().on_click).contains("Unfold(true)"));
        update(&mut app.st, Act::Unfold(true));
        tween::forget("notch");
        assert!(there(&app.st, "notch/wall/accent/teal").is_some() && there(&app.st, "notch/wall/palette/midnight").is_some());
        // What is around stays where it is.
        assert_eq!((there(&app.st, "notch/wall/accents"), there(&app.st, "notch/wall/find")), (Some(row), first));
        // The search folds them, and gives them back.
        update(&mut app.st, Act::Find(true));
        tween::forget("notch");
        assert!(there(&app.st, "notch/wall/accent/teal").is_none() && there(&app.st, "notch/wall/color/blue").is_some());
        update(&mut app.st, Act::Find(false));
        tween::forget("notch");
        assert!(there(&app.st, "notch/wall/accent/teal").is_some());
        stand(&mut app.st, &mut s, None);
        cfg::install(Settings::builtin());
    }

    /// The bar on top, or beside the page on a screen so tall. What the page
    /// has then.
    fn stand(st: &mut State, s: &mut Settings, tall: Option<u32>) -> (f32, f32) {
        let side = if tall.is_some() { "left" } else { "top" };
        s.set("notch.enabled", Val::Str("on".into())).unwrap();
        s.set("bar.position", Val::Str(side.into())).unwrap();
        cfg::install(s.clone());
        st.pos = super::super::super::BarPos::parse(side).unwrap();
        st.notch.page = Some(super::super::Page::Wallpapers);
        st.open.insert(super::super::NOTCH);
        st.screen = Screen { width: 2048, height: tall.unwrap_or(1280) };
        frame::view(st, st.screen);
        frame::room().size
    }

    #[test]
    fn it_opens_on_the_one_in_use_beside_the_bar_too() {
        let mut app = app();
        let mut s = Settings::builtin();
        // Before and after the first time it is drawn there.
        for from in [None, Some(1280)] {
            stand(&mut app.st, &mut s, from);
            s.set("bar.position", Val::Str("left".into())).unwrap();
            cfg::install(s.clone());
            app.st.pos = super::super::super::BarPos::Left;
            opened(&mut app.st);
            let m = &app.st.notch.wallpapers;
            // Row 8 of 10, the second of the three on screen.
            assert_eq!((m.mesh.get().columns, m.mesh.get().rows, m.sel, m.top), (2, 3, 14, 6));
        }
        stand(&mut app.st, &mut s, None);
        opened(&mut app.st);
        assert_eq!(app.st.notch.wallpapers.top, 3);
        cfg::install(Settings::builtin());
    }

    /// The list that comes with the page open leaves the grid where it would
    /// have opened with it: later it asks for no other pictures.
    #[test]
    fn the_first_time_shows_the_same_tiles_as_the_others() {
        let mut app = app();
        let list = app.st.topics.remove("wallpapers").unwrap();
        // Nothing to do ahead but asking for it.
        assert_eq!(prepare(&app.st).len(), 1);
        ahead(&app.st, SCREEN);
        assert!(app.st.notch.wallpapers.ahead.get());
        opened(&mut app.st);
        app.st.topics.insert("wallpapers", list);
        topic(&mut app.st, "wallpapers");
        let m = &app.st.notch.wallpapers;
        let first = (m.sel, m.top);
        opened(&mut app.st);
        topic(&mut app.st, "wallpapers");
        let m = &app.st.notch.wallpapers;
        assert_eq!((m.sel, m.top), first);
        assert!(prepare(&app.st).is_empty());
    }

    #[test]
    fn a_folder_of_thousands_costs_what_is_on_screen() {
        let mut app = app();
        let names: Vec<String> = (0..5000).map(|i| format!("{i}.jpg")).collect();
        let all: Vec<_> = names.iter().map(|n| (n.as_str(), "mono", n == "2500.jpg")).collect();
        app.st.topics.insert("wallpapers", list(&all));
        opened(&mut app.st);
        let tiles = |st: &State| {
            let mut all = Vec::new();
            keys(&shows(st, grid_room(frame::room())), &mut all);
            all.len()
        };
        assert_eq!(tiles(&app.st), 9);
        let t0 = std::time::Instant::now();
        let at = |ms: u64| ui::transition::set_now(Some(t0 + std::time::Duration::from_millis(ms)));
        at(0);
        update(&mut app.st, Act::Scroll(ScrollDir::Down));
        for ms in [0, 20, 60, 200, 300] {
            at(ms);
            assert!(tiles(&app.st) <= 12, "a line more while it moves");
        }
        ui::transition::set_now(None);
        tween::forget("notch");
    }

    /// It says that there is more, and once there nothing is painted.
    #[test]
    fn the_scroll_bar_shows_while_there_is_more() {
        if ui::transition::motion() != ui::transition::Motion::Full {
            return;
        }
        let mut app = app();
        stand(&mut app.st, &mut Settings::builtin(), None);
        opened(&mut app.st);
        let layers = |st: &State| ui::child_count(&grid(st, grid_room(frame::room())));
        let t0 = std::time::Instant::now();
        let at = |ms: u64| ui::transition::set_now(Some(t0 + std::time::Duration::from_millis(ms)));
        at(0);
        assert_eq!(layers(&app.st), 2);
        update(&mut app.st, Act::Scroll(ScrollDir::Up));
        for ms in [0, 100, 300] {
            at(ms);
            assert_eq!(layers(&app.st), 2, "{ms}");
        }
        assert!(!tween::moving(super::super::NOTCH), "and then nothing is painted");
        // The nine of a search fit.
        typed(&mut app.st, "foto 0".into());
        update(&mut app.st, Act::Color(Some("mono")));
        at(900);
        assert_eq!((shown(&app.st).len(), layers(&app.st)), (7, 1));
        ui::transition::set_now(None);
        tween::forget("notch");
        cfg::install(Settings::builtin());
    }

    #[test]
    fn the_time_of_a_transition_goes_with_the_pointer() {
        cfg::install(Settings::builtin());
        let mut app = app();
        let st = &mut app.st;
        let (long, tall) = (380.0, size::MAIN);
        let send = |st: &mut State, phase, x: f32| {
            let p = Pointer { phase, x, y: 20.0, w: long, h: tall, button: 1, mods: 0 };
            update(st, Act::Time(p)).pop().map(|m| match m {
                Msg::Setting(entrance::TIME, Val::Int(ms)) => {
                    cfg::install(cfg::with(|s| {
                        let mut s = s.clone();
                        s.set(entrance::TIME, Val::Int(ms)).unwrap();
                        s
                    }));
                    ms
                }
                m => panic!("{m:?}"),
            })
        };
        let (from, to) = entrance::TIMES;
        // Only what is pressed moves it, and past its ends it stays there.
        assert_eq!(send(st, PointerPhase::Move, 200.0), None);
        assert_eq!(send(st, PointerPhase::Down, 60.0), Some(from));
        assert_eq!(send(st, PointerPhase::Move, 5000.0), Some(to));
        assert_eq!(send(st, PointerPhase::Up, 5000.0), None);
        assert_eq!(send(st, PointerPhase::Move, 60.0), None);
        assert_eq!(send(st, PointerPhase::Scroll(ScrollDir::Down), 60.0), Some(to - 100));
        assert_eq!(send(st, PointerPhase::Scroll(ScrollDir::Up), 60.0), Some(to));
        assert_eq!(send(st, PointerPhase::Scroll(ScrollDir::Up), 60.0), None);
        cfg::install(Settings::builtin());
    }

    /// Its time and its directions come in once, each with its own glide.
    #[test]
    fn another_transition_comes_to_rest() {
        cfg::install(Settings::builtin());
        let mut app = app();
        let st = &mut app.st;
        update(st, Act::Entrance(true));
        let t0 = std::time::Instant::now();
        let mut ms = 0;
        for kind in ["none", "wipe", "fade", "circle", "wipe", "none"] {
            let mut s = Settings::builtin();
            s.set(entrance::KIND, Val::Str(kind.into())).unwrap();
            cfg::install(s);
            for _ in 0..30 {
                ms += 16;
                ui::transition::set_now(Some(t0 + std::time::Duration::from_millis(ms)));
                let (el, (w, h)) = (view(st, SCREEN), size(st, SCREEN));
                let Some(level) = ui::locate(&el, w, h, "notch/entrance/time") else { continue };
                // What there is to see of the directions is never under it.
                let seen = ui::texts(&el, w, h);
                for (way, ..) in entrance::SIDES.1.iter().chain(entrance::FROMS.1) {
                    let Some(at) = ui::locate(&el, w, h, &format!("notch/entrance/way/{way}")) else { continue };
                    let inside = |t: &(f32, f32, f32, f32)| t.0 >= at.0 && t.0 + t.2 <= at.0 + at.2 && t.1 >= at.1 && t.1 < at.1 + at.3;
                    let shows = seen.iter().any(|(text, t)| text.starts_with(|c: char| c > '\u{e000}') && inside(t));
                    assert!(!shows || level.0 + level.2 <= at.0 + 0.5, "{kind} at {ms}: {level:?} over {way} {at:?}");
                }
            }
            assert!(!tween::moving("notch"), "{kind}");
        }
        ui::transition::set_now(None);
        tween::forget("notch");
        cfg::install(Settings::builtin());
    }

    #[test]
    fn the_transitions_take_the_place_of_the_grid() {
        let mut app = app();
        let st = &mut app.st;
        update(st, Act::Entrance(true));
        let el = view(st, SCREEN);
        let (w, h) = size(st, SCREEN);
        for name in ["fade", "zoom", "none"] {
            let (x, y, cw, ch) = ui::locate(&el, w, h, &format!("notch/entrance/{name}")).unwrap();
            assert!(x + cw <= w + 0.5 && y >= size::MAIN && y + ch <= h && cw > 120.0, "{name}: {y} {ch}");
        }
        // The arrows are theirs, and Escape gives the folder back.
        assert!(matches!(&key(st, &KeyPress::Right).unwrap()[..], [Msg::Setting(entrance::KIND, Val::Str(v))] if v == "wipe"));
        assert!(matches!(&key(st, &KeyPress::Down).unwrap()[..], [Msg::Setting(entrance::KIND, Val::Str(v))] if v == "slide"));
        assert_eq!(st.notch.wallpapers.sel, 14);
        assert!(key(st, &KeyPress::Escape).is_some_and(|m| m.is_empty()));
        assert!(!st.notch.wallpapers.entrance && key(st, &KeyPress::Escape).is_none());
        // So does looking for one.
        update(st, Act::Entrance(true));
        typed(st, "foto 1".into());
        assert!(!st.notch.wallpapers.entrance);
    }

    #[test]
    fn filtering_from_the_end_of_the_list_is_fine() {
        let mut app = app();
        let st = &mut app.st;
        for _ in 0..6 {
            key(st, &KeyPress::Down);
        }
        let room = grid_room(frame::room());
        grid(st, room);
        // The way back up starts below what is left.
        for q in ["foto 03", "nada", "", "foto 1"] {
            typed(st, q.into());
            grid(st, room);
        }
    }

    #[test]
    fn a_new_wallpaper_is_brought_on_screen() {
        let mut app = app();
        let st = &mut app.st;
        topic(st, "wallpapers");
        key(st, &KeyPress::Up);
        // The same one again: the selection stays.
        topic(st, "wallpapers");
        assert_eq!(st.notch.wallpapers.sel, 11);
        let names: Vec<String> = (0..20).map(|i| format!("Foto {i:02}.jpg")).collect();
        let all: Vec<_> = names.iter().enumerate().map(|(i, n)| (n.as_str(), "mono", i == 1)).collect();
        st.topics.insert("wallpapers", list(&all));
        topic(st, "wallpapers");
        assert_eq!((st.notch.wallpapers.sel, st.notch.wallpapers.top), (1, 0));
        st.topics.insert("wallpapers", list(&all[..1]));
        topic(st, "wallpapers");
        assert_eq!((st.notch.wallpapers.sel, st.notch.wallpapers.top), (0, 0));
    }

    /// The row of the themes has all of them, whichever is chosen from it: the shell's and the
    /// person's, each big enough to press, inside of its card.
    #[test]
    fn every_theme_stays_in_the_row() {
        let _here = t::store::tests::Here::new("wall-row");
        t::scoped(Some((t::Theme::Dark, t::ColorStyle::default())));
        let mut app = app();
        for own in [0, 1, 5] {
            for i in 0..own {
                t::store::save(&format!("mio-{i}"), t::store::tests::skin(["Selva", "Un nombre largo de verdad", "Mar"][i % 3], 0x10141a, 0x7cc4a1)).unwrap();
            }
            for (lang, glass) in [("es", "Vidrio"), ("en", "Glass")] {
                let mut s = Settings::builtin();
                s.set("general.language", Val::Str(lang.into())).unwrap();
                for tall in [None, Some(1280), Some(768)] {
                    let (w, h) = stand(&mut app.st, &mut s, tall);
                    opened(&mut app.st);
                    app.st.notch.wallpapers.open = tall.is_some();
                    assert_eq!(Palette::Glass.label(), glass);
                    let all = every_palette();
                    assert_eq!(all.len(), 3 + own);
                    for chosen in &all {
                        t::scoped_palette(Some(*chosen));
                        tween::forget("notch");
                        for p in &all {
                            let key = format!("notch/wall/palette/{}", p.as_str());
                            let shown = page(&app.st, true);
                            let e = find(&shown, &key).unwrap_or_else(|| panic!("{lang} {tall:?}: with {chosen:?} there is no {key}"));
                            assert!(says(&e.on_click).contains(&format!("Str({:?})", p.as_str())));
                            let (x, y, kw, kh) = ui::locate(&page(&app.st, true), w, h, &key).unwrap();
                            assert!(kw >= 45.0 && kh >= 45.0 && x >= 0.0 && x + kw <= w && y >= 0.0, "{lang} {tall:?} {own}: {key} {x} {y} {kw}x{kh}");
                        }
                    }
                    t::scoped_palette(None);
                    stand(&mut app.st, &mut s, None);
                }
            }
        }
        t::scoped(None);
        cfg::install(Settings::builtin());
    }

    /// A theme somebody made has up to three accents in one line: it is beside their name.
    #[test]
    fn one_line_of_accents_is_beside_its_name() {
        for (n, line) in [(1, 1), (3, 1)] {
            let all = (0..n).map(|_| ui::spacer()).collect();
            let at = ui::boxes(&labelled("Acento", swatches(all, size::MAIN)), 500.0, 2.0 * size::MAIN + size::BETWEEN, &[&[0], &[1, line]]);
            let middle = |b: (f32, f32, f32, f32)| b.1 + b.3 / 2.0;
            assert!((middle(at[0]) - middle(at[1])).abs() <= 1.0, "{n}: {at:?}");
        }
    }

    /// Midnight brings its own accents: the page offers those.
    #[test]
    fn a_palette_with_its_own_accents() {
        t::scoped(Some((t::Theme::Dark, t::ColorStyle::default())));
        t::scoped_palette(Some(Palette::Nosbar));
        let mut s = Settings::builtin();
        for (k, v) in [("notch.enabled", "on"), ("notch.accent", "wallpaper"), ("notch.accent_apps", "true")] {
            s.set_cli(k, v).unwrap();
        }
        cfg::install(s.clone());
        let mut app = app();
        app.st.topics.insert("wallpaper_accent", json!({"accent": "green", "color": "#2f7a4a"}));
        let click = |st: &State, key: &str| find(&page(st, true), key).map(|e| says(&e.on_click));
        let accent = |s: &Settings, st: &State| accent_with(s.palette(), |k| s.s(k), st);
        assert!(click(&app.st, "notch/wall/palette/midnight").unwrap().contains(r#"Setting("notch.palette", Str("midnight"))"#));
        assert!(click(&app.st, "notch/wall/accent/wallpaper").is_some());
        assert_eq!((accent(&s, &app.st), apps_accent(&s, &app.st)), (t::notch_tuned([0x2f, 0x7a, 0x4a]), Some("green")));

        s.set_cli("notch.palette", "midnight").unwrap();
        cfg::install(s.clone());
        t::set_palette(s.palette());
        assert!(click(&app.st, "notch/wall/palette/nosbar").unwrap().contains(r#"Setting("notch.palette", Str("nosbar"))"#));
        assert!(click(&app.st, "notch/wall/accent/wallpaper").is_none());
        assert!(click(&app.st, "notch/wall/accent/purple").unwrap().contains(r#"Setting("notch.palette_accent", Str("purple"))"#));
        // Its blue, whatever the wallpaper; GNOME's nearest is teal.
        assert_eq!((accent(&s, &app.st), apps_accent(&s, &app.st)), ((0x46aec5, 0x006488), Some("teal")));
        s.set_cli("notch.palette_accent", "purple").unwrap();
        assert_eq!((accent(&s, &app.st), apps_accent(&s, &app.st)), ((0xb38bd2, 0x7f42a6), Some("purple")));
        // GNOME keeps the one it has when it is GNOME's to choose.
        s.set_cli("notch.accent", "system").unwrap();
        assert_eq!(apps_accent(&s, &app.st), None);
        // Without the notch there is no palette.
        s.set_cli("notch.enabled", "off").unwrap();
        assert_eq!(s.palette(), Palette::Nosbar);
        t::scoped_palette(None);
        t::scoped(None);
        cfg::install(Settings::builtin());
    }

    #[test]
    fn the_accent_follows_gnome_or_the_wallpaper() {
        let mut st = ShellApp::new().st;
        let blue = t::notch_palette("blue").unwrap();
        // Nobody has said anything yet: the shell's blue.
        assert_eq!((accent("system", &st), accent("wallpaper", &st)), (blue, blue));
        st.topics.insert("color_scheme", json!({"scheme": "dark", "accent": "pink"}));
        st.topics.insert("wallpaper_accent", json!({"accent": "green", "color": "#2f7a4a"}));
        assert_eq!(accent("system", &st), t::notch_palette("pink").unwrap());
        assert_eq!(accent("wallpaper", &st), t::notch_tuned([0x2f, 0x7a, 0x4a]));
        st.topics.insert("wallpaper_accent", json!({"accent": "mono", "color": "#777777"}));
        assert_eq!(accent("wallpaper", &st), t::notch_palette("mono").unwrap());

        let mut s = Settings::builtin();
        s.set_cli("notch.accent", "wallpaper").unwrap();
        assert_eq!(apps_accent(&s, &st), None);
        s.set_cli("notch.accent_apps", "on").unwrap();
        assert_eq!(apps_accent(&s, &st), Some("slate"));
        st.topics.insert("wallpaper_accent", json!({"accent": "magenta", "color": "#c040c0"}));
        assert_eq!(apps_accent(&s, &st), Some("pink"));
        s.set_cli("notch.accent", "system").unwrap();
        assert_eq!(apps_accent(&s, &st), None);
    }

    /// A page by itself, on the black of its window with the place of the tabs
    /// marked, in the rooms of the design.
    pub fn alone(st: &mut State, page: super::super::Page, upright: bool, name: &str) {
        let out = PathBuf::from(std::env::var("NOSBAR_SHOTS").unwrap());
        let f = std::env::var("NOSBAR_SCALE").ok().and_then(|v| v.parse().ok()).unwrap_or(1.25);
        let mut s = cfg::with(Settings::clone);
        s.set("bar.position", Val::Str(if upright { "left" } else { "top" }.into())).unwrap();
        cfg::install(s);
        st.pos = if upright { super::super::super::BarPos::Left } else { super::super::super::BarPos::Top };
        st.notch.page = Some(page);
        st.open.insert(super::super::NOTCH);
        st.screen = Screen { width: 2048, height: 1280 };
        let room = if upright { DESIGN.0 } else { DESIGN.1 };
        let (w, h) = (room.size.0 + 22.0, room.size.1 + 22.0);
        let scale = crate::ui::scale::Scale::new(f);
        // Asks for the pictures, then has them.
        for _ in 0..2 {
            tween::forget("notch");
            let el = ui::scale::viewing(scale, || {
                frame::view(st, st.screen);
                ui::column(vec![page.view(st, st.screen).expand(true)]).with(|s| {
                    (s.padding, s.background, s.color) = (Edges::all(11.0), Some(k::bg()), Some(k::text()));
                    (s.font, s.font_size) = (Some(ui::Font::Condensed), Some(size::NAME));
                })
            });
            ui::render_to_png_scaled(el, w as u32, h as u32, scale, None, &out.join(format!("{name}.png"))).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(700));
        }
    }

    /// `NOSBAR_SHOTS=DIR WALLS=THUMBS scripts/dev/cargo-prueba test --profile prueba --lib
    /// wallpapers_shots -- --ignored --test-threads 1` (`NOSBAR_SCALE=1.6`).
    #[test]
    #[ignore = "writes review PNGs"]
    fn wallpapers_shots() {
        let mut thumbs: Vec<_> = std::fs::read_dir(std::env::var("WALLS").unwrap()).unwrap().flatten().map(|e| e.path()).collect();
        thumbs.sort();
        let names = ["red", "blue", "mono", "teal", "orange", "purple"];
        let of = |n: usize| {
            let one = |(i, p): (usize, &std::path::PathBuf)| {
                let n = p.file_name().unwrap().to_string_lossy();
                json!({"index": i, "name": n, "path": p, "thumb": p, "color": names[i % 6], "rgb": "#f75e7d", "active": i == 0})
            };
            let cells: Vec<Value> = thumbs.iter().take(n).enumerate().map(one).collect();
            json!({"count": cells.len(), "rows": cells.chunks(3).map(|c| Value::Array(c.to_vec())).collect::<Vec<_>>()})
        };
        let mut s = Settings::builtin();
        for (k, v) in [("notch.enabled", "on"), ("notch.accent", "wallpaper"), ("general.language", "es")] {
            s.set_cli(k, v).unwrap();
        }
        cfg::install(s);
        type Set = fn(&mut Model);
        let views: [(&str, Set); 6] = [
            ("", |_| {}),
            ("-colores", |m| m.open = true),
            ("-buscar", |m| (m.finding, m.query) = (true, "Wall".into())),
            ("-transicion", |m| m.entrance = true),
            ("-encima", |m| (m.over, m.keys, m.sel) = (Some(3), true, 1)),
            ("-buscar-nada", |m| (m.finding, m.query) = (true, "zzz".into())),
        ];
        for (theme, tag) in [(t::Theme::Dark, ""), (t::Theme::Light, "-claro")] {
            t::scoped(Some((theme, t::ColorStyle::Nosbar)));
            t::set_notch_accent((0xf75e7d, 0xd11f42));
            for (upright, side) in [(true, "lado"), (false, "arriba")] {
                let mut app = ShellApp::new();
                app.st.topics.insert("wallpapers", of(99));
                for (name, set) in views {
                    opened(&mut app.st);
                    set(&mut app.st.notch.wallpapers);
                    alone(&mut app.st, super::super::Page::Wallpapers, upright, &format!("fondos-{side}{name}{tag}"));
                }
                if tag.is_empty() {
                    for n in 0..=5 {
                        app.st.topics.insert("wallpapers", of(n));
                        opened(&mut app.st);
                        alone(&mut app.st, super::super::Page::Wallpapers, upright, &format!("fondos-{side}-{n}"));
                    }
                }
            }
        }
        t::scoped(None);
        cfg::install(Settings::builtin());
    }

    /// Its states for `pages_glass`.
    pub fn in_glass() -> Vec<(String, ShellApp)> {
        let mut thumbs: Vec<_> = std::fs::read_dir(std::env::var("WALLS").expect("a folder of thumbs")).unwrap().flatten().map(|e| e.path()).collect();
        thumbs.sort();
        let names = ["red", "blue", "mono", "teal", "orange", "purple"];
        let cells: Vec<Value> = (0..40).map(|i| {
            let p = &thumbs[i % thumbs.len()];
            json!({"index": i, "name": format!("wall-{i}.png"), "path": p, "thumb": p, "color": names[i % 6], "rgb": "#f75e7d", "active": i == 0})
        }).collect();
        let of = |set: fn(&mut Model)| {
            let mut app = ShellApp::new();
            app.st.topics.insert("wallpapers", json!({"count": cells.len(), "rows": cells.chunks(3).map(|c| Value::Array(c.to_vec())).collect::<Vec<_>>()}));
            app.st.notch.page = Some(super::super::Page::Wallpapers);
            opened(&mut app.st);
            set(&mut app.st.notch.wallpapers);
            app
        };
        vec![
            ("wallpapers-grid".into(), of(|_| {})),
            ("wallpapers-colors".into(), of(|m| m.open = true)),
            ("wallpapers-find".into(), of(|m| (m.finding, m.query) = (true, "Wall".into()))),
            ("wallpapers-entrance".into(), of(|m| m.entrance = true)),
            ("wallpapers-over".into(), of(|m| (m.over, m.keys, m.sel) = (Some(3), true, 1))),
            ("wallpapers-nothing".into(), of(|m| (m.finding, m.query) = (true, "zzz".into()))),
        ]
    }
}
