//! The menu of an icon of the dock, and the previews of an app's windows:
//! both come out of the dock over the icon, in `dock_menu`, one black shape
//! with it as the menus of the bar are with the bar.

use super::super::notch::{contour, kit as k};
use super::super::notch::pieces::{self, size, Is, Over};
use super::super::notch::union::{self, Part};
use super::super::{Msg, State};
use super::{act, depth, flat, items, side, span, split, Act};
use crate::services::apps::{self, How};
use crate::services::hypr::dock::{self as service, App};
use crate::services::hypr::vistas::{self, Source, Want};
use crate::settings::{tr, Val};
use crate::theme;
use crate::ui::shape::{Home, Shape};
use crate::ui::{self, Align, Color, Edges, Element, Ellipsize, FontWeight, Radius, Screen, Side, Style};

/// From the other side of the screen, at least.
const ENDS: f32 = 8.0;
/// As wide as what it says, between these.
const WIDTH: (f32, f32) = (220.0, 340.0);
/// A window in the previews, at most, and the least of a thin one: room for
/// some of its name beside the cross.
const PREVIEW: (f32, f32) = (220.0, 140.0);
const THIN: f32 = 148.0;
/// Around a window and its name.
const EDGE: f32 = 6.0;

#[derive(Clone, Debug)]
pub struct Menu {
    pub id: String,
    pub output: String,
    /// The middle of the icon along the edge.
    pub middle: f32,
    /// The windows, and not what can be done.
    pub windows: bool,
}

#[derive(Clone, Debug)]
pub enum Pick {
    Windows(bool),
    Window(u64),
    CloseWindow(u64),
    New,
    Own(String),
    Pin(bool),
    Quit,
    Kill,
    Open,
    Empty,
    Eject,
}

fn pick_msg(p: Pick) -> Msg {
    act(Act::Pick(p))
}

/// The app of the menu, if it is open.
fn open(id: &str) -> Option<App> {
    service::board().apps.iter().find(|a| a.id == id).cloned()
}

pub fn pick(st: &mut State, p: Pick) -> Vec<Msg> {
    let Some(m) = st.notch.own_dock.menu.clone() else { return Vec::new() };
    let app = open(&m.id);
    let all = |a: &App| a.windows.iter().map(|w| w.address).collect::<Vec<_>>();
    let id = m.id.clone();
    let mut out = Vec::new();
    match p {
        Pick::Windows(on) => {
            if let Some(x) = &mut st.notch.own_dock.menu {
                x.windows = on;
            }
            return Vec::new();
        }
        Pick::Window(address) => {
            if let Some(w) = app.iter().flat_map(|a| &a.windows).find(|w| w.address == address) {
                super::bring(w);
            }
        }
        Pick::CloseWindow(address) => {
            service::go(move || service::close(&[address]));
            // The last one takes the menu with it.
            if app.is_some_and(|a| a.windows.len() > 1) {
                return Vec::new();
            }
        }
        Pick::New => out = super::launch(id, How::NewWindow),
        Pick::Own(a) => out = super::launch(id, How::Action(a)),
        Pick::Pin(on) => {
            let to = service::placed(service::pins(), &id, on.then_some(usize::MAX));
            out.push(Msg::Setting("dock.pinned", Val::Str(service::said(&to))));
        }
        Pick::Quit => {
            if let Some(a) = app {
                service::go(move || service::close(&all(&a)));
            }
        }
        Pick::Kill => {
            if let Some(a) = app {
                service::kill(&a.pids());
            }
        }
        Pick::Open => out = super::click(st, &id),
        Pick::Empty => service::go(service::empty_trash),
        Pick::Eject => service::go(move || service::eject(&id)),
    }
    st.notch.own_dock.menu = None;
    out.push(Msg::Arm(super::LEAVE, super::LEAVE_MS));
    out
}

