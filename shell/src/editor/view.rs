//! The editor's window: the title bar with the actions, the canvas and what
//! floats over it (menu, shortcuts, questions, notices), and the pieces the
//! panel and the tools are made of. Tokens come from the notch's kit.

use std::hash::{Hash, Hasher};

use super::app::{Editor, Msg};
use super::frame::Rgba;
use super::{ocr, render, thumbs, view_side, view_tools};
use crate::services::behind::own;
use crate::settings::tr;
use crate::ui::{
    self, tween, Align, Color, Direction, Edges, Element, Ellipsize, Font, FontWeight, Live, Radius, Screen, Shadow,
    Style,
};
use crate::views::notch::kit::{self, accent, bg, common, common_hover, gel, line, on_accent, pane, surface, text, text2, text3, well};

/// Height of the title bar and of what is on it.
pub const HEADER: f32 = 48.0;
const HEAD_BUTTON: f32 = 34.0;
/// Between the window's edge and what is inside, and between those.
pub const EDGE: f32 = 6.0;
/// Radius of the canvas and the cards: the window's minus `EDGE`.
pub const INNER: f32 = ui::WINDOW_RADIUS - EDGE;
/// Width of the side panel.
pub const SIDE: f32 = 280.0;
/// Narrower windows show the panel over the canvas.
const NARROW: f32 = 900.0;
/// Narrower ones have no room for the labels of Copy and Save.
const COMPACT: f32 = 760.0;
/// How long things take to come in.
pub const COME: u32 = 160;

pub mod g {
    pub const SIDEBAR: &str = "\u{ec24}";
    pub const UNDO: &str = "\u{e08a}";
    pub const REDO: &str = "\u{e08c}";
    pub const COPY: &str = "\u{e1ca}";
    pub const SAVE: &str = "\u{e248}";
    pub const MORE: &str = "\u{e1fe}";
    pub const FOLDER: &str = "\u{e256}";
    pub const PASTE: &str = "\u{e196}";
    pub const SAVE_AS: &str = "\u{e20c}";
    pub const SCAN_TEXT: &str = "\u{ebb6}";
    pub const KEYBOARD: &str = "\u{e2d8}";
    pub const CLEAR: &str = "\u{e21e}";
    pub const CHECK: &str = "\u{e182}";
    pub const WARNING: &str = "\u{e4e0}";
    pub const PROHIBIT: &str = "\u{e3de}";
    pub const IMAGE: &str = "\u{e2ca}";
    pub const TRASH: &str = "\u{e4a6}";
    pub const PLUS: &str = "\u{e3d4}";
    pub const MINUS: &str = "\u{e32a}";
    pub const SQUARE: &str = "\u{e45e}";
    pub const RESTORE: &str = "\u{e1cc}";
    pub const X: &str = "\u{e4f6}";
}

// ---------------------------------------------------------------- pieces

pub fn glyph<M>(icon: &str, size: f32) -> Element<M> {
    ui::text(icon).with(|s| {
        s.font = Some(Font::Icons);
        s.font_size = Some(size);
        s.font_weight = Some(FontWeight::Normal);
    })
}

pub fn label<M>(s: impl Into<String>, size: f32) -> Element<M> {
    ui::text_with(s, Ellipsize::End, false, None).halign(Align::Start).with(|st| st.font_size = Some(size))
}

pub fn strong<M>(e: Element<M>) -> Element<M> {
    e.with(|s| s.font_weight = Some(FontWeight::Bold))
}

pub fn dim<M>(e: Element<M>) -> Element<M> {
    e.with(|s| s.color = Some(text2()))
}

pub fn fill(c: impl Into<ui::Fill>) -> Style {
    let mut s = Style::new();
    s.fill(c);
    s
}

/// How a button looks at rest.
#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    /// Only its icon, until the pointer is over it.
    Ghost,
    Raised,
    /// On, or the one to press.
    On,
}

fn dressed<M>(e: Element<M>, look: Look, msg: Option<M>, key: String, tip: &str) -> Element<M> {
    let mut e = e.key(key).valign(Align::Center).with(|s| match look {
        Look::Ghost => {}
        Look::Raised => s.background = Some(common()),
        Look::On => {
            s.fill(gel());
            s.color = Some(on_accent());
        }
    });
    if !tip.is_empty() {
        e = e.tooltip(tip);
    }
    match msg {
        Some(m) if look == Look::On => e.hover(fill(kit::geled(accent().mix(text(), 0.86)))).pressed(fill(kit::geled(accent().mix(bg(), 0.86)))).on_click(m),
        Some(m) => e.hover(fill(common_hover())).pressed(fill(common())).on_click(m),
        None => e.with(|s| s.opacity = 0.35),
    }
}

