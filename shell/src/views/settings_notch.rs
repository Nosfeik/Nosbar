//! The controls of `notch.*` in Ajustes (in Barra with the notch, in Barra
//! superior without it), and the board of pieces in order that the bar's own
//! modules use too.

use std::cell::RefCell;
use std::collections::HashMap;

use super::notch::kit::{self, g, ic};
use super::notch::{bar_icon, bar_tray, contour, pop_tray, wallpapers};
use super::settings::{self as page, card_color, natural_width, ph, row_width, WINDOW};
use super::settings_look as look;
use super::settings_p2::{minutes_text, steps_control};
use super::{Msg, State};
use crate::services::machine;
use crate::settings::{self as cfg, tr, Settings, Val};
use crate::theme as t;
use crate::ui::{self, tween, Align, Color, Drag, DragPhase, Edges, Element, FontWeight, Radius, Style};

// ---------------------------------------------------------------- pieces in order

/// What can be put in order: a chip each, moved with the pointer or its
/// two arrows.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Board {
    /// The modules of the bar (`bar.order`, pildora).
    Modules,
    /// The pieces of the top bar (`notch.order`); what is before the notch
    /// goes to its left, and a click hides one or brings it back.
    Pieces,
}

impl Board {
    /// `Msg::Drag` source, and the start of its keys.
    fn id(self) -> &'static str {
        match self {
            Self::Modules => "settings_order",
            Self::Pieces => "settings_pieces",
        }
    }
    pub fn of(source: &str) -> Option<Self> {
        [Self::Modules, Self::Pieces].into_iter().find(|b| b.id() == source)
    }
    fn setting(self) -> &'static str {
        match self {
            Self::Modules => "bar.order",
            Self::Pieces => "notch.order",
        }
    }
    fn order(self, s: &Settings) -> Vec<&'static str> {
        let all = match self {
            Self::Modules => s.order(),
            Self::Pieces => s.notch_order(),
        };
        all.into_iter().filter(|p| !machine::no_piece(p)).collect()
    }
    fn shown(self, s: &Settings, item: &str) -> bool {
        match self {
            Self::Modules => s.shows(item),
            Self::Pieces => s.notch_shows(item),
        }
    }
    /// What each one is, beside its name; the ones of the font are the bar's.
    fn icon(self, item: &str) -> Option<&'static str> {
        Some(match item {
            _ if self == Self::Modules => return None,
            "launcher" => ic::LAUNCHER,
            "workspaces" => ic::WORKSPACES,
            "overview" => ic::OVERVIEW,
            "presets" => ic::PRESETS,
            "tools" => ic::TOOLS,
            "updates" => ic::UPDATES,
            "tray" => ic::TRAY,
            "controls" => ic::CONTROLS_PANEL,
            "battery" => g::BATTERY_FULL,
            "clock" => g::CLOCK,
            "power" => ic::SHUT_DOWN,
            _ => ic::NOTCH,
        })
    }
    fn name(self, item: &str) -> &'static str {
        match (self, item) {
            (_, "workspaces") => tr("Workspaces", "Workspaces"),
            (_, "tools") => tr("Herramientas", "Tools"),
            (_, "tray") => tr("Bandeja", "Tray"),
            (_, "battery") => tr("Batería", "Battery"),
            (_, "clock") => tr("Reloj", "Clock"),
            (Self::Modules, "avatar") => tr("Avatar", "Avatar"),
            (Self::Modules, "media") => tr("Música", "Music"),
            (Self::Modules, _) => tr("Indicadores", "Indicators"),
            (_, "launcher") => tr("Lanzador", "Launcher"),
            (_, "overview") => tr("Vista general", "Overview"),
            (_, "presets") => tr("Presets", "Presets"),
            (_, "updates") => tr("Actualizaciones", "Updates"),
            (_, "controls") => tr("Controles", "Controls"),
            (_, "power") => tr("Energía", "Power"),
            _ => "Notch",
        }
    }
}

const CHIP: f32 = 30.0;
/// An arrow and what is around it, at the ends of a chip.
const ARROW: f32 = 28.0;
/// The arrow itself, and the gap around it.
const INNER: f32 = 22.0;
const EDGE: f32 = 4.0;
/// The chips of a bar that stands on a side.
const STANDING: f32 = 240.0;

