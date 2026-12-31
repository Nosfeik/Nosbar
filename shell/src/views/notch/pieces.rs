//! The pieces of the floating menus: everything that hangs from the bar is made
//! of these, so all of it is one family and all of it is easy to click.
//!
//! **What is clicked** is never under `size::LEAST`, and what is used most is
//! `size::MAIN`: no function here takes a smaller one. Between two there is
//! `size::BETWEEN`, or they are cells of one box (`joined`).
//!
//! **What a color says** is `Is`, and only it reaches for the accent:
//! the full accent is the chosen one among several, a soft one is something
//! that is on, and a soft box with the ghost is where you are in a list.
//!
//! `kit` stays for what is not a menu (Ajustes, the editors, the dock) and for
//! text, glyphs and folds. Sizes and colors a surface needs are here: it does
//! not write its own.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use super::super::Msg;
use super::kit as k;
use super::widgets::draw;
use crate::settings as cfg;
use crate::theme::{self, laid, tone};
use crate::ui::{self, Align, Color, Edges, Element, Fill, Font, FontWeight, Nav, Pointer, Radius, Shadow, Side, Style};

pub use super::hold::Hold;
pub use super::widgets::draw::Face;

// ---------------------------------------------------------------- sizes

/// Every size of the menus, in logical px. Drawn at 1.25 in the design: 48 are
/// 60 there.
pub mod size {
    /// The least of anything that is clicked: rows of the small menus, the
    /// tray, the keys of a grid.
    pub const LEAST: f32 = 45.0;
    /// What is used most: buttons, tabs, strips, sliders, rows.
    pub const MAIN: f32 = 48.0;
    /// A tile, or a row with its switch.
    pub const TILE: f32 = 51.0;
    /// A notice: its buttons and `NOTICE_PAD` over and under them.
    pub const NOTICE: f32 = MAIN + 2.0 * NOTICE_PAD;
    pub const NOTICE_PAD: f32 = 3.0;

    /// Between two things that are clicked.
    pub const BETWEEN: f32 = 6.0;
    /// Between the cells of one box.
    pub const SEAM: f32 = 3.0;
    /// Between two cards, and between the parts of a window.
    pub const GAP: f32 = 8.0;
    /// Between the rows of a list.
    pub const ROWS: f32 = 3.0;
    /// From the border of a window to what is in it.
    pub const AIR: f32 = 10.0;
    /// What a card has around what is in it: of a list, and of controls.
    pub const CARD_AIR: f32 = 10.0;
    pub const CARD_ROOMY: f32 = 13.0;
    /// The border of a window.
    pub const LINE: f32 = 2.0;

    /// Corners: of a window, of a card, of a box that is clicked, of a tab or
    /// a cell, and of the side of a cell that is joined to another.
    pub const WINDOW_R: f32 = 24.0;
    pub const CARD_R: f32 = 16.0;
    pub const BOX_R: f32 = 13.0;
    pub const CELL_R: f32 = 11.0;
    pub const SEAM_R: f32 = 4.0;
    /// The curve that joins a window to the bar.
    pub const JOINT: f32 = 16.0;

    /// The glyph of a button, the one before its name, the one of a tile or a
    /// strip, and the one at the start of a row.
    pub const ICON: f32 = 21.0;
    pub const NAMED_ICON: f32 = 20.0;
    pub const TILE_ICON: f32 = 22.0;
    pub const ROW_ICON: f32 = 20.0;
    /// The ghost of where you are, and what it has at each side in a row.
    pub const GHOST: f32 = 21.0;
    pub const CHANNEL: f32 = 11.0;
    /// The face of a notice, and its corners; with room, and its corners.
    pub const FACE: f32 = 38.0;
    pub const FACE_R: f32 = 10.0;
    pub const FACE_ROOMY: f32 = 42.0;

    /// Letters: the title of a card and how many there are, the title of a
    /// notice (with room) and what it says, the name of a control, and the
    /// small ones (the second line of a row, when, the name of some rows).
    pub const TITLE: f32 = 22.0;
    pub const COUNT: f32 = 18.0;
    pub const NOTE: f32 = 18.0;
    pub const NOTE_ROOMY: f32 = 19.0;
    pub const SAYS: f32 = 16.0;
    pub const NAME: f32 = 15.0;
    pub const SMALL: f32 = 14.0;

    /// At the sides of a name in a button, and at the ends of a row or a tile.
    pub const SIDES: f32 = 11.0;
    pub const ALONE: f32 = 14.0;
    pub const ENDS: f32 = 13.0;

    /// Nothing that is clicked is under 45, and what matters is 48 or more.
    const _: () = assert!(LEAST >= 45.0 && MAIN >= 48.0 && TILE >= MAIN && NOTICE >= MAIN);
}

/// The `min_width` of a box `wide` with `side` at each side: the engine counts it
/// without its padding.
fn least(wide: f32, side: f32) -> Option<f32> {
    Some(wide - 2.0 * side)
}

/// `v` on whole pixels of the screen, and at least one: a line, or the edge
/// around a knob.
fn thin(v: f32) -> f32 {
    let f = ui::scale::global().factor();
    (v * f).round().max(1.0) / f
}

// ---------------------------------------------------------------- colors

/// Over `common`: a button under the pointer, the main one of some, what a
/// slider has done.
pub fn raised() -> Color {
    theme::notch_raised()
}
/// A row, or a notice, under the pointer: half way from its card to a button.
pub fn row_over() -> Color {
    if theme::is_glass() { k::half(k::common()) } else { k::common().mix(k::pane(), 0.5) }
}
/// What a slider has done, over its box, where it is told from it.
fn done() -> Color {
    theme::notch_done()
}
/// Secondary text of the menus, on `bg`, a card or a button.
pub fn dim() -> Color {
    tone(|t| t.dim)
}
/// The same on `raised`, and the glyphs that say less than the rest (a ×, a
/// caret, the ones of a slider) wherever they are.
pub fn dim_raised() -> Color {
    tone(|t| t.dim_raised)
}
/// `dim_raised` for words: on light glass a bit more of an ink, or they get a glow around to be read.
pub fn dim_words() -> Color {
    if theme::is_glass() && theme::is_light() { dim_raised().mix(k::text(), 0.6) } else { dim_raised() }
}
/// The dots of a slider, the bar of a scroll: never text.
pub fn dots() -> Color {
    tone(|t| t.dots)
}
/// What an action that ends or deletes something says (`ending`).
pub fn danger() -> Color {
    tone(|t| t.danger)
}
/// Something that is on, and the same under the pointer: as much of the accent
/// over the card as it takes (`palette::soft_accent`).
pub fn on_soft() -> (Color, Color) {
    let (soft, over, _) = on();
    (soft, over)
}
/// The accent as a glyph on either of `on_soft`.
pub fn on_ink() -> Color {
    on().2
}
/// The ink of a glyph in a control that is on (`Is::On`): on glass it is on the accent itself.
pub fn on_glyph() -> Color {
    if theme::is_glass() { k::on_accent() } else { on_ink() }
}
fn on() -> (Color, Color, Color) {
    thread_local! {
        static LAST: std::cell::Cell<Option<([Color; 5], (Color, Color, Color))>> = const { std::cell::Cell::new(None) };
    }
    let glass = theme::is_glass();
    // Of glass, the looks of its veils: what is read is checked on them.
    let of = if glass { [k::accent(), tone(|t| t.pane), tone(|t| t.common), tone(|t| t.raised), k::text()] } else { [k::accent(), k::pane(), k::common(), raised(), k::text()] };
    // A veil and the color it looks like are never the same, so neither are both keys.
    if let Some((_, c)) = LAST.get().filter(|(was, _)| *was == of) {
        return c;
    }
    let c = if glass {
        theme::soft_veils(of[0], of[1], [of[2], of[3]], of[4])
    } else {
        let (soft, over) = theme::soft_accent_for(of[0], of[1], of[2], of[3], of[4]);
        (soft, over, theme::notch_ink_on(over))
    };
    LAST.set(Some((of, c)));
    c
}

/// What a control sits on: that says what it looks like when nothing happens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    /// The black of the window: tabs, strips, what is over a list.
    Window,
    /// A card.
    Card,
}

impl Over {
    pub fn base(self) -> Color {
        match self {
            Self::Window => k::pane(),
            Self::Card => k::common(),
        }
    }
}

/// What the color of a control says. The numbers are how much of it shows,
/// 0..=1, while it changes: `Is::on`, `Is::chosen` and `Is::here` glide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Is {
    /// It is there to be pressed.
    Plain,
    /// The main one of some (pause, apply). Not in the accent: it is not a
    /// choice.
    Main,
    /// Something that is on: soft accent. Many can be at once.
    On(f32),
    /// The chosen one among several, which leaves the others: full accent.
    Chosen(f32),
    /// Where you are in a list or a strip: a soft box, and the ghost. In a list
    /// that has it every row is this, 0.0 the others: they keep its place, and
    /// nothing moves over.
    Here(f32),
    /// Not now: only its outline, and nothing to press.
    Unable,
}

impl Is {
    /// `key` is its glide (`"<window>/<what>"`).
    pub fn on(key: &str, on: bool) -> Self {
        Self::On(k::lit(key, on))
    }
    pub fn chosen(key: &str, chosen: bool) -> Self {
        Self::Chosen(k::lit(key, chosen))
    }
    pub fn here(key: &str, here: bool) -> Self {
        Self::Here(k::lit(key, here))
    }

    /// It has a fill of its own now: what is beside it in its box takes it too
    /// (`joined`).
    pub fn filled(self) -> bool {
        matches!(self, Self::Main) || matches!(self, Self::On(t) | Self::Chosen(t) | Self::Here(t) if t > 0.0)
    }

