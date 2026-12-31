//! Presets: a look and a mode with one click, and back with another.
//! The settings are read and applied here (they live on this thread); the
//! rest is `services::presets`.

use super::super::{BarPos, Msg, State};
use super::kit::{self as k, ic, vstr};
use super::pieces::{self as p, size, Is, Over};
use super::{bar, pop, Act as Notch, Pop, POP};
use crate::services::presets::{self, Book, Preset};
use crate::settings::{self as cfg, tr, Val};
use crate::theme::Palette;
use crate::ui::{self, Align, Color, Edges, Element, Font, KeyPress, Radius, Screen, Transition};
use serde::Deserialize;
use std::collections::BTreeMap;

const FIELD: &str = "notch/presets";
/// A little screen, and its corners.
const TILE: (f32, f32) = (149.0, 93.0);
const CORNER: f32 = 14.0;
/// The ring of the active one, and the gap to its screen.
const RING: f32 = 2.0;
/// Its name and its pencil, under it.
const NAME: f32 = size::LEAST;
const COLUMNS: usize = 2;
pub(crate) const FORGET: &str = "notch/pop_presets/undo";

#[derive(Default)]
pub struct Model {
    book: Book,
    /// The one being edited, and its name so far.
    edit: Option<(String, String)>,
    /// Id and name of the one just deleted, while it can come back.
    pub(crate) gone: Option<(String, String)>,
}

#[derive(Clone, Debug)]
pub enum Act {
    /// Apply it; the active one goes back to what was before.
    Use(String),
    Edit(String),
    Done,
    /// It takes what is on screen now.
    Overwrite(String),
    Remove(String),
    Undelete,
    /// Save what is on screen as a new one.
    Add,
}

fn msg(a: Act) -> Msg {
    Msg::Notch(Notch::PopPresets(a))
}
fn motion() -> Msg {
    Msg::Motion(POP, change())
}
fn change() -> Transition {
    Transition::fade().resize(super::frame::POP_CARD)
}
fn words(w: &[&str]) -> Vec<String> {
    w.iter().map(|w| (*w).to_owned()).collect()
}

// ---------------------------------------------------------------- state

/// Settings a preset the user saves keeps: how everything looks and moves,
/// not what is where on this machine.
fn kept(key: &str) -> bool {
    const LEFT_OUT: [&str; 10] = [
        "bar.side",
        "bar.avatar",
        "notch.enabled",
        "notch.tray_hidden",
        "notch.tray_order",
        "notch.launcher_icon",
        "notch.focus_min",
        "notch.break_min",
        "notch.timer_min",
        "notch.updates",
    ];
    const MORE: [&str; 4] = ["wallpaper.accent", "display.night_light", "notifications.position", "notifications.osd_position"];
    // `notch.bar_*` goes as the `bar.*` it stands for.
    let look = ["bar.", "notch.", "animations."].iter().any(|s| key.starts_with(s)) && !key.starts_with("notch.bar_");
    (look && !LEFT_OUT.contains(&key)) || MORE.contains(&key)
}

/// Mode → its state now, for the ones something here knows about.
fn modes(st: &State) -> BTreeMap<String, String> {
    let switch = |v: &serde_json::Value| v.as_bool().map(|on| if on { "on" } else { "off" }.to_owned());
    let now = [
        ("dnd", switch(&st.topic("notifications")["dnd"]["enabled"])),
        ("caffeine", switch(&st.topic("caffeine")["on"])),
        ("game", switch(&st.topic("game")["on"])),
        ("power", st.topic("power")["profile"].as_str().filter(|p| !p.is_empty()).map(str::to_owned)),
    ];
    now.into_iter().filter_map(|(k, v)| Some((k.to_owned(), v?))).collect()
}
/// The command that puts a mode in a state.
fn command(mode: &str, to: &str) -> Vec<String> {
    match mode {
        "dnd" => words(&["notify", "dnd", to]),
        "power" => words(&["power", "profile", to]),
        _ => words(&[mode, to]),
    }
}

