//! Look of the notch and its bar: tokens and the pieces every page is made
//! of. Pages take colors, sizes and radii from here and never write their own.
//! The colors are the palette's (`theme::Palette`).

use super::super::Msg;
use super::widgets::draw;
use crate::settings::tr;
use crate::theme::{self, tone};
use crate::ui::{self, tween, Align, Color, Direction, Edges, Element, Fill, Font, FontWeight, Radius, Shows, Style};

pub use super::super::pildora::kit::{items, vbool, vnum, vstr};

// ---------------------------------------------------------------- tokens

/// Radius of a card inside the notch and of the bar's pills.
pub const RADIUS: f32 = 16.0;
/// Radius of the notch and of the popups: a card's plus the padding.
pub const RADIUS_OUT: f32 = 24.0;
/// Padding of the notch and the popups, and the gap between their cards.
pub const PAD: f32 = 8.0;
pub const GAP: f32 = 8.0;
/// Edge of an outlined card, and what a `group` shows around its parts.
pub const EDGE: f32 = 4.0;
/// Buttons, rows' icons.
pub const CONTROL: f32 = 40.0;
/// The search on top of a list and the button beside it.
pub const FIELD: f32 = 48.0;
/// The dashboard's big switches and a header with its buttons.
pub const TOGGLE: f32 = 48.0;
/// Thickness of a slider's track.
const TRACK: f32 = 5.0;

pub const SMALL: f32 = 12.0;
pub const BODY: f32 = 14.0;
pub const TITLE: f32 = 16.0;
pub const BIG: f32 = 20.0;
pub const ICON: f32 = 18.0;

/// Every change inside the notch takes this long (Ambxst's 240 ms).
pub const MS: u32 = 240;

/// The color of the background, for what is a color: letters on something full, a hole in a
/// picture, a cover. What is a pane is made of `surface`.
pub fn bg() -> Color {
    theme::notch_bg()
}
/// What a pane is made of, for `Style::fill`: an island of the bar, a window of the notch, a
/// menu, the dock, a notice. `bg` in a theme of ink. No pane is ever on another one.
pub fn surface() -> Fill {
    theme::notch_surface()
}
/// The same for what floats and is under 40 tall: a name.
pub fn surface_thin() -> Fill {
    theme::notch_surface_thin()
}
/// A card on `surface`. On glass this and the ones after it are veils: they have an alpha,
/// and what is under them shows. As the fill of a card, `well`.
pub fn pane() -> Color {
    theme::notch_pane()
}
/// A card, for `Style::fill`: on glass a veil, with no edge.
pub fn well() -> Fill {
    if theme::is_glass() { Fill::well(pane()) } else { pane().into() }
}
/// What is on, and the main one of some, for `Style::fill`: the accent.
pub fn gel() -> Fill {
    geled(accent())
}
/// A control, for `Style::fill`: on glass a veil of white, or of ink in light.
pub fn clear() -> Fill {
    if theme::is_glass() { Fill::drop(common(), 1.0) } else { common().into() }
}
/// One that says more than the rest, and the row where you are, or the chosen one: more of it.
pub fn thick() -> Color {
    theme::notch_chosen()
}
/// The main one of some, that is as much of it and is no choice: a hair off it on glass, where the
/// chosen one has an edge (`ui::glass::piece::of`).
pub fn main() -> Color {
    let c = theme::notch_raised();
    if theme::is_glass() { Color { a: c.a.saturating_sub(1), ..c } } else { c }
}
/// A key on the veil of the row one is in, for `Style::fill`: as dark as the tab on screen, and no
/// choice either.
pub fn dark_key() -> Fill {
    let c = theme::notch_tab();
    Fill::drop(Color { a: c.a - 1, ..c }, 1.0)
}
/// What some that are side by side are in, on glass: less than any of them.
pub fn container() -> Color {
    let c = common();
    Color { a: (f32::from(c.a) * 0.62) as u8, ..c }
}
/// The tab on screen on glass, for `Style::fill`: dark, and what it says is of the accent.
pub fn marked_tab() -> Fill {
    if theme::is_glass() { Fill::drop(theme::notch_tab(), 1.0) } else { gel() }
}
/// The ink on `marked_tab`.
pub fn on_tab() -> Color {
    if theme::is_glass() { theme::notch_bright() } else { on_accent() }
}
/// The row in use of a list, for `Style::fill`: the accent in a theme of ink.
pub fn here() -> Fill {
    if theme::is_glass() { Fill::drop(thick(), 1.0) } else { gel() }
}
/// One of some that are a picture and its name, for `Style::fill`: the accent, or a button, in a
/// theme of ink.
pub fn cell(on: bool) -> Fill {
    match on {
        true if theme::is_glass() => Fill::pill(thick()),
        true => gel(),
        false if theme::is_glass() => Fill::drop(container(), 1.0),
        false => common().into(),
    }
}
/// The ink of the chosen row of a list (`thick`, or the accent in a theme of ink).
pub fn on_row() -> Color {
    if theme::is_glass() { text() } else { on_accent() }
}
/// The ink of the ones that are not chosen, beside the one that is.
pub fn unchosen(base: Color) -> Color {
    // (With nothing of the pane under them they are told by the edge of the one that is.)
    if theme::is_glass() { base.alpha(0.88 + 0.06 * theme::clearer()) } else { base }
}
/// What is written in, for `Style::fill`. `ink` in a theme of ink.
pub fn groove(ink: Color) -> Fill {
    if theme::is_glass() { Fill::groove(Color::TRANSPARENT) } else { ink.into() }
}
/// The one the pointer brings to what has no box of its own.
pub fn film() -> Style {
    fill(Fill::film(Color::TRANSPARENT, 1.0))
}
/// Under the pointer, for what has no box at rest: `ink` in a theme of ink.
pub fn lights(ink: Color) -> Style {
    if theme::is_glass() { film() } else { fill(ink) }
}
/// The pointer over one of some that are in one box, in a theme of glass.
pub fn over_piece() -> Style {
    fill(Fill::film(Color::TRANSPARENT, 0.6))
}
/// What the pointer does to a control in a theme of glass: there is more of it by itself.
pub fn pressable() -> Style {
    fill(clear())
}
/// What a knob leaves under it on glass, where it is white over anything.
pub fn knob_shade() -> Vec<ui::Shadow> {
    let shade = |y: f32, blur: f32, spread: f32, much: f32| ui::Shadow { x: 0.0, y, blur, spread, color: Color::rgb(0, 0, 0).alpha(much), inset: false };
    // On a pane that is clearer than the shell's own the accent may be as light as it: a line tells it.
    let line = Some(theme::clearer()).filter(|v| *v > 0.0).map(|v| shade(0.0, 0.0, 1.0, 0.50 * v));
    if theme::is_glass() { line.into_iter().chain([shade(1.5, 5.0, 0.0, 0.20)]).collect() } else { Vec::new() }
}
/// `gel` in another color: of the accent under the pointer, or one of its own.
pub fn geled(c: Color) -> Fill {
    match theme::is_glass() {
        true if c == accent() => Fill::gel(theme::notch_gel()),
        true => Fill::gel(c),
        false => c.into(),
    }
}
/// A button or a row on `pane`.
pub fn common() -> Color {
    theme::notch_common()
}
pub fn common_hover() -> Color {
    theme::notch_common_hover()
}
/// A row without a box under the pointer: on the window as a card is, on glass a veil of
/// half a button.
pub fn row_over() -> Color {
    if theme::is_glass() { half(common()) } else { pane() }
}
/// What is over the rest of its page for a while and has to hide it: a card in the hand, what
/// the pointer reads in a graph. `ink` in a theme of ink; on glass, a drop of gel with no hue: a
/// pane would show in its rim what is behind the window, and not the page it is over.
pub fn over(ink: Color) -> Fill {
    match theme::is_glass() {
        true if theme::is_light() => Fill::gel(bg()),
        true => Fill::gel(text().mix(bg(), 0.22)),
        false => ink.into(),
    }
}
/// What it leaves under it on glass, for what has no shadow of its own in ink.
pub fn over_shadow() -> Vec<ui::Shadow> {
    if theme::is_glass() { vec![lifted(4.0, 14.0, 0.34)] } else { Vec::new() }
}
/// Half of a veil.
pub fn half(veil: Color) -> Color {
    Color { a: veil.a / 2, ..veil }
}
/// Outlines, separators and empty tracks.
pub fn line() -> Color {
    theme::notch_line()
}
pub fn text() -> Color {
    tone(|t| t.text)
}
/// Labels and secondary data.
pub fn text2() -> Color {
    tone(|t| t.text2)
}
/// Empty workspaces and what is off.
pub fn text3() -> Color {
    tone(|t| t.text3)
}
/// The accent in use: `notch.accent` or the palette's own.
pub fn accent() -> Color {
    theme::notch_accent()
}
/// The accent as text or a glyph (`theme::notch_ink`).
pub fn accent_ink() -> Color {
    theme::notch_ink()
}
/// The accent of a glyph or a name of the bar and the menus. On glass, where anything may be
/// behind it, the one that reads (`accent_ink`).
pub fn accent_glyph() -> Color {
    if theme::is_glass() { accent_ink() } else { accent() }
}
/// Something told by its hue (a series, the color of a card), `ink` as a letter. On glass a letter
/// is so light, or so dark, that they are all one: there it is the accent `name` with some of it.
pub fn hue(name: &str, ink: Color) -> Color {
    let of = theme::notch_palette(name).filter(|_| theme::is_glass());
    let (light, much) = (theme::is_light(), if theme::is_light() { 0.6 } else { 0.7 });
    of.map_or(ink, |c| Color::hex(if light { c.1 } else { c.0 }).mix(ink, much))
}
/// Text and icons on `accent`.
pub fn on_accent() -> Color {
    theme::on_notch_accent()
}
pub fn accent_soft() -> Color {
    let (dark, light) = theme::palette().tones().soft;
    accent().alpha(if theme::is_light() { light } else { dark })
}
pub fn pink() -> Color {
    tone(|t| t.pink)
}
pub fn red() -> Color {
    tone(|t| t.red)
}
/// Red as something full, or as light, which is not read: on glass the red of a text is so
/// pale that it warns nobody.
pub fn alarm() -> Color {
    if !theme::is_glass() {
        return red();
    }
    let (dark, light) = theme::Palette::Nosbar.tones().red;
    Color::hex(if theme::is_light() { light } else { dark })
}
pub fn green() -> Color {
    tone(|t| t.green)
}
pub fn yellow() -> Color {
    tone(|t| t.yellow)
}
/// Text of a critical notification.
pub fn orange() -> Color {
    tone(|t| t.orange)
}
pub fn sky() -> Color {
    tone(|t| t.sky)
}
pub fn peach() -> Color {
    tone(|t| t.peach)
}
pub fn violet() -> Color {
    tone(|t| t.violet)
}
/// A key of the keyboard, and its side under it.
pub fn key_face() -> Color {
    tone(|t| t.key_face)
}
pub fn key_edge() -> Color {
    tone(|t| t.key_edge)
}

