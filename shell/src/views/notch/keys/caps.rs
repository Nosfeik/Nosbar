//! Keys that look like keys, and the mouse, the touchpad and the parts of
//! the screen with the piece that is used lit.

use tiny_skia::{FillRule, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};

use super::super::super::Msg;
use super::super::kit::{self as k, g};
use super::super::pieces as p;
use super::super::widgets::draw::gen;
use super::data::{Button, Press, Spot, Swipe, Way, MODS};
use crate::settings::tr;
use crate::theme;
use crate::ui::glass::ink;
use crate::ui::{self, Align, Color, Element, FontWeight, Radius, Shadow};

const ARROWS: [&str; 4] = ["\u{e058}", "\u{e06c}", "\u{e08e}", "\u{e03e}"];
const BACKSPACE: &str = "\u{e0ae}";
const SUN_DIM: &str = "\u{e474}";
const STOP: &str = "\u{e46c}";
const APP: &str = "\u{e5da}";
const DOTS: &str = "\u{e1fe}";
const CALCULATOR: &str = "\u{e538}";
/// Round the other way.
const BACK: &str = "\u{e08a}";

/// What a key has on it.
#[derive(Debug, PartialEq)]
enum Face {
    Text(String),
    Glyph(&'static str),
}

/// The picture of the keys that have one, and what they are called.
fn picture(key: &str) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match key {
        "Left" => (ARROWS[0], "Izquierda", "Left arrow"),
        "Right" => (ARROWS[1], "Derecha", "Right arrow"),
        "Up" => (ARROWS[2], "Arriba", "Up arrow"),
        "Down" => (ARROWS[3], "Abajo", "Down arrow"),
        "BackSpace" => (BACKSPACE, "Retroceso", "Backspace"),
        "Audio Raise Volume" => (g::SPEAKER, "Subir volumen", "Volume up"),
        "Audio Lower Volume" => (g::SPEAKER_LOW, "Bajar volumen", "Volume down"),
        "Audio Mute" => (g::SPEAKER_X, "Silencio", "Mute"),
        "Audio Mic Mute" => (g::MIC_SLASH, "Micrófono", "Microphone"),
        "Audio Play" => (g::PLAY, "Reproducir", "Play"),
        "Audio Pause" => (g::PAUSE, "Pausa", "Pause"),
        "Audio Stop" => (STOP, "Parar", "Stop"),
        "Audio Next" => (g::NEXT, "Siguiente", "Next"),
        "Audio Prev" => (g::PREV, "Anterior", "Previous"),
        "Mon Brightness Up" => (g::SUN, "Subir brillo", "Brightness up"),
        "Mon Brightness Down" => (SUN_DIM, "Bajar brillo", "Brightness down"),
        "Display" => (g::MONITOR, "Pantalla", "Display"),
        "Keyboard" => (g::KEYBOARD, "Teclado", "Keyboard"),
        "WLAN" | "RFKill" => (g::WIFI, "Wi-Fi", "Wi-Fi"),
        "Bluetooth" => (g::BLUETOOTH, "Bluetooth", "Bluetooth"),
        "Calculator" => (CALCULATOR, "Calculadora", "Calculator"),
        _ => return None,
    })
}
/// The name of the keys that say something else on the keyboard.
fn named(key: &str) -> Option<(&'static str, &'static str)> {
    Some(match key {
        "Space" => ("Espacio", "Space"),
        "Delete" => ("Supr", "Del"),
        "Insert" => ("Insert", "Ins"),
        "Print" => ("Impr Pant", "PrtSc"),
        "Page Up" => ("Re Pág", "PgUp"),
        "Page Down" => ("Av Pág", "PgDn"),
        "Home" => ("Inicio", "Home"),
        "End" => ("Fin", "End"),
        "Mon Brightness Cycle" => ("Brillo", "Brightness"),
        "Kbd Brightness Up" => ("Luz +", "Light +"),
        "Kbd Brightness Down" => ("Luz −", "Light −"),
        "Kbd Light On Off" => ("Luz", "Light"),
        _ => return None,
    })
}
/// It has a picture and no letter, and is not an arrow.
pub fn pictured(key: &str) -> bool {
    picture(key).is_some() && !matches!(key, "Left" | "Right" | "Up" | "Down" | "BackSpace")
}
fn face(key: &str) -> Face {
    match (picture(key), named(key)) {
        (Some((glyph, ..)), _) => Face::Glyph(glyph),
        (_, Some((es, en))) => Face::Text(tr(es, en).into()),
        _ => Face::Text(key.into()),
    }
}
/// What a key is looked for by.
pub fn names(key: &str) -> Vec<String> {
    let more = picture(key).map(|p| [p.1, p.2]).or_else(|| named(key).map(|n| [n.0, n.1]));
    std::iter::once(key.to_owned()).chain(more.into_iter().flatten().map(str::to_owned)).collect()
}