/// What the chips of the notch's look are bigger by.
fn grown() -> f32 {
    if look::on() { look::CONTROL - CHIP } else { 0.0 }
}
const GAP: f32 = 6.0;
/// The pointer moves this far before a press is a drag.
const SLOP: f32 = 4.0;

struct Held {
    board: Board,
    item: &'static str,
    /// Of the pointer inside the chip, and the pointer now.
    grab: (f32, f32),
    at: (f32, f32),
    from: (f32, f32),
    moved: bool,
}

/// The board as last drawn, to know what the pointer is on.
#[derive(Default, Clone)]
struct Drawn {
    room: f32,
    widths: HashMap<&'static str, f32>,
    /// One under another, as in a bar on a side.
    column: bool,
    /// `grown` when it was drawn.
    grown: f32,
}

impl Drawn {
    fn chip(&self) -> f32 {
        CHIP + self.grown
    }
    fn arrow(&self) -> f32 {
        ARROW + self.grown
    }
}

#[derive(Default)]
struct UiState {
    held: Option<Held>,
    drawn: HashMap<Board, Drawn>,
}

thread_local! {
    static UI: RefCell<UiState> = RefCell::default();
}

/// Top-left of each chip, in as many lines as `room` takes.
fn slots(order: &[&'static str], d: &Drawn) -> Vec<(f32, f32)> {
    if d.column {
        return (0..order.len()).map(|i| (((d.room - STANDING) / 2.0).floor(), i as f32 * (d.chip() + EDGE))).collect();
    }
    let (mut x, mut y) = (0.0, 0.0);
    let mut out = Vec::new();
    for item in order {
        let w = d.widths.get(item).copied().unwrap_or(0.0);
        if x > 0.0 && x + w > d.room {
            (x, y) = (0.0, y + d.chip() + GAP);
        }
        out.push((x, y));
        x += w + GAP;
    }
    out
}

/// `order` with `item` where a chip whose corner is at `at` falls. The end
/// of a line and the start of the next are one place: the nearest to where
/// it was moves the fewest.
fn dropped(order: &[&'static str], item: &'static str, at: (f32, f32), d: &Drawn) -> Vec<&'static str> {
    let was = order.iter().position(|i| *i == item).unwrap_or(0);
    let rest: Vec<_> = order.iter().copied().filter(|i| *i != item).collect();
    let away = |v: &Vec<&'static str>, i: usize| {
        let (x, y) = slots(v, d)[i];
        // The line first, then the place in it.
        (x - at.0).abs() + 8.0 * (y - at.1).abs()
    };
    (0..=rest.len())
        .map(|i| {
            let mut v = rest.clone();
            v.insert(i, item);
            (away(&v, i), i.abs_diff(was), v)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
        .map(|(.., v)| v)
        .unwrap_or_default()
}

fn held_corner(h: &Held) -> (f32, f32) {
    (h.at.0 - h.grab.0, h.at.1 - h.grab.1)
}

/// A drag over the board; the order changes when it is let go.
pub fn drag(board: Board, d: Drag) -> Vec<Msg> {
    cfg::with(|s| UI.with(|u| dragged(&mut u.borrow_mut(), s, board, d)))
}

fn dragged(u: &mut UiState, s: &Settings, board: Board, d: Drag) -> Vec<Msg> {
    let order = board.order(s);
    let Some(drawn) = u.drawn.get(&board).cloned() else { return Vec::new() };
    let places = slots(&order, &drawn);
    let height = places.last().map_or(0.0, |p| p.1) + drawn.chip();
    let at = (d.x * drawn.room, d.y * height);
    match d.phase {
        DragPhase::Start => {
            u.held = order.iter().zip(&places).find_map(|(item, (x, y))| {
                let inside = (*x..x + drawn.widths[item]).contains(&at.0) && (*y..y + drawn.chip()).contains(&at.1);
                let grab = (at.0 - x, at.1 - y);
                inside.then_some(Held { board, item, grab, at, from: at, moved: false })
            });
            Vec::new()
        }
        DragPhase::Move => {
            if let Some(h) = &mut u.held {
                h.at = at;
                h.moved |= (at.0 - h.from.0).hypot(at.1 - h.from.1) > SLOP;
            }
            Vec::new()
        }
        DragPhase::End => match u.held.take() {
            Some(h) if h.moved => {
                let new = dropped(&order, h.item, held_corner(&h), &drawn);
                if new == order { Vec::new() } else { vec![Msg::Setting(board.setting(), Val::Str(new.join(",")))] }
            }
            // An arrow with nowhere to go is still not the eye.
            Some(h) if h.grab.0 < drawn.arrow() && order.first() == Some(&h.item) => Vec::new(),
            Some(h) if h.grab.0 > drawn.widths[h.item] - drawn.arrow() && order.last() == Some(&h.item) => Vec::new(),
            Some(h) if board == Board::Pieces && h.item != "notch" => {
                vec![Msg::Setting("notch.hidden", Val::Str(s.notch_hidden_with(h.item, s.notch_shows(h.item))))]
            }
            _ => Vec::new(),
        },
    }
}

pub fn reset_ui() {
    UI.with(|u| u.borrow_mut().held = None);
}

const EYE: (&str, &str) = ("\u{f0208}", "\u{e220}");
const EYE_OFF: (&str, &str) = ("\u{f0209}", "\u{e224}");

/// A glyph of the style's own icon font: Nerd Font, or Phosphor in pildora.
fn icon((nerd, phosphor): (&str, &str), size: f32) -> Element<Msg> {
    if t::pildora() || look::on() {
        ph(phosphor, size)
    } else {
        ui::text(nerd).with(|s| s.font_size = Some(size))
    }
}

fn text(name: impl Into<String>) -> Element<Msg> {
    ui::text(name).valign(Align::Center).with(|s| s.font_size = Some(look::size(13.0)))
}

fn chip(board: Board, s: &Settings, item: &'static str, i: usize, n: usize, vertical: bool) -> Element<Msg> {
    let arrows = if vertical {
        [("\u{f0143}", page::PH_CARET_UP), ("\u{f0140}", page::PH_CARET_DOWN)]
    } else {
        [("\u{f0141}", page::PH_CARET_LEFT), ("\u{f0142}", page::PH_CARET_RIGHT)]
    };
    let anchor = item == "notch";
    let inner = INNER + grown();
    let arrow = |which: usize, step: i64, on: bool, name: &str| {
        let b = ui::row(vec![icon(arrows[which], 14.0).expand(true)])
            .with(|st| {
                st.width = Some(inner);
                st.height = Some(inner);
                st.radius = Radius::all(inner / 2.0);
                st.opacity = if on { 1.0 } else { 0.3 };
            })
            .key(format!("{}_{item}_{name}", board.id()));
        if !on {
            return b;
        }
        let order = board.order(s);
        let to = match board {
            Board::Modules => cfg::move_module(&order, item, step),
            Board::Pieces => cfg::move_notch_piece(&order, item, step),
        };
        let hover = if anchor { t::accent_fg().alpha(0.14) } else { t::hover() };
        b.hover(Style { background: Some(hover), ..Style::new() }).on_click(Msg::Setting(board.setting(), Val::Str(to)))
    };
    let shown = board.shown(s, item);
    let mut middle: Vec<_> = board.icon(item).map(|i| kit::glyph(i, 16.0)).into_iter().collect();
    middle.push(text(board.name(item)));
    let toggles = board == Board::Pieces && !anchor;
    if toggles {
        middle.insert(0, icon(if shown { EYE } else { EYE_OFF }, 15.0));
    }
    let middle = ui::row(middle).spacing(6.0).with(|st| {
        st.height = Some(inner);
        st.padding = Edges::vh(0.0, if board == Board::Pieces { 6.0 } else { 0.0 });
        st.radius = Radius::all(inner / 2.0);
        st.opacity = if shown { 1.0 } else { 0.5 };
        st.font_weight = (anchor || look::on()).then_some(FontWeight::Bold);
    });
    let middle = if toggles {
        middle
            .hover(Style { background: Some(t::hover()), ..Style::new() })
            .tooltip(if shown { tr("Ocultar", "Hide") } else { tr("Mostrar", "Show") })
            .key(format!("{}_{item}_eye", board.id()))
    } else {
        middle
    };
    // For the keyboard it is one: Shift and an arrow move it, Enter is the eye.
    let hide = toggles.then(|| Msg::Setting("notch.hidden", Val::Str(s.notch_hidden_with(item, shown))));
    let column = vertical && look::on();
    let mut chip = ui::row(vec![arrow(0, -1, i > 0, "back"), middle.expand(column), arrow(1, 1, i + 1 < n, "fwd")]);
    chip.on_right_click = hide;
    chip.nav(ui::Nav::Carry)
        .spacing(4.0)
        .halign(Align::Start)
        .valign(Align::Start)
        .key(format!("{}_{item}", board.id()))
        .with(|st| {
            st.height = Some(CHIP + grown());
            st.width = column.then_some(STANDING);
            st.padding = Edges::all(EDGE);
            st.radius = Radius::all((CHIP + grown()) / 2.0);
            // Opaque: it goes over the others while it moves (on glass, only in the hand).
            st.background = Some(if t::is_glass() { t::button_bg() } else { page::over(t::button_bg(), card_color()) });
            if anchor {
                st.fill(kit::geled(t::accent()));
                st.color = Some(t::accent_fg());
            }
        })
}

fn board(which: Board, st: &State, s: &Settings, vertical: bool) -> Element<Msg> {
    let order = which.order(s);
    let n = order.len();
    let mut widths = HashMap::new();
    let mut chips: HashMap<&str, Element<Msg>> = HashMap::new();
    for (i, item) in order.iter().enumerate() {
        let (w, el) = natural_width(chip(which, s, item, i, n, vertical));
        widths.insert(*item, w);
        chips.insert(item, el);
    }
    let drawn = Drawn { room: row_width(st), widths, column: vertical && look::on(), grown: grown() };
    let (order, held) = UI.with(|u| {
        let mut u = u.borrow_mut();
        u.drawn.insert(which, drawn.clone());
        match u.held.as_ref().filter(|h| h.board == which && h.moved) {
            Some(h) => (dropped(&order, h.item, held_corner(h), &drawn), Some((h.item, held_corner(h)))),
            None => (order, None),
        }
    });
    let places = slots(&order, &drawn);
    let height = places.last().map_or(0.0, |p| p.1) + drawn.chip();
    let mut layers = Vec::new();
    let mut over = None;
    for (item, (x, y)) in order.iter().zip(places) {
        let Some(el) = chips.remove(item) else { continue };
        let lifted = held.filter(|h| h.0 == *item).map(|h| h.1);
        let (to, ms) = match lifted {
            Some((hx, hy)) => ((hx.clamp(0.0, (drawn.room - drawn.widths[item]).max(0.0)), hy.clamp(-GAP, height - drawn.chip() + GAP)), 0),
            None => ((x, y), 200),
        };
        let at = |axis: &str, v: f32| tween::value(&format!("{WINDOW}/{}/{item}/{axis}", which.id()), v, ms);
        let (px, py) = (at("x", to.0), at("y", to.1));
        let el = el.with(|st| {
            st.margin.left = px;
            st.margin.top = py;
            if lifted.is_some() {
                st.shadows.push(kit::lifted(4.0, 14.0, 0.45));
                if st.background.is_some_and(|c| c.a < 255) {
                    st.background = Some(page::over(t::button_bg(), card_color()));
                }
            }
        });
        if lifted.is_none() {
            layers.push(el);
            continue;
        }
        // Where it would land.
        layers.push(ui::row(vec![]).halign(Align::Start).valign(Align::Start).with(|st| {
            st.width = Some(drawn.widths[item]);
            st.height = Some(drawn.chip());
            st.margin.left = x;
            st.margin.top = y;
            st.radius = Radius::all(drawn.chip() / 2.0);
            st.background = Some(t::fg().transparentize(0.92));
        }));
        over = Some(el);
    }
    layers.extend(over);
    ui::overlay(layers)
        .with(|st| {
            st.width = Some(drawn.room);
            st.height = Some(height);
        })
        .halign(Align::Start)
        .on_drag(move |d| Msg::Drag(which.id(), d))
        .key(which.id())
        .nav(ui::Nav::Grid(String::new().into()))
}

fn standing(s: &Settings) -> bool {
    matches!(s.bar_position(), "left" | "right")
}

/// Ajustes → Barra → Orden de los módulos.
pub fn modules(st: &State, s: &Settings) -> Element<Msg> {
    board(Board::Modules, st, s, standing(s))
}

/// As the bar has them: in a line on top, one under another on a side.
pub fn pieces(st: &State, s: &Settings) -> Element<Msg> {
    board(Board::Pieces, st, s, standing(s))
}

// ---------------------------------------------------------------- the rest

/// On a full desktop the bar has the notch unless it is turned off.
pub fn enabled(_: &State, s: &Settings) -> Element<Msg> {
    if !crate::session::full() {
        let options = [("auto", "Solo en GNOME", "On GNOME only"), ("on", "Sí", "Yes"), ("off", "No", "No")];
        return page::select("notch.enabled", &s.s("notch.enabled"), &options);
    }
    let on = s.notch();
    let msg = Msg::Setting("notch.enabled", Val::Str(if on { "off" } else { "auto" }.into()));
    page::switch_with(on, msg, "settings_sw_notch.enabled".into())
}

pub fn accent(st: &State, s: &Settings) -> Element<Msg> {
    let (key, now, all) = wallpapers::accents_of(s, st);
    let dots = all
        .into_iter()
        .map(|(name, (dark, light))| {
            let mark = match name {
                "system" => ("\u{f0379}", g::DESKTOP),
                "wallpaper" => ("\u{f02e9}", g::IMAGE),
                _ if name == now => ("\u{f012c}", page::PH_CHECK),
                _ => ("", ""),
            };
            let color = Color::hex(if t::is_light() { light } else { dark });
            let mark = icon(mark, 14.0).with(|s| s.color = Some(super::notch::pieces::on_swatch(color)));
            page::swatch(color, mark, name == now, wallpapers::accent_label(name))
                .on_click(Msg::Setting(key, Val::Str(name.into())))
                .key(format!("settings_notch_accent_{name}"))
        })
        .collect();
    let gap = if look::on() { 4.0 } else { 2.0 };
    page::dots_row(page::flow(dots, row_width(st), gap, gap)).nav(ui::Nav::Grid(format!("settings_notch_accent_{now}").into()))
}

/// The line around the bar and the dock: each choice, drawn.
pub fn outline(st: &State, s: &Settings) -> Element<Msg> {
    let now = s.s("notch.outline");
    let width = look::picture_width(contour::MODES.len(), row_width(st));
    let cells = contour::MODES.map(|mode| {
        let name = match mode {
            "off" => tr("Nunca", "Never"),
            "auto" => tr("Automático", "Automatic"),
            _ => tr("Siempre", "Always"),
        };
        (mode, name, mode == now, Msg::Setting("notch.outline", Val::Str(mode.into())), contour::picture(mode, st.pos, width))
    });
    look::pictures("notch.outline", cells.into())
}

/// The icon as the bar shows it, beside its file.
pub fn launcher_icon(_: &State, s: &Settings) -> Element<Msg> {
    let picture = match bar_icon::path(&s.s("notch.launcher_icon"), kit::accent_ink()) {
        Some(file) => ui::image(file, false).halign(Align::Center).valign(Align::Center).with(|s| {
            s.width = Some(24.0);
            s.height = Some(24.0);
        }),
        None => kit::glyph(super::notch::frame::GHOST, 20.0).with(|s| s.color = Some(kit::accent_ink())),
    };
    let disc = ui::row(vec![picture.expand(true)]).valign(Align::Center).with(|s| {
        s.width = Some(34.0);
        s.height = Some(34.0);
        s.radius = Radius::all(17.0);
        s.background = Some(if t::is_glass() { kit::common() } else { kit::bg() });
    });
    let default = cfg::def("notch.launcher_icon").map(cfg::Def::default_val);
    let default = default.as_ref().and_then(Val::as_str).unwrap_or("");
    let field = page::text_field("notch.launcher_icon", &s.s("notch.launcher_icon"), default);
    ui::row(vec![disc, field]).spacing(10.0).halign(Align::End).valign(Align::Center)
}

/// The tray's icons; the ones turned off wait behind its arrow.
pub fn tray_icons(st: &State, s: &Settings) -> Element<Msg> {
    let here = pop_tray::choices(st);
    let gone = s.s("notch.tray_hidden");
    let gone = gone.split('|').filter(|a| !a.is_empty() && !here.iter().any(|i| kit::vstr(i, "app") == *a));
    let entries = here
        .iter()
        .map(|i| (kit::vstr(i, "app"), kit::vstr(i, "title"), bar_tray::picture(&i["icon"], 16.0), !bar_tray::hidden(i)))
        .chain(gone.map(|a| (a, a, None, false)));
    let chips: Vec<_> = entries
        .map(|(app, title, picture, shown)| {
            let mut parts = vec![icon(if shown { EYE } else { EYE_OFF }, 15.0)];
            parts.extend(picture);
            parts.push(text(if title.is_empty() { app } else { title }));
            let height = CHIP + grown();
            let row = ui::row(parts).spacing(8.0).with(|st| {
                st.height = Some(height);
                st.font_weight = look::on().then_some(FontWeight::Bold);
                st.padding = Edges::vh(0.0, 12.0);
                st.opacity = if shown { 1.0 } else { 0.5 };
            });
            ui::row(vec![row])
                .with(|st| {
                    st.radius = Radius::all(height / 2.0);
                    st.background = Some(t::button_bg());
                })
                .hover(Style { background: Some(t::hover()), ..Style::new() })
                .tooltip(if shown { tr("Ocultar", "Hide") } else { tr("Mostrar", "Show") })
                .on_click(bar_tray::hide(app, shown))
                .key(format!("settings_tray_{app}"))
        })
        .collect();
    if chips.is_empty() {
        return page::muted(tr("Sin íconos", "No icons"), 13.0);
    }
    page::flow(chips, row_width(st), GAP, GAP)
}

/// Like the clock's popup: one by one up to five, then by fives.
const MINUTES: &[i64] = &[
    1, 2, 3, 4, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55, 60, 75, 90, 105, 120, 150, 180, 240, 300, 360, 480, 600, 720,
];

fn minutes(key: &'static str, s: &Settings) -> Element<Msg> {
    let most = match cfg::def(key).map(|d| d.kind) {
        Some(cfg::Kind::Int(_, hi)) => hi,
        _ => 60,
    };
    let steps = &MINUTES[..MINUTES.partition_point(|m| *m <= most)];
    steps_control(key, s.get(key).as_int().unwrap_or(1), steps, minutes_text)
}
pub fn focus(_: &State, s: &Settings) -> Element<Msg> {
    minutes("notch.focus_min", s)
}
pub fn pause(_: &State, s: &Settings) -> Element<Msg> {
    minutes("notch.break_min", s)
}
pub fn timer(_: &State, s: &Settings) -> Element<Msg> {
    minutes("notch.timer_min", s)
}

const ENGINES: &[(&str, &str)] = &[
    ("Google", cfg::DEFAULT_SEARCH),
    ("DuckDuckGo", "https://duckduckgo.com/?q="),
    ("Brave", "https://search.brave.com/search?q="),
    ("Bing", "https://www.bing.com/search?q="),
];

/// The usual ones, or any address the words go at the end of.
pub fn web_search(st: &State, s: &Settings) -> Element<Msg> {
    let now = s.s("notch.web_search");
    let pills = ENGINES
        .iter()
        .map(|(name, url)| ((*name).to_owned(), *url == now, Msg::Setting("notch.web_search", Val::Str((*url).into()))))
        .collect();
    let room = row_width(st);
    let (w, pills) = natural_width(super::settings_p2::pill_in(pills, "web_search", room));
    let mut field = page::text_field("notch.web_search", &now, cfg::DEFAULT_SEARCH).halign(Align::Fill);
    // Beside them, or under them on a narrow screen.
    if room - w >= 212.0 {
        field.style.width = None;
        ui::row(vec![pills, field.expand(true)]).spacing(12.0)
    } else {
        field.style.width = Some(room.min(360.0));
        ui::column(vec![pills.halign(Align::Start), field.halign(Align::Start)]).spacing(8.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORDER: [&str; 5] = ["a", "b", "notch", "c", "d"];

    fn drawn() -> Drawn {
        Drawn { room: 340.0, widths: ORDER.iter().map(|i| (*i, 100.0)).collect(), ..Drawn::default() }
    }

    #[test]
    fn chips_wrap_and_drop_where_they_are_let_go() {
        let d = drawn();
        let at = slots(&ORDER, &d);
        assert_eq!(at, [(0.0, 0.0), (106.0, 0.0), (212.0, 0.0), (0.0, 36.0), (106.0, 36.0)]);
        // Back where it was, and a little off.
        assert_eq!(dropped(&ORDER, "b", (106.0, 0.0), &d), ORDER);
        assert_eq!(dropped(&ORDER, "b", (130.0, 9.0), &d), ORDER);
        assert_eq!(dropped(&ORDER, "a", (106.0, 0.0), &d), ["b", "a", "notch", "c", "d"]);
        assert_eq!(dropped(&ORDER, "d", (0.0, 0.0), &d), ["d", "a", "b", "notch", "c"]);
        assert_eq!(dropped(&ORDER, "a", (300.0, 40.0), &d), ["b", "notch", "c", "d", "a"]);
    }

    #[test]
    fn each_piece_has_its_own_icon() {
        let icons: Vec<_> = cfg::NOTCH_PIECES.iter().map(|p| Board::Pieces.icon(p).unwrap()).collect();
        assert!(icons.iter().enumerate().all(|(i, c)| !icons[..i].contains(c)));
        // Only the notch is what is left.
        assert_eq!(icons.iter().filter(|c| **c == ic::NOTCH).count(), 1);
    }

    /// The end of a line and the start of the next look the same: the
    /// chips in between stay.
    #[test]
    fn a_tie_moves_the_fewest() {
        let mut d = drawn();
        d.widths.insert("notch", 130.0);
        // "d" wraps under "a" before the notch and after it.
        assert_eq!(dropped(&ORDER, "d", (0.0, 36.0), &d)[..3], ["a", "b", "notch"]);
    }

    #[test]
    fn a_press_hides_a_piece_and_a_drag_moves_it() {
        let mut s = Settings::builtin();
        let order = s.notch_order();
        let mut u = UiState::default();
        let widths = order.iter().map(|i| (*i, 50.0)).collect();
        u.drawn.insert(Board::Pieces, Drawn { room: 1000.0, widths, ..Drawn::default() });
        let ev = |phase, x: f32| Drag { phase, x: x / 1000.0, y: 0.5, at: (x, 0.0) };
        let set = |out: Vec<Msg>| match &out[..] {
            [] => None,
            [Msg::Setting(k, Val::Str(v))] => Some((*k, v.clone())),
            _ => panic!(),
        };
        // The launcher (0..50), its first arrow with nowhere to go, then the
        // notch (168..218), which stays.
        for (x, want) in [(40.0, Some(("notch.hidden", "launcher".to_owned()))), (10.0, None), (180.0, None)] {
            dragged(&mut u, &s, Board::Pieces, ev(DragPhase::Start, x));
            dragged(&mut u, &s, Board::Pieces, ev(DragPhase::Move, x + 2.0));
            assert_eq!(set(dragged(&mut u, &s, Board::Pieces, ev(DragPhase::End, x + 2.0))), want);
        }
        dragged(&mut u, &s, Board::Pieces, ev(DragPhase::Start, 10.0));
        dragged(&mut u, &s, Board::Pieces, ev(DragPhase::Move, 66.0));
        let (key, value) = set(dragged(&mut u, &s, Board::Pieces, ev(DragPhase::End, 66.0))).unwrap();
        s.set_cli(key, &value).unwrap();
        assert_eq!(s.notch_order()[..2], ["workspaces", "launcher"]);
        // Between two chips there is nothing to take.
        dragged(&mut u, &s, Board::Pieces, ev(DragPhase::Start, 53.0));
        assert!(u.held.is_none());
    }

    #[test]
    fn minutes_reach_the_ends_of_every_setting() {
        for key in ["notch.focus_min", "notch.break_min", "notch.timer_min"] {
            let Some(cfg::Kind::Int(lo, hi)) = cfg::def(key).map(|d| d.kind) else { panic!("{key}") };
            assert!(MINUTES[0] == lo && MINUTES.contains(&hi), "{key}");
        }
    }
}
