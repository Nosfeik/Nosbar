//! The side panel: the background, the picture in it and the file it makes.

use super::app::{Editor, Msg};
use super::canvas::STRIP_PAD;
use super::export::Format;
use super::frame::{self, BgMode, GradKind, Gradient, R};
use super::history::Turn;
use super::picker::Target;
use super::view::{
    button, choice, choice_text, dim, fill, floating, g, glyph, grid, hash_of, label, picked, picture, slider, strong, swatch, tile, Look,
    EDGE, HEADER, INNER, SIDE,
};
use crate::services::{screenshot, util};
use crate::settings::tr;
use crate::ui::{self, Align, Edges, Element, Radius, Style};
use crate::views::notch::kit::{self, common, common_hover, text};

pub const PAD: f32 = 12.0;
/// Room inside a card.
pub const INSIDE: f32 = SIDE - 2.0 * PAD;
/// Pictures shown before the rest scrolls.
const PICTURES_H: f32 = 186.0;

const PAINT: &str = "\u{e392}";
const TURN_LEFT: &str = "\u{e038}";
const TURN_RIGHT: &str = "\u{e036}";
const FLIP_H: &str = "\u{ed6a}";
const FLIP_V: &str = "\u{ed6c}";
pub const MORE_COLORS: &str = "\u{e6c8}";

pub fn card<M>(name: &str, aside: Option<Element<M>>, rows: Vec<Element<M>>) -> Element<M> {
    let mut head = vec![strong(label(name, kit::BODY)).valign(Align::Center).expand(true)];
    head.extend(aside);
    let mut all = vec![ui::row(head).halign(Align::Fill).with(|s| s.height = Some(20.0))];
    all.extend(rows);
    ui::column(all).spacing(12.0).halign(Align::Fill).with(|s| {
        s.padding = Edges::all(PAD);
        s.radius = Radius::all(INNER);
        s.fill(kit::well());
    })
}

/// The number of a slider, in a place that doesn't change with it.
pub fn reading<M>(value: String, width: f32) -> Element<M> {
    ui::row(vec![ui::spacer(), dim(label(value, 13.0)).valign(Align::Center)]).valign(Align::Center).with(|s| s.width = Some(width))
}

/// "Name — slider — value".
fn amount(name: &str, value: f32, hi: f32, unit: &str, key: &str, f: impl Fn(f32) -> Msg + Send + Sync + 'static) -> Element<Msg> {
    ui::row(vec![
        ui::row(vec![label(name, 13.0).valign(Align::Center)]).with(|s| s.width = Some(62.0)),
        slider(value, 0.0, hi, key, f).expand(true).halign(Align::Fill),
        reading(format!("{value:.0}{unit}"), 34.0),
    ])
    .spacing(4.0)
    .halign(Align::Fill)
    .with(|s| s.height = Some(24.0))
}

/// A line that turns something on and off.
pub fn switch<M>(name: &str, on: bool, msg: M, key: &str) -> Element<M> {
    ui::row(vec![label(name, 13.0).valign(Align::Center).expand(true), kit::switch(&format!("editor/{key}"), on)])
        .halign(Align::Fill)
        .with(|s| s.height = Some(24.0))
        .on_click(msg)
        .key(key.to_string())
}

// ---------------------------------------------------------------- background

fn solids(ed: &Editor) -> Element<Msg> {
    let now = ed.frame.solid;
    let one = |c: frame::Rgba, key: String| swatch(c, c == now, Msg::Solid(c), key, "", 26.0);
    let mut cells: Vec<_> = frame::SOLIDS.iter().enumerate().map(|(i, c)| one(*c, format!("ed_solid_{i}"))).collect();
    if !frame::SOLIDS.contains(&now) {
        cells.push(one(now, "ed_solid_own".into()));
    }
    cells.push(more_colors(ed, Target::Solid, "ed_solid_more", 26.0).halign(Align::Center));
    grid(cells, 8, 6.0)
}

/// Opens the colors of `target`.
pub fn more_colors(ed: &Editor, target: Target, key: &str, size: f32) -> Element<Msg> {
    let open = ed.picker.as_ref().is_some_and(|p| p.target == target);
    button(MORE_COLORS, size, if open { Look::On } else { Look::Raised }, Some(Msg::PickOpen(target)), key, tr("Más colores", "More colors"))
}