    /// Its fill at rest, under the pointer and pressed. `bare`: a row, which has
    /// no box of its own.
    fn fills(self, over: Over, bare: bool) -> [Color; 3] {
        let base = if bare { Color::TRANSPARENT } else { over.base() };
        // On the window what a control says goes over the card it is, or in glass it would
        // be lighter there than on a card and its letters would not read.
        let on = |c: Color| if over == Over::Window && !bare { laid(c, base) } else { c };
        let (raised, soft) = (on(raised()), on_soft());
        let soft = (on(soft.0), on(soft.1));
        let to = |c: Color, t: f32| if base.a == 0 { c.alpha(t * f32::from(c.a) / 255.0) } else { c.mix(base, t) };
        let hover = match (bare, over) {
            (false, _) => raised,
            (true, Over::Window) => k::row_over(),
            (true, Over::Card) => row_over(),
        };
        let here = if bare || over == Over::Window { on(k::common()) } else { raised };
        match self {
            Self::Plain => [base, hover, base],
            Self::Main => [raised, main_over(raised), raised],
            Self::On(t) if t >= 0.5 => [to(soft.0, t), soft.1, soft.0],
            Self::Chosen(t) if t >= 0.5 => [to(k::accent(), t), k::accent().mix(k::text(), 0.86), k::accent().mix(k::bg(), 0.86)],
            Self::Here(t) if t >= 0.5 => [to(here, t), here, here],
            Self::On(t) => [to(soft.0, t), hover, base],
            Self::Chosen(t) => [to(k::accent(), t), hover, base],
            Self::Here(t) => [to(here, t), hover, here],
            Self::Unable => [Color::TRANSPARENT; 3],
        }
    }
    /// What `c`, one of its fills, is made of.
    fn made(self, c: Color, over: Over, bare: bool) -> Fill {
        match self {
            // On its way it is only its color: there is no half of a drop.
            Self::Chosen(t) if t >= 1.0 || c.a == 255 && t >= 0.5 => k::geled(c),
            _ if c.a > 0 && !bare && over == Over::Window && c == over.base() => k::well(),
            _ => c.into(),
        }
    }
    /// `fills` on glass: a veil, and the accent as far as it has gone. A row has none until
    /// something is said of it, and the chosen one has more of the veil: the accent is of what is
    /// on.
    fn glass(self, bare: bool) -> [Fill; 3] {
        let of = |c: Color, t: f32| if bare { Fill::film(c, t) } else { Fill::drop(c, t) };
        let (none, dye) = (Color::TRANSPARENT, theme::notch_gel());
        let rest = if bare { none.into() } else { of(none, 1.0) };
        match self {
            Self::Plain => [rest, of(none, 1.0), of(none, 1.0)],
            Self::Main => [of(k::main(), 1.0); 3],
            Self::Chosen(t) if t > 0.0 => if bare { [of(k::thick(), t); 3] } else { [Fill::pill(k::thick().mix(k::common(), t)); 3] },
            // As it goes on it is its dye that comes, and the pointer adds nothing to it.
            Self::On(t) if t > 0.0 => [of(dye, t); 3],
            Self::On(_) | Self::Chosen(_) => [rest, of(none, 1.0), of(none, 1.0)],
            Self::Here(t) if bare => [if t > 0.0 { of(k::thick(), t) } else { rest }, of(k::thick(), 1.0), of(k::thick(), 1.0)],
            Self::Here(t) => [of(k::thick(), t); 3],
            Self::Unable => [of(none, 1.0); 3],
        }
    }
    /// The color of what it says.
    fn ink(self, s: &mut Style) {
        match self {
            Self::Unable if theme::is_glass() => (s.color, s.opacity) = (Some(k::text()), s.opacity * 0.5),
            Self::Chosen(_) if theme::is_glass() => s.color = Some(k::text()),
            Self::On(t) if theme::is_glass() => k::inked(s, k::text(), t),
            Self::Chosen(t) => k::inked(s, k::text(), t),
            Self::Unable => (s.color, s.raw_color) = (Some(if theme::contrasted() { k::text3() } else { dim() }), true),
            _ => s.color = Some(k::text()),
        }
    }
    /// The color of its glyph, if it is not the one of what it says.
    fn tint(self) -> Option<Color> {
        match self {
            Self::On(t) if t > 0.0 && !theme::is_glass() => Some(on_ink().mix(k::text(), t)),
            _ => None,
        }
    }
    fn able(self) -> bool {
        self != Self::Unable
    }
}

/// The main one of some under the pointer. As light as it gets while what it says reads.
fn main_over(raised: Color) -> Color {
    if theme::is_glass() { raised } else { raised.mix(k::text(), 0.94) }
}

/// An edge drawn inside of a box, which takes no room.
fn rim(color: Color) -> Shadow {
    Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: thin(1.5), color, inset: true }
}

/// With more contrast each of `Is` has a shape of its own too: what can be
/// pressed has a thin edge, what is on a thick one in the accent, where you are
/// a thick one in the color of the text, the chosen one is a full box without
/// any, and what can't be used is an edge with nothing in it.
fn edged(is: Is, bare: bool) -> Option<Shadow> {
    let thick = |color| Shadow { spread: thin(2.5), ..rim(color) };
    match is {
        _ if !theme::contrasted() => None,
        Is::On(t) if t >= 0.5 => Some(thick(on_ink())),
        Is::Here(t) if t >= 0.5 => Some(thick(k::text())),
        Is::Chosen(t) if t >= 0.5 => None,
        Is::Plain | Is::On(_) | Is::Here(_) | Is::Chosen(_) if bare => None,
        _ => Some(rim(k::line())),
    }
}

/// The box of a control with what `is` says, and its click.
fn dressed(e: Element<Msg>, over: Over, is: Is, bare: bool, msg: Msg) -> Element<Msg> {
    if theme::is_glass() {
        let [rest, hover, pressed] = is.glass(bare);
        let e = e.with(|s| {
            s.fill(rest);
            // (The dye of a row comes all over it at once, and does not spread: it is there later,
            // when the two inks read as well as each other.)
            match is {
                Is::On(t) if bare => Is::On(t - 0.13),
                _ => is,
            }
            .ink(s);
        });
        let fill = |f: Fill| { let mut s = Style::new(); s.fill(f); s };
        return if is.able() { e.hover(fill(hover)).pressed(fill(pressed)).on_click(msg) } else { e };
    }
    let [rest, hover, pressed] = is.fills(over, bare);
    let e = e.with(|s| {
        s.fill(is.made(rest, over, bare));
        is.ink(s);
        if !is.able() {
            s.shadows = vec![rim(over.base())];
        }
        if let Some(edge) = edged(is, bare) {
            s.shadows = vec![edge];
        }
    });
    if !is.able() {
        return e;
    }
    let fill = |c: Color| { let mut s = Style::new(); s.fill(is.made(c, over, bare)); s };
    let hover = if bare { fill(hover) } else { k::under_pointer(is.made(hover, over, bare)) };
    e.hover(hover).pressed(fill(pressed)).on_click(msg)
}

/// `e` in that color, if any: as it is, without the correction the light theme
/// makes to text (they already read where they go), or the ghost of a row would
/// be of another accent than the one of a slider.
fn tinted(e: Element<Msg>, c: impl Into<Option<Color>>) -> Element<Msg> {
    let c = c.into();
    e.with(|s| {
        if c.is_some() {
            (s.color, s.raw_color) = (c, true);
        }
    })
}

fn name(t: &str) -> Element<Msg> {
    k::label(t, size::NAME, FontWeight::Bold).valign(Align::Center)
}

/// The ghost of where you are, `size` big: painted as the one of a slider,
/// since the letter of the font has air around it.
pub fn ghost(size: f32) -> Element<Msg> {
    let c = k::accent_ink();
    ui::canvas(draw::gen(("ghost", c)), move |w, h| draw::alone(w, h, c)).expand(false).halign(Align::Center).valign(Align::Center).with(|s| {
        (s.width, s.height) = (Some(size), Some(size));
        (s.color, s.raw_color) = (Some(c), true);
    })
}

/// The place of the ghost at the start of a row, with as much as `t` of it.
fn channel(t: f32) -> Element<Msg> {
    let ghost = (t > 0.0).then(|| ghost(size::GHOST).with(|s| s.opacity = t * t));
    ui::row(ghost.into_iter().collect()).with(|s| {
        s.width = Some(size::GHOST);
        // The rest of the row starts as far from it as it does from the edge.
        s.margin.right = size::CHANNEL - size::AIR;
    })
}

// ---------------------------------------------------------------- surfaces

/// From the border of a window to what is in it: with the border it is on
/// whole pixels, and so is what it holds.
fn inside() -> f32 {
    let scale = ui::scale::global();
    (scale.px(size::AIR + size::LINE) - scale.px(size::LINE)) / scale.factor()
}

/// What `window` has around its content, border and all: what is added to the
/// size of a page to get the one of its window.
pub fn around(from: Option<Side>) -> Edges {
    let scale = ui::scale::global();
    let (free, joined) = (scale.px(size::AIR + size::LINE) / scale.factor(), inside());
    let of = |s: Side| if from == Some(s) { joined } else { free };
    Edges { top: of(Side::Top), right: of(Side::Right), bottom: of(Side::Bottom), left: of(Side::Left) }
}