/// A square button; without a message it is off.
pub fn button<M>(icon: &str, size: f32, look: Look, msg: Option<M>, key: impl Into<String>, tip: &str) -> Element<M> {
    let e = ui::row(vec![glyph(icon, (size * 0.47).round()).expand(true)]).with(|s| {
        s.width = Some(size);
        s.height = Some(size);
        s.radius = Radius::all((size * 0.4).round());
    });
    dressed(e, look, msg, key.into(), tip)
}

/// A button with its name.
pub fn named_button<M>(icon: &str, name: &str, height: f32, look: Look, msg: Option<M>, key: &str, tip: &str) -> Element<M> {
    let mut parts = Vec::new();
    if !icon.is_empty() {
        parts.push(glyph(icon, 16.0));
    }
    parts.push(strong(label(name, kit::BODY)).halign(Align::Center));
    let e = ui::row(vec![ui::row(parts).spacing(8.0).halign(Align::Center).expand(true)]).with(|s| {
        s.height = Some(height);
        s.padding = Edges::vh(0.0, if icon.is_empty() { 16.0 } else { 13.0 });
        s.radius = Radius::all((height * 0.4).round());
    });
    dressed(e, look, msg, key.into(), tip)
}

pub fn vline<M>(height: f32, around: f32) -> Element<M> {
    ui::row(vec![]).valign(Align::Center).with(|s| {
        s.width = Some(1.0);
        s.height = Some(height);
        s.margin = Edges::vh(0.0, around);
        s.background = Some(line());
    })
}

/// The window is of glass, for it is known what is behind it. Where nobody knows it is solid.
pub fn sees() -> bool {
    crate::theme::is_glass() && !crate::theme::contrasted() && own::spot().is_some()
}

/// What the window is made of: a pane, as round as the compositor cuts it.
pub fn made(s: &mut Style) {
    s.background = Some(ground());
    if let Some(at) = own::spot().filter(|_| sees()) {
        s.fill(ui::Fill { color: ground(), ..kit::surface() });
        s.radius = Radius::all(at.radius / ui::scale::global().text());
    }
}

/// The color of the window where there is nothing to see through it: on glass a flat gray of the
/// theme, that its cards are cut in.
pub fn ground() -> Color {
    match (crate::theme::is_glass(), crate::theme::is_light()) {
        (false, _) => bg(),
        (_, true) => Color::hex(0xe3e6ec),
        _ => Color::hex(0x1c1f27),
    }
}

/// What floats over it, where the window is solid: on glass a lighter one.
pub fn strip() -> ui::Fill {
    match (crate::theme::is_glass(), crate::theme::is_light()) {
        (false, _) => surface(),
        (_, true) => Color::hex(0xf7f8fb).into(),
        _ => Color::hex(0x2b2f3a).into(),
    }
}

/// A hue as something full or as a mark. On glass they are paled for what may be behind, and
/// nothing is here: the ones of ink.
pub fn hue(which: fn(&crate::theme::Tones) -> crate::theme::Pair) -> Color {
    if !crate::theme::is_glass() || sees() {
        return crate::theme::tone(which);
    }
    let (dark, light) = which(&crate::theme::Palette::Nosbar.tones());
    Color::hex(if crate::theme::is_light() { light } else { dark })
}

/// A bar of tools floating over the canvas, a menu, a question: where the window is of glass
/// they are too, over what the window has under them.
pub fn floating<M>(e: Element<M>, padding: f32, radius: f32) -> Element<M> {
    e.with(|s| {
        s.fill(strip());
        if sees() {
            // What is on it starts where its rim ends, or nearly.
            (s.made, s.rim, s.on_page) = (ui::Made::Glass, (padding + 4.0).clamp(7.0, 14.0), true);
        }
        s.border_width = 1.0;
        s.border_color = Some(line());
        s.radius = Radius::all(radius + padding + 1.0);
        s.padding = Edges::all(padding);
        s.shadows = vec![Shadow { x: 0.0, y: 4.0, blur: 16.0, spread: 0.0, color: Color::rgba(0, 0, 0, 40), inset: false }];
    })
}

/// It fades in and rises a little when its window part opens
/// (`tween::glide` of `editor/NAME`).
pub fn coming<M>(e: Element<M>, name: &str, from_top: bool) -> Element<M> {
    let v = tween::value(&format!("editor/{name}"), 1.0, COME);
    e.with(|s| {
        s.opacity *= v;
        let off = (1.0 - v) * 8.0;
        if from_top {
            s.margin.top -= off;
        } else {
            s.margin.bottom -= off;
        }
    })
}

