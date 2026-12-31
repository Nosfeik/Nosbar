//! Ajustes beside the notch: the same pages with the notch's look. The
//! builders of `views::settings*` come here for each piece while it is on
//! (`theme::notch_look`); without the notch they draw their own.

use super::notch::kit::{self as k, g, ic};
use super::notch::list::cursor;
use super::pildora::settings::phosphor;
use super::settings::{flow, PAGE, WINDOW};
use super::{BarPos, Msg};
use crate::settings::{tr, Val};
use crate::ui::{self, tween, Align, Color, Edges, Element, Font, FontWeight, Nav, Radius, Style};

pub use crate::theme::notch_look as on;

/// A control of a row, and what goes inside its box.
pub const CONTROL: f32 = 36.0;
const EDGE: f32 = k::EDGE;
const INNER: f32 = CONTROL - 2.0 * EDGE;
const ROUND: f32 = 12.0;
const ROUND_IN: f32 = ROUND - EDGE;
/// Buttons in a row of a list.
const BUTTON: f32 = 32.0;
const SLIDER: f32 = 220.0;
/// What a slider says beside it.
const VALUE: f32 = 52.0;

/// The widest a picture of the screen gets.
const SCREEN: f32 = 152.0;

const SUN_HORIZON: &str = "\u{e5b6}";
const NOTHING: &str = "\u{e3de}"; // prohibit

fn fill(c: impl Into<ui::Fill>) -> Style {
    let mut s = Style::new();
    s.fill(c);
    s
}

// ---------------------------------------------------------------- text

/// The kit has three sizes; the pages ask for more.
pub fn size(px: f32) -> f32 {
    match px {
        _ if !on() => px,
        ..=12.5 => k::SMALL,
        ..=15.0 => k::BODY,
        _ => px,
    }
}

/// A glyph of the pages, in the notch's icon font, or one of our own.
pub fn glyph(nerd: &str, size: f32) -> Element<Msg> {
    let e = match phosphor(nerd) {
        Some(code) => k::glyph(code, size),
        None => k::glyph(nerd, size).with(|s| s.font = Some(if !("\u{f000}".."\u{100000}").contains(&nerd) { Font::Phosphor } else { Font::Nerd })),
    };
    e.with(|s| s.font_weight = Some(FontWeight::Normal))
}

// ---------------------------------------------------------------- controls

pub fn switch(on: bool, msg: Msg, key: String) -> Element<Msg> {
    let x = k::flip(&format!("{WINDOW}/{key}"), on);
    let (long, at) = k::knob_at(x, 18.0, 38.0);
    let knob = ui::row(vec![]).valign(Align::Center).halign(Align::Start).with(|s| {
        s.width = Some(long);
        s.height = Some(18.0);
        s.radius = Radius::all(9.0);
        s.fill(k::knob(k::on_accent(), k::knob_off(), x));
        s.margin.left = 3.0 + at;
    });
    ui::overlay(vec![knob])
        .halign(Align::End)
        .valign(Align::Center)
        .with(|s| {
            s.width = Some(44.0);
            s.height = Some(24.0);
            s.radius = Radius::all(12.0);
            s.fill(k::turned(x, k::track_off().0));
        })
        .hover(fill(k::turned(x, k::track_off().1)))
        .on_click(msg)
        .key(key)
}

/// One of the choices of `segments`.
pub struct Choice {
    pub icon: Option<&'static str>,
    pub text: String,
    pub on: bool,
    pub msg: Msg,
    pub key: String,
}

impl Choice {
    pub fn new(text: impl Into<String>, on: bool, msg: Msg, key: String) -> Self {
        Self { icon: None, text: text.into(), on, msg, key }
    }

    fn face(&self) -> Element<Msg> {
        let mut parts: Vec<_> = self.icon.map(|i| k::glyph(i, 16.0)).into_iter().collect();
        parts.push(k::bold(self.text.as_str()).valign(Align::Center));
        ui::row(parts).spacing(6.0).halign(Align::Center).expand(true)
    }

    fn slot(&self) -> Element<Msg> {
        ui::row(vec![self.face()]).with(|s| {
            s.height = Some(INNER);
            s.padding = Edges::vh(0.0, 12.0);
        })
    }

    /// The one in use is on the accent, unless its box is not `still` there.
    fn button(self, still: bool) -> Element<Msg> {
        let e = self.slot().with(|s| {
            s.radius = Radius::all(ROUND_IN);
            if self.on && still {
                s.fill(k::picked());
                s.color = Some(k::on_row());
            } else if crate::theme::is_glass() {
                (s.color, s.raw_color) = (Some(k::unchosen(k::text())), true);
            }
        });
        let e = e.key(self.key);
        if self.on { e } else { e.hover(k::lights(k::common_hover())).on_click(self.msg) }
    }
}