/// The gradient's colors on a strip.
fn strip(ed: &Editor) -> Element<Msg> {
    let mut flat = ed.frame.gradient.clone();
    (flat.kind, flat.angle) = (GradKind::Linear, 0.0);
    let k = ed.ui.get();
    let open = match ed.picker.as_ref().map(|p| p.target) {
        Some(Target::Stop(i)) => Some(i),
        _ => ed.stop_held(),
    };
    let on = kit::accent();
    let gen = hash_of((format!("{flat:?}"), open, k.to_bits(), on.r, on.g, on.b));
    ui::canvas(gen, move |w, h| {
        let mut pm = tiny_skia::Pixmap::new(w, h)?;
        let (fw, fh) = (w as f32, h as f32);
        // The colors go from the middle of the first handle to the last's.
        let (pad, thick) = (STRIP_PAD * k, (16.0 * k).round());
        let mut long = flat.clone();
        for s in &mut long.stops {
            s.0 = (pad + s.0 * (fw - 2.0 * pad)) / fw;
        }
        let bar = frame::gradient(&long, w, thick as u32)?;
        super::pixels::copy_rounded(&mut pm, &bar, 0, ((fh - thick) / 2.0).round() as i32, thick / 2.0);
        for (i, (t, c)) in flat.stops.iter().enumerate() {
            let (x, y) = (pad + t * (fw - 2.0 * pad), fh / 2.0);
            let mut dot = |r: f32, c| {
                if let Some(p) = frame::rrect(R::new(x - r * k, y - r * k, 2.0 * r * k, 2.0 * r * k), r * k) {
                    pm.fill_path(&p, &frame::paint(c), tiny_skia::FillRule::Winding, tiny_skia::Transform::identity(), None);
                }
            };
            dot(10.0, [0, 0, 0, 70]);
            dot(9.0, if open == Some(i) { [on.r, on.g, on.b, 255] } else { [255, 255, 255, 255] });
            dot(6.0, *c);
        }
        Some(pm)
    })
    .on_pointer(Msg::Strip)
    .cursor(ui::Cursor::Pointer)
    .key("ed_strip")
    .expand(false)
    .halign(Align::Fill)
    .with(|s| s.height = Some(24.0))
}

fn gradient_tile(ed: &Editor, gr: &Gradient, on: bool, key: String) -> Element<Msg> {
    let shown = gr.clone();
    let radius = 10.0 - if on { 3.0 } else { 0.0 };
    let small = tile(hash_of(format!("{gr:?}")), radius, ed.ui.get(), move |w, h| frame::gradient(&shown, w, h));
    picked(small, 38.0, on, Msg::Gradient(gr.clone()), key)
}

fn gradients(ed: &Editor) -> Vec<Element<Msg>> {
    let now = &ed.frame.gradient;
    let mut known = false;
    let mut cells: Vec<Element<Msg>> = Vec::new();
    for (i, (_, preset)) in frame::GRADIENTS.iter().enumerate() {
        let gr = Gradient { kind: now.kind, ..preset.clone() };
        let on = gr == *now;
        known |= on;
        cells.push(gradient_tile(ed, &gr, on, format!("ed_grad_{i}")));
    }
    for (i, gr) in ed.gradients.iter().enumerate() {
        let on = gr == now;
        known |= on;
        let mut t = gradient_tile(ed, gr, on, format!("ed_kept_{i}"));
        if on {
            let x = ui::row(vec![glyph(g::X, 9.0).expand(true)])
                .halign(Align::End)
                .valign(Align::Start)
                .with(|s| {
                    s.width = Some(18.0);
                    s.height = Some(18.0);
                    s.radius = Radius::all(9.0);
                    s.margin = Edges::trbl(-5.0, -5.0, 0.0, 0.0);
                    s.background = Some(common_hover());
                    s.color = Some(text());
                })
                .hover(Style { background: Some(kit::alarm()), color: Some(kit::bg()), ..Style::new() })
                .on_click(Msg::Forget(i))
                .on_release()
                .key(format!("ed_forget_{i}"))
                .tooltip(tr("Quitar", "Remove"));
            t = ui::overlay(vec![t, x]).halign(Align::Fill);
        }
        cells.push(t);
    }
    if !known {
        cells.push(add_tile(g::PLUS, 38.0, Msg::Keep, "ed_keep", tr("Conservar", "Keep")));
    }
    let kinds = [(GradKind::Linear, tr("Lineal", "Linear")), (GradKind::Radial, "Radial"), (GradKind::Conic, tr("Cónico", "Conic"))];
    let on = kinds.iter().position(|k| k.0 == now.kind);
    let kinds = kinds.iter().map(|(k, n)| (choice_text(n), "", Msg::GradKind(*k))).collect();
    let mut rows = vec![strip(ed), grid(cells, 3, 8.0), choice("grad_kind", INSIDE, 34.0, kinds, on)];
    if now.kind != GradKind::Radial {
        rows.push(amount(tr("Ángulo", "Angle"), now.angle, 360.0, "°", "ed_angle", Msg::GradAngle));
    }
    rows
}