/// The ink of the ones that are not chosen. It is smaller than in the menus of the shell and may be
/// over a page with pictures: what tells the chosen one is its box.
fn unchosen() -> Color {
    if crate::theme::is_glass() { text().alpha(0.94) } else { text() }
}
/// One of a few, on a track `width` wide: the mark slides to it.
pub fn choice<M>(key: &str, width: f32, height: f32, options: Vec<(Element<M>, &str, M)>, on: Option<usize>) -> Element<M> {
    let n = options.len().max(1);
    let pad = 3.0;
    // Whole screen pixels, or the mark ends up beside its cell; the last
    // one takes what is left.
    let k = ui::scale::global();
    let room = k.px(width) - 2.0 * k.px(pad);
    let cell = (room / n as f32).floor() / k.factor();
    let last = room / k.factor() - cell * (n - 1) as f32;
    let wide = move |i: usize| if i + 1 == n { last } else { cell };
    let radius = (height * 0.36).round();
    let mut layers = Vec::new();
    if let Some(i) = on {
        let x = tween::value(&format!("editor/{key}"), i as f32, kit::MS) * cell;
        layers.push(ui::row(vec![]).halign(Align::Start).valign(Align::Fill).with(|s| {
            s.width = Some(wide(i));
            s.margin.left = x;
            s.radius = Radius::all(radius - pad);
            s.fill(kit::picked());
        }));
    }
    let cells = options
        .into_iter()
        .enumerate()
        .map(|(i, (what, tip, msg))| {
            let sel = on == Some(i);
            let mut e = ui::row(vec![what.expand(true)]).valign(Align::Fill).key(format!("{key}_{i}")).with(|s| {
                s.width = Some(wide(i));
                s.radius = Radius::all(radius - pad);
                s.color = Some(if sel { kit::on_row() } else { unchosen() });
            });
            if !tip.is_empty() {
                e = e.tooltip(tip);
            }
            if sel { e } else { e.hover(fill(common_hover())).on_click(msg) }
        })
        .collect();
    layers.push(ui::row(cells).halign(Align::Fill).valign(Align::Fill));
    ui::overlay(layers).valign(Align::Center).with(|s| {
        s.width = Some(width);
        s.height = Some(height);
        s.padding = Edges::all(pad);
        s.radius = Radius::all(radius);
        s.fill(kit::groove(common()));
    })
    .nav(ui::Nav::Pick)
}

pub fn choice_text<M>(s: &str) -> Element<M> {
    label(s, 13.0).halign(Align::Center)
}

pub fn slider<M>(value: f32, lo: f32, hi: f32, key: &str, f: impl Fn(f32) -> M + Send + Sync + 'static) -> Element<M> {
    let v = ((value - lo) / (hi - lo)).clamp(0.0, 1.0);
    kit::slider(v, move |v| f(lo + v.clamp(0.0, 1.0) * (hi - lo)))
        .expand(false)
        .key(key.to_string())
        .with(|s| s.height = Some(24.0))
}

pub fn ui_color(c: Rgba) -> Color {
    Color::rgba(c[0], c[1], c[2], c[3])
}

/// A round color; the one in use has a ring around it.
pub fn swatch<M>(c: Rgba, on: bool, msg: M, key: String, tip: &str, size: f32) -> Element<M> {
    let clear = c[3] == 0;
    let ring = if on { 2.0 } else { 0.0 };
    let dot = size - 2.0 * if on { 4.0 } else { 0.0 };
    let inside = clear.then(|| dim(glyph(g::PROHIBIT, (dot * 0.72).round())).expand(true));
    let dot = ui::row(inside.into_iter().collect()).halign(Align::Center).valign(Align::Center).with(|s| {
        s.width = Some(dot);
        s.height = Some(dot);
        s.radius = Radius::all(dot / 2.0);
        if !clear {
            s.background = Some(ui_color(c));
            s.border_width = 1.0;
            s.border_color = Some(text().alpha(0.16));
        }
    });
    let mut e = ui::row(vec![dot.expand(true)])
        .halign(Align::Center)
        .valign(Align::Center)
        .with(|s| {
            s.width = Some(size);
            s.height = Some(size);
            s.radius = Radius::all(size / 2.0);
            s.border_width = ring;
            s.border_color = Some(accent());
        })
        .hover(Style { opacity: 0.8, ..Style::new() })
        .on_click(msg)
        .nav(ui::Nav::Picture)
        .key(key);
    if !tip.is_empty() {
        e = e.tooltip(tip);
    }
    e
}

/// Rows of `cols` equal cells (the last row keeps the same cell size).
pub fn grid<M>(cells: Vec<Element<M>>, cols: usize, spacing: f32) -> Element<M> {
    // The one in use has a ring.
    let on = cells.iter().find(|c| c.style.border_width > 0.0).and_then(|c| c.key.clone()).unwrap_or_default();
    let mut rows = Vec::new();
    let mut it = cells.into_iter().peekable();
    while it.peek().is_some() {
        let mut row: Vec<Element<M>> = it.by_ref().take(cols).collect();
        while row.len() < cols {
            row.push(ui::spacer());
        }
        rows.push(ui::row(row).spacing(spacing).homogeneous(true).halign(Align::Fill));
    }
    ui::column(rows).spacing(spacing).halign(Align::Fill).nav(ui::Nav::Grid(on))
}