/// The window of a menu: black, a border on its free sides, round corners, and
/// `children` one under the other with `size::GAP`. `from`: the edge it hangs
/// from (the bar's, or the screen's), where it has no border and curves into
/// it; None for one that floats. Its size is the content's and `around`.
pub fn window(from: Option<Side>, children: Vec<Element<Msg>>) -> Element<Msg> {
    let air = inside();
    let line = |s: Side| if from == Some(s) { 0.0 } else { size::LINE };
    let round = |a: Side, b: Side| if from == Some(a) || from == Some(b) { 0.0 } else { size::WINDOW_R };
    ui::column(children).spacing(size::GAP).with(|s| {
        s.fill(k::surface());
        s.border_width = size::LINE;
        s.border_sides = from.map(|_| Edges { top: line(Side::Top), right: line(Side::Right), bottom: line(Side::Bottom), left: line(Side::Left) });
        s.border_color = Some(k::line());
        s.radius = Radius {
            tl: round(Side::Top, Side::Left),
            tr: round(Side::Top, Side::Right),
            br: round(Side::Bottom, Side::Right),
            bl: round(Side::Bottom, Side::Left),
        };
        s.joint = if from.is_some() { size::JOINT } else { 0.0 };
        s.shadows = if from.is_some() { super::contour::of_bar() } else { k::shadows() };
        s.padding = Edges::all(air);
        s.color = Some(k::text());
        s.font = Some(Font::Condensed);
        s.font_size = Some(size::NAME);
    })
}

/// A card of a window: `children` one under the other, `gap` apart
/// (`size::GAP`, `BETWEEN` for controls, `ROWS` for a list), with `air` around
/// them (`size::CARD_AIR`, `CARD_ROOMY`).
pub fn card(air: f32, gap: f32, children: Vec<Element<Msg>>) -> Element<Msg> {
    ui::column(children).spacing(gap).with(|s| {
        s.fill(k::well());
        s.radius = Radius::all(size::CARD_R);
        s.padding = Edges::all(air);
    })
}

/// The first row of a card: its title, how many there are of it, if that says
/// something, and its buttons at the end (`button`, `named`).
pub fn heading(title: &str, count: Option<usize>, buttons: Vec<Element<Msg>>) -> Element<Msg> {
    let mut parts = vec![k::label(title, size::TITLE, FontWeight::Bold).valign(Align::Center)];
    if let Some(n) = count {
        // On the line of the title.
        parts.push(dimmed(k::label(n.to_string(), size::COUNT, FontWeight::Bold)).valign(Align::Center).with(|s| s.margin.top = 3.0));
    }
    let parts = ui::row(parts).spacing(10.0).expand(true).with(|s| s.padding.left = 10.0);
    ui::row(vec![parts, ui::row(buttons).spacing(size::BETWEEN)]).spacing(size::BETWEEN).with(|s| s.height = Some(size::MAIN))
}

/// The name of a group of rows.
pub fn section(title: &str) -> Element<Msg> {
    dimmed(k::label(title, size::SMALL, FontWeight::Bold)).with(|s| s.padding = Edges { top: 5.0, bottom: 2.0, left: size::ENDS, ..Edges::ZERO })
}

/// Something that is only read, beside its name: no box, so nobody presses it.
/// Between two of them, `FACTS`.
pub fn fact(what: &str, value: &str) -> Element<Msg> {
    let what = dimmed(k::label(what, size::NAME, FontWeight::Normal));
    ui::row(vec![what.valign(Align::Center), name(value)]).spacing(8.0)
}
pub const FACTS: f32 = 29.0;

/// Text, or a glyph, that is secondary.
pub fn dimmed(e: Element<Msg>) -> Element<Msg> {
    tinted(e, dim())
}

// ---------------------------------------------------------------- buttons

/// A button that is only a glyph: a square of `size::MAIN`. Wider with
/// `.with(|s| s.width = …)` (the main one of a player), or in a grid of equal
/// parts. It needs its `.tooltip`.
pub fn button(over: Over, is: Is, icon: &str, msg: Msg) -> Element<Msg> {
    faced(over, is, tinted(k::glyph(icon, size::ICON), is.tint()), msg)
}
/// `button` of something that matters less than what is beside it (a ×, the
/// song before, what unfolds): its glyph is a step dimmer.
pub fn lesser(over: Over, icon: &str, msg: Msg) -> Element<Msg> {
    faced(over, Is::Plain, tinted(k::glyph(icon, size::ICON), dim_raised()), msg)
}
/// `button` with a face of its own (a color, a picture).
pub fn faced(over: Over, is: Is, face: Element<Msg>, msg: Msg) -> Element<Msg> {
    let e = ui::row(vec![face.halign(Align::Center).valign(Align::Center).expand(true)]).with(|s| {
        (s.width, s.height) = (Some(size::MAIN), Some(size::MAIN));
        s.radius = Radius::all(size::BOX_R);
    });
    dressed(e, over, is, false, msg)
}

/// A button with its name, and a glyph before it: `size::MAIN` tall, as long as
/// its name, or what its row gives it. Alone in its row it has more at its
/// sides: `.with(|s| s.padding = Edges::vh(0.0, size::ALONE))`.
pub fn named(over: Over, is: Is, icon: Option<&str>, text: &str, msg: Msg) -> Element<Msg> {
    let glyph = icon.map(|i| tinted(k::glyph(i, size::NAMED_ICON), is.tint()));
    let e = ui::row(vec![ui::row(glyph.into_iter().chain([name(text)]).collect()).spacing(8.0).halign(Align::Center).expand(true)]).with(|s| {
        (s.height, s.min_width) = (Some(size::MAIN), least(size::MAIN, size::SIDES));
        s.radius = Radius::all(size::BOX_R);
        s.padding = Edges::vh(0.0, size::SIDES);
    });
    dressed(e, over, is, false, msg)
}

/// A button that ends or deletes something: what it says is of `danger`.
/// On dark glass a red that reads there has so much white in it that it warns nobody: there it is
/// the box that is red.
pub fn ending(e: Element<Msg>) -> Element<Msg> {
    // (On glass the red is under the words, and red words on it would read with a blot.)
    if !theme::is_glass() || e.on_click.is_none() {
        return tinted(e, danger());
    }
    let e = tinted(e, k::text());
    // In the dark a deeper one, and more of it: over a white window what is behind made it so light
    // that its words asked for a shade around them.
    let (red, [much, over, down]) = match theme::is_light() {
        true => (k::alarm(), [0.34, 0.46, 0.40]),
        false => (k::alarm().mix(Color::hex(0x000000), 0.68), [0.68, 0.80, 0.74]),
    };
    let of = |much: f32| {
        let mut s = Style::new();
        s.fill(Fill::drop(red.alpha(much), 1.0));
        s
    };
    e.with(|s| s.fill(Fill::drop(red.alpha(much), 1.0))).hover(of(over)).pressed(of(down))
}

/// How many there are of a group, which it unfolds: `open` is how much it is,
/// 0..=1 (`kit::open`).
pub fn counter(over: Over, n: usize, open: f32, msg: Msg) -> Element<Msg> {
    let face = ui::row(vec![tinted(name(&n.to_string()), dim_words()), k::caret(open)]).spacing(3.0);
    let face = tinted(face, dim_raised());
    let e = faced(over, Is::Plain, face, msg);
    e.with(|s| (s.width, s.min_width, s.padding) = (None, least(54.0, 6.0), Edges::vh(0.0, 6.0)))
}

/// A tile: something that is on or off (`Is::on`), with its name if there is
/// room for it: what it is on, if that has one. It takes the width it is given.
pub fn tile(is: Is, icon: &str, text: Option<&str>, msg: Msg) -> Element<Msg> {
    tile_of(is, k::glyph(icon, size::TILE_ICON), text, msg)
}
/// The ink of `k::inked`, as a color.
fn ink_on(t: f32, base: Color) -> Color {
    let mut s = Style::new();
    k::inked(&mut s, base, t);
    s.color.unwrap_or(base)
}
/// `tile` with a face of its own (the fan of the Wi-Fi): it takes the ink of the
/// tile where it says none.
pub fn tile_of(is: Is, face: Element<Msg>, text: Option<&str>, msg: Msg) -> Element<Msg> {
    let glyph = face;
    let face = match text {
        Some(t) => {
            let ink = match is {
                Is::On(t) if theme::is_glass() => ink_on(t, k::text()),
                _ if is.able() => k::text(),
                _ => dim(),
            };
            ui::row(vec![glyph, tinted(name(t).expand(true), ink)]).spacing(8.0)
        }
        None => ui::row(vec![glyph.expand(true)]),
    };
    let e = face.with(|s| {
        let side = if text.is_some() { size::ENDS } else { 0.0 };
        (s.height, s.min_width) = (Some(size::TILE), least(size::MAIN, side));
        s.radius = Radius::all(size::BOX_R);
        s.padding = Edges::vh(0.0, side);
    });
    let mut e = dressed(e, Over::Card, is, false, msg);
    // The ink of the box is the one of the glyph: it changes with the pointer.
    let ink = |over: bool| match is {
        Is::On(t) if theme::is_glass() => ink_on(t, if over { dim_raised() } else { dim() }),
        Is::On(t) => on_ink().mix(if over { dim_raised() } else { dim() }, t),
        _ if over || is == Is::Main => dim_raised(),
        _ => dim(),
    };
    (e.style.color, e.style.raw_color) = (Some(ink(false)), true);
    if let Some(s) = &mut e.hover {
        (s.color, s.raw_color) = (Some(ink(true)), true);
    }
    e
}

/// The ink on a color to choose. On glass, where it is any of a wallpaper, the one that reads.
pub fn on_swatch(color: Color) -> Color {
    let [white, dark] = [0xffffff, 0x0c0d10].map(Color::hex);
    match theme::is_glass() {
        true if theme::contrast(white, color) >= theme::contrast(dark, color).min(4.5) => white,
        true => dark,
        false => k::on_accent(),
    }
}