// ---------------------------------------------------------------- text

pub fn label(t: impl Into<String>, size: f32, weight: FontWeight) -> Element<Msg> {
    ui::text_with(t, ui::Ellipsize::End, false, None).halign(Align::Start).with(|s| {
        s.font = Some(Font::Condensed);
        s.font_size = Some(size);
        s.font_weight = Some(weight);
    })
}
pub fn body(t: impl Into<String>) -> Element<Msg> {
    label(t, BODY, FontWeight::Normal)
}
pub fn bold(t: impl Into<String>) -> Element<Msg> {
    label(t, BODY, FontWeight::Bold)
}
pub fn dim(e: Element<Msg>) -> Element<Msg> {
    e.with(|s| s.color = Some(text2()))
}
/// Paler than any color can be: the light theme darkens pale text back.
/// Days of another month, the icon of an empty list.
pub fn faint(e: Element<Msg>) -> Element<Msg> {
    e.with(|s| s.opacity = if theme::is_glass() { 0.80 } else { 0.38 })
}
/// A Phosphor glyph (`g::*`).
pub fn glyph(code: &str, size: f32) -> Element<Msg> {
    ui::text(code).halign(Align::Center).valign(Align::Center).with(|s| {
        s.font = Some(Font::Phosphor);
        s.font_size = Some(size);
    })
}

// ---------------------------------------------------------------- surfaces