/// How the keys of the page look, or the ones of Ajustes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cap {
    /// A flat box, as everything in the menus.
    Flat,
    /// With its side under it.
    Solid,
}

/// How far down a key goes.
fn depth(h: f32) -> f32 {
    (h * 0.09).clamp(2.0, 4.0).round()
}
fn font(cap: Cap, h: f32) -> f32 {
    match cap {
        // 13 on a row, 24 on the big ones.
        Cap::Flat => (h * 0.3 + 5.8).round(),
        Cap::Solid => (h * 0.42).clamp(11.0, 25.0).round(),
    }
}
/// As wide as on a keyboard, more or less: the letters are square, Tab and
/// Super wider, the space bar the widest.
fn width(cap: Cap, face: &Face, key: &str, h: f32) -> f32 {
    let Face::Text(t) = face else { return h };
    let n = t.chars().count() as f32;
    match (key, cap) {
        ("Space", _) => h * 2.9,
        _ if n < 2.0 => h,
        (_, Cap::Flat) => (n * font(cap, h) * 0.5 + h * 0.6).max(h * 1.2),
        (_, Cap::Solid) => (n * font(cap, h) * 0.53 + h * 0.62).max(h * 1.2),
    }
    .round()
}

/// A key `h` tall, sunk `down` (0..=1).
pub fn key(cap: Cap, name: &str, h: f32, down: f32) -> Element<Msg> {
    let face = face(name);
    let w = width(cap, &face, name, h);
    let label = match face {
        Face::Text(t) => k::label(t, font(cap, h), FontWeight::Bold).halign(Align::Center).valign(Align::Center),
        Face::Glyph(code) => k::glyph(code, (h * if cap == Cap::Flat { 0.56 } else { 0.5 }).round()),
    };
    let e = ui::row(vec![label.expand(true)]).halign(Align::Start).valign(Align::Start);
    if cap == Cap::Flat {
        // Down it is on, as whatever else is on, and goes down a hair.
        let sunk = (h * 0.035 * down).round();
        return e.with(|s| {
            (s.width, s.height) = (Some(w), Some(h));
            (s.margin.top, s.margin.bottom) = (sunk, -sunk);
            s.radius = Radius::all((h * 0.12 + 4.0).round());
            if theme::is_glass() {
                // A key, however big it is: with rounder corners the engine makes it a capsule.
                s.radius = Radius::all((h * 0.12 + 4.0).round().min(7.5));
                s.fill(ui::Fill::drop(theme::notch_gel(), down));
                return k::inked(s, k::text(), down);
            }
            s.background = Some(p::on_soft().0.mix(p::raised(), down));
            (s.color, s.raw_color) = (Some(p::on_ink().mix(k::text(), down)), true);
        });
    }
    let d = depth(h);
    let sunk = (d * down).round();
    e.with(|s| {
        s.width = Some(w);
        s.height = Some(h - d);
        s.margin.top = sunk;
        s.margin.bottom = d - sunk;
        s.radius = Radius::all((h * 0.24).round());
        if theme::is_glass() {
            // Its side is the shade it leaves, that goes with it.
            s.fill(ui::Fill::drop(theme::notch_gel(), down));
            return k::inked(s, k::text(), down);
        }
        s.background = Some(k::accent().mix(k::key_face(), down));
        s.color = Some(k::on_accent().mix(k::text(), down));
        let edge = k::accent().mix(k::key_edge(), down).mix(k::key_edge(), 0.55);
        // Its side, and a hairline all around that sets it apart from a card.
        s.shadows = vec![
            Shadow { x: 0.0, y: d - sunk, blur: 0.0, spread: 0.0, color: edge, inset: false },
            Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, color: k::key_edge().alpha(if down > 0.5 { 0.2 } else { 0.5 }), inset: false },
        ];
    })
}