/// A color to choose: all of its box is clicked, and the chosen one has a ring.
/// `icon`: what it is, if it is not just a color (the wallpaper's).
pub fn swatch(color: Color, chosen: bool, icon: Option<&str>, msg: Msg) -> Element<Msg> {
    const DISC: f32 = 24.0;
    let (edge, air) = (thin(2.5), thin(3.0));
    let glyph = icon.map(|i| k::glyph(i, 13.0).with(|s| (s.color, s.raw_color) = (Some(on_swatch(color)), true)).expand(true));
    let disc = ui::row(glyph.into_iter().collect()).with(|s| {
        (s.width, s.height) = (Some(DISC), Some(DISC));
        s.radius = Radius::all(DISC / 2.0);
        s.fill(if theme::is_glass() { Fill::gel(color) } else { color.into() });
    });
    let ring = ui::row(vec![disc]).with(|s| {
        s.padding = Edges::all(air);
        s.border_width = edge;
        s.border_color = Some(if chosen { k::text() } else { Color::TRANSPARENT });
        s.radius = Radius::all(DISC / 2.0 + air + edge);
    });
    faced(Over::Card, Is::Plain, ring, msg).with(|s| (s.min_width, s.width, s.radius) = (s.width, None, Radius::all(size::CELL_R)))
}

// ---------------------------------------------------------------- a switch

/// A switch: only its picture, the row around it takes the click. `key` is its
/// glide; `able`: it can be turned now.
pub fn switch(key: &str, on: bool, able: bool) -> Element<Msg> {
    const W: f32 = 45.0;
    const H: f32 = 24.0;
    let (edge, t) = (thin(3.0), k::flip(key, on));
    let (wide, tall) = (ui::whole(W), ui::whole(H));
    let knob = tall - 2.0 * edge;
    let (long, at) = k::knob_at(t, knob, wide - 2.0 * edge);
    let dot = ui::row(vec![]).halign(Align::Start).valign(Align::Center).with(|s| {
        (s.width, s.height) = (Some(long), Some(knob));
        s.radius = Radius::all(knob / 2.0);
        s.margin.left = edge + at;
        s.fill(k::knob(k::on_accent(), tone(|t| t.knob), t));
        s.shadows = k::knob_shade();
    });
    ui::row(vec![dot]).valign(Align::Center).with(|s| {
        (s.width, s.height) = (Some(W), Some(H));
        s.radius = Radius::all(H / 2.0);
        s.fill(k::turned(t, theme::notch_track(false).0));
        // (On glass the row it is in is half there already.)
        s.opacity = if able || theme::is_glass() { 1.0 } else { 0.6 };
    })
}

/// A row that turns something on and off, with its switch at the end: a click
/// anywhere on it does. `tall`: `size::TILE`, or `size::MAIN` in the small
/// menus. `key` is the glide of the switch.
pub fn switched(over: Over, tall: f32, key: &str, text: &str, on: bool, able: bool, msg: Msg) -> Element<Msg> {
    let e = ui::row(vec![name(text).expand(true), switch(key, on, able)]).spacing(10.0).with(|s| {
        s.height = Some(tall.max(size::LEAST));
        s.radius = Radius::all(if over == Over::Window { size::CARD_R } else { size::BOX_R });
        s.padding = Edges { left: size::ENDS + 1.0, right: size::ENDS, ..Edges::ZERO };
    });
    dressed(e, over, if able { Is::Plain } else { Is::Unable }, false, msg)
}

// ---------------------------------------------------------------- one of several

/// One of some that are chosen.
pub struct Cell {
    pub key: String,
    pub icon: Option<&'static str>,
    pub name: String,
    pub msg: Msg,
}

/// Tabs on the black (`Over::Window`) or segments in a card: parts of the same
/// width, with the accent under the chosen one (`sel`), which slides to the
/// next. `text`: with their names; without, the name is the tooltip. `glide`
/// is where the accent is (`"<window>/<what>"`).
pub fn cells(over: Over, glide: &str, sel: Option<usize>, text: bool, all: Vec<Cell>) -> Element<Msg> {
    cells_of(over, glide, sel, text, size::MAIN, all)
}
/// `cells` that are `tall`.
pub fn cells_of(over: Over, glide: &str, sel: Option<usize>, text: bool, tall: f32, all: Vec<Cell>) -> Element<Msg> {
    let one = |c: Cell| {
        let shows = text || c.icon.is_none();
        let parts = c.icon.map(|i| k::glyph(i, size::ICON)).into_iter().chain(shows.then(|| name(&c.name))).collect();
        let e = ui::row(vec![ui::row(parts).spacing(8.0).halign(Align::Center).expand(true)]).key(c.key).on_click(c.msg);
        let side = if shows { 6.0 } else { 0.0 };
        let e = e.with(|s| (s.min_width, s.padding) = (least(size::LEAST, side), Edges::vh(0.0, side)));
        if shows { e } else { e.tooltip(c.name) }
    };
    segments(over, glide, sel, (tall, size::BETWEEN), all.into_iter().map(one).collect())
}
/// `cells` with faces of their own, `tall` and so far apart. One that nobody
/// can press does not light up.
pub fn segments(over: Over, glide: &str, sel: Option<usize>, (tall, gap): (f32, f32), faces: Vec<Element<Msg>>) -> Element<Msg> {
    let mut e = k::choices(glide, sel, k::Choices { height: tall, gap, radius: size::CELL_R, base: over.base(), tabs: over == Over::Window }, faces);
    // Under the pointer they are as any other button.
    if let ui::Kind::Overlay { children: layers } = &mut e.kind {
        // (Over them there may be the glass that goes.)
        if let Some(ui::Kind::Box { children: tabs, .. }) = layers.iter_mut().rev().map(|top| &mut top.kind).find(|k| matches!(k, ui::Kind::Box { .. })) {
            for c in tabs {
                if c.on_click.is_none() {
                    (c.hover, c.pressed) = (None, None);
                }
                // (On glass they are over the piece they already are: `choices` says it.)
                for (s, to) in [(&mut c.hover, raised()), (&mut c.pressed, over.base())] {
                    if let Some(s) = s.as_mut().filter(|_| !theme::is_glass()) {
                        s.background = Some(to);
                    }
                }
            }
        }
    }
    e
}

// ---------------------------------------------------------------- rows

/// A row of a list, without a box until something is said of it: where you are
/// (`Is::here` in all the rows of a list with the ghost), the one in use
/// (`Is::chosen`), or the pointer. `tall`: `size::MAIN`, or `size::LEAST` in the
/// small menus; `size::ROWS` from one to the next. Of its `parts`, the one that
/// takes the room has `.expand(true)` (`row_name`).
pub fn row(over: Over, is: Is, tall: f32, parts: Vec<Element<Msg>>, msg: Msg) -> Element<Msg> {
    row_of(over, is, tall, parts, true, msg)
}
/// A row (or its arrow) that is on, `is` of the way from the chosen one of a list to one of some
/// that are on, in a theme of ink: both have a fill, that goes from one to the other, and the ink is
/// the one that is read there. On glass the chosen one has the ink of the rest, and `Is::On` says it.
pub fn shares(e: Element<Msg>, over: Over, is: Is) -> Element<Msg> {
    let Is::On(t) = is else { return e };
    if theme::is_glass() || t <= 0.0 || t >= 1.0 {
        return e;
    }
    let [soft, ..] = Is::On(1.0).fills(over, true);
    let fill = soft.mix(k::accent(), t);
    let under = laid(fill, over.base());
    let reads = |c: Color| theme::contrast(c, under);
    let ink = if reads(k::on_accent()) > reads(k::text()) { k::on_accent() } else { k::text() };
    e.with(|s| (s.background, s.color, s.raw_color) = (Some(fill), Some(ink), true))
}
/// `row` with a box of its own, always there (the tasks, the processes).
pub fn boxed(over: Over, is: Is, tall: f32, parts: Vec<Element<Msg>>, msg: Msg) -> Element<Msg> {
    row_of(over, is, tall, parts, false, msg)
}
fn row_of(over: Over, is: Is, tall: f32, parts: Vec<Element<Msg>>, bare: bool, msg: Msg) -> Element<Msg> {
    let ghost = if let Is::Here(t) = is { Some(channel(t)) } else { None };
    let start = if ghost.is_some() { size::CHANNEL } else { size::ENDS };
    let e = ui::row(ghost.into_iter().chain(parts).collect()).spacing(size::AIR).with(|s| {
        s.height = Some(tall.max(size::LEAST));
        s.radius = Radius::all(size::BOX_R);
        s.padding = Edges { left: start, right: size::ENDS, ..Edges::ZERO };
    });
    dressed(e, over, is, bare, msg)
}
/// What unfolds a row, at its end: a cell of its own, as tall as it is and
/// `size::LEAST` wide. With a row that has a fill they are one box; beside one
/// that has none this is a whole button: `joined` knows. `open`: how much it is
/// unfolded (`kit::open`).
pub fn arrow(over: Over, is: Is, tall: f32, open: f32, msg: Msg) -> Element<Msg> {
    let ink = match is {
        Is::Chosen(_) => None,
        // (What is on is of the accent, solid, and so is this end of it.)
        Is::On(t) if theme::is_glass() => Some(ink_on(t, dim_raised())),
        _ => Some(dim_raised()),
    };
    let e = ui::row(vec![tinted(k::caret(open), ink).halign(Align::Center).expand(true)]).with(|s| {
        (s.width, s.height) = (Some(size::LEAST), Some(tall.max(size::LEAST)));
        s.radius = Radius::all(size::CELL_R);
    });
    // By itself it is a button on what the row is on.
    let (is, bare) = if is.filled() { (is, true) } else { (Is::Plain, false) };
    dressed(e, over, is, bare, msg)
}
/// The name in a row, which takes the room there is.
pub fn row_name(text: &str) -> Element<Msg> {
    name(text).expand(true)
}
/// What a row says besides its name (a lock, its battery, its version): dimmer,
/// but on the accent of a chosen one it has the ink of the rest.
pub fn row_aside(is: Is, e: Element<Msg>) -> Element<Msg> {
    match is {
        Is::Chosen(t) if t >= 0.5 => e,
        _ => dimmed(e),
    }
}
/// The glyph at the start of a row.
pub fn row_icon(icon: &str) -> Element<Msg> {
    k::glyph(icon, size::ROW_ICON)
}