/// What is on screen now, as a preset.
fn snapshot(st: &State, id: String, name: String) -> Preset {
    let settings = cfg::with(|s| {
        cfg::DEFS.iter().filter(|d| kept(d.key)).map(|d| (d.key.to_owned(), s.get(d.key).to_json())).collect()
    });
    Preset { id, name, settings, modes: modes(st), ..Preset::default() }
}
/// The settings of a preset that this version knows.
fn values(p: &Preset) -> Vec<(&'static str, Val)> {
    p.settings.iter().filter_map(|(k, v)| cfg::val(k, v)).collect()
}
/// The active one, while its settings are still the ones on screen.
fn active(m: &Model) -> Option<&Preset> {
    let p = m.book.presets.iter().find(|p| Some(&p.id) == m.book.active.as_ref())?;
    cfg::with(|s| values(p).iter().all(|(k, v)| s.get(k) == *v)).then_some(p)
}

/// The messages that apply `p`, and what goes back.
fn apply(st: &State, p: &Preset) -> Vec<Msg> {
    let now = modes(st);
    let list = values(p);
    let before = Preset {
        settings: cfg::with(|s| list.iter().map(|(k, _)| ((*k).to_owned(), s.get(k).to_json())).collect()),
        modes: p.modes.keys().filter_map(|k| Some((k.clone(), now.get(k)?.clone()))).collect(),
        ..Preset::default()
    };
    presets::applied(&p.id, before, changes(p, &now));
    vec![Msg::Settings(list)]
}
/// Commands for the modes that are not already so. The game mode moves some
/// of the others by itself (services/game.rs): it goes first, and then all.
fn changes(p: &Preset, now: &BTreeMap<String, String>) -> Vec<Vec<String>> {
    let differs = |k: &str| p.modes.get(k).is_some_and(|v| now.get(k) != Some(v));
    let all = differs("game");
    let mut list: Vec<_> = p.modes.iter().filter(|(k, _)| all || differs(k)).collect();
    list.sort_by_key(|(k, _)| *k != "game");
    list.into_iter().map(|(k, v)| command(k, v)).collect()
}
fn revert(st: &State) -> Vec<Msg> {
    let Some(before) = &st.notch.pop_presets.book.before else { return Vec::new() };
    presets::reverted(changes(before, &modes(st)));
    vec![Msg::Settings(values(before))]
}

/// `nosbar notch preset NAME` (or its id).
pub fn use_named(st: &State, name: &str) -> Result<Vec<Msg>, String> {
    let list = &st.notch.pop_presets.book.presets;
    let same = |p: &&Preset| p.id == name || self::name(p).eq_ignore_ascii_case(name);
    list.iter().find(same).map(|p| apply(st, p)).ok_or_else(|| format!("no preset {name}"))
}

// ---------------------------------------------------------------- view

fn name(p: &Preset) -> String {
    if !p.name.is_empty() {
        return p.name.clone();
    }
    match p.id.as_str() {
        "night" => tr("Noche", "Night"),
        "light" => tr("Claro", "Light"),
        "focus" => tr("Concentración", "Focus"),
        "game" => tr("Juego", "Game"),
        _ => tr("Preset", "Preset"),
    }
    .to_owned()
}

fn solid(w: f32, h: f32, r: f32, c: Color) -> Element<Msg> {
    ui::row(vec![]).with(|s| {
        (s.width, s.height) = (Some(w), Some(h));
        s.radius = Radius::all(r);
        s.background = Some(c);
    })
}

/// The colors a preset leaves: what it doesn't name is what there is now.
struct Look {
    light: bool,
    accent: Color,
    palette: Palette,
    pos: BarPos,
    style: String,
}
fn look(st: &State, p: &Preset) -> Look {
    let get = |key: &str| {
        let own = p.settings.get(key).and_then(|v| v.as_str()).map(str::to_owned);
        own.unwrap_or_else(|| cfg::with(|s| s.s(key)))
    };
    let light = get("bar.theme") == "light";
    let palette = Palette::parse(&get("notch.palette")).unwrap_or_default();
    let (dark, bright) = super::wallpapers::accent_with(palette, get, st);
    let accent = Color::hex(if light { bright } else { dark });
    Look { light, accent, palette, pos: BarPos::parse(&get("bar.position")).unwrap_or(BarPos::Top).shown(), style: get("bar.style") }
}