/// What is not a key among them: the dots between the first and the last of
/// many, the arrow of what goes back.
fn aside(cap: Cap, glyph: &str, h: f32) -> Element<Msg> {
    let e = k::glyph(glyph, (h * 0.55).round());
    if cap == Cap::Flat { p::dimmed(e) } else { k::dim(e) }
}

// ---------------------------------------------------------------- pictures

/// Draws in a box of its own units, `w` wide.
struct Sketch {
    pm: Pixmap,
    scale: f32,
}
impl Sketch {
    fn new(w: u32, h: u32, units: f32) -> Option<Self> {
        Some(Self { pm: Pixmap::new(w, h)?, scale: w as f32 / units })
    }
    fn paint(c: Color) -> Paint<'static> {
        let mut p = Paint { anti_alias: true, ..Default::default() };
        p.set_color_rgba8(c.r, c.g, c.b, c.a);
        p
    }
    fn at(&self, x: f32, y: f32) -> Transform {
        Transform::from_scale(self.scale, self.scale).pre_translate(x, y)
    }
    fn rect(&mut self, (x, y, w, h): (f32, f32, f32, f32), r: f32, c: Color) {
        if let Some(p) = ui::rrect(w, h, r) {
            let at = self.at(x, y);
            self.pm.fill_path(&p, &Self::paint(c), FillRule::Winding, at, None);
        }
    }
    /// Nothing there: every pixel it touches.
    fn clear(&mut self, (x, y, w, h): (f32, f32, f32, f32)) {
        let (wide, tall) = (self.pm.width() as usize, self.pm.height() as usize);
        let ends = |from: f32, long: f32, most: usize| {
            ((from * self.scale).floor().max(0.0) as usize, (((from + long) * self.scale).ceil() as usize).min(most))
        };
        let ((x0, x1), (y0, y1)) = (ends(x, w, wide), ends(y, h, tall));
        for row in self.pm.data_mut().chunks_exact_mut(wide * 4).take(y1).skip(y0) {
            row[x0.min(x1) * 4..x1 * 4].fill(0);
        }
    }
    fn ring(&mut self, (x, y, w, h): (f32, f32, f32, f32), r: f32, width: f32, c: Color) {
        if let Some(p) = ui::rrect(w, h, r) {
            let at = self.at(x, y);
            self.pm.stroke_path(&p, &Self::paint(c), &Stroke { width, ..Default::default() }, at, None);
        }
    }
    fn line(&mut self, points: &[(f32, f32)], width: f32, c: Color) {
        let mut p = PathBuilder::new();
        for (i, (x, y)) in points.iter().enumerate() {
            if i == 0 { p.move_to(*x, *y) } else { p.line_to(*x, *y) }
        }
        if let Some(p) = p.finish() {
            let s = Stroke { width, line_cap: LineCap::Round, line_join: tiny_skia::LineJoin::Round, ..Default::default() };
            let at = self.at(0.0, 0.0);
            self.pm.stroke_path(&p, &Self::paint(c), &s, at, None);
        }
    }
}

/// The colors of a picture: its outline, its body and what is lit.
#[derive(Clone, Copy, Hash, PartialEq)]
struct Ink {
    line: Color,
    body: Color,
    lit: Color,
}
fn ink() -> Ink {
    Ink { line: k::text2(), body: k::key_face(), lit: k::accent() }
}