pub fn add_tile<M>(icon: &str, height: f32, msg: M, key: &str, tip: &str) -> Element<M> {
    ui::row(vec![glyph(icon, 16.0).expand(true)])
        .halign(Align::Fill)
        .with(|s| {
            s.height = Some(height);
            s.radius = Radius::all(10.0);
            s.background = Some(common());
        })
        .hover(fill(common_hover()))
        .on_click(msg)
        .key(key.to_string())
        .tooltip(tip)
}

fn pictures(ed: &Editor) -> Element<Msg> {
    let now = ed.frame.image.as_ref();
    let mut all: Vec<_> = ed.wallpapers.iter().collect();
    if let Some(p) = now.filter(|p| !ed.wallpapers.contains(p)) {
        all.insert(0, p);
    }
    let mut cells = vec![add_tile(g::FOLDER, 54.0, Msg::PickPicture, "ed_picture_open", tr("Abrir imagen", "Open image"))];
    cells.extend(all.iter().map(|p| picture(ed.ui.get(), p, 54.0, now == Some(p), Msg::Picture((*p).clone()), format!("ed_picture_{}", hash_of(p)))));
    let long = cells.len() > 9;
    let cells = grid(cells, 3, 8.0);
    if long { ui::scroll("ed_pictures", cells).halign(Align::Fill).with(|s| s.max_height = Some(PICTURES_H)) } else { cells }
}

/// Phosphor's gradient is a stack of dashes: this one is a gradient.
pub fn gradient_icon<M>(k: f32, on: bool) -> Element<M> {
    let c = if on { kit::on_accent() } else { text() };
    let draw = move |w: u32, h: u32| {
        let mut pm = tiny_skia::Pixmap::new(w, h)?;
        let (w, h, line) = (w as f32, h as f32, 1.6 * k);
        let shape = frame::rrect(R::new(line / 2.0, line / 2.0, w - line, h - line), 3.5 * k)?;
        let ink = |a: u8| tiny_skia::Color::from_rgba8(c.r, c.g, c.b, a);
        let stops = vec![tiny_skia::GradientStop::new(0.15, ink(255)), tiny_skia::GradientStop::new(0.9, ink(0))];
        let (from, to) = (tiny_skia::Point::from_xy(0.0, 0.0), tiny_skia::Point::from_xy(w, h));
        let id = tiny_skia::Transform::identity();
        let paint = tiny_skia::Paint { shader: tiny_skia::LinearGradient::new(from, to, stops, tiny_skia::SpreadMode::Pad, id)?, anti_alias: true, ..Default::default() };
        pm.fill_path(&shape, &paint, tiny_skia::FillRule::Winding, id, None);
        pm.stroke_path(&shape, &frame::paint([c.r, c.g, c.b, 255]), &tiny_skia::Stroke { width: line, ..Default::default() }, id, None);
        Some(pm)
    };
    ui::canvas(hash_of((c.r, c.g, c.b, k.to_bits())), draw).expand(false).halign(Align::Center).valign(Align::Center).with(|s| {
        s.width = Some(16.0);
        s.height = Some(16.0);
    })
}

fn background(ed: &Editor) -> Element<Msg> {
    let mode = ed.frame.mode;
    let modes = [
        (BgMode::None, glyph(g::PROHIBIT, 17.0), tr("Ninguno", "None")),
        (BgMode::Solid, glyph(PAINT, 17.0), tr("Color", "Color")),
        (BgMode::Gradient, gradient_icon(ed.ui.get(), mode == BgMode::Gradient), tr("Degradado", "Gradient")),
        (BgMode::Image, glyph(g::IMAGE, 17.0), tr("Imagen", "Image")),
    ];
    let on = modes.iter().position(|m| m.0 == mode);
    let modes = modes.into_iter().map(|(m, icon, tip)| (icon, tip, Msg::Mode(m))).collect();
    let mut rows = vec![choice("mode", INSIDE, 38.0, modes, on)];
    match ed.frame.mode {
        BgMode::None => {}
        BgMode::Solid => rows.push(solids(ed)),
        BgMode::Gradient => rows.extend(gradients(ed)),
        BgMode::Image => rows.push(pictures(ed)),
    }
    card(tr("Fondo", "Background"), None, rows)
}

// ---------------------------------------------------------------- picture