/// What a choice of a row looks like, if a picture says it. The ones of the
/// bar have it on its own edge.
pub fn picture(key: &str, value: &str) -> Option<&'static str> {
    let at = |top, left, right| crate::settings::with(|s| match BarPos::parse(s.bar_position()) {
        Some(BarPos::Left) => left,
        Some(BarPos::Right) => right,
        _ => top,
    });
    Some(match (key, value) {
        ("notch.place", "sym") => at(ic::BAR_TOP_SYM, ic::BAR_LEFT_SYM, ic::BAR_RIGHT_SYM),
        ("notch.place", "even") => at(ic::BAR_TOP_EVEN, ic::BAR_LEFT_EVEN, ic::BAR_RIGHT_EVEN),
        ("notch.place", "center") => at(ic::BAR_TOP_CENTER, ic::BAR_SIDE_CENTER, ic::BAR_SIDE_CENTER),
        ("notch.scroll", "volume") => g::SPEAKER,
        ("notch.scroll", "track") => g::NEXT,
        ("dock.length", "icons") => ic::DOCK_SHORT,
        ("dock.length", "edge") => ic::DOCK_WHOLE_EDGE,
        ("dock.indicator", "dashes") => ic::MARK_DASHES,
        ("dock.indicator", "dots") => ic::MARK_DOTS,
        ("dock.indicator", "line") => ic::MARK_LINE,
        ("dock.click", "cycle") => ic::NEXT_WINDOW,
        ("dock.click", "minimize") => ic::MINIMIZE,
        ("dock.click", "previews") => ic::PREVIEWS,
        // As in the controls of a recording.
        ("recorder.keys", "shortcuts") => ic::PRESSED,
        ("recorder.keys", "all") => ic::KEYBOARD,
        ("recorder.keys", "off") => NOTHING,
        ("dock.wheel", "none") => NOTHING,
        ("dock.wheel", "windows") => ic::WINDOWS,
        ("dock.wheel", "workspaces") => ic::WORKSPACES,
        _ => return None,
    })
}

/// One out of a few, in a box: the accent slides to the one in use. In more
/// than one line when `room` is short.
pub fn segments(id: &str, choices: Vec<Choice>, room: f32) -> Element<Msg> {
    let on = choices.iter().position(|c| c.on);
    // At the window's own scale: a text cut to its width at 1x loses its end.
    let widths: Vec<f32> = choices.iter().map(|c| ui::measure(c.face(), 4000.0).0.ceil() + 24.0).collect();
    let boxed = |e: Element<Msg>| {
        e.halign(Align::End).valign(Align::Center).nav(Nav::Pick).with(|s| {
            s.padding = Edges::all(EDGE);
            s.radius = Radius::all(ROUND);
            s.fill(k::groove(k::common()));
            k::edge(s, k::line(), 1.5);
        })
    };
    if widths.iter().sum::<f32>() + 2.0 * EDGE > room {
        return boxed(flow(choices.into_iter().map(|c| c.button(true)).collect(), room - 2.0 * EDGE, 0.0, EDGE));
    }
    if let (true, true) = (crate::theme::is_glass(), choices.len() <= ui::glass::lens::CELLS) {
        // The engine has what marks the one in use (`ui::glass::lens`).
        let mut at = [(0.0, 0.0); ui::glass::lens::CELLS];
        let mut x = 0.0;
        for (to, w) in at.iter_mut().zip(&widths) {
            (*to, x) = ((x, *w), x + w);
        }
        let row = |f: &dyn Fn(&Choice) -> Element<Msg>| ui::row(choices.iter().zip(&widths).map(|(c, w)| f(c).with(|s| s.width = Some(*w))).collect());
        let lit = row(&|c| c.slot()).with(|s| (s.color, s.raw_color) = (Some(k::on_row()), true)).untouched();
        let buttons = row(&|c| {
            let e = c.slot().key(c.key.clone()).with(|s| {
                s.radius = Radius::all(ROUND_IN);
                (s.color, s.raw_color) = (Some(k::unchosen(k::text())), true);
            });
            if c.on { e } else { e.hover(k::lights(k::common_hover())).on_click(c.msg.clone()) }
        });
        let way = ui::glass::lens::Way::Cells { n: widths.len(), at, radius: ROUND_IN };
        return boxed(ui::overlay(vec![buttons, lit]).lens(k::held(&format!("{WINDOW}/{id}"), on, way, false)));
    }
    let glide = |what: &str, to: f32| tween::value(&format!("{WINDOW}/{id}/{what}"), to, k::MS);
    let moving = on.and_then(|i| {
        let to = (widths[..i].iter().sum::<f32>(), widths[i]);
        let (x, w) = (glide("x", to.0), glide("w", to.1));
        let lit = || ui::row(choices.iter().zip(&widths).map(|(c, w)| c.slot().with(|s| s.width = Some(*w))).collect());
        ((x, w) != to).then(|| k::passing((x, 0.0), (w, INNER), (widths.iter().sum(), INNER), ROUND_IN, k::picked(), lit()))
    });
    let still = moving.is_none();
    let buttons = choices.into_iter().zip(widths).map(|(c, w)| c.button(still).with(|s| s.width = Some(w)));
    boxed(ui::overlay(std::iter::once(ui::row(buttons.collect())).chain(moving).collect()))
}

/// Less, the value and more. `None`: that end was reached.
pub fn stepper(key: &str, less: Option<Msg>, value: String, more: Option<Msg>) -> Element<Msg> {
    let step = |icon: &str, to: Option<Msg>, name: &str| {
        let e = ui::row(vec![k::glyph(icon, 14.0).expand(true)])
            .with(|s| {
                s.width = Some(INNER);
                s.height = Some(INNER);
                s.radius = Radius::all(ROUND_IN);
                if crate::theme::is_glass() {
                    s.fill(if to.is_some() { k::clear() } else { ui::Fill::frost() });
                }
            })
            .key(format!("settings_step_{key}_{name}"));
        match to {
            Some(m) if crate::theme::is_glass() => e.hover(k::pressable()).pressed(k::pressable()).on_click(m),
            Some(m) => e.hover(fill(k::common_hover())).on_click(m),
            None => e.with(|s| s.color = Some(k::text3())),
        }
    };
    let value = k::bold(value).halign(Align::Center).valign(Align::Center).with(|s| s.min_width = Some(56.0));
    ui::row(vec![step(g::MINUS, less, "minus"), value, step(g::PLUS, more, "plus")])
        .spacing(EDGE)
        .halign(Align::End)
        .valign(Align::Center)
        .nav(Nav::Step)
        .key(format!("settings_steps_{key}"))
        .with(|s| {
            s.padding = Edges::all(EDGE);
            s.radius = Radius::all(ROUND);
            s.fill(k::groove(k::common()));
            k::edge(s, k::line(), 1.5);
        })
}