/// The one that is open, and where it goes.
struct Laid {
    card: Element<Msg>,
    page: &'static str,
    /// What it takes along the edge, and how far it comes out of the dock.
    part: Part,
    short: f32,
    /// How deep the dock is.
    out: f32,
}
fn laid(st: &State, m: &Menu, screen: Screen) -> Laid {
    let app = open(&m.id).filter(|a| !a.windows.is_empty());
    let side = side(st);
    let (sw, sh) = (screen.width as f32, screen.height as f32);
    let out = depth(st, &service::board(), &m.output);
    let (from, room) = span(st, side, screen);
    let (card, page) = match app.as_ref().filter(|_| m.windows) {
        Some(a) => (previews(a, screen, side), "windows"),
        None => {
            vistas::look("dock", Vec::new());
            (list(m, app.as_ref(), side, if flat(side) { sh - ENDS - out } else { union::cap(sh, room) }), "menu")
        }
    };
    let (long, short) = split(side, ui::size_of(&card, sw, sh));
    let along = from + ui::whole(union::place(m.middle - from, long, room));
    Laid { card, page, part: (along, along + long), short, out }
}

/// What the one of that output takes along the edge of the dock. Without a name
/// (the tests), whichever there is.
pub fn part(st: &State, screen: Screen, output: &str) -> Option<Part> {
    let m = st.notch.own_dock.menu.as_ref().filter(|m| output.is_empty() || m.output == output)?;
    Some(laid(st, m, screen).part)
}

pub fn view(st: &State, screen: Screen) -> Element<Msg> {
    let Some(m) = &st.notch.own_dock.menu else {
        vistas::look("dock", Vec::new());
        return ui::overlay(vec![]);
    };
    let Laid { card, page, part, short, out } = laid(st, m, screen);
    let side = side(st);
    let (sw, sh) = (screen.width as f32, screen.height as f32);
    // It comes out of the dock at the icon.
    let (across, line) = match side {
        Side::Left | Side::Top => (out, out),
        Side::Right => (sw - out - short, sw - out),
        Side::Bottom => (sh - out - short, sh - out),
    };
    let (x, y) = split(side, (part.0, across));
    let (hx, hy) = split(side, (m.middle - 20.0, line));
    let (hw, hh) = split(side, (40.0, 0.0));
    let home = Home { x: hx, y: hy, w: hw, h: hh, radius: k::RADIUS_OUT, merges: true };
    let shape = Shape { home, from: side, page: format!("dock-{page}/{}", m.id).into(), still: None, lands: None, glides: false, on_bar: true, shelf: [0.0; 2], tips: true };
    let dock = super::own(&super::plan(st, &service::board(), screen, None), side, screen);
    let card = card.with(|s| s.shadows = contour::of_dock(super::MENU, &m.output, side, dock, screen));
    let card = card.key("dock/menu").shape(shape).on_hover(|on| act(Act::Inside(on)));
    ui::overlay(vec![super::at(Side::Bottom, card, x, y)])
}

/// Its box out of the dock on `side`, around what is `width` px wide.
fn boxed(side: Side, children: Vec<Element<Msg>>, width: f32) -> Element<Msg> {
    let air = pieces::around(Some(side));
    pieces::window(Some(side), children).spacing(size::BETWEEN).with(|s| s.width = Some(width + air.left + air.right))
}

fn row(text: impl Into<String>, p: Pick) -> Element<Msg> {
    ended(text, None, p)
}
/// With something at its end.
fn ended(text: impl Into<String>, end: Option<Element<Msg>>, p: Pick) -> Element<Msg> {
    let parts = std::iter::once(pieces::row_name(&text.into())).chain(end).collect();
    // On glass a row has no box until the pointer is on it.
    let row = if theme::is_glass() { pieces::row } else { pieces::boxed };
    row(Over::Window, Is::Plain, size::MAIN, parts, pick_msg(p))
}