/// A card on the notch.
pub fn card(child: Element<Msg>, padding: f32) -> Element<Msg> {
    ui::column(vec![child.expand(true)]).with(|s| {
        s.fill(well());
        s.radius = Radius::all(RADIUS);
        s.padding = Edges::all(padding);
    })
}
/// What sets the bar's boxes and the panels apart from the wallpaper and
/// the windows behind: a soft shadow, and in light a hairline around it.
pub fn shadows() -> Vec<ui::Shadow> {
    let much = theme::wears().0.shadow;
    let shadow = |y, blur, spread, a: u8| ui::Shadow { x: 0.0, y, blur, spread, color: Color { r: 16, g: 20, b: 32, a: (f32::from(a) * much).min(255.0) as u8 }, inset: false };
    if theme::is_light() {
        vec![shadow(0.0, 0.0, 1.0, 26), shadow(1.0, 9.0, 0.0, 52)]
    } else {
        vec![shadow(1.0, 9.0, 0.0, 90)]
    }
}
/// Of something in the hand, over the rest of its page: black in the dark; on
/// paper that much is a stain.
pub fn lifted(y: f32, blur: f32, alpha: f32) -> ui::Shadow {
    let (ink, alpha) = if theme::is_light() { (Color::rgb(16, 20, 32), alpha * 0.55) } else { (Color::rgb(0, 0, 0), alpha) };
    ui::Shadow { x: 0.0, y, blur, spread: 0.0, color: ink.alpha(alpha), inset: false }
}
/// What the desktop draws (GNOME's dock, menus and dialogs, Hyprland's
/// borders) wears the notch's colors: `estilo.css` in the extension and
/// services/hypr/aspecto.rs have them by these names.
pub fn tell_gnome() {
    if !crate::services::gnome::offers("colores") {
        return;
    }
    let hex = |c: Color| format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b);
    let light = theme::is_light();
    let soft = accent();
    // They are said without an alpha, and there is no glass there: on it, the looks of the
    // veils.
    let flat = |c: Color, look: fn(&theme::Tones) -> theme::Pair| if c.a == 255 { c } else { tone(look) };
    crate::services::gnome::send("colores", serde_json::json!({
        "claro": light,
        "sombra": f64::from(shadows().last().map_or(0, |s| s.color.a)) / 255.0,
        "fondo": hex(bg()),
        "tarjeta": hex(flat(pane(), |t| t.pane)),
        "boton": hex(flat(common(), |t| t.common)),
        "boton_encima": hex(flat(common_hover(), |t| t.common_hover)),
        "linea": hex(flat(line(), |t| t.line)),
        "texto": hex(text()),
        "texto2": hex(text2()),
        "texto3": hex(text3()),
        "apagado": hex(text3()),
        "acento": hex(accent()),
        "acento_suave": format!("rgba({}, {}, {}, 0.22)", soft.r, soft.g, soft.b),
        "sobre_acento": hex(on_accent()),
        "rojo": hex(red()),
        "fijar": tr("Fijar", "Pin"),
        "soltar": tr("Soltar", "Unpin"),
    }));
}
/// The floating box under a pill.
pub fn popup(children: Vec<Element<Msg>>, width: f32) -> Element<Msg> {
    // With the border exactly PAD: each rounds up at 125 % and what is
    // inside would lose two pixels.
    let scale = ui::scale::global();
    let inside = (scale.px(PAD) - scale.px(2.0)) / scale.factor();
    ui::column(children).spacing(GAP).with(|s| {
        s.fill(surface());
        s.border_width = 2.0;
        s.border_color = Some(line());
        s.shadows = shadows();
        s.radius = Radius::all(RADIUS_OUT);
        s.padding = Edges::all(inside);
        s.width = Some(width);
        s.color = Some(text());
        s.font = Some(Font::Condensed);
        s.font_size = Some(BODY);
    })
}
pub fn hline() -> Element<Msg> {
    ui::row(vec![]).with(|s| {
        s.height = Some(1.0);
        s.background = Some(line());
    })
}
pub fn vline() -> Element<Msg> {
    ui::row(vec![]).with(|s| {
        s.width = Some(1.0);
        s.background = Some(line());
    })
}
/// The line that takes the room between a label and its value.
pub fn leader() -> Element<Msg> {
    ui::row(vec![]).expand(true).valign(Align::Center).with(|s| {
        s.height = Some(2.0);
        s.radius = Radius::all(1.0);
        s.background = Some(line());
    })
}
/// A separator with its name in the middle ("System").
pub fn divider(title: &str) -> Element<Msg> {
    let title = label(title, SMALL, FontWeight::Normal).halign(Align::Center).valign(Align::Center);
    ui::row(vec![leader(), title, leader()]).spacing(12.0)
}
/// A vertical scroll with a thin indicator, only while there is more.
pub fn scroll(key: impl Into<ui::Key>, child: Element<Msg>) -> Element<Msg> {
    ui::scroll_bar(key, child, Color::TRANSPARENT, text3()).with(|s| s.padding.right = PAD)
}

// ---------------------------------------------------------------- controls