pub fn hash_of(v: impl Hash) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

/// A canvas with round corners (logical `radius`) in the space it is given.
pub fn tile<M>(gen: u64, radius: f32, ui_scale: f32, draw: impl Fn(u32, u32) -> Option<tiny_skia::Pixmap> + Send + Sync + 'static) -> Element<M> {
    ui::canvas(hash_of((gen, ui_scale.to_bits())), move |w, h| {
        let pm = draw(w, h)?;
        let mut out = tiny_skia::Pixmap::new(w, h)?;
        super::pixels::copy_rounded(&mut out, &pm, 0, 0, radius * ui_scale);
        Some(out)
    })
    .halign(Align::Fill)
    .valign(Align::Fill)
}

/// Something to pick from a grid: it fills `height`, and it has a ring
/// when it's the one in use (leave it 3 px less radius then).
pub fn picked<M>(what: Element<M>, height: f32, on: bool, msg: M, key: String) -> Element<M> {
    ui::row(vec![what])
        .halign(Align::Fill)
        .with(|s| {
            s.height = Some(height);
            s.radius = Radius::all(10.0);
            s.border_width = if on { 2.0 } else { 0.0 };
            s.border_color = Some(accent());
            s.padding = Edges::all(if on { 1.0 } else { 0.0 });
        })
        .hover(Style { opacity: 0.85, ..Style::new() })
        .on_click(msg)
        .nav(ui::Nav::Picture)
        .key(key)
}

/// A picture to pick, small.
pub fn picture<M>(ui_scale: f32, path: &std::path::Path, height: f32, on: bool, msg: M, key: String) -> Element<M> {
    let p = path.to_path_buf();
    let radius = 10.0 - if on { 3.0 } else { 0.0 };
    let small = tile(hash_of((path, thumbs::ready(path))), radius, ui_scale, move |w, h| thumbs::get(&p, w, h).map(|pm| (*pm).clone()))
        .with(|s| {
            s.radius = Radius::all(radius);
            s.background = Some(common());
        });
    picked(small, height, on, msg, key)
}

// ---------------------------------------------------------------- title bar

/// The window's buttons, together in a capsule.
pub fn window_buttons<M>(win: ui::WindowState, [least, most, close]: [M; 3]) -> Element<M> {
    let one = |icon: &str, size: f32, msg: M, key: &str| {
        ui::row(vec![glyph(icon, size).expand(true)])
            .with(|s| {
                s.width = Some(28.0);
                s.height = Some(24.0);
                s.radius = Radius::all(12.0);
                s.color = Some(text().alpha(0.75));
            })
            .hover(Style { background: Some(text().alpha(0.13)), color: Some(text()), ..Style::new() })
            .pressed(Style { background: Some(text().alpha(0.22)), color: Some(text()), ..Style::new() })
            .on_click(msg)
            .on_release()
            .key(key.to_string())
    };
    let (size, icon) = if win.maximized || win.fullscreen { (12.0, g::RESTORE) } else { (11.0, g::SQUARE) };
    ui::row(vec![one(g::MINUS, 12.0, least, "ed_min"), one(icon, size, most, "ed_max"), one(g::X, 12.0, close, "ed_close")])
        .valign(Align::Center)
        .with(|s| {
            s.padding = Edges::all(2.0);
            s.radius = Radius::all(14.0);
            s.background = Some(text().alpha(0.08));
            s.margin = Edges::trbl(0.0, 4.0, 0.0, 6.0);
        })
}

fn title(ed: &Editor, room: f32) -> Element<Msg> {
    let name = ed.path.file_name().map(|n| n.to_string_lossy().into_owned());
    let name = name.unwrap_or_else(|| tr("Editor de imágenes", "Image editor").to_string());
    let text = ui::text_with(name, Ellipsize::Middle, false, None).with(|s| {
        s.font_weight = Some(FontWeight::Medium);
        s.color = Some(kit::text().alpha(if ed.win.active { 0.75 } else { 0.5 }));
        s.max_width = Some(room.max(0.0));
    });
    let dot = ui::row(vec![]).valign(Align::Center).with(|s| {
        s.width = Some(6.0);
        s.height = Some(6.0);
        s.radius = Radius::all(3.0);
        s.background = Some(accent());
    });
    let mut parts = vec![text];
    if ed.dirty && !ed.empty {
        parts.push(dot);
    }
    ui::row(parts).spacing(8.0).halign(Align::Center).valign(Align::Center).visible(room > 60.0)
}