/// Its name, where the ones of the rows start.
fn title(name: &str) -> Element<Msg> {
    pieces::dimmed(ui::text_with(name, Ellipsize::End, false, Some(28))).halign(Align::Start).with(|s| {
        s.font_weight = Some(FontWeight::Bold);
        s.font_size = Some(size::SMALL);
        s.padding = Edges { top: 5.0, left: size::ENDS, ..Edges::ZERO };
    })
}

/// At most `tall`: what doesn't fit scrolls under its name.
fn list(m: &Menu, app: Option<&App>, side: Side, tall: f32) -> Element<Msg> {
    let b = service::board();
    let mut rows: Vec<Element<Msg>> = Vec::new();
    let name;
    if m.id == "trash" {
        name = tr("Papelera", "Trash").to_owned();
        rows.push(row(tr("Abrir", "Open"), Pick::Open));
        if b.trash.as_ref().is_some_and(|t| t.full) {
            rows.push(pieces::ending(row(tr("Vaciar la papelera", "Empty trash"), Pick::Empty)).on_release());
        }
    } else if let Some(d) = b.drives.iter().find(|d| d.path == m.id) {
        name = d.name.clone();
        rows.push(row(tr("Abrir", "Open"), Pick::Open));
        rows.push(row(tr("Expulsar", "Eject"), Pick::Eject));
    } else {
        let pins = service::pins();
        let item = items(&b, &pins).into_iter().find(|i| i.id == m.id);
        name = item.map_or_else(|| m.id.clone(), |i| i.name);
        let entry = apps::index().and_then(|x| x.apps.iter().find(|a| a.entry.id == m.id).map(|a| a.entry.clone()));
        let n = app.map_or(0, |a| a.windows.len());
        if n > 0 {
            let more = pieces::dimmed(k::glyph(k::g::CARET_RIGHT, size::SMALL)).valign(Align::Center);
            rows.push(ended(if n > 1 { tr("Todas las ventanas", "All windows") } else { tr("Ventana", "Window") }, Some(more), Pick::Windows(true)));
        }
        if let Some(e) = &entry {
            let same = |a: &apps::Action| a.id.replace(['-', '_'], "").eq_ignore_ascii_case("newwindow");
            if !e.actions.iter().any(same) {
                rows.push(row(if n > 0 { tr("Ventana nueva", "New window") } else { tr("Abrir", "Open") }, Pick::New));
            }
            rows.extend(e.actions.iter().map(|a| row(a.name.clone(), Pick::Own(a.id.clone()))));
            let on = pins.contains(&m.id);
            rows.push(row(if on { tr("Soltar", "Unpin") } else { tr("Fijar", "Pin") }, Pick::Pin(!on)));
        }
        if let Some(a) = app {
            let quit = if n > 1 { crate::i18n::with(tr("Cerrar {} ventanas", "Quit {} windows"), &n) } else { tr("Cerrar", "Quit").to_owned() };
            rows.push(row(quit, Pick::Quit).on_release());
            if !a.pids().is_empty() {
                rows.push(pieces::ending(row(tr("Forzar el cierre", "Force quit"), Pick::Kill)).on_release());
            }
        }
    }
    let title = title(&name);
    let air = pieces::around(Some(side));
    let around = air.left + air.right;
    let own = |e: &Element<Msg>| ui::size_of(e, WIDTH.1 - around, 4000.0);
    let widest = rows.iter().chain([&title]).map(|r| own(r).0).fold(0.0, f32::max);
    let rows = ui::column(rows).spacing(size::BETWEEN);
    let most = tall - air.top - air.bottom - own(&title).1 - size::BETWEEN;
    let rows = if own(&rows).1 > most { k::scroll("dock/actions", rows).with(|s| s.height = Some(most)) } else { rows };
    boxed(side, vec![title, rows], widest.ceil().clamp(WIDTH.0 - around, WIDTH.1 - around))
}

