//! Pieces shared by the popups of this style (calendar,
//! launcher, power menu, OSD, lists...). Built only from `tokens` and
//! `widgets`: no colors, radii or shadows of their own.

use serde_json::Value;

use super::super::Msg;
use super::tokens as t;
use super::widgets as w;
use crate::ui::{self, Align, Color, Edges, Element, FontWeight, Radius, Style};

// ---------------------------------------------------------------- data

pub fn vstr<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

pub fn vnum(v: &Value, k: &str) -> f64 {
    v[k].as_f64().unwrap_or(0.0)
}

pub fn vbool(v: &Value, k: &str) -> bool {
    v[k].as_bool().unwrap_or(false)
}

pub fn items(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

pub fn run(args: &[&str]) -> Msg {
    Msg::Run(args.iter().map(|s| (*s).to_owned()).collect())
}

// ---------------------------------------------------------------- surfaces

/// Space between the blocks of a panel (4/8 grid).
pub const GAP: f32 = 16.0;
/// Radius of the rows, strips and fields inside a panel: the panel's 24
/// minus a padding of 4 (concentric with the 20 of the segmented control).
pub const ROW_RADIUS: f32 = 16.0;
pub const STRIP_RADIUS: f32 = 20.0;

/// A popup card: `width` wide, 24 px padding and radius, blocks 16 apart.
pub fn panel(children: Vec<Element<Msg>>, width: f32) -> Element<Msg> {
    w::card(ui::column(children).spacing(GAP), Edges::all(t::PANEL_PAD), 0.0).with(|s| s.width = Some(width))
}

/// Header of a panel: icon, title and whatever goes at the end.
pub fn header(glyph: &str, title: &str, trailing: Vec<Element<Msg>>) -> Element<Msg> {
    let mut children = vec![
        w::icon(glyph, t::ICON).with(|s| s.margin.right = 12.0),
        w::label(title, t::TITLE, FontWeight::Medium),
        ui::spacer().expand(true),
    ];
    children.extend(trailing);
    ui::row(children).with(|s| s.min_height = Some(40.0))
}

/// A row on the surface color (like the 12a's footer of quick settings).
pub fn strip(children: Vec<Element<Msg>>) -> Element<Msg> {
    ui::row(children).spacing(12.0).with(|s| {
        s.background = Some(t::surface());
        s.radius = Radius::all(STRIP_RADIUS);
        s.padding = Edges::vh(10.0, 16.0);
        s.min_height = Some(44.0);
    })
}

/// Icon and text side by side, in the color of the text around them.
pub fn icon_text(glyph: &str, text: impl Into<String>, size: f32) -> Element<Msg> {
    ui::row(vec![
        w::icon(glyph, t::ICON_SMALL).valign(Align::Center).with(|s| s.margin.right = 6.0),
        w::label(text, size, FontWeight::Normal).valign(Align::Center),
    ])
}

/// Secondary text (text2).
pub fn dim(e: Element<Msg>) -> Element<Msg> {
    e.with(|s| s.color = Some(t::text2()))
}

/// A search field on the surface: magnifier and the input, no placeholder.
pub fn search(key: &'static str, value: &str) -> Element<Msg> {
    let input = ui::input(key, value, "", move |s| Msg::Input(key, s), Some(Msg::Submit(key)))
        .with(|s| {
            s.font_size = Some(t::BODY_L);
            s.padding = Edges::vh(0.0, 0.0);
        })
        .valign(Align::Center)
        .expand(true);
    ui::row(vec![
        dim(w::icon(MAGNIFIER, t::ICON)).valign(Align::Center).with(|s| s.margin.right = 12.0),
        input,
    ])
    .with(|s| {
        s.height = Some(48.0);
        s.radius = Radius::all(24.0);
        s.padding = Edges::vh(0.0, 16.0);
        s.background = Some(t::surface());
    })
}

/// Hover and press of a row with no fill of its own.
pub fn row_states(e: Element<Msg>) -> Element<Msg> {
    w::flat_states(e)
}

/// The keyboard selection of a list: an accent-soft box behind the rows
/// (named, so it slides from row to row like in the other styles).
pub fn selection_style() -> Style {
    Style { radius: Radius::all(ROW_RADIUS), background: Some(t::accent_soft()), ..Style::new() }
}

/// `selection_style`'s box at row `slot` of a list (pitch, top inset and
/// height of its rows), with the bar's 3×16 accent mark inside its start
/// edge: the row Enter opens is found at a glance, light theme included.
pub fn list_selection(name: &str, slot: usize, pitch: f32, y0: f32, h: f32) -> Element<Msg> {
    let mut b = super::super::tools::slider(name, slot, pitch, y0, h, selection_style());
    if let ui::Kind::Box { children, .. } = &mut b.kind {
        children.push(w::open_mark(true).valign(Align::Center).with(|s| s.margin.left = 6.0));
    }
    b
}

/// On the selection box a row's own hover would cover it.
pub fn on_selection(mut e: Element<Msg>, on: bool) -> Element<Msg> {
    if on {
        if let Some(h) = e.hover.as_mut() {
            h.background = Some(Color::TRANSPARENT);
        }
    }
    e
}

/// A pill button with text (and an optional icon): accent when `primary`,
/// surface otherwise.
pub fn pill_button(key: impl Into<ui::Key>, glyph: Option<&str>, text: &str, primary: bool, msg: Msg) -> Element<Msg> {
    let (fill, ink) = if primary { (t::accent(), t::on_accent()) } else { (t::surface(), t::text()) };
    let mut children = Vec::new();
    if let Some(g) = glyph {
        children.push(w::icon(g, t::ICON_SMALL).valign(Align::Center).with(|s| s.margin.right = 8.0));
    }
    children.push(w::label(text, t::BODY, FontWeight::Medium).valign(Align::Center));
    let b = ui::row(children)
        .with(|s| {
            s.height = Some(40.0);
            s.padding = Edges::vh(0.0, 20.0);
            s.radius = Radius::all(20.0);
            s.background = Some(fill);
            s.color = Some(ink);
        })
        .on_click(msg)
        .key(key);
    let over = t::text();
    b.hover(Style { background: Some(fill.mix(over, 0.90)), ..Style::new() })
        .pressed(Style { background: Some(fill.mix(over, 0.80)), ..Style::new() })
}

/// Centered dialog over the whole monitor; a click outside closes it.
pub fn dialog(name: &'static str, panel: Element<Msg>) -> Element<Msg> {
    ui::overlay(vec![
        ui::spacer().on_click(Msg::Close(name)),
        panel.halign(Align::Center).valign(Align::Center),
    ])
}

/// A collection with nothing in it at all: its icon and the state in a
/// few words, with 24 px around (the card shrinks to it).
pub fn empty_state(glyph: &str, text: &str) -> Element<Msg> {
    ui::column(vec![
        dim(w::icon(glyph, 40.0)).halign(Align::Center),
        dim(w::label(text, t::BODY, FontWeight::Normal)).halign(Align::Center),
    ])
    .spacing(12.0)
    .with(|s| s.padding = Edges::all(24.0))
}

/// `pill_button` that does nothing yet: dim, without hover or press.
pub fn disabled(mut b: Element<Msg>) -> Element<Msg> {
    b.on_click = None;
    b.hover = None;
    b.pressed = None;
    b.with(|s| s.opacity = 0.4)
}

/// Empty state of a list: just its icon, big and dim (no text).
pub fn empty(glyph: &str) -> Element<Msg> {
    dim(w::icon(glyph, 40.0)).halign(Align::Center).valign(Align::Center).expand(true)
}

// ---------------------------------------------------------------- glyphs

// Phosphor regular (names from the font's ligatures).
pub const CARET_LEFT: &str = "\u{e138}";
pub const CARET_RIGHT: &str = "\u{e13a}";
pub const CARET_UP: &str = "\u{e13c}";
pub const CARET_DOWN: &str = "\u{e136}";
pub const MAGNIFIER: &str = "\u{e30c}";
pub const CHECK: &str = "\u{e182}";
pub const PLUS: &str = "\u{e3d4}";
pub const MINUS: &str = "\u{e32a}";
pub const ARROW_CLOCKWISE: &str = "\u{e036}";
pub const ARROW_LEFT: &str = "\u{e058}";
pub const SIGN_OUT: &str = "\u{e42a}";
pub const MOON: &str = "\u{e330}";
pub const MOON_STARS: &str = "\u{e58e}";
pub const PUSH_PIN: &str = "\u{e3e2}";
pub const PUSH_PIN_SLASH: &str = "\u{e3e4}";
pub const COPY: &str = "\u{e1ca}";
pub const KEYBOARD: &str = "\u{e2d8}";
pub const GLOBE: &str = "\u{e288}";
pub const HEADPHONES: &str = "\u{e2a6}";
pub const SPEAKER_HIFI: &str = "\u{ea08}";
pub const MICROPHONE: &str = "\u{e326}";
pub const BLUETOOTH_CONNECTED: &str = "\u{e0dc}";
pub const LOCK_SIMPLE: &str = "\u{e308}";
pub const CPU: &str = "\u{e610}";
pub const MEMORY: &str = "\u{e9c4}";
pub const HARD_DRIVES: &str = "\u{e2a0}";
pub const THERMOMETER: &str = "\u{e5c6}";
pub const FAN: &str = "\u{e9f2}";
pub const GAUGE: &str = "\u{e628}";
pub const LEAF: &str = "\u{e2da}";
pub const SCALES: &str = "\u{e750}";
pub const ROCKET: &str = "\u{e3fc}";
pub const CLOCK: &str = "\u{e19a}";
pub const CAMERA: &str = "\u{e10e}";
pub const RECORD: &str = "\u{e3ee}";
pub const PALETTE: &str = "\u{e6c8}";
pub const TEXT_T: &str = "\u{e48a}";
pub const LINK: &str = "\u{e2e2}";
pub const IMAGES: &str = "\u{e836}";
pub const IMAGE_SQUARE: &str = "\u{e2cc}";
pub const DESKTOP: &str = "\u{e560}";
pub const FRAME_CORNERS: &str = "\u{e626}";
pub const ARROWS_OUT: &str = "\u{e0a2}";
pub const EYE: &str = "\u{e220}";
pub const EYE_SLASH: &str = "\u{e224}";
pub const APP_WINDOW: &str = "\u{e5da}";
pub const BATTERY_FULL: &str = "\u{e0c0}";
pub const SHUFFLE: &str = "\u{e422}";
pub const REPEAT: &str = "\u{e3f6}";
pub const SUN_DIM: &str = "\u{e474}";
pub const WARNING: &str = "\u{e4e0}";
pub const KEY: &str = "\u{e2d6}";
pub const INFO: &str = "\u{e2ce}";
pub const PLUGS: &str = "\u{eb56}";
pub const WIFI_NONE: &str = "\u{e4f0}";
pub const CLIPBOARD_TEXT: &str = "\u{e198}";
pub const RADIO: &str = "\u{eb08}";

// ---------------------------------------------------------------- choice lists

pub const CHOICE_H: f32 = 44.0;
pub const CHOICE_GAP: f32 = 2.0;

/// Rows to pick one from; the one in use sits on an accent-soft box named
/// `name`, so it slides to the new one (like the other styles).
pub fn choices(name: &str, active: Option<usize>, rows: Vec<Element<Msg>>) -> Element<Msg> {
    let under = active.map(|i| {
        super::super::tools::slider(name, i, CHOICE_H + 2.0 * CHOICE_GAP, CHOICE_GAP, CHOICE_H, selection_style())
    });
    ui::overlay(under.into_iter().chain([ui::column(rows)]).collect())
}

/// One row of `choices`: icon or mark, text, the check when in use.
pub fn choice(cells: Vec<Element<Msg>>, msg: Msg, active: bool, name: String) -> Element<Msg> {
    choice_at(cells, msg, active, active, name)
}

/// `choice` whose row may not be the one under the selection (`selected`:
/// a list the arrow keys move through, the check stays on `active`).
pub fn choice_at(cells: Vec<Element<Msg>>, msg: Msg, active: bool, selected: bool, name: String) -> Element<Msg> {
    let mut cells = cells;
    cells.push(
        w::icon(CHECK, t::ICON_SMALL)
            .valign(Align::Center)
            .with(|s| s.opacity = if active { 1.0 } else { 0.0 }),
    );
    let r = ui::row(cells).spacing(12.0).with(|s| {
        s.height = Some(CHOICE_H);
        s.padding = Edges::vh(0.0, 12.0);
        s.margin = Edges::vh(CHOICE_GAP, 0.0);
        s.radius = Radius::all(ROW_RADIUS);
    });
    on_selection(row_states(r).on_click(msg), selected).transition(name)
}

/// On = accent pill, off = surface circle, `h` tall (the 12a's rule). For
/// `strip`s: the circle is the second surface so it shows on the first.
pub fn switch(key: impl Into<ui::Key>, glyph: &str, on: bool, h: f32, msg: Option<Msg>) -> Element<Msg> {
    let key = key.into();
    let (fill, ink) = if on { (t::accent(), t::on_accent()) } else { (t::surface2(), t::text()) };
    let e = ui::row(vec![w::icon(glyph, t::ICON_SMALL).expand(true)])
        .with(|s| {
            s.width = Some(if on { h * 1.6 } else { h });
            s.height = Some(h);
            s.radius = Radius::all(h / 2.0);
            s.background = Some(fill);
            s.color = Some(ink);
        })
        .valign(Align::Center)
        .transition(format!("{key}-pill"))
        .key(key);
    match msg {
        Some(m) => e.on_click(m),
        None => e,
    }
}