/// How long a slider is in `room`, with its value.
pub fn slider_in(room: f32) -> f32 {
    room - 8.0 - VALUE
}

/// A slider with its value on the right.
pub fn slider(key: String, value: f32, shown: String, width: Option<f32>, f: impl Fn(f32) -> Msg + Send + Sync + 'static) -> Element<Msg> {
    let bar = k::slider(value, f).key(key).with(|s| s.width = Some(width.unwrap_or(SLIDER)));
    let shown = k::bold(shown).halign(Align::End).valign(Align::Center);
    ui::row(vec![bar.expand(false), ui::row(vec![shown.expand(true)]).with(|s| s.width = Some(VALUE))])
        .spacing(8.0)
        .halign(Align::End)
        .valign(Align::Center)
}

/// The box of a text field, on the window (the search) or on a card.
pub fn field_style(on_window: bool) -> Style {
    let mut s = Style {
        color: Some(k::text()),
        font: Some(Font::Condensed),
        font_size: Some(k::BODY),
        radius: Radius::all(ROUND),
        height: Some(CONTROL),
        ..Style::new()
    };
    s.fill(k::groove(if on_window { k::pane() } else { k::common() }));
    k::edge(&mut s, k::line(), 1.5);
    s
}

/// A button with a text, an icon before it: the accent when it is the one to
/// press.
pub fn button(icon: Option<&str>, text: &str, msg: Msg, key: String, primary: bool) -> Element<Msg> {
    let mut parts: Vec<_> = icon.map(|i| glyph(i, 16.0)).into_iter().collect();
    parts.push(k::bold(text).valign(Align::Center));
    let e = ui::row(vec![ui::row(parts).spacing(6.0).halign(Align::Center).expand(true)]).with(|s| {
        s.height = Some(BUTTON);
        s.radius = Radius::all(10.0);
        s.padding = Edges::vh(0.0, 12.0);
        s.fill(if primary { k::gel() } else { k::clear() });
        s.color = Some(if primary { k::on_accent() } else { k::text() });
    });
    k::states(e, primary).on_click(msg).key(key).valign(Align::Center)
}

/// Only its icon, with no box until the pointer is over it.
pub fn icon_button(icon: &str, msg: Msg, key: String, tip: &str) -> Element<Msg> {
    ui::row(vec![glyph(icon, 16.0).expand(true)])
        .with(|s| {
            s.width = Some(BUTTON);
            s.height = Some(BUTTON);
            s.radius = Radius::all(10.0);
        })
        .hover(k::lights(k::common_hover()))
        .pressed(k::lights(k::common()))
        .on_click(msg)
        .key(key)
        .valign(Align::Center)
        .tooltip(tip)
}

/// A row of a list inside a card; `on`: the one in use.
pub fn item(s: &mut Style, on: bool) {
    s.padding = Edges::vh(4.0, 12.0);
    s.radius = Radius::all(ROUND);
    if on {
        s.fill(k::here());
    }
    s.color = on.then(k::on_row);
}

/// The box of the row in use (`item`) on its way to another one, `y` px down a
/// list `tall` high; `lit`: the rows.
pub fn passing(y: f32, (w, h): (f32, f32), tall: f32, lit: Element<Msg>) -> Element<Msg> {
    k::passing((0.0, y), (w, h), (w, tall), ROUND, k::here(), lit)
}

/// The cell in use among some to pick from.
///
/// They are all buttons, and on glass one that is only a thicker veil was a level or two of 255
/// apart from the rest: it has the edge of any chosen piece.
pub fn chosen(e: Element<Msg>) -> Element<Msg> {
    let e = e.with(|s| {
        s.fill(k::cell(true));
        s.color = Some(k::on_row());
    });
    k::states(e, true)
}

/// What something is, where its button would go.
pub fn badge(text: &str, key: String) -> Element<Msg> {
    ui::row(vec![k::glyph(g::CHECK, 14.0), k::bold(text).valign(Align::Center)])
        .spacing(6.0)
        .with(|s| {
            s.height = Some(BUTTON);
            s.padding = Edges::vh(0.0, 12.0);
            s.radius = Radius::all(10.0);
            s.fill(if crate::theme::is_glass() { ui::Fill::drop(k::accent_soft(), 1.0) } else { k::accent_soft().into() });
            s.color = Some(k::accent_ink());
        })
        .key(key)
        .valign(Align::Center)
}

/// How wide a wallpaper is, inside its border, for `n` of them to fill a line
/// with `gap` between them.
pub fn cell(room: f32, n: usize, gap: f32) -> f32 {
    ((room - (n - 1) as f32 * gap) / n as f32).floor() - 10.0
}

/// How many cells `wide` fill a line of `room`, at least `gap` apart, and the
/// gap that takes them to its end.
pub fn spread(room: f32, wide: f32, gap: f32) -> (usize, f32) {
    let n = ((room + gap) / (wide + gap)).floor().max(2.0);
    // Never a hair more than the room.
    (n as usize, (((room - n * wide) / (n - 1.0) * 4.0).floor() / 4.0).max(gap))
}