/// A screen this small: the wallpaper and the bar. `inset` in its ring.
fn screen(st: &State, p: &Preset, inset: bool) -> Element<Msg> {
    let less = if inset { 4.0 * RING } else { 0.0 };
    let (w, h, r) = (TILE.0 - less, TILE.1 - less, CORNER - less / 2.0);
    let look = look(st, p);
    let of = |(dark, light): crate::theme::Pair| Color::hex(if look.light { light } else { dark });
    let paper = of(look.palette.tones().bg);
    // A bar of glass shows some of its wallpaper.
    let paper = if look.palette == Palette::Glass { paper.alpha(0.6) } else { paper };
    let ink = of(match look.palette {
        // Darker than its text: the marks on black are only a hint.
        Palette::Nosbar => (0x4c5265, 0x9aa1b3),
        other => other.tones().text3,
    });
    let current = k::items(&st.topic("wallpapers")["rows"])
        .iter()
        .flat_map(k::items)
        .find(|w| w["active"] == true)
        .map(|w| vstr(w, "thumb").to_owned())
        .filter(|t| !t.is_empty())
        // It is not one of the folder.
        .or_else(|| Some(vstr(&st.topic("wallpaper_background"), "path").to_owned()));
    let thumb = p.thumb.as_ref().map(|t| t.to_string_lossy().into_owned()).or(current).filter(|t| !t.is_empty());
    let back = match thumb {
        Some(t) => ui::image(t, true).with(|s| {
            (s.width, s.height) = (Some(w), Some(h));
            s.radius = Radius::all(r);
        }),
        None => solid(w, h, r, if look.light { Color::hex(0xc9d3e6) } else { Color::hex(0x2a3142) }),
    };
    let at = |e: Element<Msg>, h: Align, v: Align, m: f32| e.halign(h).valign(v).with(|s| s.margin = Edges::all(m));
    let mut layers = vec![back];
    let upright = matches!(look.pos, BarPos::Left | BarPos::Right);
    let edge = if look.pos == BarPos::Right { Align::End } else { Align::Start };
    if upright && crate::theme::ColorStyle::parse(&look.style) != Some(crate::theme::ColorStyle::Nosbar) {
        let marks = (0..4).map(|i| solid(4.0, 4.0, 2.0, if i == 0 { look.accent } else { ink }).halign(Align::Center));
        let bar = ui::column(marks.collect()).spacing(4.0).with(|s| {
            (s.width, s.height) = (Some(10.0), Some(h - 6.0));
            s.padding = Edges::vh(4.0, 0.0);
            s.radius = Radius::all(if look.style == "pildora" { 5.0 } else { 3.0 });
            s.background = Some(paper);
        });
        layers.push(at(bar, edge, Align::Center, 3.0));
    } else {
        // Both sides of the bar and the notch between them, hanging from the
        // same edge. The sides start where the round corner of this screen
        // ends: one this thin cannot follow it.
        let side = |long: f32, [tl, tr, br, bl]: [f32; 4]| {
            let (w, h) = if upright { (10.0, long) } else { (long, 10.0) };
            solid(w, h, 0.0, paper).with(|s| s.radius = Radius { tl, tr, br, bl })
        };
        let from = |e: Element<Msg>, h: Align, v: Align| {
            e.halign(h).valign(v).with(|s| if upright { s.margin = Edges::vh(r, 0.0) } else { s.margin = Edges::vh(0.0, r) })
        };
        // Square where they hang from.
        let (round, longs) = match look.pos {
            BarPos::Left => ([0.0, 5.0, 5.0, 0.0], [16.0, 14.0, 12.0]),
            BarPos::Right => ([5.0, 0.0, 0.0, 5.0], [16.0, 14.0, 12.0]),
            _ => ([0.0, 0.0, 5.0, 5.0], [30.0, 42.0, 24.0]),
        };
        for (long, along) in longs.into_iter().zip([Align::Start, Align::Center, Align::End]) {
            let (h, v) = if upright { (edge, along) } else { (along, Align::Start) };
            layers.push(from(side(long, round), h, v));
        }
    }
    if crate::theme::is_glass() {
        // One as light as the glass, or as dark, would have no end.
        layers.push(ui::row(vec![]).with(|s| {
            (s.width, s.height) = (Some(w), Some(h));
            s.radius = Radius::all(r);
            s.border_width = 1.0;
            s.border_color = Some(k::line());
        }));
    }
    let corner = if look.pos == BarPos::Right { Align::Start } else { Align::End };
    layers.push(at(badges(p), corner, Align::End, 5.0));
    ui::overlay(layers)
}