/// The highlight of where you are, by itself, for a list where it glides from
/// row to row under them (`List`): the soft box and the ghost at its start.
pub fn cursor() -> Element<Msg> {
    let ghost = ghost(size::GHOST).halign(Align::Start).valign(Align::Center).with(|s| s.margin.left = size::CHANNEL);
    ui::overlay(vec![ghost]).with(|s| {
        s.radius = Radius::all(size::BOX_R);
        s.fill(if theme::is_glass() { Fill::drop(k::thick(), 1.0) } else { k::common().into() });
        k::edge(s, k::text(), thin(2.0));
    })
}
/// Where what a row says starts, past the ghost of `cursor`.
pub const PAST_CURSOR: f32 = size::GHOST + 2.0 * size::CHANNEL;

/// Cells of one box, side by side: a row and what is done to it (its colors,
/// its bin), or what it unfolds (`arrow`). `filled`: the row has a fill, the
/// same as the rest (`Is::filled`, or the pointer is on it); without one there
/// is no box to be one, and each keeps its corners. The first takes the room.
pub fn joined(filled: bool, parts: Vec<Element<Msg>>) -> Element<Msg> {
    let last = parts.len().saturating_sub(1);
    let parts = parts.into_iter().enumerate().map(|(i, e)| {
        let of = |end: bool| if end { size::BOX_R } else { size::SEAM_R };
        let (l, r) = (of(i == 0), of(i == last));
        let radius = Radius { tl: l, tr: r, br: r, bl: l };
        e.expand(i == 0).with(|s| if filled { s.radius = radius })
    });
    ui::row(parts.collect()).spacing(size::SEAM)
}
/// One of the cells `joined` to a row: a glyph, with its fill.
pub fn cell(over: Over, is: Is, tall: f32, icon: &str, msg: Msg) -> Element<Msg> {
    let e = faced(over, is, tinted(k::glyph(icon, size::ROW_ICON), dim_raised()), msg);
    e.with(|s| s.height = Some(tall.max(size::LEAST)))
}

// ---------------------------------------------------------------- a notice

/// A notification, in the list and as it comes: the same piece.
pub struct Notice {
    /// Whose it is, `size::FACE` big with corners of `size::FACE_R`.
    pub face: Element<Msg>,
    /// What it says: `says`, or something longer.
    pub says: Element<Msg>,
    /// `named(Over::Card, Is::Plain, …)`, one for each.
    pub actions: Vec<Element<Msg>>,
    /// The group it is of: `counter`.
    pub more: Option<Element<Msg>>,
    /// What takes it away: `close`.
    pub close: Option<Element<Msg>>,
    /// Its actions go under what it says, in equal parts (the toast), not
    /// beside it (the list).
    pub under: bool,
    /// The pointer is on it: its buttons stand out of it. Who has the list
    /// knows (`on_hover`).
    pub pointed: bool,
}
impl Notice {
    pub fn new(face: Element<Msg>, says: Element<Msg>) -> Self {
        Self { face, says, actions: Vec::new(), more: None, close: None, under: false, pointed: false }
    }
}

/// The title of a notice, when it came, and what it says in one line. `roomy`:
/// under a bar on top, where they are bigger.
pub fn says(title: &str, when: &str, line: &str, roomy: bool) -> Element<Msg> {
    let title = k::label(title, if roomy { size::NOTE_ROOMY } else { size::NOTE }, FontWeight::Bold).valign(Align::Center);
    let when = dimmed(k::label(when, size::SMALL, FontWeight::Medium)).valign(Align::Center).with(|s| s.margin.top = 2.0);
    let mut lines = vec![ui::row(vec![title, when]).spacing(8.0)];
    if !line.is_empty() {
        lines.push(dimmed(k::label(line, size::SAYS, FontWeight::Normal)));
    }
    ui::column(lines)
}

/// The one that takes a notice away.
pub fn close(msg: Msg) -> Element<Msg> {
    let x = tinted(k::glyph(k::g::X, 16.0), dim_raised());
    faced(Over::Card, Is::Plain, x, msg).on_release()
}

/// What a notice looks like under the pointer (`hover`), for one that is not
/// made with `notice`: all of a long one, open.
pub fn lit() -> Style {
    if theme::is_glass() {
        return k::film();
    }
    Style { background: Some(row_over()), shadows: vec![rim(k::line())], ..Style::new() }
}
/// A button of a row that is lit (`pointed`) goes up a step, or it would not
/// stand out of it.
fn lift(pointed: bool, e: Element<Msg>) -> Element<Msg> {
    e.with(|s| if pointed && s.background == Some(k::common()) { s.background = Some(raised()) })
}

/// A notice: a click on it opens it (`msg`). It is `size::NOTICE` tall, or what
/// it is given.
pub fn notice(n: Notice, msg: Msg) -> Element<Msg> {
    let Notice { face, says, actions, more, close, under, pointed } = n;
    let lift = |e| lift(pointed, e);
    let some = !actions.is_empty();
    let does = ui::row(actions.into_iter().map(lift).collect()).spacing(size::BETWEEN).homogeneous(under);
    let mut line = vec![face.valign(Align::Center), says.valign(Align::Center).expand(true).with(|s| s.margin.left = size::SIDES - size::BETWEEN)];
    let mut down = None;
    if some && under {
        down = Some(does);
    } else if some {
        line.push(does.valign(Align::Center));
    }
    line.extend(more.into_iter().chain(close).map(|e| lift(e).valign(Align::Center)));
    let line = ui::row(line).spacing(size::BETWEEN).expand(true).with(|s| (s.min_height, s.padding.left) = (Some(size::MAIN), 7.0));
    let e = ui::column(std::iter::once(line).chain(down).collect()).spacing(size::BETWEEN).with(|s| {
        s.radius = Radius::all(size::CARD_R);
        s.padding = Edges::all(size::NOTICE_PAD);
        if pointed {
            let lit = lit();
            (s.background, s.made, s.rim, s.shadows) = (lit.background, lit.made, lit.rim, lit.shadows);
        }
    });
    lights(e).on_click(msg)
}
/// A notice under the pointer, `notice` or made by hand: it is lit, and its
/// buttons go up a step.
pub fn lights(e: Element<Msg>) -> Element<Msg> {
    e.hover(lit()).pressed(lit()).lifts(k::common(), raised())
}

// ---------------------------------------------------------------- a slider

/// The face of the sliders in use (`notch.slider`). On glass there is one: a thin track and a
/// white capsule with the ghost.
pub fn face() -> Face {
    if theme::is_glass() {
        // A thin line and a capsule, that is a lens while it is held.
        return Face::Line;
    }
    cfg::with(|s| if s.s("notch.slider") == "line" { Face::Line } else { Face::Fill })
}

/// How a slider is parted: a constant of who has it, for `level` to draw it and
/// for `at` to say where the pointer is. Both know the face it has, and who
/// calls does not: its gestures are the same with either.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Track {
    head: f32,
    apart: bool,
    reads: f32,
}

impl Track {
    /// Its glyph is part of what is dragged (the light).
    pub const fn new() -> Self {
        Self { head: size::MAIN, apart: false, reads: 0.0 }
    }
    /// Its glyph is a button (it mutes), a cell of its own.
    pub const fn button() -> Self {
        Self { apart: true, ..Self::new() }
    }
    /// What it has before the track takes `wide` px: a name; 0.0, nothing.
    pub const fn head(self, wide: f32) -> Self {
        Self { head: wide, ..self }
    }
    /// It says something, `wide` px long at most: `READS`, or more.
    pub const fn reads(self, wide: f32) -> Self {
        Self { reads: wide, ..self }
    }

    fn button_end(self) -> f32 {
        self.head + if self.apart { size::SEAM } else { 0.0 }
    }
    /// Where the ghost goes from, and what it leaves at the end: with the box it
    /// goes all the way, and the number makes room for it; the line has its
    /// ends, and leaves the number its place.
    fn ends(self, face: Face) -> (f32, f32) {
        let start = self.button_end();
        match face {
            Face::Fill => (start, 0.0),
            Face::Line => {
                let read = if self.reads > 0.0 { self.reads.max(READS) + draw::READ_AIR } else { 0.0 };
                // By its glyph it needs no more air.
                let edge = self.apart || self.head == 0.0;
                // On glass they all start at the same place, with a button before them or without.
                let seam = if theme::is_glass() && !edge { size::SEAM + draw::READ_END } else { 0.0 };
                (start + if edge { draw::READ_END } else { seam }, draw::READ_END + read)
            }
        }
    }

    /// Where the pointer is on it: of `.on_pointer`, in the element `level`
    /// gives.
    pub fn at(self, p: &Pointer) -> At {
        self.at_of(face(), p)
    }
    pub(super) fn at_of(self, face: Face, p: &Pointer) -> At {
        let scale = (p.h / size::MAIN).max(f32::EPSILON);
        let (x, (start, tail), stand) = (p.x / scale, self.ends(face), face.stand());
        let long = (p.w / scale - start - tail - stand).max(1.0);
        At { value: (x - start - stand / 2.0) / long, on_head: x < self.button_end(), long, stand }
    }
}