fn picture_of(w: f32, h: f32, tag: impl std::hash::Hash, i: Ink, units: f32, draw: impl Fn(&mut Sketch, Ink) + Send + Sync + 'static) -> Element<Msg> {
    ui::canvas(gen((tag, i)), move |w, h| {
        let mut s = Sketch::new(w, h, units)?;
        draw(&mut s, i);
        Some(s.pm)
    })
    .expand(false)
    .halign(Align::Start)
    .valign(Align::Center)
    .with(|s| {
        s.width = Some(w.round());
        s.height = Some(h.round());
    })
}

/// A mouse `h` tall with one of its parts lit, `down` of it.
fn mouse(button: Button, h: f32, down: f32) -> Element<Msg> {
    let i = ink();
    let drags = matches!(button, Button::Drag | Button::DragRight);
    // With an arrow beside it: it moves.
    let units = if drags { 34.0 } else { 20.0 };
    let steps = (down * 4.0).round() as u8;
    picture_of(h * units / 28.0, h, ("mouse", button, steps), i, units, move |s, i| {
        let soft = i.lit.mix(i.body.alpha(1.0), 0.55 + 0.45 * f32::from(steps) / 4.0);
        let body = (1.0, 1.0, 18.0, 26.0);
        s.rect(body, 9.0, i.body.mix(i.line.alpha(0.0), 0.96));
        // The halves of its top, inside the outline.
        let half = |right: bool| {
            let mut p = PathBuilder::new();
            let (x, turn) = if right { (10.0, 1.0) } else { (10.0, -1.0) };
            p.move_to(x, 1.0);
            p.cubic_to(x + turn * 5.0, 1.0, x + turn * 9.0, 5.0, x + turn * 9.0, 10.0);
            p.line_to(x + turn * 9.0, 12.0);
            p.line_to(x, 12.0);
            p.close();
            p.finish()
        };
        let lit = match button {
            Button::Left | Button::Drag => half(false),
            Button::Right | Button::DragRight => half(true),
            _ => None,
        };
        if let Some(p) = lit {
            let at = s.at(0.0, 0.0);
            s.pm.fill_path(&p, &Sketch::paint(soft), FillRule::Winding, at, None);
        }
        s.line(&[(1.0, 12.0), (19.0, 12.0)], 1.4, i.line);
        s.line(&[(10.0, 1.0), (10.0, 12.0)], 1.4, i.line);
        let wheel = matches!(button, Button::Wheel | Button::Middle);
        s.rect((7.6, 4.0, 4.8, 8.0), 2.4, if wheel { soft } else { i.line });
        s.ring(body, 9.0, 1.7, i.line);
        if button == Button::Wheel {
            s.line(&[(7.0, 17.6), (10.0, 15.4), (13.0, 17.6)], 1.5, i.lit);
            s.line(&[(7.0, 21.4), (10.0, 23.6), (13.0, 21.4)], 1.5, i.lit);
        }
        if drags {
            s.line(&[(23.0, 14.0), (32.0, 14.0)], 1.8, i.lit);
            s.line(&[(28.5, 10.5), (32.0, 14.0), (28.5, 17.5)], 1.8, i.lit);
        }
    })
}

fn swipe(dir: Swipe, h: f32) -> Element<Msg> {
    picture_of(h * 40.0 / 28.0, h, ("pad", dir), ink(), 40.0, move |s, i| {
        let pad = (1.0, 1.0, 38.0, 26.0);
        s.rect(pad, 5.0, i.body);
        s.ring(pad, 5.0, 1.7, i.line);
        match dir {
            Swipe::Sides => {
                for x in [15.0, 20.0, 25.0] {
                    s.rect((x - 1.9, 12.1, 3.8, 3.8), 1.9, i.lit);
                }
                s.line(&[(10.0, 10.6), (6.6, 14.0), (10.0, 17.4)], 1.7, i.lit);
                s.line(&[(30.0, 10.6), (33.4, 14.0), (30.0, 17.4)], 1.7, i.lit);
            }
            Swipe::Up => {
                for x in [15.0, 20.0, 25.0] {
                    s.rect((x - 1.9, 16.6, 3.8, 3.8), 1.9, i.lit);
                }
                s.line(&[(15.6, 11.0), (20.0, 6.8), (24.4, 11.0)], 1.7, i.lit);
            }
        }
    })
}