fn header(ed: &Editor, width: f32) -> Element<Msg> {
    let compact = width < COMPACT;
    let framed = ui::App::decorated(ed, super::app::WINDOW);
    let head = |icon, look, msg, key: &str, tip: &str| button(icon, HEAD_BUTTON, look, msg, key, tip);
    let tip = |name: &str, keys: &str| format!("{name}  {keys}");
    let mut start = Vec::new();
    let mut end = Vec::new();
    if !ed.empty {
        let free = ed.crop.is_none();
        start = vec![
            head(g::SIDEBAR, Look::Ghost, free.then_some(Msg::Sidebar), "ed_sidebar", &tip(tr("Panel", "Panel"), "F9")),
            head(g::UNDO, Look::Ghost, ed.hist.can_undo().then_some(Msg::Undo), "ed_undo", &tip(tr("Deshacer", "Undo"), "Ctrl+Z")),
            head(g::REDO, Look::Ghost, ed.hist.can_redo().then_some(Msg::Redo), "ed_redo", &tip(tr("Rehacer", "Redo"), "Ctrl+Shift+Z")),
        ];
        let ready = !ed.busy;
        let act = |icon, name: &str, look, msg: Msg, key: &str, keys: &str| {
            let msg = ready.then_some(msg);
            if compact {
                button(icon, HEAD_BUTTON, look, msg, key, &tip(name, keys))
            } else {
                named_button(icon, name, HEAD_BUTTON, look, msg, key, keys)
            }
        };
        end.push(act(g::COPY, tr("Copiar", "Copy"), Look::Raised, Msg::Copy, "ed_copy", "Ctrl+C"));
        end.push(act(g::SAVE, tr("Guardar", "Save"), Look::On, Msg::Save, "ed_save", "Ctrl+S"));
    }
    end.push(head(g::MORE, if ed.menu { Look::Raised } else { Look::Ghost }, Some(Msg::Menu), "ed_menu", tr("Más", "More")));
    if framed {
        end.push(window_buttons(ed.win, [Msg::Minimize, Msg::Maximize, Msg::Close]));
    }
    let side = |n: Vec<Element<Msg>>| ui::row(n).spacing(4.0).valign(Align::Center);
    let taken = if ed.empty { 160.0 } else if compact { 220.0 } else { 370.0 };
    ui::center_box(Direction::Row, Some(side(start)), Some(title(ed, width - 2.0 * taken)), Some(side(end)))
        .halign(Align::Fill)
        .with(|s| {
            s.height = Some(HEADER);
            s.padding = Edges::vh(0.0, EDGE + 1.0);
        })
        .titlebar()
}

// ---------------------------------------------------------------- canvas

pub fn toast<M>(t: Option<&super::app::Toast>) -> Option<Element<M>> {
    let t = t?;
    let (icon, color) = if t.error { (g::WARNING, kit::red()) } else { (g::CHECK, kit::accent_ink()) };
    let e = ui::row(vec![
        glyph(icon, 16.0).with(|s| s.color = Some(color)),
        ui::text_with(t.text.clone(), Ellipsize::Middle, false, None).with(|s| s.max_width = Some(420.0)),
    ])
    .spacing(8.0)
    .halign(Align::Center)
    .valign(Align::Start)
    .key("ed_toast");
    let e = floating(e, 0.0, 19.0).with(|s| {
        s.height = Some(38.0);
        s.padding = Edges::vh(0.0, 15.0);
        s.margin = Edges::all(12.0);
    });
    Some(coming(e, "toast", true))
}

/// The picture with the drawings, painted piece by piece as it changes.
fn picture_canvas(ed: &Editor, w: f32, h: f32) -> Element<Msg> {
    let k = ed.ui.get();
    let job = ed.job((w * k).round(), (h * k).round());
    let place = hash_of((
        [job.view.s, job.view.ox, job.view.oy, w, h, k].map(f32::to_bits),
        job.backdrop,
        job.accent,
        job.round.1,
    ));
    let gen = hash_of((ed.gen, place));
    let (last, last_gen, last_place) = ed.seen.replace((gen, ed.gen, place));
    let touched = ed.touched.take();
    // Only what was touched since then, when nothing else moved.
    let changed = (ed.whole <= last_gen && place == last_place).then(|| {
        let r = touched.map_or(super::frame::R::default(), |r| {
            let c = job.geom.content;
            let at = super::frame::R::new(r.x + c.cx(), r.y + c.cy(), r.w, r.h);
            job.view.rect(at).grown(super::overlay::REACH * k)
        });
        [r.x.floor(), r.y.floor(), (r.x + r.w).ceil(), (r.y + r.h).ceil()]
    });
    let cache = ed.cache.clone();
    let part = std::sync::Arc::new(move |size, part| render::draw(&cache, &job, size, part));
    let whole = part.clone();
    ui::canvas(gen, move |w, h| whole((w, h), [0, 0, w, h]))
        .live(Live { from: last, changed, draw: part })
        .on_pointer(Msg::Canvas)
        .cursor(ed.cursor())
        .key("ed_canvas")
        .halign(Align::Fill)
        .valign(Align::Fill)
}