fn fill(c: impl Into<Fill>) -> Style {
    let mut s = Style::new();
    s.fill(c);
    s
}
/// Under the pointer: `c`.
pub fn under_pointer(c: impl Into<Fill>) -> Style {
    fill(c)
}
/// With more contrast, an edge drawn inside of a box, which takes no room: around
/// what has a place and is not told from its card by its color alone.
pub fn edge(s: &mut Style, color: Color, spread: f32) {
    if theme::contrasted() {
        s.shadows.push(ui::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread, color, inset: true });
    }
}
/// Hover and press of something clickable on `base`.
pub fn states(e: Element<Msg>, on: bool) -> Element<Msg> {
    // With more contrast what can be pressed has an edge, and the one in use
    // is a full box.
    let boxed = !on && e.style.background.is_some_and(|c| c.a > 0);
    let e = if boxed { e.with(|s| edge(s, line(), 1.0)) } else { e };
    if theme::is_glass() {
        // It is what it is at rest, and the engine makes it more of it.
        let own = Style { background: e.style.background, made: e.style.made, rim: e.style.rim, ..Style::new() };
        // One with no box at rest gets it with the pointer.
        let bare = !on && e.style.background.is_none_or(|c| c.a == 0) && e.style.made == ui::Made::Ink;
        return if bare { e.hover(film()).pressed(film()) } else { e.hover(own.clone()).pressed(own) };
    }
    if on {
        e.hover(under_pointer(geled(accent().mix(text(), 0.86)))).pressed(fill(geled(accent().mix(bg(), 0.86))))
    } else {
        e.hover(under_pointer(common_hover())).pressed(fill(common()))
    }
}
/// A square button: accent when `on`.
pub fn button(icon: &str, on: bool, size: f32, msg: Msg) -> Element<Msg> {
    let e = ui::row(vec![glyph(icon, (size * 0.45).round()).expand(true)]).with(|s| {
        s.width = Some(size);
        s.height = Some(size);
        s.radius = Radius::all((size * 0.4).round());
        s.fill(if on { gel() } else { clear() });
        s.color = Some(if on { on_accent() } else { text() });
    });
    states(e, on).on_click(msg)
}
/// A button with no fill until the pointer is over it (a tab).
pub fn ghost(icon: &str, on: bool, size: f32, msg: Msg) -> Element<Msg> {
    let e = button(icon, on, size, msg);
    let e = if on { e } else { e.with(|s| s.fill(Color::TRANSPARENT)) };
    if !on && theme::is_glass() { e.hover(film()).pressed(film()) } else { e }
}
/// `ghost` with a face of its own.
pub fn bare(face: Element<Msg>, size: f32, msg: Msg) -> Element<Msg> {
    let mut e = ghost("", false, size, msg);
    if let ui::Kind::Box { children, .. } = &mut e.kind {
        *children = vec![face.expand(true)];
    }
    e
}
/// The track of a switch that is off, and the same under the pointer; its knob.
pub fn track_off() -> (Color, Color) {
    theme::notch_track(true)
}
pub fn knob_off() -> Color {
    tone(|t| t.knob_low)
}
/// A switch: only its picture, the row around it takes the click. `key` is
/// its glide.
pub fn switch<M>(key: &str, on: bool) -> Element<M> {
    const W: f32 = 40.0;
    const H: f32 = 24.0;
    const KNOB: f32 = 16.0;
    let t = flip(key, on);
    let edge = (H - KNOB) / 2.0;
    let (long, at) = knob_at(t, KNOB, W - 2.0 * edge);
    let knob = ui::row(vec![]).halign(Align::Start).valign(Align::Center).with(|s| {
        s.width = Some(long);
        s.height = Some(KNOB);
        s.radius = Radius::all(KNOB / 2.0);
        s.margin.left = edge + at;
        s.fill(knob(on_accent(), knob_off(), t));
        s.shadows = knob_shade();
    });
    ui::row(vec![knob]).valign(Align::Center).with(|s| {
        s.width = Some(W);
        s.height = Some(H);
        s.radius = Radius::all(H / 2.0);
        s.fill(turned(t, track_off().0));
    })
}
/// How far on a switch is: on glass its knob has weight, and turns back from where it is and as
/// fast as it went.
pub fn flip(key: &str, on: bool) -> f32 {
    const FLIPS: tween::Spring = tween::Spring { period: 0.34, damping: 0.88, after: 0 };
    if theme::is_glass() { tween::spring(key, f32::from(u8::from(on)), FLIPS, 0.004).clamp(0.0, 1.0) } else { open(key, on) }
}
/// The knob of a switch `t` of its way on, `size` tall, in a track that leaves it `room`:
/// how long it is, and where. On glass it is a capsule, longer while it goes.
pub fn knob_at(t: f32, size: f32, room: f32) -> (f32, f32) {
    let rest = if theme::is_glass() { (size * 1.5).min(room * 0.68).round() } else { size };
    let long = if theme::is_glass() { rest + (room - rest) * 0.5 * t * (1.0 - t) } else { size };
    (long, t * (room - long))
}
/// Its face: on glass, white.
pub fn knob(on: Color, off: Color, t: f32) -> Fill {
    if theme::is_glass() { Color::hex(0xffffff).into() } else { on.mix(off, t).into() }
}
/// The track of a switch `t` of its way on, over what it is off.
pub fn turned(t: f32, off: Color) -> Fill {
    if theme::is_glass() {
        return Fill::drop(theme::notch_gel().mix(off, t), 1.0);
    }
    if t >= 1.0 { gel() } else { accent().mix(off, t).into() }
}
/// The search field on top of a list. `key` is the field of `Msg::Input`.
pub fn search(key: &'static str, value: &str, icon: &str, placeholder: &str) -> Element<Msg> {
    ui::row(vec![
        dim(glyph(icon, ICON)).with(|s| s.margin.right = 10.0),
        ui::input(key, value, placeholder, move |t| Msg::Input(key, t), Some(Msg::Submit(key)))
            .with(|s| {
                s.font = Some(Font::Condensed);
                s.font_size = Some(TITLE);
                s.color = Some(text());
            })
            .valign(Align::Center)
            .expand(true),
    ])
    .with(|s| {
        s.height = Some(FIELD);
        s.radius = Radius::all(RADIUS);
        s.padding = Edges::vh(0.0, 14.0);
        s.fill(groove(pane()));
        edge(s, line(), 1.5);
    })
}
/// Nothing to show where a list or its detail goes. `text` only when the icon
/// does not say it all.
pub fn empty(icon: &str, text: &str) -> Element<Msg> {
    let mut parts = vec![faint(glyph(icon, 40.0))];
    if !text.is_empty() {
        parts.push(dim(body(text)).halign(Align::Center));
    }
    let e = ui::column(parts).spacing(PAD).halign(Align::Center).valign(Align::Center).expand(true);
    ui::column(vec![e]).expand(true)
}
/// A row of a list: accent when selected.
pub fn row(children: Vec<Element<Msg>>, on: bool, height: f32, msg: Msg) -> Element<Msg> {
    let e = ui::row(children).spacing(12.0).with(|s| {
        s.height = Some(height);
        s.radius = Radius::all(RADIUS);
        s.padding = Edges::vh(0.0, 12.0);
        s.fill(if on { here() } else { Color::TRANSPARENT.into() });
        s.color = Some(if on { on_row() } else { text() });
    });
    let e = match () {
        () if on => e,
        () if theme::is_glass() => e.hover(film()).pressed(film()),
        () => e.hover(fill(row_over())).pressed(fill(common())),
    };
    e.on_click(msg)
}
/// A horizontal slider, 0..=1.
pub fn slider<M>(value: f32, f: impl Fn(f32) -> M + Send + Sync + 'static) -> Element<M> {
    gripped(ui::slider(value, Direction::Row, line(), accent(), TRACK, f)).valign(Align::Center).expand(true)
}
fn gripped<M>(mut e: Element<M>) -> Element<M> {
    if let ui::Kind::Slider { knob, grip, .. } = &mut e.kind {
        (*knob, *grip) = (Some(text()), true);
    }
    e
}

/// How full something is, as a line without a ghost: for what is only read.
pub fn meter(value: f32, color: Color) -> Element<Msg> {
    let (steps, empty) = ((value.clamp(0.0, 1.0) * 4000.0).round() as u32, line());
    ui::canvas(draw::gen(("meter", steps, color, empty)), move |w, h| draw::meter(w, h, steps as f32 / 4000.0, color, empty))
        .valign(Align::Center)
        .with(|s| s.height = Some(METER))
}
const METER: f32 = 3.0;

// ---------------------------------------------------------------- motion

/// A color that changes: quicker than what moves.
pub const COLOR_MS: u32 = 160;

/// How much of `on` shows (0..=1): something turned on or off takes its
/// colors little by little. `key` is its glide (`"<window>/<what>"`).
pub fn lit(key: &str, on: bool) -> f32 {
    if theme::is_glass() {
        // It spreads from where it was pressed, and turns back from where it is.
        const SPREADS: tween::Spring = tween::Spring { period: 0.36, damping: 1.0, after: 0 };
        return tween::spring(key, f32::from(u8::from(on)), SPREADS, 0.004).clamp(0.0, 1.0);
    }
    tween::value(key, f32::from(u8::from(on)), COLOR_MS)
}

/// The ink of something the accent covers as `lit` (0..=1): `base` out of it. On glass it
/// changes at once, when the dye gets to where it is: half of each is read on neither, not even
/// for a frame.
pub fn inked(s: &mut Style, base: Color, lit: f32) {
    let lit = if theme::is_glass() { f32::from(u8::from(lit >= 0.55)) } else { lit };
    s.color = Some(on_accent().mix(theme::readable_text(base), lit));
    s.raw_color = true;
}