/// A small screen: `lit` is what counts of it.
fn screen(h: f32, tag: &'static str, draw: impl Fn(&mut Sketch, Ink) + Send + Sync + 'static) -> Element<Msg> {
    picture_of(h * 40.0 / 28.0, h, tag, ink(), 40.0, move |s, i| {
        s.rect((1.0, 1.0, 38.0, 26.0), 4.0, i.body);
        draw(s, i);
        s.ring((1.0, 1.0, 38.0, 26.0), 4.0, 1.7, i.line);
    })
}

fn spot(at: Spot, h: f32) -> Element<Msg> {
    let glyph = match at {
        Spot::Workspaces => {
            return picture_of(h * 44.0 / 28.0, h, "ws", ink(), 44.0, |s, i| {
                s.rect((1.0, 5.0, 42.0, 18.0), 9.0, i.body);
                s.ring((1.0, 5.0, 42.0, 18.0), 9.0, 1.5, i.line);
                s.rect((7.0, 11.0, 13.0, 6.0), 3.0, i.lit);
                for x in [24.0, 32.0] {
                    s.rect((x, 11.5, 5.0, 5.0), 2.5, i.line);
                }
            })
        }
        Spot::Notch => {
            return screen(h, "notch", |s, i| s.rect((11.0, -4.0, 18.0, 12.0), 4.0, i.lit));
        }
        Spot::Edge => {
            return screen(h, "edge", |s, i| s.rect((21.0, 4.0, 15.0, 20.0), 2.0, i.lit));
        }
        Spot::Controls => k::ic::CONTROLS_PANEL,
        Spot::Bell => g::BELL,
        Spot::Tray => g::CARET_UP,
        Spot::App => APP,
    };
    let i = ink();
    let size = (h * 0.86).round();
    ui::row(vec![k::glyph(glyph, (h * 0.5).round()).expand(true)]).halign(Align::Start).valign(Align::Center).with(|s| {
        s.width = Some(size);
        s.height = Some(size);
        s.radius = Radius::all((size * 0.4).round());
        s.background = Some(i.body);
        s.border_width = 1.0;
        s.border_color = Some(i.line.alpha(0.6));
        s.color = Some(k::text());
    })
}

// ---------------------------------------------------------------- the keyboard