/// A color to pick: the one in use has a ring around it.
pub fn swatch(color: Color, mark: Element<Msg>, on: bool, name: &'static str) -> Element<Msg> {
    // The ring goes around the dot: the pointer's, the keyboard's or its own.
    const DOT: f32 = 32.0;
    let round = |s: &mut Style, d: f32| {
        s.width = Some(d);
        s.height = Some(d);
        s.radius = Radius::all(d / 2.0);
    };
    let d = DOT - 4.0 - 6.0 * tween::value(&format!("{WINDOW}/swatch/{name}"), f32::from(u8::from(on)), k::MS);
    let dot = ui::row(vec![mark.expand(true)]).halign(Align::Center).valign(Align::Center).with(|s| {
        round(s, d);
        s.fill(if crate::theme::is_glass() { ui::Fill::gel(color) } else { color.into() });
    });
    ui::overlay(vec![dot])
        .with(|s| {
            round(s, DOT);
            s.shadows = vec![ring(if on { k::text() } else { Color::TRANSPARENT })];
        })
        .hover(Style { shadows: vec![ring(if on { k::text() } else { k::text3() })], ..Style::new() })
        .tooltip(name)
}

/// 2 px just inside an edge.
pub fn ring(color: Color) -> ui::Shadow {
    ui::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 2.0, color, inset: true }
}

// ---------------------------------------------------------------- the side of the bar