fn image(ed: &Editor) -> Element<Msg> {
    let turn = |icon, t, key: &str, tip: &str| {
        button(icon, 36.0, Look::Raised, Some(Msg::Turn(t)), key, tip).halign(Align::Fill).with(|s| s.width = None)
    };
    let mut rows = vec![ui::row(vec![
        turn(TURN_LEFT, Turn::Left, "ed_turn_left", tr("Girar a la izquierda", "Turn left")),
        turn(TURN_RIGHT, Turn::Right, "ed_turn_right", tr("Girar a la derecha", "Turn right")),
        turn(FLIP_H, Turn::FlipH, "ed_flip_h", tr("Voltear de lado", "Flip horizontally")),
        turn(FLIP_V, Turn::FlipV, "ed_flip_v", tr("Voltear de cabeza", "Flip vertically")),
    ])
    .spacing(6.0)
    .homogeneous(true)
    .halign(Align::Fill)];
    let f = &ed.frame;
    if f.framed() {
        rows.push(
            ui::column(vec![
                amount(tr("Margen", "Padding"), f.padding, 75.0, "%", "ed_padding", Msg::Padding),
                amount(tr("Esquinas", "Corners"), f.radius, 50.0, "%", "ed_radius", Msg::Radius),
                amount(tr("Sombra", "Shadow"), f.shadow, 10.0, "", "ed_shadow", Msg::Shadow),
            ])
            .spacing(6.0)
            .halign(Align::Fill),
        );
        let ratios = frame::ASPECTS.iter().enumerate().map(|(i, (name, a))| {
            let on = f.aspect == *a;
            let e = ui::row(vec![choice_text(name).expand(true)]).halign(Align::Fill).key(format!("ed_aspect_{i}")).with(|s| {
                s.height = Some(30.0);
                s.radius = Radius::all(10.0);
                s.fill(if on { kit::cell(true) } else { kit::clear() });
                s.color = Some(if on { kit::on_row() } else { text() });
            });
            if on { e } else { e.hover(fill(common_hover())).on_click(Msg::Aspect(*a)) }
        });
        rows.push(grid(ratios.collect(), 5, 6.0));
        let mut marks = Vec::new();
        if ed.bal.is_some() {
            marks.push(switch(tr("Centrar el contenido", "Center the content"), f.balance, Msg::Balance(!f.balance), "ed_balance"));
        }
        marks.push(switch(tr("Marca de agua", "Watermark"), f.watermark, Msg::Watermark(!f.watermark), "ed_watermark"));
        rows.push(ui::column(marks).spacing(6.0).halign(Align::Fill));
    }
    card(tr("Imagen", "Image"), None, rows)
}

fn file(ed: &Editor) -> Element<Msg> {
    let (w, h) = ed.result_size();
    let dir = screenshot::tilde(ed.folder_shown(), &util::home());
    let formats = Format::ALL.iter().map(|f| (choice_text(f.label()), "", Msg::Format(*f))).collect();
    let on = Format::ALL.iter().position(|f| *f == ed.format);
    let folder = ui::row(vec![
        glyph(g::FOLDER, 16.0),
        ui::text_with(dir, ui::Ellipsize::Middle, false, None).halign(Align::Start).valign(Align::Center).expand(true).with(|s| s.font_size = Some(13.0)),
    ])
    .spacing(9.0)
    .halign(Align::Fill)
    .with(|s| {
        s.height = Some(34.0);
        s.padding = Edges::vh(0.0, 11.0);
        s.radius = Radius::all(12.0);
        s.background = Some(common());
    })
    .hover(fill(common_hover()))
    .on_click(Msg::OpenFolder)
    .key("ed_folder")
    .tooltip(tr("Abrir la carpeta", "Open the folder"));
    card(
        tr("Archivo", "File"),
        Some(dim(label(format!("{w} × {h}"), 13.0)).valign(Align::Center)),
        vec![choice("format", INSIDE, 34.0, formats, on), folder],
    )
}

fn cards(ed: &Editor, key: &str) -> Element<Msg> {
    let cards = ui::column(vec![background(ed), image(ed), file(ed)]).spacing(EDGE).halign(Align::Start).with(|s| s.width = Some(SIDE));
    ui::scroll(key, cards)
}

/// Beside the canvas, `width` of it showing.
pub fn panel(ed: &Editor, width: f32) -> Element<Msg> {
    cards(ed, "ed_side").valign(Align::Fill).with(|s| s.width = Some(width))
}

/// Over the canvas, `v` of the way in.
pub fn sheet(ed: &Editor, v: f32) -> Element<Msg> {
    floating(ui::column(vec![cards(ed, "ed_side").expand(true).valign(Align::Fill)]), EDGE, INNER)
        .halign(Align::Start)
        .valign(Align::Start)
        .key("ed_sheet")
        .with(|s| {
            s.margin = Edges::trbl(HEADER, 0.0, EDGE, EDGE + 1.0 - (1.0 - v) * 24.0);
            s.opacity = v;
        })
}