/// The rows of a laptop's keyboard: each key and how wide it is. The ones on
/// the right that say the same as one on the left have no name.
#[rustfmt::skip]
const KEYBOARD: [&[(&str, f32)]; 6] = [
    &[("Esc", 1.0), ("F1", 1.0), ("F2", 1.0), ("F3", 1.0), ("F4", 1.0), ("F5", 1.0), ("F6", 1.0), ("F7", 1.0), ("F8", 1.0), ("F9", 1.0), ("F10", 1.0), ("F11", 1.0), ("F12", 1.0), ("Insert", 1.0), ("Print", 1.0), ("Delete", 1.0)],
    &[("`", 1.0), ("1", 1.0), ("2", 1.0), ("3", 1.0), ("4", 1.0), ("5", 1.0), ("6", 1.0), ("7", 1.0), ("8", 1.0), ("9", 1.0), ("0", 1.0), ("-", 1.0), ("=", 1.0), ("BackSpace", 2.0), ("Home", 1.0)],
    &[("Tab", 1.5), ("Q", 1.0), ("W", 1.0), ("E", 1.0), ("R", 1.0), ("T", 1.0), ("Y", 1.0), ("U", 1.0), ("I", 1.0), ("O", 1.0), ("P", 1.0), ("[", 1.0), ("]", 1.0), ("\\", 1.5), ("Page Up", 1.0)],
    &[("Caps Lock", 1.75), ("A", 1.0), ("S", 1.0), ("D", 1.0), ("F", 1.0), ("G", 1.0), ("H", 1.0), ("J", 1.0), ("K", 1.0), ("L", 1.0), (";", 1.0), ("'", 1.0), ("Enter", 2.25), ("Page Down", 1.0)],
    &[("Shift", 2.25), ("Z", 1.0), ("X", 1.0), ("C", 1.0), ("V", 1.0), ("B", 1.0), ("N", 1.0), ("M", 1.0), (",", 1.0), (".", 1.0), ("/", 1.0), ("", 1.75), ("Up", 1.0), ("End", 1.0)],
    &[("Ctrl", 1.25), ("Super", 1.25), ("Alt", 1.25), ("Space", 6.25), ("", 1.5), ("", 1.5), ("Left", 1.0), ("Down", 1.0), ("Right", 1.0)],
];
/// All the rows are as wide.
const UNITS: f32 = 16.0;
/// How tall a key is of how wide.
const TALL: f32 = 0.88;

/// Every key and its place: x, y and how wide it is.
fn keys() -> impl Iterator<Item = (&'static str, (f32, f32, f32))> {
    KEYBOARD.iter().enumerate().flat_map(|(y, row)| {
        row.iter().scan(0.0, move |x, (name, wide)| {
            let at = *x;
            *x += wide;
            Some((*name, (at, y as f32 * TALL, *wide)))
        })
    })
}

/// What is drawn of a key, a bit smaller while it is `down`.
fn body((x, y, wide): (f32, f32, f32), down: f32) -> (f32, f32, f32, f32) {
    let edge = 0.07 + 0.05 * down;
    (x + edge, y + edge, wide - 2.0 * edge, TALL - 2.0 * edge)
}

/// The keyboard with nothing pressed, drawn once for each size: of what moves
/// on it only the keys that do are drawn again.
fn at_rest(w: u32, h: u32, c: Color) -> Option<Pixmap> {
    type Kept = Option<((u32, u32, Color), Pixmap)>;
    thread_local!(static KEPT: std::cell::RefCell<Kept> = const { std::cell::RefCell::new(None) });
    KEPT.with_borrow_mut(|kept| {
        if let Some((_, pm)) = kept.as_ref().filter(|k| k.0 == (w, h, c)) {
            return Some(pm.clone());
        }
        let mut s = Sketch::new(w, h, UNITS)?;
        keys().for_each(|(_, key)| s.rect(body(key, 0.0), 0.2, c));
        *kept = Some(((w, h, c), s.pm.clone()));
        Some(s.pm)
    })
}

/// How tall the keyboard is, `w` wide.
pub fn board_height(w: f32) -> f32 {
    (w / UNITS * TALL * KEYBOARD.len() as f32).round()
}

/// Where the keys of `way` are on a keyboard `w` wide, in the accent, and a bit
/// smaller while they are down; None if none of them is on it.
pub fn board(way: &Way, w: f32, down: impl Fn(bool, usize) -> f32) -> Option<Element<Msg>> {
    // A few steps are enough, and they are the same picture again.
    let step = |d: f32| (d * 6.0).round() as u8;
    let mut lit: Vec<(String, u8)> = Vec::new();
    for (n, (_, p)) in way.keys.iter().enumerate() {
        let Press::Key(name) = p else { continue };
        lit.push((name.clone(), step(down(false, n))));
    }
    let has = |name: &str| KEYBOARD.iter().flat_map(|r| r.iter()).any(|(k, _)| *k == name);
    if !lit.iter().any(|(k, _)| has(k)) {
        return None;
    }
    lit.extend(MODS.iter().filter(|(bit, _)| way.mods & bit > 0).enumerate().map(|(n, (_, name))| (name.to_string(), step(down(true, n)))));
    let colors = (k::accent(), k::common());
    let canvas = ui::canvas(gen(("keyboard", lit.clone(), colors)), move |w, h| {
        let colors = (ink::here(colors.0), ink::here(colors.1));
        let mut s = Sketch { pm: at_rest(w, h, colors.1)?, scale: w as f32 / UNITS };
        for (name, key) in keys() {
            let Some((_, sunk)) = lit.iter().find(|(k, _)| k == name) else { continue };
            s.clear(body(key, 0.0));
            s.rect(body(key, f32::from(*sunk) / 6.0), 0.2, colors.0);
        }
        Some(s.pm)
    });
    Some(canvas.expand(false).halign(Align::Center).valign(Align::Center).with(|s| {
        s.width = Some(w);
        s.height = Some(board_height(w));
    }))
}