/// The modes it turns on, on a pill at a corner of the screen.
fn badges(p: &Preset) -> Element<Msg> {
    let on = |mode: &str| p.modes.get(mode).is_some_and(|v| v == "on");
    let mut icons = Vec::new();
    if p.settings.get("display.night_light").is_some_and(|v| v != "off") {
        icons.push(ic::NIGHT_LIGHT);
    }
    for (mode, icon) in [("dnd", k::g::BELL_SLASH), ("caffeine", ic::CAFFEINE), ("game", ic::GAME_MODE)] {
        if on(mode) {
            icons.push(icon);
        }
    }
    if p.modes.get("power").is_some_and(|v| v == "performance") {
        icons.push(ic::PROFILE_FAST);
    }
    if icons.is_empty() {
        return ui::row(vec![]).visible(false);
    }
    ui::row(icons.into_iter().map(|i| k::glyph(i, 12.0)).collect()).spacing(5.0).with(|s| {
        s.height = Some(20.0);
        s.padding = Edges::vh(0.0, 6.0);
        s.radius = Radius::all(10.0);
        // Over a picture: on glass a scrim, what is under it still shows.
        s.background = Some(if crate::theme::is_glass() { k::bg().alpha(0.80) } else { k::bg() });
        s.color = Some(k::accent_glyph());
    })
}

fn tile(st: &State, preset: &Preset, on: bool, editing: bool) -> Element<Msg> {
    let ringed = on || editing;
    let picture = ui::row(vec![screen(st, preset, ringed).expand(true)]).with(|s| {
        s.width = Some(TILE.0);
        s.height = Some(TILE.1);
        s.radius = Radius::all(CORNER);
        if ringed {
            s.padding = Edges::all(RING);
            s.border_width = RING;
            s.border_color = Some(if editing { p::dim() } else { k::accent() });
        }
    });
    let id = &preset.id;
    let picture = picture
        .hover(ui::Style { opacity: 0.85, ..ui::Style::new() })
        .on_click(msg(Act::Use(id.clone())))
        .on_right_click(msg(Act::Edit(id.clone())))
        .tooltip(if on && st.notch.pop_presets.book.before.is_some() { tr("Deshacer", "Undo") } else { tr("Aplicar", "Apply") })
        .key(format!("preset-{id}"))
        .nav(ui::Nav::Picture);
    let title = p::row_name(&name(preset));
    let title = if on { title.with(|s| s.color = Some(bar::bare_tint())) } else { title };
    let (icon, tip, act) = if editing { (k::g::CHECK, tr("Listo", "Done"), Act::Done) } else { (PENCIL, tr("Editar", "Edit"), Act::Edit(id.clone())) };
    let pencil = p::lesser(Over::Window, icon, msg(act)).tooltip(tip).key(format!("preset-edit-{id}")).with(|s| {
        (s.width, s.height) = (Some(size::LEAST), Some(size::LEAST));
    });
    let row = ui::row(vec![title, pencil]).spacing(size::BETWEEN).with(|s| {
        s.height = Some(NAME);
        s.padding.left = 6.0;
    });
    ui::column(vec![picture, row]).spacing(size::BETWEEN).with(|s| s.width = Some(TILE.0)).transition(format!("preset-tile-{id}"))
}
const PENCIL: &str = "\u{e3b4}";

/// By itself on the window it has the corners of a card.
fn alone(e: Element<Msg>) -> Element<Msg> {
    e.with(|s| s.radius = Radius::all(size::CARD_R))
}

/// In the free place of the last row, or a row of its own.
fn add(tile: bool) -> Element<Msg> {
    let plus = k::glyph(PLUS, if tile { 26.0 } else { size::ICON }).with(|s| s.color = Some(bar::bare_tint()));
    let plus = p::faced(Over::Window, Is::Plain, plus, msg(Act::Add)).with(|s| {
        s.width = tile.then_some(TILE.0);
        s.height = Some(if tile { TILE.1 } else { size::MAIN });
    });
    alone(plus).tooltip(tr("Guardar lo de ahora", "Save the current look")).valign(Align::Start).key("preset-add").transition("preset-tile-add")
}
const PLUS: &str = "\u{e3d4}";