/// The screen with the bar on each side, to pick one.
pub fn sides(sides: &[(&'static str, &'static str, &'static str)], now: &str, room: f32) -> Element<Msg> {
    let width = picture_width(sides.len(), room);
    let cells = sides.iter().map(|&(side, es, en)| {
        let on = side == now;
        let screen = screen(BarPos::parse(side).unwrap_or(BarPos::Top), on, width);
        (side, tr(es, en), on, Msg::Setting("bar.position", Val::Str(side.into())), screen)
    });
    pictures("bar.position", cells.collect())
}

/// The screen of each of `n` pictures.
pub fn picture_width(n: usize, room: f32) -> f32 {
    let n = n as f32;
    (((room - (n - 1.0) * k::GAP) / n).floor() - 24.0).min(SCREEN)
}

/// A value, its name, whether it is the one in use, what picks it and its
/// screen.
pub type Picture = (&'static str, &'static str, bool, Msg, Element<Msg>);

/// One out of a few, each with its picture.
pub fn pictures(id: &str, cells: Vec<Picture>) -> Element<Msg> {
    let n = cells.len();
    pictures_in(id, cells, n)
}

/// The same in lines of `columns`.
pub fn pictures_in(id: &str, cells: Vec<Picture>, columns: usize) -> Element<Msg> {
    let now = cells.iter().find(|c| c.2).map_or("", |c| c.0);
    let cells = cells.into_iter().map(|(value, name, on, msg, screen)| {
        let name = k::bold(name).halign(Align::Center);
        let e = ui::column(vec![screen, name]).spacing(8.0).expand(true).with(|s| {
            s.padding = Edges::trbl(12.0, 12.0, 10.0, 12.0);
            s.radius = Radius::all(ROUND);
            s.fill(k::cell(on));
            s.color = Some(if on { k::on_row() } else { k::text() });
        });
        let e = e.key(format!("settings_seg_{id}_{value}")).nav(Nav::Picture);
        // The one in use too: chosen with the keyboard, it stays there.
        k::states(e, on).on_click(msg)
    });
    let nav = Nav::Grid(format!("settings_seg_{id}_{now}").into());
    let mut lines: Vec<_> = Vec::new();
    let mut cells = cells.peekable();
    while cells.peek().is_some() {
        lines.push(ui::row(cells.by_ref().take(columns.max(1)).collect()).spacing(k::GAP).homogeneous(true));
    }
    match lines.len() {
        1 => lines.remove(0).nav(nav),
        _ => ui::column(lines).spacing(k::GAP).nav(nav),
    }
}

/// A small screen with its bar and a window.
fn screen(side: BarPos, on: bool, width: f32) -> Element<Msg> {
    let to = |v: f32| (v * width / SCREEN).round();
    let (ink, bar) = (if on { k::accent() } else { k::text2() }, 6.0);
    if side != BarPos::Bottom {
        // What hangs from the edge of the screen is not of the color around it.
        return hanging(side, if on { k::text() } else { k::text2() }, width);
    }
    let pill = |w: f32, h: f32| {
        ui::row(vec![]).with(|s| {
            s.width = Some(w);
            s.height = Some(h);
            s.radius = Radius::all(w.min(h) / 2.0);
            s.background = Some(ink);
        })
    };
    let window = ui::row(vec![]).expand(true).with(|s| {
        s.radius = Radius::all(5.0);
        s.background = Some(k::common());
    });
    let mut parts = if side.horizontal() {
        let mut line = vec![ui::row(vec![pill(to(26.0), bar), ui::spacer(), pill(to(26.0), bar)])];
        if side == BarPos::Top {
            line.push(ui::row(vec![]).halign(Align::Center).valign(Align::Start).with(|s| {
                s.width = Some(to(44.0));
                s.height = Some(bar + EDGE);
                s.margin.top = -EDGE;
                s.radius = Radius { tl: 0.0, tr: 0.0, bl: 5.0, br: 5.0 };
                s.background = Some(ink);
            }));
        }
        vec![ui::overlay(line), window]
    } else {
        vec![ui::column(vec![pill(bar, to(22.0)), ui::spacer(), pill(bar, to(14.0)), ui::spacer(), pill(bar, to(22.0))]), window]
    };
    if matches!(side, BarPos::Right | BarPos::Bottom) {
        parts.reverse();
    }
    let parts = if side.horizontal() { ui::column(parts) } else { ui::row(parts) };
    ui::row(vec![parts.spacing(EDGE).expand(true)]).halign(Align::Center).with(|s| {
        s.width = Some(width);
        s.height = Some((width * 0.625).round());
        s.radius = Radius::all(8.0);
        s.padding = Edges::all(EDGE);
        s.background = Some(k::bg());
    })
}

/// The same with the bar that hangs from an edge: its two sides around
/// their corners of the screen and the notch between them.
pub fn hanging(side: BarPos, ink: Color, width: f32) -> Element<Msg> {
    /// The corner of the screen, and the round ones of what hangs.
    const OUT: f32 = 8.0;
    const IN: f32 = 5.0;
    let to = |v: f32| (v * width / SCREEN).round();
    let (top, deep) = (side == BarPos::Top, 6.0 + EDGE);
    let shape = |long: f32, [tl, tr, br, bl]: [f32; 4]| {
        ui::row(vec![]).with(|s| {
            (s.width, s.height) = if top { (Some(long), Some(deep)) } else { (Some(deep), Some(long)) };
            s.radius = Radius { tl, tr, br, bl };
            s.background = Some(ink);
        })
    };
    let (first, notch, last) = match side {
        BarPos::Top => ([OUT, 0.0, IN, 0.0], [0.0, 0.0, IN, IN], [0.0, OUT, 0.0, IN]),
        BarPos::Left => ([OUT, 0.0, IN, 0.0], [0.0, IN, IN, 0.0], [0.0, IN, 0.0, OUT]),
        _ => ([0.0, OUT, 0.0, IN], [IN, 0.0, 0.0, IN], [IN, 0.0, OUT, 0.0]),
    };
    let (ends, middle) = if top { (to(26.0), to(44.0)) } else { (to(22.0), to(14.0)) };
    let pieces = vec![shape(ends, first), ui::spacer(), shape(middle, notch), ui::spacer(), shape(ends, last)];
    let bar = if top { ui::row(pieces) } else { ui::column(pieces) };
    let window = ui::row(vec![]).expand(true).with(|s| {
        s.radius = Radius::all(5.0);
        s.background = Some(k::common());
        s.margin = match side {
            BarPos::Top => Edges::trbl(0.0, EDGE, EDGE, EDGE),
            BarPos::Left => Edges::trbl(EDGE, EDGE, EDGE, 0.0),
            _ => Edges::trbl(EDGE, 0.0, EDGE, EDGE),
        };
    });
    let mut parts = vec![bar, window];
    if side == BarPos::Right {
        parts.reverse();
    }
    let parts = if top { ui::column(parts) } else { ui::row(parts) };
    ui::row(vec![parts.spacing(EDGE).expand(true)]).halign(Align::Center).with(|s| {
        s.width = Some(width);
        s.height = Some((width * 0.625).round());
        s.radius = Radius::all(OUT);
        s.background = Some(k::bg());
    })
}

/// The same without a bar.
pub fn bare(width: f32) -> Element<Msg> {
    let window = ui::row(vec![]).expand(true).with(|s| {
        s.radius = Radius::all(5.0);
        s.background = Some(k::common());
    });
    ui::row(vec![window]).halign(Align::Center).with(|s| {
        s.width = Some(width);
        s.height = Some((width * 0.625).round());
        s.radius = Radius::all(8.0);
        s.padding = Edges::all(EDGE);
        s.background = Some(k::bg());
    })
}

/// How the theme is chosen: one of the two, or by itself.
pub fn themes(now: &str, room: f32) -> Element<Msg> {
    let set = |key, v: &str| Msg::Setting(key, Val::Str(v.into()));
    let choice = |value: &'static str, icon, text: &str| Choice {
        icon: Some(icon),
        text: text.into(),
        on: value == now,
        msg: match value {
            "dark" | "light" => Msg::Many(vec![set("bar.theme_auto", "off"), set("bar.theme", value)]),
            _ => set("bar.theme_auto", value),
        },
        key: format!("settings_seg_bar.theme_{value}"),
    };
    let choices = vec![
        choice("dark", g::MOON, tr("Oscuro", "Dark")),
        choice("light", g::SUN, tr("Claro", "Light")),
        choice("schedule", g::CLOCK, tr("Horario", "Schedule")),
        choice("sun", SUN_HORIZON, tr("Con el sol", "Sunset to sunrise")),
    ];
    segments("bar.theme", choices, room)
}

// ---------------------------------------------------------------- the window

/// Width of the categories, and of their icons alone.
pub const TABS: f32 = 208.0;
pub const TABS_ICONS: f32 = 40.0;
/// The top of both sides: the search, and the title with its buttons.
const HEAD: f32 = 44.0;
/// Left of the list, without the categories: the padding, and the line with
/// its gaps.
const PAGE_PAD: f32 = k::PAD + 2.0 * k::PAD + 1.0;
/// Over and under the list.
const LIST_TOP: f32 = k::PAD + HEAD + k::PAD + k::PAD;
/// On glass, how much further in the list ends: what it cuts and its mark are off the rim.
fn rim() -> (f32, f32) {
    if crate::theme::is_glass() { (6.0, 4.0) } else { (0.0, 0.0) }
}
/// What the page has beside the list, and over and under it.
pub fn page_pad() -> f32 {
    PAGE_PAD + rim().0
}
pub fn list_top() -> f32 {
    LIST_TOP + rim().1
}
/// Right of the rows: the window's padding, with the scroll's mark in it.
pub const GUTTER: f32 = 10.0;
/// Between two rows.
pub const ROW_GAP: f32 = 4.0;
/// What a row spends around its contents.
pub fn row_pad() -> f32 {
    page_pad() + GUTTER + 2.0 * k::RADIUS
}
const TAB: f32 = 40.0;
const TAB_GAP: f32 = 4.0;

/// Roomy on a big monitor, whole on a small one, and with room for its `tabs`
/// if the monitor has it.
pub fn window(screen: ui::Screen, tabs: usize) -> (f32, f32) {
    // Each of them on whole pixels, which can be a bit more than it says.
    let step = (TAB + TAB_GAP).max(ui::whole(TAB) + ui::whole(TAB_GAP));
    let least = (k::PAD + HEAD + k::PAD + tabs as f32 * step - TAB_GAP + k::PAD).clamp(640.0, 860.0);
    let (w, h) = (screen.width as f32, screen.height as f32);
    // In the middle of the screen it is clear of the bar on top: on a small one the
    // last category scrolls.
    let least = least.min((h - 2.0 * super::notch::ZONE - 2.0 * crate::theme::gaps()).max(640.0));
    let even = |v: f32| (v / 4.0).round() * 4.0;
    (even((w * 0.46).clamp(900.0, 1120.0)), even((h * 0.58).clamp(least, 860.0)))
}

/// A category in the sidebar: its icon, its name, where it goes and its id.
pub type Tab = (&'static str, &'static str, Msg, &'static str);

/// The categories, `on` the one on screen. Its box is the highlight of the
/// lists (`list::cursor`): soft, with the ghost at its start under the
/// magnifier of the search, and a transition of the window takes it to the
/// next one under the names (`bar_motion`). Narrow, their icons alone on a soft box.
pub fn tabs(list: Vec<Tab>, on: Option<usize>, wide: bool, highlight: &str) -> Element<Msg> {
    let pad = (TAB - k::ICON) / 2.0;
    let slot = |e: Element<Msg>| e.with(|s| s.height = Some(TAB));
    let line = |cells: Vec<Element<Msg>>| ui::column(cells).spacing(TAB_GAP);
    let back = (0..list.len()).map(|i| {
        if on != Some(i) {
            return slot(ui::row(vec![]));
        }
        let ink = if crate::theme::is_glass() { k::accent_ink() } else { k::accent() };
        let mark = if wide { cursor(ink) } else { fill_box(k::common()) };
        // Under the names: on its way it covers none of them.
        slot(mark.transition_under(highlight.to_owned()))
    });
    let tabs = list.iter().enumerate().map(|(i, (icon, title, msg, id))| {
        let mut parts = vec![glyph(icon, k::ICON).with(|s| s.width = Some(k::ICON))];
        if wide {
            parts.push(k::label(*title, k::BODY, FontWeight::Bold).valign(Align::Center).expand(true));
        }
        let e = ui::row(parts).spacing(TAB_NAME).with(|s| {
            s.padding = Edges { left: if wide { GUTTER_TAB } else { pad }, right: if wide { TAB_END } else { pad }, ..Edges::ZERO };
            s.radius = Radius::all(k::RADIUS);
            s.color = Some(k::text());
        });
        let e = e.on_click(msg.clone()).key(format!("settings_nav_{id}")).transition(format!("settings-nav-{id}"));
        let e = if on == Some(i) { e } else { e.hover(k::lights(k::row_over())).pressed(k::lights(k::common())) };
        slot(if wide { e } else { e.tooltip(*title) })
    });
    ui::overlay(vec![line(back.collect()), line(tabs.collect())])
}
/// Where a category starts, after the ghost's place; from its icon to its
/// name, and what the name leaves at the end.
const GUTTER_TAB: f32 = super::notch::list::GUTTER;
const TAB_NAME: f32 = 8.0;
const TAB_END: f32 = 8.0;

fn fill_box(c: Color) -> Element<Msg> {
    ui::row(vec![]).with(|s| {
        s.fill(if crate::theme::is_glass() { ui::Fill::drop(k::thick(), 1.0) } else { c.into() });
        s.radius = Radius::all(k::RADIUS);
    })
}

/// The search of the window.
pub fn search(inside: Element<Msg>) -> Element<Msg> {
    ui::row(vec![k::dim(k::glyph(g::MAGNIFIER, k::ICON)), inside.valign(Align::Center).expand(true)]).spacing(10.0).with(|s| {
        s.height = Some(HEAD);
        s.radius = Radius::all(k::RADIUS);
        s.padding = Edges::vh(0.0, 14.0);
        s.fill(k::groove(k::pane()));
        k::edge(s, k::line(), 1.5);
    })
}

/// The name of a group of rows.
pub fn group(title: &str, first: bool) -> Element<Msg> {
    k::divider(title).with(|s| s.margin = Edges::trbl(if first { 0.0 } else { 12.0 }, k::RADIUS, 4.0, k::RADIUS))
}

/// What Ajustes and the first run are made of: a pane, as the engine asks what is behind
/// the glass of a window without a panel too.
pub fn ground() -> ui::Fill {
    k::surface()
}

fn box_style(s: &mut Style) {
    s.fill(ground());
    s.color = Some(k::text());
    s.font = Some(Font::Condensed);
    s.font_size = Some(k::BODY);
    s.radius = Radius::all(k::RADIUS_OUT);
    s.shadows = k::shadows();
    s.shadows.push(ring(k::line()));
}

/// The window: the search over the categories, a line, and the page with its
/// title. Narrow, the categories are their icons and the search has the place
/// of the title.
pub fn panel(
    search: Element<Msg>,
    tabs: Element<Msg>,
    title: &str,
    reset: Option<&'static str>,
    list: Element<Msg>,
    (width, height, side): (f32, f32, f32),
) -> Element<Msg> {
    let icons = side < TABS;
    // On its way out or in with its page, as the rows: with pictures of their
    // own there is no other one as big as the page, all but empty, to melt.
    let name = (!icons).then(|| format!("settings-head-{title}"));
    let tabs = ui::scroll("settings_nav", tabs).expand(true);
    let title = k::label(title, k::BIG, FontWeight::Bold).valign(Align::Center).expand(true).with(|s| s.margin.left = k::RADIUS);
    let (left, first) = if icons { (vec![tabs], search.expand(true)) } else { (vec![search, tabs], title) };
    let ghost = |icon, msg, key: String, tip| k::ghost(icon, false, k::CONTROL, msg).key(key).valign(Align::Center).tooltip(tip);
    let mut head = vec![first];
    head.extend(reset.map(|id| ghost(g::UNDO, Msg::SettingsReset(id), format!("settings_reset_{id}"), tr("Restablecer", "Reset")).on_release()));
    // The one that closes stays while the page changes, which goes under it: on glass, that
    // covers nothing, only the list goes, and ends below the head.
    let glass = crate::theme::is_glass();
    let close = ghost(g::X, Msg::Close(WINDOW), "settings_close".into(), tr("Cerrar", "Close")).transition("settings-close").with(|s| {
        if !glass {
            s.background = Some(k::bg());
        }
    });
    let head = ui::row(head).spacing(EDGE).with(|s| {
        s.height = Some(HEAD);
        s.margin.right = k::CONTROL + EDGE + k::PAD;
    });
    let head = match name {
        Some(name) => head.transition(name),
        None => head,
    };
    // Its own width, whatever a row asks for.
    let wide = |e: Element<Msg>| e.with(|s| s.width = Some(width - side - page_pad()));
    let page = if glass {
        wide(ui::column(vec![head, wide(ui::column(vec![list])).transition(PAGE)]).spacing(k::PAD))
    } else {
        wide(ui::column(vec![head, list]).spacing(k::PAD)).transition(PAGE)
    };
    let close = ui::row(vec![close]).halign(Align::End).valign(Align::Start).with(|s| {
        s.height = Some(HEAD);
        s.margin.right = k::PAD;
    });
    let left = ui::column(left).spacing(k::PAD).with(|s| s.width = Some(side));
    ui::row(vec![left, k::vline(), ui::overlay(vec![page, close]).expand(true)]).spacing(k::PAD).with(|s| {
        box_style(s);
        s.width = Some(width);
        s.height = Some(height);
        s.padding = Edges::trbl(k::PAD, rim().0, k::PAD, k::PAD);
        s.margin = Edges::all(crate::theme::gaps());
    })
}

/// A row: its name and its control, on a card.
pub fn row(body: Element<Msg>) -> Element<Msg> {
    body.with(|s| {
        s.padding = Edges::vh(10.0, k::RADIUS);
        s.min_height = Some(CONTROL);
        s.radius = Radius::all(k::RADIUS);
        s.fill(k::well());
    })
}

/// The buttons in a row that is on the accent: theirs is a veil that lets it through, so they are
/// of its ink. On glass that row is a veil itself, and they are what they are.
pub fn on_gel(row: &mut [Element<Msg>]) {
    if crate::theme::is_glass() {
        return;
    }
    // Of the other side of that ink: it reads better on it, never worse.
    let ink = k::on_accent();
    let pale = u32::from(ink.r) + u32::from(ink.g) + u32::from(ink.b) > 384;
    let veil = |much: f32| Some(Color::hex(if pale { 0x000000 } else { 0xffffff }).alpha(much));
    for e in row.iter_mut().filter(|e| e.on_click.is_some() && e.style.background.is_some()) {
        (e.style.background, e.style.color) = (veil(0.13), Some(k::on_accent()));
        e.hover = Some(Box::new(Style { background: veil(0.21), ..Style::new() }));
        e.pressed = Some(Box::new(Style { background: veil(0.30), ..Style::new() }));
    }
}

/// What a detached piece is measured with.
pub fn font() -> Option<Font> {
    on().then_some(Font::Condensed)
}

/// The body of a pane with nothing to see through it: a little lighter in the dark than one
/// is, to be told from the window it is on, and not white in light, where a field is.
pub fn solid() -> Color {
    k::bg().mix(k::text(), if crate::theme::is_light() { 0.94 } else { 0.87 })
}

/// A question over the window: a pane that shows the page it is on (`Style::on_page`), as the
/// ones of the editor. Where there is nothing to see through, or no wish to, it is solid.
pub fn dialog(children: Vec<Element<Msg>>) -> Element<Msg> {
    ui::column(children).spacing(16.0).halign(Align::Center).valign(Align::Center).with(|s| {
        box_style(s);
        if crate::theme::is_glass() {
            s.fill(solid());
            if !crate::theme::contrasted() {
                (s.made, s.rim, s.on_page) = (ui::Made::Glass, 14.0, true);
            }
        }
        s.width = Some(400.0);
        s.padding = Edges::all(20.0);
    })
}

#[cfg(test)]
mod tests {
    use super::super::{settings, settings_p2, ShellApp};
    use super::*;
    use crate::settings::{self as cfg, Settings};
    use crate::theme::{scoped, ColorStyle, Theme};
    use crate::ui::Screen;

    /// Every category has room for its name after the ghost's place and its
    /// icon, at each output's scale.
    #[test]
    fn the_categories_fit_after_the_ghost() {
        let room = TABS - GUTTER_TAB - k::ICON - TAB_NAME - TAB_END;
        for sec in settings::SECTIONS {
            for title in sec.titles() {
                for scale in [1.0, 1.25, 1.5, 5.0 / 3.0, 2.0] {
                    let name = || ui::measure(k::label(title, k::BODY, FontWeight::Bold), 1000.0).0;
                    let w = ui::scale::viewing(ui::scale::Scale::output(scale), name);
                    assert!(w <= room, "{title}: {w} px in {room} at {scale}");
                }
            }
        }
    }

    /// Each category has an icon that no other one has, and the bar's is the
    /// bar on its own edge.
    #[test]
    fn no_two_categories_look_the_same() {
        const EDGES: [BarPos; 4] = [BarPos::Top, BarPos::Left, BarPos::Right, BarPos::Bottom];
        // Without the notch the bar on top has a page of its own.
        let shown = settings::SECTIONS.iter().filter(|s| s.id != "notch");
        for at in EDGES {
            let icons: std::collections::HashSet<_> = shown.clone().map(|s| s.icon(at)).collect();
            assert_eq!(icons.len(), shown.clone().count(), "{at:?}");
        }
        assert_eq!(EDGES.map(|at| settings::SECTIONS[0].icon(at)).iter().collect::<std::collections::HashSet<_>>().len(), 4);
    }

    /// A row has a picture for all of its choices or for none, and they differ.
    #[test]
    fn a_row_has_all_of_its_pictures_or_none() {
        let mut with = 0;
        for edge in ["top", "left", "right"] {
            let mut s = Settings::builtin();
            s.set_cli("bar.position", edge).unwrap();
            cfg::install(s);
            for row in settings::ENTRIES {
                let settings::Ctl::Select(key, choices) = row.ctl else { continue };
                let all: Vec<_> = choices.iter().filter_map(|c| picture(key, c.0)).collect();
                assert!(all.is_empty() || all.len() == choices.len(), "{key}: {} of {}", all.len(), choices.len());
                assert!(all.iter().enumerate().all(|(i, p)| !all[..i].contains(p)), "{key} has one twice");
                with += usize::from(!all.is_empty());
            }
        }
        assert_eq!(with, 7 * 3);
        cfg::install(Settings::builtin());
    }

    #[test]
    fn a_choice_fits_its_name_at_any_scale() {
        for scale in [1.0, 1.25, 1.5, 1.6, 1.75, 2.0] {
            let scale = ui::scale::Scale::output(scale);
            ui::scale::viewing(scale, || {
                for name in ["1.25×", "90°", "60 Hz", "Encendida", "Con el sol", "Muy rápida"] {
                    let choice = || Choice::new(name, false, Msg::Close(WINDOW), "one".into());
                    let whole = scale.px(ui::measure(choice().face(), 4000.0).0);
                    let e = segments("t", vec![choice()], 4000.0);
                    let ui::Kind::Overlay { children } = e.kind else { panic!() };
                    let ui::Kind::Box { children, .. } = &children.last().unwrap().kind else { panic!() };
                    let room = scale.px(children[0].style.width.unwrap()) - 2.0 * scale.px(12.0);
                    assert!(room >= whole, "{name} at {scale:?}: {whole} in {room}");
                }
            });
        }
    }

    /// Every page beside the notch, for review: `LOOK_OUT=/dir scripts/dev/cargo-prueba test
    /// --lib render_the_look -- --ignored`.
    #[test]
    #[ignore = "writes review PNGs"]
    fn render_the_look() {
        let var = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.into());
        let out = std::path::PathBuf::from(var("LOOK_OUT", "target/settings-shots"));
        let (w, h) = (var("LOOK_W", "1280").parse().unwrap(), var("LOOK_H", "800").parse().unwrap());
        let (pages, side, style, words) = (var("LOOK_PAGES", ""), var("LOOK_SIDE", "top"), var("LOOK_STYLE", "nosbar"), var("LOOK_SEARCH", ""));
        for (name, theme) in [("dark", Theme::Dark), ("light", Theme::Light)] {
            scoped(Some((theme, ColorStyle::parse(&style).unwrap())));
            let mut s = Settings::builtin();
            for (k, v) in [("notch.enabled", "on"), ("bar.position", &side), ("bar.style", &style), ("bar.theme", name), ("general.language", &var("LOOK_LANG", "es"))] {
                s.set_cli(k, v).unwrap();
            }
            cfg::install(s);
            let mut app = ShellApp::new();
            app.st.screen = Screen { width: w, height: h };
            app.st.pos = BarPos::parse(&side).unwrap();
            settings_p2::shots::sample(&mut app.st);
            match var("LOOK_MODAL", "").as_str() {
                "outputs" => app.st.topics.get_mut("outputs").unwrap()["pending"] = serde_json::json!({"seconds": 7}),
                "wifi" => app.st.topics.get_mut("wifi").unwrap()["need_password"] = serde_json::json!("Vecino 5G"),
                "bluetooth" => app.st.topics.get_mut("bluetooth").unwrap()["request"] =
                    serde_json::json!({"id": 3, "kind": "confirm", "address": "AA:01", "name": "Phone 5 Pro Max", "code": "042917", "entered": 0, "service": null}),
                _ => {}
            }
            tween::forget(WINDOW);
            settings::set_query(words.clone());
            for (i, sec) in settings::SECTIONS.iter().enumerate().filter(|(_, s)| pages.is_empty() || pages.split(',').any(|p| p == s.id)) {
                app.st.ui.insert(settings::SECTION_KEY, i as i64);
                settings::scroll_to(&mut app.st, i, var("LOOK_AT", "0").parse().unwrap());
                let el = settings::view_on(&app.st, app.st.screen);
                ui::render_to_png(&el, w, h, &out.join(format!("{}-{name}.png", sec.id))).unwrap();
            }
        }
    }
}