/// The first icon if `on`, the second one if not: one is gone before the
/// other shows. `key` is its glide.
pub fn either(key: &str, on: bool, icons: (&str, &str), size: f32) -> Element<Msg> {
    let t = lit(key, on);
    let (icon, seen) = if t >= 0.5 { (icons.0, 2.0 * t - 1.0) } else { (icons.1, 1.0 - 2.0 * t) };
    glyph(icon, size).with(|s| s.opacity *= seen).tells(key, t >= 0.5)
}

/// The accent and its ink over `base`, as `lit` as it is.
pub fn light(e: Element<Msg>, lit: f32, base: Color) -> Element<Msg> {
    e.with(|s| {
        s.fill(match base.a {
            _ if theme::is_glass() && base.a == 0 => Fill::film(theme::notch_gel(), lit),
            _ if theme::is_glass() => Fill::drop(theme::notch_gel(), lit),
            _ if lit >= 1.0 => gel(),
            0 => accent().alpha(lit).into(),
            _ => accent().mix(base, lit).into(),
        });
        inked(s, text(), lit);
    })
}

/// Something at the end of a row that comes and goes: the rest makes it room
/// (`width` and the row's `gap`) while it fades. None once it is gone.
pub fn comes(key: &str, on: bool, width: f32, gap: f32, e: impl FnOnce() -> Element<Msg>) -> Option<Element<Msg>> {
    let t = open(key, on);
    if !on && t <= 0.0 {
        return None;
    }
    let mut e = e().with(|s| {
        s.margin.left -= (width + gap) * (1.0 - t);
        s.opacity *= t * t;
    });
    if !on {
        // On its way out nobody presses it.
        (e.on_click, e.on_right_click, e.hover, e.key) = (None, None, None, None);
    }
    Some(e)
}

/// The page of a list beside it: it fades in when it is of another row, `id`.
pub fn of(key: &str, id: impl std::hash::Hash, e: Element<Msg>) -> Element<Msg> {
    use std::hash::{DefaultHasher, Hasher};
    let mut h = DefaultHasher::new();
    id.hash(&mut h);
    let t = tween::anew(key, h.finish(), COLOR_MS);
    e.with(|s| s.opacity *= t)
}

/// Something that gives way to the next one: a title, a cover.
#[derive(Default)]
pub struct Swap {
    was: String,
    now: String,
    turns: u32,
}

impl Swap {
    pub fn put(&mut self, now: &str) {
        if now != self.now {
            self.was = std::mem::replace(&mut self.now, now.to_owned());
            self.turns += 1;
        }
    }
    pub fn now(&self) -> &str {
        &self.now
    }
    /// `now`, over the one before while that one goes. Two texts (`through`)
    /// are never seen at once. `key` is the glide.
    pub fn draw(&self, key: &str, now: &str, through: bool, one: impl Fn(&str) -> Element<Msg>) -> Element<Msg> {
        let turns = self.turns as f32;
        let t = 1.0 - (turns - tween::value(key, turns, MS)).clamp(0.0, 1.0);
        if t >= 1.0 || now != self.now {
            return one(now);
        }
        let (old, new) = if through { ((1.0 - 3.0 * t).max(0.0), (1.5 * t - 0.5).max(0.0)) } else { (1.0, t) };
        ui::overlay(vec![one(&self.was).with(|s| s.opacity *= old), one(now).with(|s| s.opacity *= new)])
    }
}

/// How long a page of a `Reel` takes to push the one before out.
pub const TURN_MS: u32 = 260;

/// Pages side by side in a box that shows one: a month and the next. The new
/// one pushes the old one out, whole and right behind it, so nothing is ever
/// read over something else. Asked for another on the way, it goes on from
/// where it is.
#[derive(Clone, Debug)]
pub struct Reel {
    /// Where the page on screen is, or where the box is going.
    at: i32,
    /// The pages it may still show, and where each one is.
    pages: Vec<(i32, i32)>,
}

impl Default for Reel {
    fn default() -> Self {
        Self::on(0)
    }
}

impl Reel {
    pub fn on(page: i32) -> Self {
        Self { at: 0, pages: vec![(0, page)] }
    }
    pub fn page(&self) -> i32 {
        self.get(self.at).unwrap_or_default()
    }
    fn get(&self, place: i32) -> Option<i32> {
        self.pages.iter().find(|(p, _)| *p == place).map(|(_, page)| *page)
    }
    /// The glide may be from another time: never where there is no page.
    fn within(&self, v: f32) -> f32 {
        let ends = self.pages.iter().map(|(p, _)| *p as f32);
        ends.clone().reduce(f32::min).zip(ends.reduce(f32::max)).map_or(v, |(a, b)| v.clamp(a, b))
    }

    /// To `page`, which is after this one if `by` > 0. `key` is the glide.
    pub fn turn(&mut self, key: &str, page: i32, by: i32) {
        let v = tween::shown(key).unwrap_or(self.at as f32);
        self.turn_from(v, page, by);
    }
    fn turn_from(&mut self, v: f32, page: i32, by: i32) {
        let v = self.within(v);
        let mut to = self.at + by.signum();
        // One that still shows stays what it is until it is out.
        while (to as f32 - v).abs() < 1.0 && self.get(to).is_some_and(|p| p != page) {
            to += by.signum();
        }
        self.pages.retain(|(p, _)| *p != to);
        self.pages.push((to, page));
        self.at = to;
        let (from, until) = ((v.floor() as i32).min(to), (v.ceil() as i32).max(to));
        self.pages.retain(|(p, _)| (from..=until).contains(p));
    }

    /// `one` page, `width` wide; the ones on their way out are only to be
    /// seen (`one` is told if it is the page to use). `key` is the glide.
    pub fn draw(&self, key: &str, width: f32, one: impl Fn(i32, bool) -> Element<Msg>) -> Element<Msg> {
        self.draw_at(tween::value(key, self.at as f32, TURN_MS), width, one)
    }
    fn draw_at(&self, v: f32, width: f32, one: impl Fn(i32, bool) -> Element<Msg>) -> Element<Msg> {
        // By whole pixels of the screen, all of them the same: the text stays
        // sharp and the pages, joined.
        let unit = ui::scale::viewed();
        let px = |x: f32| (x * unit).round() / unit;
        let (width, gone) = (px(width), px((self.within(v) - self.at as f32) * width));
        let page = |place: i32, page: i32| {
            let x = (place - self.at) as f32 * width - gone;
            let used = place == self.at;
            (used || x.abs() < width).then(|| {
                let e = one(page, used).with(|s| (s.margin.left, s.margin.right) = (x, -x));
                if used { e } else { e.untouched() }
            })
        };
        // The one to use is always the first: the pointer stays on its place.
        let rest = self.pages.iter().filter(|(p, _)| *p != self.at).filter_map(|&(p, id)| page(p, id));
        ui::overlay(page(self.at, self.page()).into_iter().chain(rest).collect()).clipped()
    }
}