// ---------------------------------------------------------------- a way

/// `press` `h` tall, sunk `down`.
fn press(cap: Cap, p: &Press, h: f32, down: f32) -> Element<Msg> {
    match p {
        Press::Key(name) => key(cap, name, h, down),
        Press::Place(at) => spot(*at, h),
        Press::Mouse(b) => mouse(*b, h, down),
        Press::Swipe(d) => swipe(*d, h),
        Press::Corner => screen(h, "corner", |s, i| s.rect((-6.0, -6.0, 18.0, 16.0), 5.0, i.lit)),
    }
}

fn gap(cap: Cap, h: f32) -> f32 {
    match (cap, h < 30.0) {
        (Cap::Flat, true) => 4.0,
        (Cap::Flat, false) => 6.0,
        (Cap::Solid, true) => 3.0,
        (Cap::Solid, false) => 5.0,
    }
}

/// The keys of `way`. `down(None)` is how sunk the modifiers are, by their
/// place, and `down(Some)` its other keys. `all`: every one of a series, not
/// only its ends.
pub fn way(cap: Cap, way: &Way, h: f32, all: bool, down: impl Fn(bool, usize) -> f32) -> Element<Msg> {
    let mut parts: Vec<Element<Msg>> = Vec::new();
    for (n, (_, name)) in MODS.iter().filter(|(bit, _)| way.mods & bit > 0).enumerate() {
        parts.push(key(cap, name, h, down(true, n)));
    }
    let short = way.run && !all;
    let last = way.keys.len().saturating_sub(1);
    for (n, (_, p)) in way.keys.iter().enumerate() {
        if short && n > 0 && n < last {
            if n == 1 {
                parts.push(aside(cap, DOTS, h));
            }
            continue;
        }
        parts.push(press(cap, p, h, down(false, n)));
    }
    if way.back {
        parts.push(aside(cap, BACK, h));
    }
    ui::row(parts).spacing(gap(cap, h)).halign(Align::Start).valign(Align::Center).with(|s| s.height = Some(h))
}

/// How wide that is.
pub fn way_width(cap: Cap, way: &Way, h: f32, all: bool) -> f32 {
    let key = |name: &str| width(cap, &face(name), name, h);
    let mut each: Vec<f32> = MODS.iter().filter(|(bit, _)| way.mods & bit > 0).map(|(_, name)| key(name)).collect();
    let short = way.run && !all;
    for (n, (_, p)) in way.keys.iter().enumerate() {
        if short && n > 0 && n + 1 < way.keys.len() {
            if n == 1 {
                each.push(h * 0.55);
            }
            continue;
        }
        each.push(match p {
            Press::Key(name) => key(name),
            Press::Mouse(Button::Drag | Button::DragRight) => h * 34.0 / 28.0,
            Press::Mouse(_) => h * 20.0 / 28.0,
            Press::Place(Spot::Workspaces) => h * 44.0 / 28.0,
            Press::Place(Spot::Notch | Spot::Edge) | Press::Swipe(_) | Press::Corner => h * 40.0 / 28.0,
            Press::Place(_) => h * 0.86,
        });
    }
    if way.back {
        each.push(h * 0.55);
    }
    each.iter().map(|w| w.round()).sum::<f32>() + gap(cap, h) * (each.len() as f32 - 1.0).max(0.0)
}