/// Nothing open: what to start from.
fn start_page(ed: &Editor) -> Element<Msg> {
    let action = |icon, name: &str, look, msg, key: &str, keys: &str| named_button(icon, name, 44.0, look, Some(msg), key, keys);
    let mut parts = vec![
        glyph(g::IMAGE, 56.0).with(|s| s.color = Some(text3())),
        ui::row(vec![
            action(g::FOLDER, tr("Abrir", "Open"), Look::On, Msg::Open, "ed_start_open", "Ctrl+O"),
            action(g::PASTE, tr("Pegar", "Paste"), Look::Raised, Msg::Paste, "ed_start_paste", "Ctrl+V"),
        ])
        .spacing(8.0)
        .halign(Align::Center),
    ];
    if !ed.recent.is_empty() {
        let cells = ed.recent.iter().enumerate().map(|(i, p)| {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            picture(ed.ui.get(), p, 108.0, false, Msg::OpenFile(p.clone()), format!("ed_recent_{i}")).tooltip(name)
        });
        parts.push(grid(cells.collect(), 3, 8.0).with(|s| s.width = Some(540.0)));
    }
    let column = ui::column(parts.into_iter().map(|p| p.halign(Align::Center)).collect()).spacing(28.0);
    ui::column(vec![column.halign(Align::Center).valign(Align::Center).expand(true)]).halign(Align::Fill).valign(Align::Fill).with(|s| {
        s.fill(well());
        s.radius = Radius::all(INNER);
    })
}

fn canvas(ed: &Editor, w: f32, h: f32) -> Element<Msg> {
    let mut layers = Vec::new();
    if ed.empty {
        layers.push(start_page(ed));
    } else {
        layers.push(picture_canvas(ed, w, h));
        let k = ed.ui.get();
        layers.extend(view_tools::dock(ed, w, ed.view_at(w * k, h * k).s));
    }
    if ed.dropping {
        layers.push(
            ui::row(vec![glyph(g::IMAGE, 64.0).with(|s| s.color = Some(kit::accent_ink())).expand(true)])
                .halign(Align::Fill)
                .valign(Align::Fill)
                .with(|s| {
                    s.background = Some(pane().alpha(0.92));
                    s.border_width = 2.0;
                    s.border_color = Some(accent());
                    s.radius = Radius::all(INNER);
                }),
        );
    }
    layers.extend(toast(ed.toast.as_ref()));
    ui::overlay(layers).expand(true).halign(Align::Fill).valign(Align::Fill)
}

// ---------------------------------------------------------------- over it all

/// A line of a menu: what it does and its keys; without a message it is off.
pub fn menu_item<M>(icon: &str, name: &str, keys: &str, msg: Option<M>, key: &str) -> Element<M> {
    let on = msg.is_some();
    let e = ui::row(vec![
        glyph(icon, 17.0).with(|s| s.width = Some(20.0)),
        label(name, kit::BODY).valign(Align::Center).expand(true),
        dim(label(keys, 13.0)).valign(Align::Center),
    ])
    .spacing(12.0)
    .halign(Align::Fill)
    .key(key.to_string())
    .with(|s| {
        s.height = Some(36.0);
        s.padding = Edges::vh(0.0, 10.0);
        s.radius = Radius::all(12.0);
        s.opacity = if on { 1.0 } else { 0.35 };
    });
    match msg {
        Some(m) => e.hover(fill(common())).pressed(fill(common_hover())).on_click(m),
        None => e,
    }
}