/// What a number takes at least: "100%".
pub const READS: f32 = 34.0;

impl Default for Track {
    fn default() -> Self {
        Self::new()
    }
}

/// Where the pointer is on a slider.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct At {
    /// The value there: under 0 or over 1 past its ends.
    pub value: f32,
    /// On its glyph, or its name.
    pub on_head: bool,
    long: f32,
    stand: f32,
}
impl At {
    /// On the ghost of one at `v`: it can be taken without moving it.
    pub fn on_ghost(&self, v: f32) -> bool {
        (self.value - v).abs() * self.long <= self.stand / 2.0
    }
}

/// A slider: `Level { value: Some(v), icon: …, ..Level::new(TRACK) }`.
pub struct Level<'a> {
    pub track: Track,
    pub over: Over,
    /// Its glyph (`level_icon`), or what goes in its place for a moment.
    pub icon: Option<Element<Msg>>,
    /// Its name, after the glyph: `Track::head` makes it room.
    pub name: &'a str,
    /// 0..=1. None: nobody knows it.
    pub value: Option<f32>,
    /// Where the ghost looks, -1..=1 (`Hold::eyes`).
    pub look: f32,
    /// Its number (`Track::reads`).
    pub says: &'a str,
    /// Only the line says it: with the box it is on its own (the start).
    pub shy: bool,
    /// The number always beside the ghost, so some one over another have it
    /// alike.
    pub inside: bool,
    /// It is silent: the level stays, without the accent and with the eyes of
    /// the ghost closed. Its glyph is the crossed one.
    pub silent: bool,
    /// It is over 100 %: in yellow.
    pub loud: bool,
    /// What tells it from others (its glide): the number remembers at which
    /// side of the ghost it is, and does not go back and forth.
    pub id: &'a str,
}

impl Level<'_> {
    pub fn new(track: Track) -> Self {
        Level { track, over: Over::Card, icon: None, name: "", value: None, look: 0.0, says: "", shy: false, inside: false, silent: false, loud: false, id: "" }
    }
}

/// What is read on the liquid of a slider that has no button before it.
pub fn on_liquid(e: Element<Msg>) -> Element<Msg> {
    if theme::is_glass() && face() == Face::Fill { tinted(e, k::on_accent()) } else { e }
}
/// The glyph of a slider.
pub fn level_icon(icon: &str) -> Element<Msg> {
    tinted(k::glyph(icon, size::ICON), dim_raised())
}

/// A slider of `size::MAIN`, with the face of `notch.slider`. All of it takes
/// the pointer: `.on_pointer` with `Track::at` (and a `Hold`), and for the
/// keyboard `.key` and `.on_click` (Enter). Without them it is only read.
pub fn level(l: Level) -> Element<Msg> {
    level_of(face(), l)
}

/// The button of a `Track::button` is a stop of its own for the keyboard, by the
/// name of `key`, before the level: Enter there does its `.on_click` too.
pub fn stops(key: String, mut level: Element<Msg>) -> Element<Msg> {
    if let ui::Kind::Box { children, .. } = &mut level.kind {
        children[0].key = Some(key.into());
    }
    level
}

pub(super) fn level_of(face: Face, l: Level) -> Element<Msg> {
    let Level { track, over, value, .. } = l;
    let base = over.base();
    // What is under its head is yellow too.
    let ink = match face == Face::Fill && !track.apart {
        true if l.loud => Some(loud().1),
        // The liquid of its level goes over it.
        true if theme::is_glass() && value.is_some() => Some(wet_ink(l.silent)),
        _ => None,
    };
    let boxed = |e: Element<Msg>, radius: Radius| e.with(|s| {
        // On glass it is its track and nothing else.
        s.fill(if theme::is_glass() { Color::TRANSPARENT } else { base });
        s.radius = radius;
    });
    // Over what is painted in it, which would hide the one of its box.
    let edge = |radius: Radius| theme::contrasted().then(|| ui::row(vec![]).with(|s| {
        s.radius = radius;
        k::edge(s, k::line(), thin(1.5));
    }));
    let head = {
        let named = !l.name.is_empty();
        let parts: Vec<_> = l.icon.into_iter().chain(named.then(|| name(l.name))).map(|e| tinted(e, ink)).collect();
        let parts = ui::row(parts).spacing(size::AIR);
        let parts = if named { parts.halign(Align::Start).with(|s| s.margin.left = size::ENDS) } else { parts.halign(Align::Center) };
        ui::row(vec![parts.expand(true)]).with(|s| (s.width, s.color) = (Some(track.head), Some(k::text())))
    };
    let (round, seam) = (size::BOX_R, size::SEAM_R);
    // What is painted starts past the button, if it is one.
    let (own, (start, tail)) = (if track.apart { track.button_end() } else { 0.0 }, track.ends(face));
    let slide = draw::Slide {
        up: false,
        face,
        start: start - own,
        tail,
        radius: (if track.apart && !theme::is_glass() { seam } else { round }, round),
        value,
        look: l.look,
        asleep: l.silent,
        inside: l.inside,
    };
    let says = if l.shy && face == Face::Fill { "" } else { l.says };
    let run = slid(slide, says, l.loud, l.id);
    let e = if track.apart {
        let radius = Radius { tl: round, tr: seam, br: seam, bl: round };
        let head = if theme::is_glass() {
            // A button of its own, as round as the rest: it is no part of the groove.
            head.with(|s| {
                s.radius = Radius::all(round);
                s.fill(k::clear());
            }).hover(k::pressable())
        } else {
            boxed(head, radius).hover(Style { background: Some(raised()), ..Style::new() })
        };
        let head = head.with(|s| k::edge(s, k::line(), thin(1.5)));
        let radius = if theme::is_glass() { Radius::all(round) } else { Radius { tl: seam, tr: round, br: round, bl: seam } };
        let run = boxed(ui::overlay(std::iter::once(run).chain(edge(radius)).collect()).expand(true), radius);
        // Apart: what is between them is not theirs.
        ui::row(vec![head, run]).spacing(size::SEAM).with(|s| (s.background, s.radius) = (Some(Color::TRANSPARENT), Radius::all(round)))
    } else {
        boxed(ui::overlay([run, ui::row(vec![head])].into_iter().chain(edge(Radius::all(round))).collect()), Radius::all(round))
    };
    let e = e.with(|s| s.height = Some(size::MAIN));
    if let Some(v) = value { e.nav(Nav::Level(v)) } else { e }
}

/// A level that stands, `size::MAIN` wide and `tall`, with its glyph at the
/// bottom and its number over it: only read (the osd beside the bar).
pub fn standing(l: Level, tall: f32) -> Element<Msg> {
    standing_of(face(), l, tall)
}

pub(super) fn standing_of(face: Face, l: Level, tall: f32) -> Element<Msg> {
    const FOOT: f32 = 38.0;
    const READ: f32 = 20.0;
    let says = !l.says.is_empty();
    let slide = draw::Slide {
        up: true,
        face,
        // Its number is over the glyph, and the ghost never gets to it.
        start: FOOT + if says && face == Face::Fill { READ } else { 0.0 },
        tail: if face == Face::Line { size::NAME + draw::READ_END + if says { draw::READ_AIR } else { 0.0 } } else { 0.0 },
        radius: (size::BOX_R, size::BOX_R),
        value: l.value,
        look: l.look,
        asleep: l.silent,
        inside: false,
    };
    let ink = match face {
        Face::Fill if l.loud => Some(loud().1),
        Face::Fill if theme::is_glass() && l.value.is_some() => Some(wet_ink(l.silent)),
        _ => None,
    };
    let icon = l.icon.map(|i| tinted(i, ink).halign(Align::Center).valign(Align::End).with(|s| s.margin.bottom = (FOOT - size::ICON) / 2.0));
    ui::overlay(std::iter::once(slid(slide, l.says, l.loud, l.id)).chain(icon).collect()).with(|s| {
        (s.width, s.height) = (Some(size::MAIN), Some(tall));
        s.fill(if theme::is_glass() { Color::TRANSPARENT } else { l.over.base() });
        s.radius = Radius::all(size::BOX_R);
    })
}

/// A level past 100 %: the yellow it is, and what is read on it. On light glass the yellow of
/// the theme is as dark as a letter needs, which is a brown: there it is the one it was.
fn loud() -> (Color, Color) {
    match theme::notch_palette("yellow") {
        Some((yellow, _)) if theme::is_glass() && theme::is_light() => (Color::hex(yellow), k::text()),
        _ => (k::yellow(), k::on_accent()),
    }
}

/// What is read on the liquid of a slider; one that is silent has no accent.
fn wet_ink(silent: bool) -> Color {
    if silent { k::bg() } else { k::on_accent() }
}