/// Name (`old` until something is typed), what it holds and the bin.
fn editor(id: &str, text: &str, old: &str) -> Element<Msg> {
    // All of its box takes the click.
    let field = ui::input(FIELD, text, old, |t| Msg::Input(FIELD, t), Some(Msg::Submit(FIELD))).with(|s| {
        s.font = Some(Font::Condensed);
        s.font_size = Some(size::NAME);
        s.padding = Edges::vh(0.0, size::ENDS);
    });
    let field = alone(ui::row(vec![field.expand(true)])).expand(true).with(|s| s.fill(k::groove(k::pane())));
    let button = |icon: &str, tip: &'static str, a: Act| alone(p::button(Over::Window, Is::Plain, icon, msg(a))).tooltip(tip);
    ui::row(vec![
        field,
        button("\u{e248}", tr("Guardar lo de ahora aquí", "Save the current look here"), Act::Overwrite(id.into())),
        p::ending(button(k::g::TRASH, tr("Borrar", "Delete"), Act::Remove(id.into()))),
    ])
    .spacing(size::BETWEEN)
    .with(|s| s.height = Some(size::MAIN))
    .transition("preset-editor")
}

/// The one just deleted, on its way out, and what brings it back.
fn deleted(name: &str) -> Element<Msg> {
    let (l, r) = (size::CARD_R, size::SEAM_R);
    let gone = ui::row(vec![p::dimmed(k::glyph(k::g::TRASH, size::ROW_ICON)), p::row_name(name)]).spacing(size::AIR).expand(true).with(|s| {
        s.radius = Radius { tl: l, tr: r, br: r, bl: l };
        s.padding = Edges::vh(0.0, size::ENDS);
        s.fill(k::well());
    });
    let undo = p::cell(Over::Window, Is::Plain, size::MAIN, k::g::UNDO, msg(Act::Undelete)).tooltip(tr("Deshacer", "Undo"));
    let undo = undo.with(|s| s.radius = Radius { tl: r, tr: l, br: l, bl: r });
    ui::row(vec![gone, undo]).spacing(size::SEAM).with(|s| s.height = Some(size::MAIN)).transition("preset-gone")
}

pub fn size(st: &State, screen: Screen) -> (f32, f32) {
    let m = &st.notch.pop_presets;
    let (between, main) = (ui::whole(size::BETWEEN), ui::whole(size::MAIN));
    let (row, gap) = (ui::whole(TILE.1) + between + ui::whole(NAME), ui::whole(size::GAP));
    let edit = if m.edit.is_some() || m.gone.is_some() { main + gap } else { 0.0 };
    let n = m.book.presets.len();
    let tiles = n.div_ceil(COLUMNS) as f32 * (row + gap) + if n.is_multiple_of(COLUMNS) { main } else { -gap };
    let most = screen.height as f32 - super::ZONE - 60.0;
    (COLUMNS as f32 * ui::whole(TILE.0) + gap, (tiles + edit).min(most.max(row)))
}

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    let m = &st.notch.pop_presets;
    let on = active(m).map(|p| p.id.as_str());
    let editing = m.edit.as_ref().map(|e| e.0.as_str());
    let mut tiles: Vec<_> =
        m.book.presets.iter().map(|p| tile(st, p, on == Some(p.id.as_str()), editing == Some(p.id.as_str()))).collect();
    let n = tiles.len();
    if !n.is_multiple_of(COLUMNS) {
        tiles.push(add(true));
    }
    let mut tiles = tiles.into_iter();
    let mut grid: Vec<_> =
        (0..n.div_ceil(COLUMNS)).map(|_| ui::row(tiles.by_ref().take(COLUMNS).collect()).spacing(size::GAP)).collect();
    if n.is_multiple_of(COLUMNS) {
        grid.push(add(false));
    }
    let grid = ui::scroll("presets", ui::column(grid).rows().spacing(size::GAP)).expand(true);
    let mut parts = Vec::new();
    if let Some((id, text)) = &m.edit {
        let old = m.book.presets.iter().find(|p| p.id == *id).map(name).unwrap_or_default();
        parts.push(editor(id, text, &old));
    } else if let Some((_, name)) = &m.gone {
        parts.push(deleted(name));
    }
    parts.push(grid);
    ui::column(parts).spacing(size::GAP)
}

// ---------------------------------------------------------------- page