/// The biggest of `sizes` with which `way` fits in `room`.
pub fn fits(cap: Cap, w: &Way, room: f32, all: bool, sizes: &[f32]) -> Option<f32> {
    sizes.iter().copied().find(|h| way_width(cap, w, *h, all) <= room)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::data::{ALT, SUPER};

    #[test]
    fn the_rows_of_the_keyboard_end_together() {
        for (y, row) in KEYBOARD.iter().enumerate() {
            assert_eq!(row.iter().map(|k| k.1).sum::<f32>(), UNITS, "row {y}");
        }
        // Up is over Down.
        let left = |y: usize, name: &str| KEYBOARD[y].iter().take_while(|k| k.0 != name).map(|k| k.1).sum::<f32>();
        assert_eq!(left(4, "Up"), left(5, "Down"));
        let on = |name: &str| board(&Way { mods: SUPER, keys: vec![(0, Press::Key(name.into()))], ..Way::default() }, 380.0, |_, _| 0.0).is_some();
        assert!(on("D") && on("Page Up") && on("`") && !on("Audio Mute"));
    }

    /// Drawn over the one at rest it is the one drawn whole, key by key.
    #[test]
    fn only_the_keys_that_move_are_drawn_again() {
        let way = Way { mods: SUPER, keys: vec![(0, Press::Key("D".into()))], ..Way::default() };
        for (down, w, h) in [(0.0, 420, 139), (0.5, 420, 139), (1.0, 420, 139), (0.5, 333, 110)] {
            let el = board(&way, 380.0, |_, _| down).unwrap();
            let ui::Kind::Canvas { draw, .. } = &el.kind else { panic!("a canvas") };
            let got = draw(w, h).unwrap();
            let mut whole = Sketch::new(w, h, UNITS).unwrap();
            for (name, key) in keys() {
                let lit = matches!(name, "D" | "Super");
                whole.rect(body(key, if lit { down } else { 0.0 }), 0.2, if lit { k::accent() } else { k::common() });
            }
            assert!(got.data() == whole.pm.data(), "{w}x{h} at {down}");
        }
    }

    #[test]
    fn keys_are_as_wide_as_on_a_keyboard() {
        let w = |name: &str| width(Cap::Flat, &face(name), name, 40.0);
        assert_eq!((w("A"), w("1"), w("Left"), w("Audio Mute")), (40.0, 40.0, 40.0, 40.0));
        assert!(w("Tab") > w("A") && w("Super") > w("Tab") && w("Space") > w("Super"), "{} {} {}", w("Tab"), w("Super"), w("Space"));
        // The laid out keys take what was counted.
        for (name, cap) in ["Super", "F10", "Enter", "Print", "Left"].into_iter().flat_map(|n| [(n, Cap::Flat), (n, Cap::Solid)]) {
            let way = Way { mods: SUPER | ALT, keys: vec![(0, Press::Key(name.into()))], ..Way::default() };
            let el = super::way(cap, &way, 40.0, false, |_, _| 0.0).key("w");
            let (.., wide, _) = ui::locate(&ui::row(vec![el]), 900.0, 100.0, "w").unwrap();
            let counted = way_width(cap, &way, 40.0, false);
            assert!((wide - counted).abs() < 1.5, "{name}: {wide} {counted}");
        }
    }

    #[test]
    fn every_key_says_what_it_is() {
        assert_eq!(face("Left"), Face::Glyph(ARROWS[0]));
        assert_eq!(face("Audio Raise Volume"), Face::Glyph(g::SPEAKER));
        assert_eq!(face("F4"), Face::Text("F4".into()));
        assert!(names("Page Up").contains(&"Re Pág".to_owned()));
        assert!(pictured("Display") && !pictured("Up") && !pictured("Tab"));
    }
}