/// What is painted of a slider, over its box.
fn slid(slide: draw::Slide, says: &str, past: bool, id: &str) -> Element<Msg> {
    thread_local! {
        /// The number of each one is beside its ghost.
        static BESIDE: RefCell<HashMap<u64, bool>> = RefCell::new(HashMap::new());
    }
    // On the yellow of the box neither the accent nor the text can be seen.
    let covered = past && slide.face == Face::Fill;
    let ghost = match () {
        () if covered => loud().1,
        () if slide.asleep => dim(),
        () => k::accent_ink(),
    };
    let (done, rest) = match slide.face {
        _ if past => (loud().0, dots()),
        Face::Fill => (done(), dim()),
        Face::Line => (ghost, dots()),
    };
    let glass = theme::is_glass().then(theme::is_light);
    let (done, ghost) = match glass {
        // Its liquid is of the accent, and what the ghost is on is milk.
        Some(_) if past => (loud().0, Color::hex(0x3a3000)),
        Some(_) if slide.asleep => (dim(), Color::hex(0x333b4d)),
        Some(_) => (theme::notch_gel(), k::accent().mix(Color::hex(0x0b1836), if theme::is_light() { 0.86 } else { 0.42 })),
        None => (done, ghost),
    };
    let ink = draw::Ink { done, rest, mark: ghost };
    // By steps no eye can see, so that a value at rest is one picture.
    let steps = slide.value.map(|v| (v.clamp(0.0, 1.0) * 4000.0).round() as u32);
    let look = (slide.look * 8.0).round() as i32;
    let slide = draw::Slide { value: steps.map(|s| s as f32 / 4000.0), look: look as f32 / 8.0, ..slide };
    let color = match slide.value {
        None => dim(),
        Some(_) if covered => loud().1,
        Some(_) => k::text(),
    };
    let said = if says.is_empty() { None } else { written(says, color) };
    // Where the pane is as the other theme it has the ink of that one.
    let turned = glass.and_then(|_| if says.is_empty() || covered { None } else { written(says, ui::glass::ink::turned(color, 1.0)) });
    // Over the liquid of its level it has the ink of what is on the accent.
    let wet = match &said {
        Some(_) if glass.is_some() && !past && slide.face == Face::Fill => written(says, wet_ink(slide.asleep)),
        _ => None,
    };
    let (name, id, keeps) = (id, draw::gen(id), !id.is_empty());
    let was = keeps && BESIDE.with_borrow(|b| b.get(&id).copied().unwrap_or(false));
    let of = [slide.start, slide.tail, slide.radius.0].map(f32::to_bits);
    let how = (slide.up, slide.face, slide.inside, slide.asleep, was);
    let gen = draw::gen(("slide", (steps, look, ink, glass), how, of, (says, color), ui::scale::viewed().to_bits()));
    let one = move |ink: draw::Ink, shows: draw::Shows| ui::canvas(draw::gen((gen, ink, shows)), {
        let (said, wet, turned) = (said.clone(), wet.clone(), turned.clone());
        move |w, h| {
        let other = ui::glass::ink::turned_here();
        let said = if other { turned.as_ref().or(said.as_ref()) } else { said.as_ref() };
        // (The ghost is on a white knob, whatever the pane is; in the lens it is on what is behind.)
        let ink = if other && ink.mark == color { draw::Ink { mark: ui::glass::ink::here(ink.mark), ..ink } } else { ink };
        let (long, deep) = if slide.up { (h, w) } else { (w, h) };
        let scale = deep as f32 / size::MAIN;
        let said = said.map(|t| &**t).map(|t| {
            let wide = if slide.up { t.height() } else { t.width() } as f32 / scale;
            let (at, beside) = slide.read_at(long as f32 / scale, wide, was);
            if keeps {
                BESIDE.with_borrow_mut(|b| b.insert(id, beside));
            }
            (wet.as_deref().filter(|_| beside || slide.up).unwrap_or(t), at)
        });
        draw::slide_part(w, h, scale, slide, said, ink, glass, shows)
        }
    });
    let Some(v) = slide.value.filter(|_| glass.is_some() && !slide.up) else { return one(ink, draw::Shows::All) };
    // Its knob is of the engine: held it is a lens (`ui::glass::lens`).
    let ((from, to), size) = draw::knob_way(&slide);
    let way = ui::glass::lens::Way::Line { from, to, size };
    let name = if keeps { format!("{name}/knob") } else { String::new() };
    let has = ui::glass::lens::Has::new(&name, v, way, ui::glass::lens::Face { fill: Color::hex(0xffffff), hair: 0.0 });
    let rider = |mark: Color| one(draw::Ink { mark, ..ink }, draw::Shows::Rider);
    ui::overlay(vec![one(ink, draw::Shows::Track), one(ink, draw::Shows::Track), rider(ink.mark), rider(k::text())]).lens(has)
}