pub fn opened(st: &mut State) -> Vec<Msg> {
    st.notch.pop_presets.edit = None;
    // The picture of the wallpaper there is now.
    vec![Msg::Run(words(&["wallpaper", "list"]))]
}

pub fn closed(st: &mut State) -> Vec<Msg> {
    rename(st);
    Vec::new()
}

/// The name typed goes to its preset.
fn rename(st: &mut State) {
    let m = &mut st.notch.pop_presets;
    if let Some((id, text)) = m.edit.take() {
        let old = m.book.presets.iter().find(|p| p.id == id).map(name);
        if !text.trim().is_empty() && old.as_deref() != Some(text.trim()) {
            presets::rename(&id, text.trim());
        }
    }
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    let find = |st: &State, id: &str| st.notch.pop_presets.book.presets.iter().find(|p| p.id == id).cloned();
    match act {
        Act::Use(id) => {
            let m = &st.notch.pop_presets;
            if m.book.before.is_some() && active(m).is_some_and(|p| p.id == id) {
                return revert(st);
            }
            find(st, &id).map(|p| apply(st, &p)).unwrap_or_default()
        }
        Act::Edit(id) => {
            rename(st);
            let name = find(st, &id).map(|p| name(&p)).unwrap_or_default();
            st.notch.pop_presets.edit = Some((id, name));
            vec![motion()]
        }
        Act::Done => {
            rename(st);
            vec![motion()]
        }
        Act::Overwrite(id) => {
            let name = find(st, &id).map(|p| p.name).unwrap_or_default();
            presets::store(snapshot(st, id, name));
            rename(st);
            vec![motion()]
        }
        Act::Remove(id) => {
            let m = &mut st.notch.pop_presets;
            m.edit = None;
            m.gone = m.book.presets.iter().find(|p| p.id == id).map(|p| (p.id.clone(), name(p)));
            presets::remove(&id);
            vec![motion(), Msg::Arm(FORGET, super::notes::UNDO_MS)]
        }
        Act::Undelete => {
            if st.notch.pop_presets.gone.take().is_some() {
                presets::undelete();
            }
            vec![motion(), Msg::Disarm(FORGET)]
        }
        Act::Add => {
            rename(st);
            let id = format!("u{}", chrono::Utc::now().timestamp_millis());
            let taken = |n: &String| st.notch.pop_presets.book.presets.iter().any(|p| name(p) == *n);
            let word = tr("Preset", "Preset");
            let title = (1..).map(|i| format!("{word} {i}")).find(|n| !taken(n)).unwrap_or_default();
            presets::store(snapshot(st, id.clone(), title));
            st.notch.pop_presets.edit = Some((id, String::new()));
            Vec::new()
        }
    }
}

/// None = not handled (Escape then closes).
pub fn key(st: &mut State, key: &KeyPress) -> Option<Vec<Msg>> {
    match key {
        KeyPress::Escape if st.notch.pop_presets.edit.is_some() => {
            st.notch.pop_presets.edit = None;
            Some(vec![motion()])
        }
        _ => None,
    }
}

/// The tile `m` brings back: it comes with the next `presets`.
pub fn returns(st: &State, m: &Msg) -> Option<String> {
    let (id, _) = st.notch.pop_presets.gone.as_ref()?;
    matches!(m, Msg::Notch(Notch::PopPresets(Act::Undelete))).then(|| format!("preset-{id}"))
}

/// Ctrl+Z brings the last one deleted back.
pub fn chord(st: &mut State, c: ui::Chord) -> Option<Vec<Msg>> {
    let m = &st.notch.pop_presets;
    (c.ctrl('z') && m.gone.is_some() && m.edit.is_none()).then(|| update(st, Act::Undelete))
}

pub fn timer(st: &mut State, id: &'static str) -> Vec<Msg> {
    if id != FORGET || st.notch.pop_presets.gone.take().is_none() || pop(st) != Some(Pop::Presets) {
        return Vec::new();
    }
    vec![motion()]
}

pub fn typed(st: &mut State, text: String) -> Vec<Msg> {
    if let Some(e) = &mut st.notch.pop_presets.edit {
        e.1 = text;
    }
    Vec::new()
}