/// The look of `choices`.
pub struct Choices {
    pub height: f32,
    pub gap: f32,
    pub radius: f32,
    /// Under the ones that are not in use.
    pub base: Color,
    /// They are the tabs of a page, and not the choices of something.
    pub tabs: bool,
}

/// Choices of the same width, side by side: the accent slides under them to
/// the one in use (`sel`, if any), and each has the ink of what it is over,
/// or its own `color`.
/// `key` is the glide; `cells` come without a background, with their click
/// and key.
pub fn choices(key: &str, sel: Option<usize>, look: Choices, cells: Vec<Element<Msg>>) -> Element<Msg> {
    let Choices { height, gap, radius, base, tabs } = look;
    let n = cells.len();
    let at = sel.filter(|_| !theme::is_glass()).map(|_| mark(key, sel));
    let nav = cells.get(sel.unwrap_or(0)).and_then(|c| c.key.clone());
    // On glass they are all in one.
    let boxes = if theme::is_glass() { 1 } else { n };
    let under = (0..boxes).map(|_| ui::row(vec![]).with(|s| {
        s.fill(if theme::is_glass() { Fill::drop(container(), 1.0) } else { base.into() });
        s.radius = Radius::all(radius);
        edge(s, line(), 1.5);
    }));
    if theme::is_glass() {
        // The engine has the lens, and what is seen through it (`ui::glass::lens`).
        let dress = |e: Element<Msg>, ink: Color| e.with(|s| {
            s.radius = Radius::all(radius);
            (s.color, s.raw_color) = (Some(ink), true);
        });
        let own = |e: &Element<Msg>| e.style.color.unwrap_or(text());
        let lit = cells.iter().map(|e| dress(ui::glass::lens::twin(e), if tabs { on_tab() } else { own(e) })).collect();
        let cells = cells.into_iter().map(|e| {
            let ink = unchosen(own(&e));
            dress(e, ink).hover(over_piece()).pressed(over_piece())
        });
        let line = |cells: Vec<Element<Msg>>| ui::row(cells).spacing(gap).homogeneous(true);
        let mut top = line(cells.collect());
        top.nav = nav.map(ui::Nav::Grid);
        let has = held(key, sel, ui::glass::lens::Way::Row { n, of: n, gap, radius }, tabs);
        return ui::overlay(vec![line(under.collect()), top, line(lit).untouched()]).with(|s| s.height = Some(height)).lens(has);
    }
    let cells = cells.into_iter().enumerate().map(|(i, e)| {
        let over = at.map_or(0.0, |at| cover(at, i));
        let e = e.with(|s| {
            s.radius = Radius::all(radius);
            let own = s.color.unwrap_or(text());
            inked(s, own, over);
        });
        match () {
            () if Some(i) == sel => e,
            () => e.hover(fill(text().alpha(0.08))).pressed(fill(text().alpha(0.14))),
        }
    });
    let line = |cells: Vec<Element<Msg>>| ui::row(cells).spacing(gap).homogeneous(true);
    let mut top = line(cells.collect());
    top.nav = nav.map(ui::Nav::Grid);
    let under = line(under.collect());
    let Some(at) = at else { return ui::overlay(vec![under, top]).with(|s| s.height = Some(height)) };
    let color = accent();
    let (steps, bits) = ((at * 4096.0).round() as u64, u32::from_le_bytes([color.r, color.g, color.b, color.a]));
    // Of how many it is one too: two groups as long as one another share no picture.
    let of = [n as u64, u64::from(gap.to_bits()), u64::from(radius.to_bits())].iter().fold(0u64, |h, v| (h ^ v).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    let mark = ui::canvas((steps << 32 | u64::from(bits)) ^ of, move |w, h| {
        let mut pm = tiny_skia::Pixmap::new(w, h)?;
        let scale = h as f32 / height;
        let step = (w as f32 + gap * scale) / n as f32;
        let x = step * steps as f32 / 4096.0;
        let path = round_rect(x, 0.0, step - gap * scale, h as f32, radius * scale)?;
        let mut paint = tiny_skia::Paint { anti_alias: true, ..Default::default() };
        paint.set_color_rgba8(color.r, color.g, color.b, color.a);
        pm.fill_path(&path, &paint, tiny_skia::FillRule::Winding, tiny_skia::Transform::identity(), None);
        Some(pm)
    });
    ui::overlay(vec![under, mark, top]).with(|s| s.height = Some(height))
}

/// What the engine has to know of what marks the chosen one of a row (`Element::lens`), which at
/// rest is `marked_tab` of some `tabs`, or `picked` of some choices.
pub fn held(key: &str, on: Option<usize>, way: ui::glass::lens::Way, tabs: bool) -> ui::glass::lens::Has {
    let on = on.map_or(-1.0, |i| i as f32);
    let face = if tabs { ui::glass::lens::Face { fill: theme::notch_tab(), hair: 0.0 } } else { ui::glass::lens::Face { fill: segment(), hair: 0.38 } };
    ui::glass::lens::Has::new(key, on, way, face)
}

/// What marks the chosen one of some on glass: a drop of the accent that goes from one to
/// the next, everywhere the same. The end that leads is quicker than the one that
/// follows, so it stretches as far as it goes, and it is thinner the longer it is; on its way
/// it is lifted and clearer, and it settles as something with weight. Without full
/// motion it is where it goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Lens {
    /// Its ends, counted in options: over one of them, twice its number.
    pub(super) ends: (f32, f32),
    /// How much it is off the glass, 0..=1.
    pub(super) up: f32,
}

impl Lens {
    const LEADS: tween::Spring = tween::Spring { period: 0.30, damping: 0.78, after: 0 };
    const FOLLOWS: tween::Spring = tween::Spring { period: 0.42, damping: 0.92, after: 20 };
    /// It is there: a quarter of a pixel, of an option of a hundred.
    const NEAR: f32 = 0.0025;
    /// How far it is lifted, at each side.
    pub(super) const LIFT: f32 = 3.0;

    pub(super) fn at(key: &str, sel: usize) -> Self {
        let to = sel as f32;
        let a = tween::spring(key, to, Self::LEADS, Self::NEAR);
        let b = tween::spring(&format!("{key}~"), to, Self::FOLLOWS, Self::NEAR);
        let far = (a - to).abs().max((b - to).abs());
        let goes = far > 0.22;
        let up = tween::value(&format!("{key}^"), f32::from(u8::from(goes)), if goes { 60 } else { 200 });
        Self { ends: (a.min(b), a.max(b)), up }
    }
    /// How much of its height it loses at each side.
    pub(super) fn thin(self) -> f32 {
        (0.055 * (self.ends.1 - self.ends.0)).min(0.09)
    }
}