/// The windows of an app as they are now. A click goes to it; the cross on a
/// corner closes it.
fn previews(a: &App, screen: Screen, side: Side) -> Element<Msg> {
    let scale = ui::scale::global();
    let fit = (scale.px(PREVIEW.0) as u32, scale.px(PREVIEW.1) as u32);
    vistas::look("dock", a.windows.iter().map(|w| Want::new(Source::Window(w.address), fit)).collect());
    let mut cards: Vec<Element<Msg>> = Vec::new();
    for w in &a.windows {
        let source = Source::Window(w.address);
        let (tw, th) = vistas::thumb(&source).map_or(fit, |t| (t.pixmap.width(), t.pixmap.height()));
        let by = (PREVIEW.0 / tw.max(1) as f32).min(PREVIEW.1 / th.max(1) as f32);
        let (pw, ph) = ((tw as f32 * by).round().max(1.0), (th as f32 * by).round().max(1.0));
        let wide = pw.max(THIN);
        let picture = vistas::pane::<Msg>(&source, (pw, ph), 10.0).unwrap_or_else(|| {
            ui::row(vec![]).with(|s| {
                (s.width, s.height) = (Some(pw), Some(ph));
                s.radius = Radius::all(10.0);
                s.background = Some(k::common());
            })
        });
        // A window may be of the color of the box.
        let edge = ui::row(vec![]).halign(Align::Center).valign(Align::Center).with(|s| {
            (s.width, s.height) = (Some(pw), Some(ph));
            s.radius = Radius::all(10.0);
            s.border_width = 1.0;
            s.border_color = Some(k::line());
        });
        let picture = ui::overlay(vec![picture.halign(Align::Center).valign(Align::Center), edge]).with(|s| (s.width, s.height) = (Some(wide), Some(PREVIEW.1)));
        let cross = pieces::close(pick_msg(Pick::CloseWindow(w.address))).tooltip(tr("Cerrar", "Close")).with(|s| (s.width, s.height) = (Some(size::LEAST), Some(size::LEAST)));
        let name = ui::text_with(w.title.clone(), Ellipsize::End, false, None).halign(Align::Start).valign(Align::Center).expand(true).with(|s| {
            s.font_weight = Some(FontWeight::Bold);
            s.font_size = Some(size::SMALL);
        });
        let fill = |c| Style { background: Some(c), ..Style::new() };
        let head = ui::row(vec![name, cross]).spacing(size::BETWEEN).with(|s| (s.width, s.height) = (Some(wide), Some(size::LEAST)));
        cards.push(
            ui::column(vec![head, picture])
                .spacing(EDGE)
                .with(|s| {
                    s.padding = Edges::all(EDGE);
                    s.radius = Radius::all(size::CARD_R);
                    s.fill(match w.focused {
                        // On glass a card is darker than what it is on: this one has to stand out.
                        true if theme::is_glass() => k::cell(true),
                        true => k::well(),
                        false => Color::TRANSPARENT.into(),
                    });
                })
                .hover(fill(pieces::row_over()))
                .on_click(pick_msg(Pick::Window(w.address))),
        );
    }
    let gap = size::BETWEEN;
    let sizes: Vec<(f32, f32)> = cards.iter().map(|c| ui::size_of(c, 4000.0, 4000.0)).collect();
    let along = |v: &(f32, f32)| if flat(side) { v.0 } else { v.1 };
    let all: f32 = sizes.iter().map(along).sum::<f32>() + gap * (cards.len().max(1) - 1) as f32;
    let widest = sizes.iter().map(|v| v.0).fold(0.0, f32::max);
    let air = pieces::around(Some(side));
    let most = if flat(side) { screen.width as f32 - air.left - air.right } else { screen.height as f32 - air.top - air.bottom } - 2.0 * union::CORNER;
    let run = if flat(side) { ui::row(cards) } else { ui::column(cards) }.spacing(gap);
    let run = if all > most && !flat(side) { k::scroll("dock/windows", run).with(|s| s.height = Some(most)) } else { run };
    boxed(side, vec![run], if flat(side) { all.min(most) } else { widest })
}