fn menu(ed: &Editor) -> Option<Element<Msg>> {
    if !ed.menu {
        return None;
    }
    let item = menu_item;
    let rule = || kit_line();
    let open = !ed.empty;
    let some = |m: Msg| open.then_some(m);
    let mut items = vec![
        item(g::FOLDER, tr("Abrir", "Open"), "Ctrl+O", Some(Msg::Open), "ed_m_open"),
        item(g::PASTE, tr("Pegar imagen", "Paste image"), "Ctrl+V", Some(Msg::Paste), "ed_m_paste"),
    ];
    if open {
        items.push(item(g::SAVE_AS, tr("Guardar como", "Save as"), "Ctrl+Shift+S", some(Msg::SaveAs), "ed_m_save_as"));
        items.push(rule());
        if ocr::available() {
            items.push(item(g::SCAN_TEXT, tr("Copiar el texto", "Copy text"), "Ctrl+Shift+C", some(Msg::CopyText), "ed_m_text"));
        }
        let drawn = !ed.scene.annots.is_empty();
        items.push(item(g::CLEAR, tr("Borrar los dibujos", "Clear drawings"), "", drawn.then_some(Msg::Clear), "ed_m_clear"));
    }
    items.push(rule());
    items.push(item(g::KEYBOARD, tr("Atajos", "Shortcuts"), "F1", Some(Msg::Shortcuts), "ed_m_keys"));
    let framed = ui::App::decorated(ed, super::app::WINDOW);
    let card = floating(ui::column(items).spacing(2.0), 6.0, 12.0).halign(Align::End).valign(Align::Start).key("ed_menu_card").with(|s| {
        s.width = Some(270.0);
        s.margin = Edges::trbl(HEADER, if framed { 60.0 } else { EDGE }, 0.0, 0.0);
    });
    // A click anywhere else closes it.
    let around = ui::row(vec![]).halign(Align::Fill).valign(Align::Fill).cursor(ui::Cursor::Default).on_click(Msg::Menu).key("ed_menu_around");
    Some(ui::overlay(vec![around, coming(card, "menu", true)]).halign(Align::Fill).valign(Align::Fill))
}

pub fn kit_line<M>() -> Element<M> {
    ui::row(vec![]).halign(Align::Fill).with(|s| {
        s.height = Some(1.0);
        s.margin = Edges::vh(4.0, 10.0);
        s.background = Some(line());
    })
}

/// The window behind a question, darker; a click on it is `msg`.
pub fn scrim<M>(msg: M, card: Element<M>) -> Element<M> {
    let shade = ui::row(vec![]).halign(Align::Fill).valign(Align::Fill).on_click(msg).cursor(ui::Cursor::Default).key("ed_scrim").with(|s| {
        s.background = Some(Color::rgba(0, 0, 0, 120));
        s.radius = Radius::all(own::spot().filter(|_| sees()).map_or(ui::WINDOW_RADIUS, |at| at.radius / ui::scale::global().text()));
    });
    ui::overlay(vec![shade, card]).halign(Align::Fill).valign(Align::Fill)
}

/// A key, as it is on the keyboard.
pub fn cap<M>(k: &str) -> Element<M> {
    ui::row(vec![label(k, 12.5).halign(Align::Center).expand(true)]).with(|s| {
        s.min_width = Some(24.0);
        s.height = Some(24.0);
        s.padding = Edges::vh(0.0, 7.0);
        s.radius = Radius::all(8.0);
        s.background = Some(common());
    })
}

/// Gradia's shortcuts window.
fn shortcuts(ed: &Editor, height: f32) -> Option<Element<Msg>> {
    if !ed.shortcuts {
        return None;
    }
    let row = |name: &str, keys: &str| {
        let caps = keys.split(' ').map(cap).collect();
        ui::row(vec![label(name, kit::BODY).valign(Align::Center).expand(true), ui::row(caps).spacing(4.0)]).spacing(16.0).halign(Align::Fill)
    };
    let head = |s: &str| strong(dim(label(s, 13.0))).with(|s| s.margin = Edges::trbl(4.0, 0.0, 2.0, 0.0));
    let mut left = vec![head(tr("Herramientas", "Tools"))];
    left.extend(super::tools::ALL.iter().enumerate().map(|(i, t)| row(t.name(), &format!("{} {i}", t.letter()))));
    left.push(row(tr("Grosor", "Thickness"), tr("Rueda", "Wheel")));
    left.push(row(tr("Recto o cuadrado", "Straight or square"), "Shift"));
    let middle = vec![
        head(tr("Edición", "Editing")),
        row(tr("Deshacer", "Undo"), "Ctrl+Z"),
        row(tr("Rehacer", "Redo"), "Ctrl+Shift+Z"),
        row(tr("Borrar", "Delete"), tr("Supr", "Del")),
        row(tr("Duplicar", "Duplicate"), "Ctrl+D"),
        row(tr("Mover", "Move"), "← ↑ ↓ →"),
        row(tr("Recortar", "Crop"), "Ctrl+R"),
        row(tr("Sin recorte", "No crop"), "Ctrl+Shift+R"),
        head(tr("Vista", "View")),
        row(tr("Acercar", "Zoom in"), "Ctrl++"),
        row(tr("Alejar", "Zoom out"), "Ctrl+-"),
        row(tr("Ajustar", "Fit"), "Ctrl+0"),
        row(tr("Tamaño real", "Actual size"), "Ctrl+1"),
        row(tr("Pantalla completa", "Full screen"), "F11"),
        row(tr("Mover la vista", "Move the view"), tr("Espacio", "Space")),
        row(tr("Panel", "Panel"), "F9"),
    ];
    let mut right = vec![
        head(tr("Archivo", "File")),
        row(tr("Abrir", "Open"), "Ctrl+O"),
        row(tr("Pegar imagen", "Paste image"), "Ctrl+V"),
        row(tr("Copiar", "Copy"), "Ctrl+C"),
        row(tr("Guardar", "Save"), "Ctrl+S"),
        row(tr("Guardar como", "Save as"), "Ctrl+Shift+S"),
    ];
    if ocr::available() {
        right.push(row(tr("Copiar el texto", "Copy text"), "Ctrl+Shift+C"));
    }
    right.push(row(tr("Cerrar", "Close"), "Ctrl+W"));
    let column = |v: Vec<Element<Msg>>, w: f32| ui::column(v).spacing(6.0).with(|s| s.width = Some(w));
    let columns = ui::row(vec![column(left, 210.0), column(middle, 236.0), column(right, 236.0)]).spacing(28.0).with(|s| s.padding = Edges::all(14.0));
    let list = ui::scroll("ed_keys", columns).with(|s| s.max_height = Some(height - 48.0));
    let card = floating(ui::column(vec![list]), kit::PAD, kit::RADIUS).halign(Align::Center).valign(Align::Center).key("ed_shortcuts");
    Some(coming(scrim(Msg::Shortcuts, card), "keys", false))
}