/// The chosen one of some that are in one box, for `Style::fill`: the accent in a theme of ink.
pub fn picked() -> Fill {
    if theme::is_glass() { Fill::pill(segment()) } else { gel() }
}
/// Its color on glass, over what they are all in (`container`).
fn segment() -> Color {
    if theme::is_light() { Color::hex(0xffffff).alpha(0.62) } else { Color::hex(0xffffff).alpha(0.10) }
}
/// The two ends of what marks the chosen one where `choices` does not draw it (a column, a
/// grid of pictures), in what `to` counts by: they go as the ones of the lens, the lowest first.
pub fn leans(key: &str, to: f32, near: f32) -> (f32, f32) {
    let a = tween::spring(key, to, Lens::LEADS, near);
    let b = tween::spring(&format!("{key}~"), to, Lens::FOLLOWS, near);
    (a.min(b), a.max(b))
}

/// A drop of the accent in `pm`, as the engine paints `Fill::gel`. `much` of it is there.
pub(super) fn drop_of_gel(pm: &mut tiny_skia::Pixmap, (x0, y0, x1, y1): (f32, f32, f32, f32), r: f32, scale: f32, c: Color, much: f32, light: bool) -> Option<()> {
    let piece = ui::glass::piece::Piece::new(ui::RectF::new(x0, y0, x1 - x0, y1 - y0), Radius::all(r), ui::glass::piece::Look::dyed(c, light), scale);
    // (Of the side its pane is of, as the ink of that is.)
    ui::glass::piece::on(pm, &ui::glass::piece::Piece { there: much, turn: f32::from(u8::from(ui::glass::ink::turned_here())), ..piece });
    Some(())
}

// ---------------------------------------------------------------- folds and marks

/// The glides that change the size of a popup: its box goes with them.
pub const FOLDS: &str = "notch_pop/fold";

/// How open something that unfolds is, on its way there: 0 folded, 1 open.
/// `key` starts with its window; in a popup, with `FOLDS`.
pub fn open(key: &str, on: bool) -> f32 {
    tween::value(key, f32::from(u8::from(on)), MS)
}
/// `rows`, `tall` each, `t` open: they come down from under what is above,
/// one after the other, and what is below makes room for `t` of them.
pub fn fold(t: f32, tall: f32, rows: Vec<Element<Msg>>) -> Element<Msg> {
    const DROP: f32 = 12.0;
    let (n, tall) = (rows.len() as f32, ui::whole(tall));
    let rows = rows.into_iter().enumerate().map(|(i, e)| {
        // Each one from when the edge gets to it, over a row and a half.
        let shown = ((t * n - i as f32 + 0.5) / 1.5).clamp(0.0, 1.0);
        e.valign(Align::Start).with(|s| {
            s.height = Some(tall);
            s.margin.top = i as f32 * tall - DROP * (1.0 - shown);
            // Whole past the edge, which cuts it.
            s.margin.bottom = t * n * tall - s.margin.top - tall;
            s.opacity *= shown;
        })
    });
    ui::overlay(rows.collect()).clipped().with(|s| s.height = Some(t * n * tall))
}
/// What says that there is more below; it turns over as it opens.
pub fn caret(t: f32) -> Element<Msg> {
    let mark = match t {
        t if t <= 0.0 => ui::text(g::CARET_DOWN),
        t if t >= 1.0 => ui::text(g::CARET_UP),
        t => ui::rotated_text(g::CARET_DOWN, 180.0 * t),
    };
    let mark = mark.halign(Align::Center).valign(Align::Center).with(|s| {
        s.font = Some(Font::Phosphor);
        s.font_size = Some(14.0);
    });
    ui::row(vec![mark.expand(true)]).valign(Align::Center).with(|s| (s.width, s.height) = (Some(14.0), Some(14.0)))
}

/// Where what marks the chosen one of some options is, counted in options:
/// it glides from one to the next (`List` does the same). Before the first
/// one when there is none.
pub fn mark(key: &str, on: Option<usize>) -> f32 {
    on.map_or(-1.0, |i| tween::value(key, i as f32, MS))
}
/// How much of option `i` it covers: 0..=1.
pub fn cover(mark: f32, i: usize) -> f32 {
    (1.0 - (mark - i as f32).abs()).clamp(0.0, 1.0)
}
/// The box of the one in use (`what`: `here`, `picked`), `size` big, on its way over some options
/// that take `all`. `lit` is what they look like on it: only the part under the box
/// shows, so no text is lost on the way. The pointer goes through it.
pub fn passing((x, y): (f32, f32), (w, h): (f32, f32), all: (f32, f32), radius: f32, what: Fill, lit: Element<Msg>) -> Element<Msg> {
    let lit = lit.with(|s| s.margin = Edges { top: -y, right: x + w - all.0, bottom: y + h - all.1, left: -x });
    ui::overlay(vec![lit]).clipped().untouched().halign(Align::Start).valign(Align::Start).with(|s| {
        (s.width, s.height) = (Some(w), Some(h));
        (s.margin.left, s.margin.top) = (x, y);
        s.radius = Radius::all(radius);
        s.fill(what);
        s.color = Some(on_row());
    })
}
/// The column of `width` where the mark goes, in the row `i`, `tall`: the part
/// of it that is in this row, over `under`. `thing` is told how far it is from
/// its place in the row.
pub fn track(mark: f32, i: usize, (width, tall): (f32, f32), under: Vec<Element<Msg>>, thing: impl FnOnce(f32) -> Element<Msg>) -> Element<Msg> {
    let by = (mark - i as f32) * tall;
    let mut layers = under;
    if by.abs() < tall {
        layers.push(thing(by).halign(Align::Center).valign(Align::Center).with(|s| (s.margin.top, s.margin.bottom) = (by, -by)));
    }
    ui::overlay(layers).clipped().with(|s| (s.width, s.height) = (Some(width), Some(tall)))
}
/// The check of the chosen row, at the end of the row `i`.
pub fn check(mark: f32, i: usize, tall: f32) -> Element<Msg> {
    track(mark, i, (16.0, tall), Vec::new(), |_| glyph(g::CHECK, 16.0).with(|s| s.color = Some(accent_ink())))
}