/// `text` as the number of a slider, painted: it goes where the ghost leaves
/// it room, and only the canvas knows how long it is.
fn written(text: &str, ink: Color) -> Option<Arc<tiny_skia::Pixmap>> {
    type Kept = HashMap<(String, Color, u32), Arc<tiny_skia::Pixmap>>;
    thread_local! {
        static KEPT: RefCell<Kept> = RefCell::new(HashMap::new());
    }
    let scale = ui::scale::global();
    let key = (text.to_owned(), ink, scale.factor().to_bits());
    if let Some(p) = KEPT.with_borrow(|kept| kept.get(&key).cloned()) {
        return Some(p);
    }
    let e = name(text).halign(Align::End).with(|s| (s.color, s.raw_color) = (Some(ink), true));
    let (w, h) = ui::size_of(&e, 400.0, size::MAIN);
    let p = Arc::new(ui::render_pixmap_scaled(ui::overlay(vec![e]), w.ceil() as u32, h.ceil() as u32, scale).ok()?);
    KEPT.with_borrow_mut(|kept| {
        if kept.len() >= 256 {
            kept.clear();
        }
        kept.insert(key, p.clone());
    });
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{ColorStyle, Theme};
    use crate::ui::scale::{viewing, Scale};
    use crate::ui::{fit, PointerPhase};

    const SCALES: [f32; 6] = [1.0, 1.25, 4.0 / 3.0, 1.5, 1.6, 5.0 / 3.0];
    const TRACKS: [Track; 6] = [Track::new().head(0.0).reads(READS), Track::new(), Track::button(), Track::new().reads(READS), Track::button().reads(READS), Track::new().head(86.0).reads(44.0)];
    const FACES: [Face; 2] = [Face::Fill, Face::Line];

    fn paint(face: Face, l: Level, wide: f32, scale: f32) -> tiny_skia::Pixmap {
        let scale = Scale::output(scale);
        viewing(scale, || {
            let e = ui::column(vec![level_of(face, l)]);
            ui::render_pixmap_scaled(e, wide as u32, size::MAIN as u32, scale).unwrap()
        })
    }
    /// The columns where that color shows.
    fn columns(pm: &tiny_skia::Pixmap, c: Color) -> Vec<u32> {
        let near = |p: &[u8]| p[3] > 200 && p[0].abs_diff(c.r) < 12 && p[1].abs_diff(c.g) < 12 && p[2].abs_diff(c.b) < 12;
        let w = pm.width();
        (0..w).filter(|x| (0..pm.height()).any(|y| near(&pm.data()[((y * w + x) * 4) as usize..][..4]))).collect()
    }

    /// Where the ghost is painted is where the pointer finds its value, with
    /// either face, however it is parted and on any screen: press on the
    /// middle of it and nothing moves.
    /// With more contrast what the accent says is told by its edge too, and
    /// what can't be pressed by having nothing in it; without it there are none.
    #[test]
    fn each_thing_a_control_says_has_a_shape_with_more_contrast() {
        let edge = |is: Is| {
            let e = dressed(ui::row(vec![]), Over::Card, is, false, Msg::Many(Vec::new()));
            (e.style.shadows.last().map(|s| ((s.spread * 10.0) as i32, s.color)), e.style.background.is_some_and(|c| c.a > 0))
        };
        let all = [Is::Plain, Is::On(1.0), Is::Chosen(1.0), Is::Here(1.0), Is::Unable];
        assert!(all[..4].iter().all(|is| edge(*is).0.is_none()));
        theme::set_contrast(true);
        let seen: Vec<_> = all.iter().map(|is| edge(*is)).collect();
        theme::set_contrast(false);
        assert!((1..seen.len()).all(|i| !seen[..i].contains(&seen[i])), "{seen:?}");
        let thick = |i: usize| seen[i].0.map_or(0, |(t, _)| t);
        assert!(thick(1) > thick(0) && thick(3) > thick(0) && seen[2].0.is_none() && !seen[4].1, "{seen:?}");
    }

    #[test]
    fn the_pointer_finds_the_ghost_where_it_is_painted() {
        theme::scoped(Some((Theme::Dark, ColorStyle::Nosbar)));
        for scale in SCALES {
            for (n, track) in TRACKS.into_iter().enumerate() {
                for face in FACES {
                    for v in [0.0, 0.08, 0.5, 0.83, 1.0] {
                        let wide = 300.0;
                        let pm = paint(face, Level { value: Some(v), says: if track.reads > 0.0 { "50" } else { "" }, ..Level::new(track) }, wide, scale);
                        // Its right edge is 100 of 256 from its middle (`draw::ghost`).
                        let right = *columns(&pm, k::accent()).last().unwrap() as f32 + 1.0;
                        let (x, w, h) = (right - draw::grid(30.0) * 100.0 / 256.0 * scale, pm.width() as f32, pm.height() as f32);
                        let p = Pointer { phase: PointerPhase::Down, x, y: 3.0, w, h, button: 1, mods: 0 };
                        let at = track.at_of(face, &p);
                        let off = (at.value - v).abs() * at.long;
                        assert!(off < 1.6 && at.on_ghost(v) && !at.on_head, "{face:?} {n} at {scale:.2}: {v} is at {:.3}, {off:.1} px away", at.value);
                        assert!(right <= w, "{face:?} {n}: whole");
                    }
                    let head = Pointer { phase: PointerPhase::Down, x: 20.0 * scale, y: 3.0, w: 300.0 * scale, h: size::MAIN * scale, button: 1, mods: 0 };
                    assert_eq!(track.at_of(face, &head).on_head, track.head > 0.0);
                }
            }
        }
        theme::scoped(None);
    }

    /// Silent it says so without a color: the eyes are closed.
    #[test]
    fn a_silent_ghost_closes_its_eyes() {
        theme::scoped(Some((Theme::Dark, ColorStyle::Nosbar)));
        for face in FACES {
            let of = |silent| paint(face, Level { value: Some(0.5), silent, ..Level::new(Track::button()) }, 300.0, 1.25);
            let (on, off) = (of(false), of(true));
            assert!(columns(&off, k::accent()).is_empty() && !columns(&on, k::accent()).is_empty(), "{face:?}");
            assert!(on.data() != off.data());
        }
        theme::scoped(None);
    }

    /// The number is always whole: at the end while there is room, beside the
    /// ghost when there is not, never over it nor over what is before it; and it
    /// does not go back and forth.
    #[test]
    fn a_number_is_never_under_the_ghost() {
        for track in [Track::new().reads(READS), Track::button().reads(READS)] {
            for face in FACES {
                for long in [160.0, 230.0, 400.0] {
                    let (start, tail) = track.ends(face);
                    let mut sides = Vec::new();
                    for v in 0..=100 {
                        let s = draw::Slide { up: false, face, start, tail, radius: (13.0, 13.0), value: Some(v as f32 / 100.0), look: 0.0, asleep: false, inside: false };
                        let (from, to) = s.stand(long).unwrap();
                        for was in [false, true] {
                            let (at, beside) = s.read_at(long, 27.0, was);
                            // It has 8 px of air at each side.
                            let clear = at + 27.0 <= from + 0.01 || at >= to - 8.0;
                            assert!(clear && at >= start - 0.01 && at + 27.0 <= long, "{face:?} {long} {v}: {at} and the ghost {from}..{to}");
                            sides.push(beside);
                        }
                        for d in s.crumbs(long, Some(s.read_at(long, 27.0, false).0)) {
                            assert!(d >= to && d <= long, "{face:?} {long} {v}: a dot at {d}");
                        }
                    }
                    if face == Face::Line {
                        assert!(!sides.contains(&true), "the line has it at the end, always");
                    }
                }
            }
        }
    }

    /// All of them, in every state: nothing that is clicked is under the rule,
    /// and nothing is lost at any scale.
    #[test]
    fn every_piece_follows_the_click_rule() {
        ui::transition::set_motion(ui::transition::Motion::Off);
        theme::scoped(Some((Theme::Dark, ColorStyle::Nosbar)));
        // With room for all of the gallery.
        let all = (2400.0, 2.0 * ui::size_of(&super::super::pieces_shots::sheet(), 2400.0, 20_000.0).1);
        for scale in SCALES {
            let small = crate::views::focus::clicks::small(super::super::pieces_shots::sheet, all, scale);
            assert!(small.is_empty(), "at {scale:.2}: {small:?}");
            let worse = fit::worse(super::super::pieces_shots::sheet, all, scale);
            assert!(worse.is_empty(), "at {scale:.2}:\n{}", worse.join("\n"));
        }
        theme::scoped(None);
    }

    /// With a pointer in the engine, not posed: each one lights up under it,
    /// and a notice stays lit under its buttons.
    #[test]
    fn they_light_up_under_the_pointer() {
        ui::transition::set_motion(ui::transition::Motion::Off);
        theme::scoped(Some((Theme::Dark, ColorStyle::Nosbar)));
        let file = std::env::temp_dir().join(format!("nosbar-pieces-{}.png", std::process::id()));
        let see = |e: Element<Msg>, at: Option<(f32, f32)>, look: (u32, u32)| {
            let e = ui::column(vec![e]).with(|s| s.background = Some(k::pane()));
            ui::render_to_png_at(&e, 400, 60, at, &file).unwrap();
            let p = image::open(&file).unwrap().to_rgba8().get_pixel(look.0, look.1).0;
            Color::rgb(p[0], p[1], p[2])
        };
        let no = || Msg::Close("x");
        let all: Vec<(&str, Box<dyn Fn() -> Element<Msg>>, Color, Color)> = vec![
            ("button", Box::new(|| button(Over::Card, Is::Plain, k::g::X, no())), k::common(), raised()),
            ("named", Box::new(|| named(Over::Window, Is::Plain, None, "x", no())), k::pane(), raised()),
            ("tile on", Box::new(|| tile(Is::On(1.0), k::g::WIFI, None, no())), on_soft().0, on_soft().1),
            ("switched", Box::new(|| switched(Over::Card, size::TILE, "x", "x", false, true, no())), k::common(), raised()),
            ("row", Box::new(|| row(Over::Card, Is::Plain, size::MAIN, vec![], no())), k::pane(), row_over()),
            ("row here", Box::new(|| row(Over::Card, Is::Here(1.0), size::MAIN, vec![], no())), k::common(), k::common()),
            ("unable", Box::new(|| button(Over::Card, Is::Unable, k::g::X, no())), k::pane(), k::pane()),
            ("mute", Box::new(|| level_of(Face::Line, Level { value: Some(0.5), ..Level::new(Track::button()) }).on_pointer(|_| Msg::Close("x"))), k::common(), raised()),
        ];
        for (what, of, rest, lit) in all {
            // Its fill, away from what it says.
            let look = (6, 24);
            assert_eq!((see(of(), None, look), see(of(), Some((10.0, 24.0)), look)), (rest, lit), "{what}");
        }
        let one = || Cell { key: "a".into(), icon: Some(k::g::X), name: "a".into(), msg: Msg::Close("x") };
        let two = || cells(Over::Card, "pieces/test", Some(0), false, vec![one(), Cell { key: "b".into(), ..one() }]);
        assert_eq!((see(two(), Some((300.0, 24.0)), (210, 24)), see(two(), Some((300.0, 24.0)), (10, 24))), (raised(), k::accent()));
        // On the × of a notice, near the end of it: both.
        let n = || notice(Notice { close: Some(close(no())), ..Notice::new(ui::row(vec![]), says("A", "", "b", false)) }, no());
        let on_close = Some((370.0, 27.0));
        assert_eq!((see(n(), None, (200, 40)), see(n(), on_close, (200, 40)), see(n(), on_close, (355, 27))), (k::pane(), row_over(), raised()));
        let _ = std::fs::remove_file(&file);
        theme::scoped(None);
    }

    /// What the design says each one measures.
    #[test]
    fn they_measure_what_the_design_says() {
        let of = |e: Element<Msg>| ui::size_of(&e, 400.0, 400.0);
        let no = || Msg::Close("x");
        for over in [Over::Window, Over::Card] {
            assert_eq!(of(button(over, Is::Plain, k::g::X, no())), (48.0, 48.0));
            assert_eq!(of(button(over, Is::Plain, k::g::X, no()).with(|s| s.width = Some(70.0))), (70.0, 48.0));
            assert_eq!(of(counter(over, 93, 0.0, no())), (54.0, 48.0));
            assert_eq!(of(arrow(over, Is::Plain, size::LEAST, 0.0, no())), (45.0, 45.0));
            // As long as its name.
            let long = |t: &str| of(named(over, Is::Plain, None, t, no())).0;
            assert_eq!(long("x"), 48.0);
            assert_eq!(long("Descartar todo"), (of(name("Descartar todo")).0 + 2.0 * size::SIDES).round());
        }
        assert_eq!(of(tile(Is::Plain, k::g::WIFI, None, no())), (48.0, 51.0));
        assert_eq!(of(switch("x", true, true)), (45.0, 24.0));
        assert_eq!(notice_tall(), 54.0);
        let (a, b) = (around(None), around(Some(Side::Left)));
        assert_eq!((a.left, a.top, b.left, b.top, b.right), (12.0, 12.0, 10.0, 12.0, 12.0));
        // The window gives its content all of the rest.
        for from in [None, Some(Side::Left), Some(Side::Top), Some(Side::Right)] {
            for scale in SCALES {
                viewing(Scale::output(scale), || {
                    let inner = || ui::row(vec![]).with(|s| (s.width, s.height) = (Some(200.0), Some(100.0)));
                    let (own, e, a) = (of(inner()), of(window(from, vec![inner()])), around(from));
                    let want = (own.0 + a.left + a.right, own.1 + a.top + a.bottom);
                    assert!((e.0 - want.0).abs() < 0.01 && (e.1 - want.1).abs() < 0.01, "{from:?} at {scale:.2}: {e:?}, not {want:?}");
                });
            }
        }
    }
    fn notice_tall() -> f32 {
        let n = Notice { close: Some(close(Msg::Close("x"))), ..Notice::new(ui::row(vec![]), says("A", "now", "b", false)) };
        ui::size_of(&notice(n, Msg::Close("x")), 400.0, 400.0).1
    }

    /// The three uses of the accent, and nothing else: only the chosen one has
    /// all of it, what is on is soft, and a button never has any.
    #[test]
    fn the_accent_says_one_thing_each() {
        theme::scoped(Some((Theme::Dark, ColorStyle::Nosbar)));
        for over in [Over::Window, Over::Card] {
            for bare in [false, true] {
                let fill = |is: Is| is.fills(over, bare)[0];
                assert_eq!(fill(Is::Chosen(1.0)), k::accent());
                assert_eq!(fill(Is::On(1.0)), on_soft().0);
                assert_eq!(fill(Is::Main), raised());
                assert!([k::common(), raised()].contains(&fill(Is::Here(1.0))));
                assert_eq!(fill(Is::Here(0.0)).a == 0, bare);
            }
        }
        theme::scoped(None);
    }

    /// The face is the one of the setting, and an old file has none.
    #[test]
    fn the_setting_says_the_face() {
        use crate::settings::{Settings, Val};
        cfg::install(Settings::builtin());
        assert_eq!(face(), Face::Fill);
        let mut s = Settings::builtin();
        s.set("notch.slider", Val::Str("line".into())).unwrap();
        cfg::install(s);
        assert_eq!(face(), Face::Line);
        cfg::install(Settings::builtin());
    }
}