pub fn submit(st: &mut State) -> Vec<Msg> {
    update(st, Act::Done)
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    if name != "presets" {
        return Vec::new();
    }
    let book = Book::deserialize(st.topic("presets")).unwrap_or_default();
    st.notch.pop_presets.book = book;
    if pop(st) == Some(Pop::Presets) { vec![Msg::Motion(POP, change().yielding())] } else { Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_saved_one_says_how_it_all_looks() {
        let mut st = super::super::super::ShellApp::new().st;
        st.topics.insert("notifications", json!({"dnd": {"enabled": true}}));
        let p = snapshot(&st, "u1".into(), "Mine".into());
        assert_eq!(p.modes, BTreeMap::from([("dnd".to_owned(), "on".to_owned())]));
        assert_eq!(p.settings["bar.theme"], "dark");
        for out in ["bar.avatar", "notch.tray_hidden", "notch.tray_order", "notch.focus_min", "display.night_temp", "other.player"] {
            assert!(!p.settings.contains_key(out), "{out}");
        }
        assert_eq!(values(&p).len(), p.settings.len());
        // As it is what's on screen, it is the active one until something changes.
        let mut m = Model { book: Book { active: Some("u1".into()), presets: vec![p], ..Book::default() }, ..Model::default() };
        assert!(active(&m).is_some());
        m.book.presets[0].settings.insert("bar.theme".into(), json!("light"));
        assert!(active(&m).is_none());
    }

    #[test]
    fn a_deleted_one_can_come_back_for_a_while() {
        let mut st = super::super::super::ShellApp::new().st;
        st.notch.pop_presets.book.presets = presets::factory();
        let screen = Screen { width: 1600, height: 1000 };
        let ask = |out: &[Msg]| out.iter().any(|m| matches!(m, Msg::Arm(FORGET, _)));
        let gone = |st: &State| st.notch.pop_presets.gone.clone().map(|g| g.1);
        update(&mut st, Act::Edit("night".into()));
        let h = size(&st, screen).1;
        assert!(ask(&update(&mut st, Act::Remove("night".into()))));
        // Its row takes the place of the editor.
        assert_eq!((gone(&st), size(&st, screen).1), (Some("Night".into()), h));
        update(&mut st, Act::Undelete);
        assert_eq!(gone(&st), None);
        update(&mut st, Act::Remove("light".into()));
        timer(&mut st, FORGET);
        assert_eq!(gone(&st), None);
    }

    #[test]
    fn only_the_modes_that_differ_are_changed() {
        let mut p = Preset::default();
        for (k, v) in [("dnd", "on"), ("power", "performance"), ("game", "off")] {
            p.modes.insert(k.into(), v.into());
        }
        let mut now: BTreeMap<_, _> = [("dnd", "on"), ("power", "balanced"), ("game", "off")].map(|(k, v)| (k.to_owned(), v.to_owned())).into();
        let power = words(&["power", "profile", "performance"]);
        assert_eq!(changes(&p, &now), [power.clone()]);
        // Leaving the game mode would undo the others.
        now.insert("game".into(), "on".into());
        assert_eq!(changes(&p, &now), [words(&["game", "off"]), words(&["notify", "dnd", "on"]), power]);
    }

    /// What it says it takes is what it takes, while one is edited and with
    /// one just deleted too, whether the last row is full or not.
    #[test]
    fn it_is_as_big_as_what_it_has() {
        use crate::ui::scale::{viewing, Scale};
        let screen = Screen { width: 1920, height: 1200 };
        for scale in [1.0, 1.25, 4.0 / 3.0, 1.5, 1.6] {
            viewing(Scale::output(scale), || {
                let mut st = super::super::super::ShellApp::new().st;
                st.notch.pop_presets.book.presets = presets::factory();
                for n in [4, 3] {
                    st.notch.pop_presets.book.presets.truncate(n);
                    for (edit, gone) in [(false, false), (true, false), (false, true)] {
                        let one = || Some(("night".to_owned(), "Noche".to_owned()));
                        (st.notch.pop_presets.edit, st.notch.pop_presets.gone) = (one().filter(|_| edit), one().filter(|_| gone));
                        let (w, h) = size(&st, screen);
                        let own = ui::size_of(&view(&st, screen), w, 4096.0);
                        assert!((own.0 - w).abs() < 0.5 && (own.1 - h).abs() < 0.5, "{own:?} in {w}x{h} at {scale:.2}: {n} {edit} {gone}");
                    }
                }
            });
        }
    }
}