/// Tabs in a column or in a row, each `size` long with `gap` between them.
/// The one on screen is on a box of the accent named `name`: a transition of
/// the window takes it to the next one, and what it goes over shows in its
/// ink while it is there. `face` is what a tab shows, and `tab` what it is
/// for the pointer, without a fill of its own for the one on screen.
pub fn tabs(
    name: &str,
    dir: Direction,
    (n, on): (usize, Option<usize>),
    (size, gap): (f32, f32),
    face: impl Fn(usize) -> Element<Msg>,
    tab: impl Fn(usize, Element<Msg>) -> Element<Msg>,
) -> Element<Msg> {
    let radius = RADIUS.min((size * 0.4).round());
    let slot = |e: Element<Msg>| {
        e.with(|s| match dir {
            Direction::Column => s.height = Some(size),
            Direction::Row => s.width = Some(size),
        })
    };
    let line = |f: &dyn Fn(usize) -> Element<Msg>| ui::flex(dir, gap, false, (0..n).map(|i| slot(f(i))).collect());
    let inked = |i: usize, c: Color| ui::column(vec![face(i).expand(true)]).with(|s| s.color = Some(c));
    let back = line(&|i| {
        let e = ui::row(vec![]);
        if on != Some(i) {
            return e;
        }
        e.transition(name.to_owned()).with(|s| {
            s.fill(marked_tab());
            s.radius = Radius::all(radius);
        })
    });
    let lit = line(&|i| inked(i, on_tab())).transition_lens(format!("{name}-ink"), name.to_owned());
    let tabs = line(&|i| {
        let own = inked(i, text());
        let faces = if on == Some(i) { vec![own.shows(Shows::Moving), inked(i, on_tab()).shows(Shows::AtRest)] } else { vec![own] };
        tab(i, ui::overlay(faces).with(|s| s.radius = Radius::all(radius)))
    });
    // Over the tabs, which may be named too (`icons`).
    ui::overlay(vec![back, tabs, lit.untouched()])
}

/// `tabs` of icons in a row: the icon, the tooltip, the key and the click of
/// each. They are named too, for a box that grows with them inside.
pub fn icons(name: &str, on: usize, (size, gap): (f32, f32), cells: Vec<(&str, &str, String, Msg)>) -> Element<Msg> {
    let face = |i: usize| glyph(cells[i].0, (size * 0.45).round());
    let tab = |i: usize, e: Element<Msg>| {
        let (_, tip, key, msg) = &cells[i];
        let e = e.tooltip(*tip).key(key.clone()).transition(key.clone()).on_click(msg.clone());
        if i == on { e } else { states(e, false) }
    };
    tabs(name, Direction::Row, (cells.len(), Some(on)), (size, gap), face, tab).with(|s| s.height = Some(size))
}

/// A page of tabs gives way to another: it comes from its side.
pub fn turn(group: &'static str, by: i32) -> ui::Transition {
    let from = if by > 0 { ui::Side::Right } else { ui::Side::Left };
    if theme::is_glass() {
        // One lets go before the other comes, and what marks the tab goes as a drop.
        return ui::Transition::nudge(from, 32.0).on(group).through().liquid().ms(MS);
    }
    ui::Transition::slide(from).on(group).ms(MS)
}

pub fn round_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w / 2.0).min(h / 2.0);
    // Where the handles of a quarter of a circle go.
    let c = r * (1.0 - 0.552_284_8);
    let (x1, y1) = (x + w, y + h);
    let mut p = tiny_skia::PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(x1 - r, y);
    p.cubic_to(x1 - c, y, x1, y + c, x1, y + r);
    p.line_to(x1, y1 - r);
    p.cubic_to(x1, y1 - c, x1 - c, y1, x1 - r, y1);
    p.line_to(x + r, y1);
    p.cubic_to(x + c, y1, x, y1 - c, x, y1 - r);
    p.line_to(x, y + r);
    p.cubic_to(x, y + c, x + c, y, x + r, y);
    p.close();
    p.finish()
}

// ---------------------------------------------------------------- glyphs

/// The icons drawn for this shell: they go wherever a `g::*` does.
pub use crate::ui::icons as ic;

/// Phosphor code points. Add the ones a page needs in the page itself.
pub mod g {
    pub use super::super::super::pildora::kit::*;
    pub const UNDO: &str = "\u{e038}";
    pub use super::super::super::pildora::widgets::{
        BELL, BELL_SLASH, BLUETOOTH, BLUETOOTH_SLASH, CLIPBOARD, ETHERNET, IMAGE, LIGHTNING, LOCK, MIC,
        MIC_SLASH, MONITOR, MUSIC, NEXT, PAUSE, PLAY, POWER, PREV, SCAN, SPEAKER, SPEAKER_LOW, SPEAKER_NONE,
        SPEAKER_X, SUN, TRASH, WIFI, WIFI_LOW, WIFI_MEDIUM, WIFI_SLASH, WIFI_X, X,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The accent of a group is painted once and kept: two groups as long as
    /// one another, one of two parts and one of three, have one each.
    #[test]
    fn two_groups_share_no_accent() {
        let gen = |n: usize, gap: f32| {
            let look = Choices { height: 48.0, gap, radius: 11.0, base: pane(), tabs: false };
            let e = choices("x", Some(0), look, (0..n).map(|_| ui::row(vec![])).collect());
            let ui::Kind::Overlay { children } = &e.kind else { panic!() };
            children.iter().find_map(|c| if let ui::Kind::Canvas { gen, .. } = &c.kind { Some(*gen) } else { None }).unwrap()
        };
        assert_eq!(gen(2, 6.0), gen(2, 6.0));
        assert!(gen(2, 6.0) != gen(3, 6.0) && gen(2, 6.0) != gen(2, 3.0));
    }

    fn places(r: &Reel) -> Vec<(i32, i32)> {
        let mut all = r.pages.clone();
        all.sort();
        all
    }

    #[test]
    fn a_reel_keeps_the_pages_on_screen_and_the_way_to_the_next() {
        let mut r = Reel::on(0);
        r.turn_from(0.0, 1, 1);
        assert_eq!((r.at, r.page(), places(&r)), (1, 1, vec![(0, 0), (1, 1)]));
        // Asked again on the way: the one that shows stays.
        r.turn_from(0.4, 2, 1);
        assert_eq!(places(&r), [(0, 0), (1, 1), (2, 2)]);
        r.turn_from(1.2, 3, 1);
        assert_eq!(places(&r), [(1, 1), (2, 2), (3, 3)]);
        // Back: the same pages the other way.
        r.turn_from(1.5, 2, -1);
        assert_eq!((r.at, places(&r)), (2, vec![(1, 1), (2, 2)]));
        // Another one where there is one on screen: past it.
        r.turn_from(1.5, -10, -1);
        assert_eq!((r.at, r.page(), places(&r)), (0, -10, vec![(0, -10), (1, 1), (2, 2)]));
        // Settled, only what comes and what goes.
        r.turn_from(0.0, 5, 1);
        assert_eq!(places(&r), [(0, -10), (1, 5)]);
        // A glide from another time.
        assert_eq!((r.within(40.0), Reel::default().within(-3.0)), (1.0, 0.0));
    }
}