fn confirm(ed: &Editor) -> Option<Element<Msg>> {
    ed.confirm.as_ref()?;
    let b = |name: &str, look, msg, key: &str| named_button("", name, 40.0, look, Some(msg), key, "").expand(true).halign(Align::Fill);
    let card = ui::column(vec![
        strong(label(tr("¿Guardar los cambios?", "Save changes?"), kit::TITLE)).halign(Align::Center),
        ui::row(vec![
            b(tr("Descartar", "Discard"), Look::Raised, Msg::Discard, "ed_c_discard").on_release().with(|s| {
                // On glass it says it with its box, as the ones that delete.
                if sees() {
                    (s.background, s.color) = (Some(kit::alarm()), Some(bg()));
                } else {
                    s.color = Some(kit::red());
                }
            }),
            b(tr("Cancelar", "Cancel"), Look::Raised, Msg::KeepEditing, "ed_c_cancel"),
            b(tr("Guardar", "Save"), Look::On, Msg::SaveFirst, "ed_c_save"),
        ])
        .spacing(8.0)
        .homogeneous(true)
        .halign(Align::Fill),
    ])
    .spacing(18.0);
    let card = floating(card, kit::PAD, kit::RADIUS).halign(Align::Center).valign(Align::Center).key("ed_confirm").with(|s| {
        s.width = Some(380.0);
        s.padding.top = 20.0;
    });
    Some(coming(scrim(Msg::KeepEditing, card), "confirm", false))
}

/// The panel is over the canvas instead of beside it.
pub fn is_narrow(width: f32) -> bool {
    width < NARROW
}

pub fn view(ed: &Editor, screen: Screen) -> Element<Msg> {
    if !ed.fixed_scale {
        ed.ui.set(ui::scale::global().factor());
    }
    let (w, h) = (screen.width as f32, screen.height as f32);
    let narrow = is_narrow(w);
    ed.narrow.set(narrow);
    let open = !ed.empty && ed.crop.is_none() && if narrow { ed.sheet } else { ed.sidebar };
    let v = tween::value("editor/side", if open { 1.0 } else { 0.0 }, 200);
    // Whole pixels: the canvas keeps its picture sharp while it moves.
    let side = ((SIDE + EDGE) * v).round();
    let beside = if narrow { 0.0 } else { side };
    let (cw, ch) = (w - 2.0 * EDGE - beside, h - HEADER - EDGE);
    let mut body = Vec::new();
    if v > 0.0 && !narrow {
        body.push(view_side::panel(ed, side));
    }
    body.push(canvas(ed, cw, ch));
    let body = ui::row(body).expand(true).halign(Align::Fill).valign(Align::Fill).with(|s| s.margin = Edges::trbl(0.0, EDGE, EDGE, EDGE));
    let mut layers = vec![ui::column(vec![header(ed, w), body]).halign(Align::Fill).valign(Align::Fill)];
    if narrow && v > 0.0 {
        layers.push(view_side::sheet(ed, v));
    }
    layers.extend(view_tools::picker(ed, EDGE + beside, cw, h));
    layers.extend(menu(ed));
    layers.extend(shortcuts(ed, h));
    layers.extend(confirm(ed));
    ui::overlay(layers).halign(Align::Fill).valign(Align::Fill).with(|s| {
        made(s);
        s.border_color = Some(line());
        s.color = Some(text());
        s.font = Some(Font::Condensed);
        s.font_size = Some(kit::BODY);
    })
}
