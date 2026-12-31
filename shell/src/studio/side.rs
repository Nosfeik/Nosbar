//! The panel beside the preview: the look of the video by tabs, or what is
//! picked on the timeline.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::app::{For, Ink, Msg, Sel, Studio, Tab};
use super::keys::Action;
use super::view::{action, clip_name, inspected, pick_row, tab_name, working, TABS};
use super::{cut, lanes, media, outgoing};
use crate::editor::frame::{self, GradKind, Gradient};
use crate::editor::view::{
    button, choice, choice_text, coming, dim, fill, floating, g, glyph, grid, hash_of, label, named_button, picked, picture, slider, swatch, tile,
    ui_color, Look, EDGE, HEADER, SIDE,
};
use crate::editor::view_side::{card, gradient_icon, reading, INSIDE};
use crate::editor::{picker, view_tools};
use crate::services::recorder::{formats, matte};
use crate::services::recorder::project::{AnnotKind, CameraLook, Clip, MomentKind, Project, Voice};
use crate::services::recorder::render::{layout, webcam};
use crate::services::recorder::spoken;
use crate::services::recorder::voice::{shop, tongues};
use crate::services::{screenshot, util};
use crate::settings::{self, tr};
use crate::ui::{self, Align, Edges, Element, Radius};
use crate::views::notch::kit::{self, accent, common, common_hover, ic, on_accent, text};

/// Changes the project through `set`.
fn edit(step: &'static str, set: impl Fn(&mut Project) + Send + Sync + 'static) -> Msg {
    Msg::Edit(step, Arc::new(set))
}

/// What a line is about, before its name; the names stay in their column
/// without it.
pub(super) fn sign(icon: &str) -> Element<Msg> {
    dim(glyph(icon, 16.0)).halign(Align::Start).valign(Align::Center).with(|s| s.width = Some(20.0))
}

/// "Icon — name — slider — value".
#[allow(clippy::too_many_arguments)]
fn knob(icon: &str, name: &str, value: f32, range: (f32, f32), says: String, key: &'static str, set: impl Fn(&mut Project, f32) + Clone + Send + Sync + 'static) -> Element<Msg> {
    knob_to(icon, name, value, range, says, key, move |v| {
        let set = set.clone();
        edit(key, move |p| set(p, v))
    })
}

/// The same for what is not in the project.
pub(super) fn knob_to(icon: &str, name: &str, value: f32, (lo, hi): (f32, f32), says: String, key: &'static str, to: impl Fn(f32) -> Msg + Send + Sync + 'static) -> Element<Msg> {
    ui::row(vec![
        sign(icon),
        ui::row(vec![label(name, 13.0).valign(Align::Center)]).with(|s| s.width = Some(80.0)),
        slider(value, lo, hi, key, to).expand(true).halign(Align::Fill),
        reading(says, 40.0),
    ])
    .spacing(4.0)
    .halign(Align::Fill)
    .with(|s| s.height = Some(24.0))
}

fn percent(v: f32) -> String {
    format!("{:.0}%", v * 100.0)
}

pub(super) fn seconds(ms: f64) -> String {
    format!("{:.1} s", ms / 1000.0)
}

/// Half of a card, for two in a row.
pub(super) const INSIDE_HALF: f32 = (INSIDE - 8.0) / 2.0;

pub(super) fn rows(v: Vec<Element<Msg>>) -> Element<Msg> {
    ui::column(v).spacing(6.0).halign(Align::Fill)
}

fn turn(icon: &str, name: &str, on: bool, key: &'static str, set: impl Fn(&mut Project, bool) + Send + Sync + 'static) -> Element<Msg> {
    turn_to(icon, name, on, key, move |on| edit(key, move |p| set(p, on)))
}

pub(super) fn turn_to(icon: &str, name: &str, on: bool, key: &'static str, to: impl FnOnce(bool) -> Msg) -> Element<Msg> {
    ui::row(vec![sign(icon), label(name, 13.0).valign(Align::Center).expand(true), kit::switch(&format!("editor/{key}"), on)])
        .spacing(4.0)
        .halign(Align::Fill)
        .with(|s| s.height = Some(24.0))
        .on_click(to(!on))
        .key(key.to_string())
}

/// What goes on and off at the end of a card's title.
fn aside(icon: &str, name: &str, on: bool, msg: Msg, key: &str) -> Element<Msg> {
    ui::row(vec![glyph(icon, 16.0), label(name, 13.0).valign(Align::Center)])
        .spacing(6.0)
        .valign(Align::Center)
        .with(|s| {
            s.height = Some(26.0);
            s.padding = Edges::vh(0.0, 9.0);
            s.radius = Radius::all(10.0);
            s.fill(if on { kit::gel() } else { common().into() });
            s.color = Some(if on { on_accent() } else { text() });
        })
        .hover(fill(if on { kit::geled(accent().mix(text(), 0.86)) } else { common_hover().into() }))
        .on_click(msg)
        .key(key.to_string())
}

/// A few to pick from, by name, `wide` in all.
fn named(key: &'static str, wide: f32, options: &[(&str, &'static str)], now: &str, set: impl Fn(&mut Project, String) + Clone + Send + Sync + 'static) -> Element<Msg> {
    let on = options.iter().position(|o| o.1 == now);
    let cells = options
        .iter()
        .map(|(name, v)| {
            let (set, v) = (set.clone(), *v);
            (choice_text(name), "", edit(key, move |p| set(p, v.to_owned())))
        })
        .collect();
    choice(key, wide, 34.0, cells, on)
}

/// An icon and its name in one of a few.
fn both(icon: Element<Msg>, name: &str) -> Element<Msg> {
    ui::row(vec![icon.valign(Align::Center), choice_text(name).valign(Align::Center)]).spacing(5.0).halign(Align::Center)
}

/// The same with icons.
fn drawn(key: &'static str, height: f32, options: Vec<(Element<Msg>, &str, &'static str)>, now: &str, set: impl Fn(&mut Project, String) + Clone + Send + Sync + 'static) -> Element<Msg> {
    let on = options.iter().position(|o| o.2 == now);
    let cells = options
        .into_iter()
        .map(|(icon, tip, v)| {
            let set = set.clone();
            (icon, tip, edit(key, move |p| set(p, v.to_owned())))
        })
        .collect();
    choice(key, INSIDE, height, cells, on)
}

/// A field to write in.
pub(super) fn field(key: &str, value: &str, hint: &str, f: impl Fn(String) -> Msg + Send + Sync + 'static) -> Element<Msg> {
    field_to(key, value, hint, f, Msg::Nothing)
}

pub(super) fn field_to(key: &str, value: &str, hint: &str, f: impl Fn(String) -> Msg + Send + Sync + 'static, done: Msg) -> Element<Msg> {
    let mut e = ui::input(key, value, hint, f, Some(done));
    if let ui::Kind::Input { autofocus, .. } = &mut e.kind {
        *autofocus = false;
    }
    e.halign(Align::Fill).valign(Align::Center).with(|s| {
        s.height = Some(34.0);
        s.padding = Edges::vh(0.0, 12.0);
        s.radius = Radius::all(12.0);
        s.background = Some(common());
    })
}

const INKS: [[u8; 4]; 7] =
    [[255, 255, 255, 255], [24, 25, 28, 255], [0xf6, 0x61, 0x51, 255], [0xf6, 0xd3, 0x2d, 255], [0x33, 0xd1, 0x7a, 255], [0x35, 0x84, 0xe4, 255], [0xc0, 0x61, 0xcb, 255]];

fn more_colors(st: &Studio, i: Ink, size: f32) -> Element<Msg> {
    let open = st.picker.as_ref().is_some_and(|p| p.target == i);
    button(ic::COLORS, size, if open { Look::On } else { Look::Raised }, Some(Msg::Pick(i)), format!("st_ink_{i:?}"), tr("Más colores", "More colors"))
}

/// The usual colors for `i`, and all the others.
fn inks(st: &Studio, i: Ink) -> Element<Msg> {
    let now = st.ink(i);
    let same = |c: [u8; 4]| c[..3] == now[..3];
    let mut cells: Vec<_> = INKS.iter().enumerate().map(|(n, c)| swatch(*c, same(*c), Msg::Paint(i, [c[0], c[1], c[2], now[3]]), format!("st_ink_{i:?}_{n}"), "", 26.0)).collect();
    if !INKS.iter().any(|c| same(*c)) {
        cells.pop();
        cells.push(swatch(now, true, Msg::Paint(i, now), format!("st_ink_{i:?}_own"), "", 26.0));
    }
    cells.push(more_colors(st, i, 26.0).halign(Align::Center));
    grid(cells, 8, 6.0)
}

// ---------------------------------------------------------------- format

/// The ones of `formats::PRESETS`: its step to undo, drawing and names.
pub(super) fn dressed(name: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    match name {
        "reels" => ("st_format_reels", ic::ASPECT_9_16, "Reels", "Reels / TikTok / Shorts"),
        "square" => ("st_format_square", ic::ASPECT_1_1, tr("Cuadrado", "Square"), ""),
        "feed" => ("st_format_feed", ic::ASPECT_4_5, "Feed", ""),
        "youtube" => ("st_format_youtube", ic::ASPECT_16_9, "YouTube", ""),
        "youtube4k" => ("st_format_youtube4k", ic::ASPECT_4K, "YouTube 4K", ""),
        _ => ("st_format_original", ic::ASPECT_ORIGINAL, "Original", ""),
    }
}

/// Where the video goes and, in a frame of another shape, what the recording
/// does in it.
fn format(st: &Studio) -> Element<Msg> {
    let now = formats::now(&st.p).map(|p| p.name);
    let cells = formats::PRESETS.iter().map(|o| {
        let (key, icon, name, tip) = dressed(o.name);
        let inside = ui::column(vec![glyph(icon, 22.0).halign(Align::Center), label(name, 12.0).halign(Align::Center)]).spacing(5.0).halign(Align::Center).valign(Align::Center).expand(true);
        let on = now == Some(o.name);
        // On glass the chosen one is a veil too: a ring is for what is a picture whole.
        let veil = crate::theme::is_glass() && !crate::theme::contrasted();
        let inside = ui::row(vec![inside]).expand(true).halign(Align::Fill).valign(Align::Fill).with(|s| {
            match veil {
                true if on => s.fill(kit::cell(true)),
                _ => s.background = Some(common()),
            }
            // The chosen one is a piece of glass, that would be a capsule from 8 on (`piece::rounder`).
            s.radius = Radius::all(if veil { 7.5 } else if on { 7.0 } else { 10.0 });
        });
        let e = picked(inside, 62.0, on && !veil, edit(key, |p| formats::choose(p, o.name)), key.into());
        if tip.is_empty() { e } else { e.tooltip(tip) }
    });
    let here = formats::PRESETS.iter().find(|o| now == Some(o.name)).map_or("", |o| dressed(o.name).0);
    let mut all = vec![grid(cells.collect(), 3, 8.0).nav(ui::Nav::Grid(here.into()))];
    if layout::reshaped(&st.p) {
        let one = |v: &'static str| match v {
            layout::FILL => (both(glyph(ic::LAYOUT_FILL, 17.0), tr("Llenar", "Fill")), "", v),
            layout::STACK => (both(glyph(if st.p.frame.above { ic::LAYOUT_ABOVE } else { ic::LAYOUT_BELOW }, 17.0), tr("Apilar", "Stack")), "", v),
            _ => (both(glyph(ic::LAYOUT_FIT, 17.0), tr("Ajustar", "Fit")), "", v),
        };
        let offered = layout::offered(&st.p);
        let on = offered.iter().copied().find(|v| *v == st.p.frame.layout).unwrap_or(layout::FIT);
        all.push(drawn(if offered.len() > 2 { "st_layout3" } else { "st_layout" }, 38.0, offered.into_iter().map(one).collect(), on, |p, v| p.frame.layout = v));
        if on == layout::STACK {
            let side = |icon: &str, name: &str| both(glyph(icon, 17.0), name);
            let sides = vec![(side(ic::LAYOUT_ABOVE, tr("Cámara arriba", "Camera above")), "", "above"), (side(ic::LAYOUT_BELOW, tr("Cámara abajo", "Camera below")), "", "below")];
            all.push(drawn("st_above", 38.0, sides, if st.p.frame.above { "above" } else { "below" }, |p, v| p.frame.above = v == "above"));
        }
    }
    card(tr("Formato", "Format"), None, all)
}

/// The same in one row, where it is only one more thing of the file.
fn formats_row(st: &Studio) -> Element<Msg> {
    let now = formats::now(&st.p).map(|p| p.name);
    let cells = formats::PRESETS
        .iter()
        .map(|o| {
            let (key, icon, name, tip) = dressed(o.name);
            (glyph(icon, 19.0), if tip.is_empty() { name } else { tip }, edit(key, |p| formats::choose(p, o.name)))
        })
        .collect();
    let name = now.map(|n| dim(label(dressed(n).2, 13.0)).valign(Align::Center));
    card(tr("Formato", "Format"), name, vec![choice("st_formats", INSIDE, 38.0, cells, formats::PRESETS.iter().position(|o| now == Some(o.name)))])
}

// ---------------------------------------------------------------- background

fn wallpapers(st: &Studio) -> Element<Msg> {
    let now = &st.p.frame.file;
    let k = st.ui.get();
    // The first one is whatever the desktop has.
    let own = media::wallpaper();
    let on = now.is_empty();
    let set = |f: String| edit("background", move |p| p.frame.file = f.clone());
    let auto = match &own {
        Some(p) => picture(k, p, 54.0, on, set(String::new()), "st_wall_own".into()),
        None => picked(ui::row(vec![glyph(ic::BACKGROUND_WALLPAPER, 18.0).expand(true)]).expand(true).halign(Align::Fill).valign(Align::Fill).with(|s| {
            s.background = Some(common());
            s.radius = Radius::all(8.0);
        }), 54.0, on, set(String::new()), "st_wall_own".into()),
    };
    let badge = ui::row(vec![glyph(ic::BACKGROUND_WALLPAPER, 14.0).expand(true)]).halign(Align::End).valign(Align::End).with(|s| {
        s.width = Some(22.0);
        s.height = Some(22.0);
        s.radius = Radius::all(11.0);
        s.margin = Edges::all(5.0);
        s.background = Some(ui::Color::rgba(0, 0, 0, 150));
        s.color = Some(ui::Color::rgb(255, 255, 255));
    });
    let mut cells = vec![ui::overlay(vec![auto, badge]).halign(Align::Fill).tooltip(tr("El del escritorio", "The desktop's own")).key("st_wall_tip")];
    cells.extend(st.wallpapers.iter().filter(|p| Some(*p) != own.as_ref()).map(|p| {
        let file = p.to_string_lossy().into_owned();
        picture(k, p, 54.0, *now == file, set(file), format!("st_wall_{}", hash_of(p)))
    }));
    let long = cells.len() > 9;
    let cells = grid(cells, 3, 8.0);
    if long { ui::scroll("st_walls", cells).halign(Align::Fill).with(|s| s.max_height = Some(186.0)) } else { cells }
}

fn gradient_of(p: &Project) -> Gradient {
    let colors: Vec<_> = p.frame.colors.iter().filter_map(|c| picker::parse_hex(c)).collect();
    let last = colors.len().max(2) as f32 - 1.0;
    Gradient { kind: GradKind::Linear, angle: p.frame.angle, stops: colors.into_iter().enumerate().map(|(i, c)| (i as f32 / last, c)).collect() }
}

fn gradients(st: &Studio) -> Vec<Element<Msg>> {
    let now = gradient_of(&st.p);
    let k = st.ui.get();
    let cells = frame::GRADIENTS.iter().take(9).enumerate().map(|(i, (_, gr))| {
        let colors: Vec<String> = gr.stops.iter().map(|s| picker::hex(s.1)).collect();
        let on = st.p.frame.colors.len() == colors.len() && now.stops.iter().zip(&gr.stops).all(|(a, b)| a.1 == b.1);
        let shown = gr.clone();
        let small = tile(hash_of(format!("{gr:?}")), if on { 7.0 } else { 10.0 }, k, move |w, h| frame::gradient(&shown, w, h));
        let angle = gr.angle;
        let msg = edit("background", move |p| (p.frame.colors, p.frame.angle) = (colors.clone(), angle));
        picked(small, 38.0, on, msg, format!("st_grad_{i}"))
    });
    let n = st.p.frame.colors.len();
    let mut stops: Vec<_> = (0..n)
        .map(|i| {
            let open = st.picker.as_ref().is_some_and(|p| p.target == Ink::Stop(i));
            swatch(st.ink(Ink::Stop(i)), open, Msg::Pick(Ink::Stop(i)), format!("st_stop_{i}"), "", 26.0)
        })
        .collect();
    let add = edit("background", |p| {
        let last = p.frame.colors.last().cloned().unwrap_or_else(|| "#3584e4".into());
        p.frame.colors.push(last);
    });
    let less = edit("background", |p| drop(p.frame.colors.pop()));
    stops.push(button(g::PLUS, 26.0, Look::Raised, (n < 5).then_some(add), "st_stop_add", tr("Agregar color", "Add a color")));
    stops.push(button(g::MINUS, 26.0, Look::Raised, (n > 2).then_some(less), "st_stop_less", tr("Quitar color", "Remove a color")));
    vec![
        grid(cells.collect(), 3, 8.0),
        ui::row(stops).spacing(7.0).halign(Align::Start),
        knob(ic::GRADIENT_ANGLE, tr("Ángulo", "Angle"), st.p.frame.angle, (0.0, 360.0), format!("{:.0}°", st.p.frame.angle), "st_angle", |p, v| p.frame.angle = v.round()),
    ]
}

fn file_name(f: &str) -> String {
    Path::new(f).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn background(st: &Studio) -> Element<Msg> {
    let f = &st.p.frame;
    let k = st.ui.get();
    let kinds = vec![
        (glyph(ic::BACKGROUND_WALLPAPER, 17.0), tr("Fondo de pantalla", "Wallpaper"), "wallpaper"),
        (gradient_icon(k, f.background == "gradient"), tr("Degradado", "Gradient"), "gradient"),
        (glyph(ic::BACKGROUND_COLOR, 17.0), tr("Color", "Color"), "color"),
        (glyph(ic::IMAGE, 17.0), tr("Imagen", "Image"), "image"),
        (glyph(ic::VIDEO_FILE, 17.0), tr("Video", "Video"), "video"),
    ];
    let set = |p: &mut Project, v: String| {
        if v == "wallpaper" && v != p.frame.background {
            p.frame.file.clear();
        }
        // Something to see from the first moment.
        if v == "gradient" && p.frame.colors.len() < 2 {
            let gr = &frame::GRADIENTS[0].1;
            p.frame.colors = gr.stops.iter().map(|s| picker::hex(s.1)).collect();
            p.frame.angle = gr.angle;
        }
        if v == "color" && p.frame.colors.is_empty() {
            p.frame.colors = vec!["#35363bff".into()];
        }
        p.frame.background = v;
    };
    let on = kinds.iter().position(|o| o.2 == f.background);
    let cells = kinds.into_iter().map(|(icon, tip, v)| {
        // These two are nothing without their file: it is that one, or what
        // there was.
        let msg = match v {
            "image" => Msg::Choose(For::Background),
            "video" => Msg::Choose(For::BackgroundVideo),
            v => edit("st_background", move |p| set(p, v.to_owned())),
        };
        (icon, tip, msg)
    });
    let mut all = vec![choice("st_background", INSIDE, 38.0, cells.collect(), on)];
    match f.background.as_str() {
        "wallpaper" => all.push(wallpapers(st)),
        "gradient" => all.extend(gradients(st)),
        "color" => {
            // Nothing is seen through a video: the clear one of the
            // screenshots is not here, and what was picked is all there.
            let [r, g, b, _] = st.ink(Ink::Solid);
            let now = [r, g, b, 255];
            let one = |c: [u8; 4], key: String| swatch(c, c == now, Msg::Paint(Ink::Solid, c), key, "", 26.0);
            let solids = || frame::SOLIDS.iter().filter(|c| c[3] == 255);
            let mut cells: Vec<_> = solids().enumerate().map(|(i, c)| one(*c, format!("st_solid_{i}"))).collect();
            if !solids().any(|c| *c == now) {
                cells.push(one(now, "st_solid_own".into()));
            }
            cells.push(more_colors(st, Ink::Solid, 26.0).halign(Align::Center));
            all.push(grid(cells, 8, 6.0));
        }
        kind => {
            let what = if kind == "video" { For::BackgroundVideo } else { For::Background };
            let name = if f.file.is_empty() { if kind == "video" { tr("Abrir video", "Open video") } else { tr("Abrir imagen", "Open image") }.into() } else { file_name(&f.file) };
            all.push(pick_row(ic::FOLDER_OPEN, name, Msg::Choose(what), "st_background_file", &f.file));
        }
    }
    card(tab_name(Tab::Background), None, all)
}

fn shape(st: &Studio) -> Element<Msg> {
    let f = &st.p.frame;
    let most = 0.3;
    let pad = |icon: &str, name: &str, i: Option<usize>, key: &'static str| {
        let v = f.pad[i.unwrap_or(0)];
        knob(icon, name, v, (0.0, most), percent(v), key, move |p, v| match i {
            Some(i) => p.frame.pad[i] = v,
            None => p.frame.pad = [v; 4],
        })
    };
    // It has no edges to be seen when it fills all of it.
    let edges = f.layout != layout::FILL || !layout::reshaped(&st.p);
    let four = st.sides || f.pad.iter().any(|v| *v != f.pad[0]);
    let mut all = if four {
        vec![
            pad(ic::PADDING, tr("Arriba", "Top"), Some(0), "st_pad_t"),
            pad("", tr("Derecha", "Right"), Some(1), "st_pad_r"),
            pad("", tr("Abajo", "Bottom"), Some(2), "st_pad_b"),
            pad("", tr("Izquierda", "Left"), Some(3), "st_pad_l"),
        ]
    } else {
        vec![pad(ic::PADDING, tr("Margen", "Padding"), None, "st_pad")]
    };
    all.push(knob(ic::CORNER_RADIUS, tr("Esquinas", "Corners"), f.radius, (0.0, 0.1), percent(f.radius * 10.0), "st_radius", |p, v| p.frame.radius = v));
    all.push(knob(ic::SHADOW, tr("Sombra", "Shadow"), f.shadow, (0.0, 1.0), percent(f.shadow), "st_shadow", |p, v| p.frame.shadow = v));
    let sides = aside(ic::PADDING_SIDES, tr("Cada lado", "Each side"), four, Msg::Sides, "st_sides");
    let whole = f.crop == [0.0, 0.0, 1.0, 1.0];
    let crop = named_button(ic::CROP, tr("Recortar", "Crop"), 34.0, if whole { Look::Raised } else { Look::On }, Some(Msg::Crop(true)), "st_crop", "").halign(Align::Fill);
    if !edges {
        // Bigger than its frame, the camera moves over it without a zoom too.
        return card(tr("Marco", "Frame"), None, vec![sweep(st), crop]);
    }
    card(tr("Marco", "Frame"), Some(sides), vec![rows(all), crop])
}

// ---------------------------------------------------------------- pointer

/// The ones the renderer draws: the desktop's, and its own (`pointer::STYLES`).
const POINTERS: [(&str, &str, &str); 6] = [
    ("system", "Sistema", "System"),
    ("dark", "Oscuro", "Dark"),
    ("light", "Claro", "Light"),
    ("round", "Redondo", "Round"),
    ("dot", "Punto", "Dot"),
    ("ring", "Aro", "Ring"),
];

/// One of them as it is on the video.
fn sample(style: &'static str, k: f32) -> Element<Msg> {
    let gen = hash_of(("pointer", style, k.to_bits()));
    ui::canvas(gen, move |w, h| media::pointer(style, 24.0 * k, w, h)).expand(false).with(|s| {
        s.width = Some(20.0);
        s.height = Some(26.0);
    })
}

fn pointer(st: &Studio) -> Vec<Element<Msg>> {
    let c = &st.p.cursor;
    if !st.p.clips.iter().any(|x| x.cursor) {
        // Imported videos have it in the picture, or not at all.
        return vec![card(tab_name(Tab::Pointer), None, vec![dim(label(tr("Sin puntero grabado", "No recorded pointer"), 13.0))])];
    }
    let show = edit("st_cursor", |p| p.cursor.set_show(!p.cursor.show));
    let on = ui::row(vec![kit::switch("editor/st_cursor", c.show)]).on_click(show).key("st_cursor").valign(Align::Center);
    let mut all = Vec::new();
    if c.show {
        let now = POINTERS.iter().position(|s| s.0 == c.style).unwrap_or(0);
        let k = st.ui.get();
        let line = |n: usize| {
            let from = n * 3;
            let cells = POINTERS[from..from + 3].iter().map(|(id, es, en)| (both(sample(*id, k), tr(es, en)), "", edit("st_style", move |p| p.cursor.style = (*id).to_owned())));
            choice(["st_style", "st_style2"][n], INSIDE, 38.0, cells.collect(), now.checked_sub(from).filter(|i| *i < 3))
        };
        all.push(ui::column(vec![line(0), line(1)]).spacing(6.0).halign(Align::Fill));
        all.push(rows(vec![
            knob(ic::POINTER_SIZE, tr("Tamaño", "Size"), c.size, (0.5, 4.0), lanes::times((c.size * 10.0).round() / 10.0), "st_c_size", |p, v| p.cursor.size = (v * 10.0).round() / 10.0),
            knob(ic::POINTER_SMOOTH, tr("Suavizado", "Smoothing"), c.smooth, (0.0, 1.0), percent(c.smooth), "st_c_smooth", |p, v| p.cursor.smooth = v),
            knob(ic::POINTER_BLUR, tr("Barrido", "Motion blur"), c.blur, (0.0, 1.0), percent(c.blur), "st_c_blur", |p, v| p.cursor.blur = v),
            knob(ic::POINTER_SWAY, tr("Vaivén", "Sway"), c.sway, (0.0, 1.0), percent(c.sway), "st_c_sway", |p, v| p.cursor.sway = v),
            knob(ic::POINTER_BOUNCE, tr("Rebote", "Bounce"), c.bounce, (0.0, 0.5), percent(c.bounce * 2.0), "st_c_bounce", |p, v| p.cursor.bounce = v),
            knob(ic::DURATION, tr("Tiempo rebote", "Bounce time"), c.bounce_ms as f32, (60.0, 500.0), format!("{} ms", c.bounce_ms), "st_c_bounce_ms", |p, v| {
                p.cursor.bounce_ms = (v / 10.0).round() as u32 * 10;
            }),
        ]));
        let mut turns = vec![
            turn(ic::POINTER_CONSTANT, tr("Mismo tamaño con zoom", "Same size when zoomed"), c.constant, "st_c_constant", |p, v| p.cursor.constant = v),
            turn(ic::POINTER_LOOP, tr("Volver al inicio", "Back to the start"), c.loops, "st_c_loops", |p, v| p.cursor.loops = v),
        ];
        // These two have one shape already.
        if !matches!(c.style.as_str(), "dot" | "ring") {
            turns.insert(0, turn(ic::POINTER_FIXED, tr("Siempre la flecha", "Always the arrow"), c.fixed, "st_c_fixed", |p, v| p.cursor.fixed = v));
        }
        all.push(rows(turns));
    }
    let kinds = vec![
        (glyph(ic::CLICK_RIPPLE, 17.0), tr("Onda", "Ripple"), "ripple"),
        (glyph(ic::CLICK_SPOTLIGHT, 17.0), tr("Foco", "Spotlight"), "spotlight"),
        (glyph(ic::CLICK_BURST, 17.0), tr("Destello", "Burst"), "burst"),
        (glyph(ic::CLICK_RINGS, 17.0), tr("Anillos", "Rings"), "rings"),
    ];
    let clicking = c.clicking();
    let clicks = ui::row(vec![kit::switch("editor/st_clicks", clicking)]).on_click(edit("st_clicks", move |p| p.cursor.set_clicks(!clicking))).key("st_clicks").valign(Align::Center);
    let mut click = Vec::new();
    if clicking {
        click.push(drawn("st_click", 38.0, kinds, &c.click, |p, v| p.cursor.click = v));
        click.push(inks(st, Ink::Click));
        click.push(rows(vec![
            knob(ic::POINTER_SIZE, tr("Tamaño", "Size"), c.click_size, (0.3, 3.0), lanes::times((c.click_size * 10.0).round() / 10.0), "st_k_size", |p, v| p.cursor.click_size = (v * 10.0).round() / 10.0),
            knob(ic::OPACITY, tr("Opacidad", "Opacity"), c.click_opacity, (0.05, 1.0), percent(c.click_opacity), "st_k_opacity", |p, v| {
                // All of it is here, none in the color.
                p.cursor.click_opacity = v;
                if p.cursor.click_color.is_ascii() {
                    p.cursor.click_color.truncate(7);
                }
            }),
            knob(ic::DURATION, tr("Duración", "Length"), c.click_ms as f32, (100.0, 1500.0), format!("{} ms", c.click_ms), "st_k_ms", |p, v| p.cursor.click_ms = (v / 10.0).round() as u32 * 10),
        ]));
    }
    vec![card(tab_name(Tab::Pointer), Some(on), all), card(tr("Clics", "Clicks"), Some(clicks), click)]
}

// ---------------------------------------------------------------- camera

/// How wide the halo can be made, in short sides of the video.
const HALO: (f32, f32) = (0.015, 0.15);

/// On or off, and how wide while it is on.
fn halo(c: &CameraLook) -> Element<Msg> {
    const KEY: &str = "st_cam_halo";
    let on = c.halo;
    let flip = edit(KEY, move |p| p.camera.halo = !on);
    if !on {
        return turn(ic::CAMERA_HALO, tr("Halo", "Halo"), on, KEY, |p, v| p.camera.halo = v);
    }
    let (lo, hi) = HALO;
    let wide = knob(ic::CAMERA_HALO, tr("Halo", "Halo"), c.halo_width, (lo, hi), percent(c.halo_width), "st_cam_halo_w", |p, v| p.camera.halo_width = (v * 200.0).round() / 200.0);
    let switch = ui::row(vec![kit::switch(&format!("editor/{KEY}"), on)]).on_click(flip).key(KEY).valign(Align::Center);
    ui::row(vec![wide.expand(true), switch]).spacing(10.0).halign(Align::Fill).with(|s| s.height = Some(24.0))
}

/// What it does while the view is close, and how much.
fn with_zoom(c: &CameraLook) -> Vec<Element<Msg>> {
    let name = ui::row(vec![sign(ic::CAMERA_ZOOM), label(tr("Con el zoom", "With the zoom"), 13.0).valign(Align::Center)]).spacing(4.0).halign(Align::Fill).with(|s| s.height = Some(24.0));
    let one = |icon: &str, name: &str| both(glyph(icon, 16.0), name);
    let what = vec![
        (one(ic::CAMERA_CIRCLE, tr("Igual", "Same")), "", ""),
        (one(ic::CAMERA_SHRINK, tr("Achicar", "Shrink")), "", "shrink"),
        (one(ic::CAMERA_GROW, tr("Agrandar", "Grow")), "", "grow"),
    ];
    let mut all = vec![name, drawn("st_cam_react", 34.0, what, &c.react, |p, v| p.camera.react = v)];
    if !c.react.is_empty() {
        all.push(knob(ic::CAMERA_SIZE, tr("Cuánto", "Amount"), c.react_by, webcam::REACT, percent(c.react_by), "st_cam_react_by", |p, v| p.camera.react_by = (v * 100.0).round() / 100.0));
    }
    all
}

/// What is behind who is in the webcam: the recording itself is never
/// touched.
fn room(st: &Studio) -> Vec<Element<Msg>> {
    let c = &st.p.camera;
    // What is not here yet says how big it is, and picking it brings it.
    let size = format!("{:.1} MB", matte::MODEL.bytes as f64 / 1e6);
    let kinds = [
        ("", ic::CAMERA_ROOM, tr("Como se grabó", "As recorded")),
        ("blur", ic::CAMERA_ROOM_BLUR, tr("Desenfocado", "Blurred")),
        ("none", ic::CAMERA_ROOM_NONE, tr("Quitado", "Removed")),
    ];
    let on = kinds.iter().position(|k| k.0 == c.room).unwrap_or(0);
    let tips: Vec<String> = kinds.iter().map(|k| if st.room.model || k.0.is_empty() { k.2.into() } else { format!("{}  {size}", k.2) }).collect();
    let cells = kinds.iter().zip(&tips).map(|((v, icon, _), tip)| {
        let mut face = vec![glyph(icon, 17.0).valign(Align::Center)];
        if !v.is_empty() && !st.room.model {
            face.push(glyph(ic::DOWNLOAD, 12.0).valign(Align::Center));
        }
        (ui::row(face).spacing(6.0).halign(Align::Center), tip.as_str(), Msg::Room(v))
    });
    let mut all = vec![choice("st_cam_room", INSIDE, 38.0, cells.collect(), Some(on))];
    if on == 0 {
        return all;
    }
    if let Some(j) = &st.matting {
        all.push(working(j.done, INSIDE, 36.0, Msg::RoomStop, "st_cam_room_stop"));
    } else if st.room.missing {
        let (icon, name) = if st.room.model { (ic::REDO, tr("Otra vez", "Try again").to_owned()) } else { (ic::DOWNLOAD, format!("{}  {size}", tr("Descargar", "Download"))) };
        all.push(named_button(icon, &name, 36.0, Look::On, Some(Msg::RoomMake), "st_cam_room_make", "").halign(Align::Fill));
    }
    if on == 1 {
        all.push(knob(ic::BLUR, tr("Desenfoque", "Blur"), c.room_blur, (0.05, 1.0), percent(c.room_blur), "st_cam_room_blur", |p, v| p.camera.room_blur = v));
        return all;
    }
    // The video's own background, or a color.
    let own = c.room_color.is_empty();
    let now = st.ink(Ink::Room);
    let same = |c: [u8; 4]| !own && c[..3] == now[..3];
    let clear = edit("st_cam_room_own", |p| p.camera.room_color.clear());
    let mut cells = vec![button(ic::BACKGROUND, 26.0, if own { Look::On } else { Look::Raised }, Some(clear), "st_cam_room_own", tr("El del video", "The video's own")).halign(Align::Center)];
    let mut one = |c: [u8; 4], key: String| cells.push(swatch(c, same(c), Msg::Paint(Ink::Room, c), key, "", 26.0));
    let inks = if own || INKS.iter().any(|c| same(*c)) { &INKS[..6] } else { &INKS[..5] };
    inks.iter().enumerate().for_each(|(n, c)| one(*c, format!("st_cam_room_{n}")));
    if inks.len() == 5 {
        one(now, "st_cam_room_mine".into());
    }
    cells.push(more_colors(st, Ink::Room, 26.0).halign(Align::Center));
    all.push(grid(cells, 8, 6.0));
    all
}

fn camera(st: &Studio) -> Element<Msg> {
    let c = &st.p.camera;
    let there = !c.file.is_empty() || st.p.clips.iter().any(|x| x.camera);
    let open = |icon: &str, name: String| pick_row(icon, name, Msg::Choose(For::Camera), "st_cam_file", &c.file);
    if !there {
        return card(tab_name(Tab::Camera), None, vec![open(ic::FOLDER_OPEN, tr("Abrir video", "Open video").into())]);
    }
    let on = ui::row(vec![kit::switch("editor/st_cam", c.show)]).on_click(edit("st_cam", |p| p.camera.show = !p.camera.show)).key("st_cam").valign(Align::Center);
    let mut all = Vec::new();
    // A piece of the frame has the size and the edges of the frame's.
    let bubble = super::geo::piece(&st.p, None).is_none();
    if c.show && bubble {
        let shapes = vec![(glyph(ic::CAMERA_CIRCLE, 17.0), tr("Círculo", "Circle"), "circle"), (glyph(ic::CAMERA_ROUNDED, 17.0), tr("Redondeado", "Rounded"), "rounded")];
        all.push(drawn("st_cam_shape", 38.0, shapes, &c.shape, |p, v| p.camera.shape = v));
    }
    if c.show {
        all.extend(room(st));
        // What of the webcam is used: from its middle, or wherever it is moved.
        let [cx, cy, cw, ch] = c.crop;
        let least = 0.2;
        let mut v = vec![];
        if bubble {
            v.push(knob(ic::CAMERA_SIZE, tr("Tamaño", "Size"), c.size, (0.08, 0.8), percent(c.size), "st_cam_size", |p, v| p.camera.size = v));
        }
        v.extend([
            knob(ic::ZOOM_AMOUNT, tr("Zoom", "Zoom"), c.zoom, (1.0, 4.0), lanes::times((c.zoom * 10.0).round() / 10.0), "st_cam_zoom", |p, v| p.camera.zoom = (v * 20.0).round() / 20.0),
            knob(ic::CROP_WIDTH, tr("Ancho", "Width"), cw, (least, 1.0), percent(cw), "st_cam_cw", |p, v| resize(&mut p.camera.crop, 0, v)),
            knob(ic::CROP_HEIGHT, tr("Alto", "Height"), ch, (least, 1.0), percent(ch), "st_cam_ch", |p, v| resize(&mut p.camera.crop, 1, v)),
        ]);
        if cw < 0.995 {
            v.push(knob(ic::CAMERA_MOVE_X, tr("Horizontal", "Horizontal"), cx / (1.0 - cw), (0.0, 1.0), percent(cx / (1.0 - cw)), "st_cam_cx", |p, v| p.camera.crop[0] = v * (1.0 - p.camera.crop[2])));
        }
        if ch < 0.995 {
            v.push(knob(ic::CAMERA_MOVE_Y, tr("Vertical", "Vertical"), cy / (1.0 - ch), (0.0, 1.0), percent(cy / (1.0 - ch)), "st_cam_cy", |p, v| p.camera.crop[1] = v * (1.0 - p.camera.crop[3])));
        }
        if bubble {
            v.push(knob(ic::CAMERA_MARGIN, tr("Margen", "Margin"), c.margin, (0.0, 0.15), percent(c.margin), "st_cam_margin", set_margin));
            v.push(knob(ic::SHADOW, tr("Sombra", "Shadow"), c.shadow, (0.0, 1.0), percent(c.shadow), "st_cam_shadow", |p, v| p.camera.shadow = v));
            v.push(halo(c));
        }
        all.push(rows(v));
        if bubble {
            all.push(rows(with_zoom(c)));
        }
        all.push(turn(ic::CAMERA_MIRROR, tr("Espejo", "Mirror"), c.mirror, "st_cam_mirror", |p, v| p.camera.mirror = v));
        let other = if c.file.is_empty() { open(ic::CAMERA_REPLACE, tr("Otro video", "Another video").into()) } else { open(ic::FOLDER_OPEN, file_name(&c.file)) };
        let mut file = vec![other.expand(true)];
        if !c.file.is_empty() {
            file.push(button(g::X, 34.0, Look::Raised, Some(edit("camera", |p| p.camera.file.clear())), "st_cam_own", tr("Quitar", "Remove")));
        }
        all.push(ui::row(file).spacing(6.0).halign(Align::Fill));
    }
    card(tab_name(Tab::Camera), Some(on), all)
}

/// Change the width (0) or the height (1) of a part, around its middle.
fn resize(c: &mut [f32; 4], side: usize, v: f32) {
    let mid = c[side] + c[side + 2] / 2.0;
    c[side + 2] = v;
    c[side] = (mid - v / 2.0).clamp(0.0, 1.0 - v);
}

/// Against a corner, it moves with its margin.
fn set_margin(p: &mut Project, v: f32) {
    let (w, h) = super::size(p);
    let short = w.min(h) as f32;
    let c = &mut p.camera;
    let half = (c.size * short / 2.0 / w as f32, c.size * short / 2.0 / h as f32);
    let along = |at: f32, half: f32, side: f32| {
        let (old, new) = (half + c.margin * short / side, half + v * short / side);
        if (at - old).abs() < 0.02 {
            new
        } else if (at - 1.0 + old).abs() < 0.02 {
            1.0 - new
        } else {
            at
        }
    };
    (c.x, c.y) = (along(c.x, half.0, w as f32), along(c.y, half.1, h as f32));
    c.margin = v;
}

// ---------------------------------------------------------------- captions

/// What the project says about its captions; if nothing, the settings.
pub(super) fn said(own: &str, what: &str, default: &str) -> String {
    let key = format!("recorder.captions.{what}");
    match own {
        "" => settings::def(&key).map_or(default.into(), |_| settings::current().s(&key)),
        s => s.into(),
    }
}

/// A caption has two rows at most.
pub(super) fn two_rows(text: &str) -> [String; 2] {
    let (a, b) = text.split_once('\n').unwrap_or((text, ""));
    [a.into(), b.replace('\n', " ")]
}

pub(super) fn one_text([a, b]: [String; 2]) -> String {
    match (a.is_empty(), b.is_empty()) {
        (_, true) => a,
        (true, _) => b,
        _ => format!("{a}\n{b}"),
    }
}

/// Made here or brought from a file.
fn with_file(st: &Studio, make: Element<Msg>) -> Element<Msg> {
    ui::row(vec![make.expand(true), action(st, Action::CaptionsFile, 36.0, Look::Raised)]).spacing(6.0).halign(Align::Fill)
}

/// Where they are: by themselves, or put. Anywhere else they are dragged to
/// on the picture is none of these.
fn placed(place: Option<[f32; 2]>) -> Element<Msg> {
    const PLACES: [(&str, &str, &str, Option<f32>); 4] =
        [("", "Automático", "Automatic", None), (ic::CAPTIONS_TOP, "Arriba", "Top", Some(0.0)), (ic::CAPTIONS_MIDDLE, "En medio", "Middle", Some(0.5)), (ic::CAPTIONS_BOTTOM, "Abajo", "Bottom", Some(1.0))];
    let cells = PLACES.iter().map(|(icon, es, en, y)| {
        let to = y.map(|y| [0.5, y]);
        let face = if icon.is_empty() { choice_text("Auto") } else { glyph(icon, 18.0) };
        (face, tr(es, en), edit("st_cap_place", move |p| p.captions.place = to))
    });
    choice("st_cap_place", INSIDE, 34.0, cells.collect(), PLACES.iter().position(|o| o.3.map(|y| [0.5, y]) == place))
}

/// The models there are to listen with; `now` is the one that does.
fn models(st: &Studio, now: &str) -> Element<Msg> {
    let cells = st.models.iter().map(|(name, size, here)| {
        let on = *name == now;
        let id = name.clone();
        // It is fetched the first time.
        let size = label(format!("{:.0} MB", *size as f64 / 1e6), 12.0).valign(Align::Center);
        let e = ui::row(vec![
            label(shop::title(name), 13.0).valign(Align::Center).expand(true),
            // On the accent, the color of the row: the dim one cannot be read there.
            match (*here, on) {
                (true, _) => glyph(g::CHECK, 13.0),
                (_, true) => size,
                _ => dim(size),
            },
        ])
        .halign(Align::Fill)
        .key(format!("st_model_{name}"))
        .with(|s| {
            s.height = Some(32.0);
            s.padding = Edges::vh(0.0, 11.0);
            s.radius = Radius::all(11.0);
            s.fill(if on { kit::cell(true) } else { kit::clear() });
            s.color = Some(if on { kit::on_row() } else { text() });
        });
        if on { e.on_click(Msg::Models) } else { e.hover(fill(common_hover())).on_click(Msg::Model(id)) }
    });
    rows(cells.collect())
}

fn captions(st: &Studio) -> Vec<Element<Msg>> {
    let c = &st.p.captions;
    let some = !c.lines.is_empty();
    let mut make = Vec::new();
    let language = said(&c.language, "language", "auto");
    let called = tongues::named(&language).map_or(tr("Automático", "Automatic"), |t| t.name());
    let by = said(&c.model, "model", "base");
    let half = |e: Element<Msg>| e.expand(true).halign(Align::Fill);
    make.push(
        ui::row(vec![
            half(pick_row(ic::CAPTIONS_MODEL, shop::title(&by).to_owned(), Msg::Models, "st_model", tr("Modelo", "Model"))),
            half(pick_row(ic::CAPTIONS_LANGUAGE, called.to_owned(), Msg::Tongues, "st_language", tr("Idioma", "Language"))),
        ])
        .spacing(6.0)
        .homogeneous(true)
        .halign(Align::Fill),
    );
    if st.models_open {
        make.push(models(st, &by));
    }
    // Not every model can, and there is nothing to do with English.
    if language != "en" && shop::translates(&said(&c.model, "model", "base")) {
        make.push(turn(ic::CAPTIONS_TRANSLATE, tr("Traducir al inglés", "Translate to English"), c.english, "st_cap_english", |p, on| p.captions.english = on));
    }
    make.push(match &st.captioning {
        Some(j) => working(j.done, INSIDE, 36.0, Msg::GenerateStop, "st_generate_stop"),
        None => with_file(st, named_button(ic::CAPTIONS_GENERATE, tr("Generar", "Generate"), 36.0, if some { Look::Raised } else { Look::On }, Some(Msg::Generate), "st_generate", "").halign(Align::Fill)),
    });
    make.push(named_button(Action::Write.icon(), Action::Write.name(), 36.0, Look::Raised, st.can(Action::Write).then_some(Msg::Do(Action::Write)), "st_write", &st.keys.says(Action::Write)).halign(Align::Fill));
    let on = some.then(|| ui::row(vec![kit::switch("editor/st_captions", c.on)]).on_click(edit("st_captions", |p| p.captions.on = !p.captions.on)).key("st_captions_on").valign(Align::Center));
    let mut all = vec![card(tab_name(Tab::Captions), on, make)];
    if some && c.on {
        // Captions made in a terminal come without a look: what they have then.
        let size = if c.size > 0.0 { c.size } else { 0.045 };
        let entrance = if c.entrance.is_empty() { "fade" } else { &c.entrance };
        let one = |icon: &str, name: &str| both(glyph(icon, 16.0), name);
        let entrances = vec![
            (one(ic::ENTRANCE_FADE, tr("Aparecer", "Fade")), "", "fade"),
            (one(ic::ENTRANCE_RISE, tr("Subir", "Rise")), "", "rise"),
            (one(ic::ENTRANCE_POP, tr("Saltar", "Pop")), "", "pop"),
        ];
        all.push(card(
            tr("Letra", "Text"),
            None,
            vec![
                font_row(&c.font, true),
                knob(ic::TEXT_SIZE, tr("Tamaño", "Size"), size, (0.02, 0.14), percent(size), "st_cap_size", |p, v| p.captions.size = (v * 200.0).round() / 200.0),
                inks(st, Ink::Caption),
                placed(c.place),
                drawn("st_entrance", 34.0, entrances, entrance, |p, v| p.captions.entrance = v),
            ],
        ));
        all.push(words(st));
    }
    all
}

/// What the words do as they are said.
fn words(st: &Studio) -> Element<Msg> {
    let c = &st.p.captions;
    let one = |icon: &str, name: &str| both(glyph(icon, 16.0), name);
    let ways = vec![
        (one(ic::WORDS_WHOLE, tr("Nada", "None")), "", ""),
        (one(ic::WORDS_MARK, tr("Marcar", "Mark")), "", "mark"),
        (one(ic::WORDS_BUILD, tr("Una a una", "One by one")), "", "build"),
    ];
    let mut all = vec![drawn("st_spoken", 34.0, ways, &c.spoken, |p, v| p.captions.spoken = v)];
    if c.spoken == "mark" {
        all.push(inks(st, Ink::Mark));
    }
    card(tr("Palabras", "Words"), None, all)
}

fn font_row(font: &str, captions: bool) -> Element<Msg> {
    let name = if font.is_empty() { tr("Predeterminada", "Default").to_owned() } else { font.to_owned() };
    pick_row(ic::FONT, name, Msg::Letters(captions), "st_font", tr("Fuente", "Font"))
}

/// A name in a list over the preview.
fn line(name: String, on: bool, msg: Msg, key: String, end: Option<Element<Msg>>) -> Element<Msg> {
    let mut v = vec![label(name, kit::BODY).valign(Align::Center).expand(true)];
    v.extend(end);
    ui::row(v)
        .spacing(8.0)
        .halign(Align::Fill)
        .with(|s| {
            s.height = Some(32.0);
            s.padding = Edges::vh(0.0, 11.0);
            s.radius = Radius::all(11.0);
            if on {
                s.fill(kit::here());
                s.color = Some(kit::on_row());
            }
        })
        .hover(if on { ui::Style::new() } else { fill(common()) })
        .on_click(msg)
        .key(key)
}

/// The fonts there are and, by its name, any of Google's.
pub fn letters(st: &Studio, h: f32) -> Option<Element<Msg>> {
    let l = st.letters.as_ref()?;
    let now = match st.sel {
        _ if l.captions => st.p.captions.font.clone(),
        Sel::Annot(i) => st.p.annots[i].font.clone(),
        _ => String::new(),
    };
    let q = l.query.trim().to_lowercase();
    let found: Vec<&String> = st.fonts.iter().filter(|f| f.to_lowercase().contains(&q)).collect();
    let mut list = Vec::new();
    if q.is_empty() {
        list.push(line(tr("Predeterminada", "Default").into(), now.is_empty(), Msg::Font(String::new()), "st_f_none".into(), None));
    }
    list.extend(found.iter().take(60).map(|f| line((*f).clone(), **f == now, Msg::Font((*f).clone()), format!("st_f_{f}"), None)));
    // One that is not here can be brought.
    if q.len() > 1 && !found.iter().any(|f| f.to_lowercase() == q) {
        let name = super::fonts::titled(&l.query);
        let icon = if l.getting { "\u{eb44}" } else { ic::DOWNLOAD };
        list.push(line(name.clone(), false, Msg::GetFont(name), "st_f_get".into(), Some(glyph(icon, 15.0))));
    }
    let list = ui::scroll("st_fonts", ui::column(list).spacing(2.0).halign(Align::Fill)).halign(Align::Fill).with(|s| s.max_height = Some((h - 260.0).clamp(120.0, 340.0)));
    let search = field("st_font_q", &l.query, tr("Buscar", "Search"), Msg::LettersQuery);
    let body = ui::column(vec![search, list]).spacing(8.0);
    Some(beside(body, "letters", 250.0, Msg::LettersClose))
}

/// The languages the captions can be in.
pub fn tongues(st: &Studio, h: f32) -> Option<Element<Msg>> {
    let q = st.tongues.as_ref()?;
    let now = said(&st.p.captions.language, "language", tongues::AUTO);
    let mut list = Vec::new();
    if q.trim().is_empty() {
        list.push(line(tr("Automático", "Automatic").into(), now == tongues::AUTO, Msg::Tongue(tongues::AUTO), "st_l_auto".into(), None));
    }
    list.extend(tongues::TONGUES.iter().filter(|t| t.answers(q)).map(|t| line(t.name().into(), t.code == now, Msg::Tongue(t.code), format!("st_l_{}", t.code), None)));
    let list = ui::scroll("st_tongues", ui::column(list).spacing(2.0).halign(Align::Fill)).halign(Align::Fill).with(|s| s.max_height = Some((h - 260.0).clamp(120.0, 340.0)));
    let search = field("st_tongue_q", q, tr("Buscar", "Search"), Msg::TonguesQuery);
    Some(beside(ui::column(vec![search, list]).spacing(8.0), "tongues", 250.0, Msg::TonguesClose))
}

/// A card next to the panel, over the preview.
pub(super) fn beside(body: Element<Msg>, name: &str, width: f32, close: Msg) -> Element<Msg> {
    let card = floating(body, 10.0, 12.0).halign(Align::End).valign(Align::Start).key(format!("st_{name}")).hover(ui::Style::new()).with(|s| {
        s.width = Some(width);
        s.margin = Edges::trbl(HEADER + 8.0, SIDE + 2.0 * EDGE + 8.0, 0.0, 0.0);
    });
    let around = ui::row(vec![]).halign(Align::Fill).valign(Align::Fill).cursor(ui::Cursor::Default).on_click(close).key(format!("st_{name}_around")).with(|s| {
        // The panel is still there to be used.
        s.margin.right = SIDE + EDGE;
        s.margin.top = HEADER;
    });
    ui::overlay(vec![around, coming(card, name, true)]).halign(Align::Fill).valign(Align::Fill)
}

pub fn picker(st: &Studio, h: f32) -> Option<Element<Msg>> {
    let pk = st.picker.as_ref()?;
    let mut all: Vec<Element<Msg>> = view_tools::color_areas(pk, st.ui.get(), (h - 400.0).clamp(80.0, 152.0), Msg::PickArea).into();
    let c = pk.color();
    if pk.alpha {
        all.push(
            ui::row(vec![slider(pk.a, 0.0, 1.0, "st_pick_alpha", Msg::PickAlpha).expand(true).halign(Align::Fill).tooltip(tr("Opacidad", "Opacity")), reading(percent(pk.a), 38.0)])
                .halign(Align::Fill)
                .spacing(4.0),
        );
    }
    let chosen = ui::row(vec![]).valign(Align::Center).with(|s| {
        s.width = Some(34.0);
        s.height = Some(34.0);
        s.radius = Radius::all(12.0);
        s.background = Some(ui_color(c));
        s.border_width = 1.0;
        s.border_color = Some(text().alpha(0.16));
    });
    all.push(ui::row(vec![chosen, field("st_pick_hex", &pk.hex, "", Msg::PickHex).expand(true)]).spacing(8.0).halign(Align::Fill));
    Some(beside(ui::column(all).spacing(12.0), "picker", 260.0, Msg::PickClose))
}

// ---------------------------------------------------------------- export

/// What can be made: its name, and the end of the one of its file.
pub(super) const KINDS: [(&str, &str); 4] = [("MP4", "mp4"), ("MOV", "mov"), ("WebM", "webm"), ("GIF", "gif")];
/// The same with an MP4 that is packed as a WebM is.
const WAYS: [(&str, &str); 5] = [KINDS[0], ("AV1", AV1), KINDS[1], KINDS[2], KINDS[3]];
const AV1: &str = "av1";
/// How many colors a GIF can have.
const COLORS: [u32; 9] = [16, 24, 32, 48, 64, 96, 128, 192, 256];
const SIZES: [(&str, u32); 5] = [("", 0), ("4K", 2160), ("1440", 1440), ("1080", 1080), ("720", 720)];

/// The captions beside the video, and whether they are in the picture too.
fn captions_file(st: &Studio) -> Option<Element<Msg>> {
    let e = &st.p.export;
    if e.format == "gif" || !st.p.captions.on || st.p.captions.lines.is_empty() {
        return None;
    }
    const KINDS: [(&str, bool, bool); 4] = [("", false, false), ("SRT", true, false), ("VTT", false, true), ("SRT + VTT", true, true)];
    let cells = KINDS.iter().map(|(n, srt, vtt)| {
        let (srt, vtt) = (*srt, *vtt);
        (choice_text(if n.is_empty() { "No" } else { n }), "", edit("st_subs", move |p| (p.export.srt, p.export.vtt) = (srt, vtt)))
    });
    let on = KINDS.iter().position(|k| (k.1, k.2) == (e.srt, e.vtt));
    let name = ui::row(vec![sign(ic::CAPTIONS_FILE), dim(label(tr("Archivo de subtítulos", "Caption file"), 13.0)).valign(Align::Center)]).spacing(4.0);
    let mut all = vec![name, choice("st_subs", INSIDE, 34.0, cells.collect(), on)];
    if e.srt || e.vtt {
        all.push(turn(ic::CAPTIONS, tr("También en la imagen", "Also burned into the video"), !e.bare, "st_subs_bare", |p, on| p.export.bare = !on));
    }
    Some(ui::column(all).spacing(6.0).halign(Align::Fill))
}

fn export(st: &Studio) -> Element<Msg> {
    let e = &st.p.export;
    let gif = e.is_gif();
    let (w, h) = super::size(&st.p);
    let on = if e.width == 0 { SIZES.iter().position(|s| s.1 == e.height) } else { None };
    let cells = SIZES
        .iter()
        .map(|(n, v)| {
            let v = *v;
            (choice_text(if n.is_empty() { tr("Original", "Original") } else { n }), "", edit("st_size", move |p| (p.export.width, p.export.height) = (0, v)))
        })
        .collect();
    let number = |key: &str, v: u32, or: u32, wide: bool| {
        let shown = if v == 0 { String::new() } else { v.to_string() };
        field(key, &shown, &or.to_string(), move |s| Msg::SetSize(wide, s)).expand(true)
    };
    let own = ui::row(vec![number("st_width", e.width, w, true), dim(label("×", 13.0)).valign(Align::Center), number("st_height", e.height, h, false)])
        .spacing(8.0)
        .halign(Align::Fill);
    let rates: &[(&str, f32)] = if gif { &[("10", 10.0), ("15", 15.0), ("20", 20.0), ("25", 25.0), ("30", 30.0)] } else { &[("", 0.0), ("24", 24.0), ("30", 30.0), ("60", 60.0)] };
    let rate = rates
        .iter()
        .map(|(n, v)| {
            let v = *v;
            (choice_text(if n.is_empty() { tr("Original", "Original") } else { n }), "", edit("st_fps", move |p| p.export.fps = v))
        })
        .collect();
    let named_row = |icon: &str, name: &str, e: Element<Msg>| {
        let name = ui::row(vec![sign(icon), dim(label(name, 13.0)).valign(Align::Center)]).spacing(4.0);
        ui::column(vec![name, e]).spacing(6.0).halign(Align::Fill)
    };
    let mut all = vec![
        named("st_format", INSIDE, &WAYS, if e.ext() == "mp4" && e.av1() { AV1 } else { e.ext() }, |p, v| {
            // An MP4 too, that not everything opens.
            p.export.codec = if v == AV1 { AV1.into() } else { String::new() };
            formats::encode(p, if v == AV1 { "mp4" } else { &v });
        }),
        // A format has its own size.
        named_row(ic::EXPORT_SIZE, tr("Tamaño", "Size"), if st.p.frame.preset.is_empty() { ui::column(vec![choice("st_size", INSIDE, 34.0, cells, on), own]).spacing(8.0).halign(Align::Fill) } else { own }),
        named_row(ic::FRAME_RATE, tr("Cuadros por segundo", "Frames per second"), choice(if gif { "st_fps_gif" } else { "st_fps" }, INSIDE, 34.0, rate, rates.iter().position(|r| (r.1 - e.fps).abs() < 0.01))),
        if gif {
            let at = COLORS.iter().position(|n| *n >= e.gif_colors).unwrap_or(COLORS.len() - 1);
            let last = (COLORS.len() - 1) as f32;
            knob(ic::COLORS, tr("Colores", "Colors"), at as f32, (0.0, last), COLORS[at].to_string(), "st_gif_colors", move |p, v| {
                p.export.gif_colors = COLORS[v.round().clamp(0.0, last) as usize];
            })
        } else {
            knob(ic::QUALITY, tr("Calidad", "Quality"), e.quality, (0.1, 1.0), percent(e.quality), "st_quality", |p, v| p.export.quality = (v * 20.0).round() / 20.0)
        },
    ];
    if gif {
        all.push(rows(vec![
            turn(ic::LOOP, tr("En bucle", "Loop"), e.gif_loop, "st_gif_loop", |p, v| p.export.gif_loop = v),
            turn(ic::SMALLER, tr("Más chico", "Smaller file"), e.gif_small, "st_gif_small", |p, v| p.export.gif_small = v),
        ]));
    }
    all.extend(captions_file(st));
    all.push(named_row(ic::RANGE, tr("Tramo", "Range"), outgoing::marks(st)));
    all.push(named_row(ic::QUEUE, tr("También en", "Also in"), outgoing::also(st)));
    // One of the other kind is not what this would make.
    let made = st.exported.as_ref().filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case(e.ext())));
    let to = made.cloned().unwrap_or_else(|| st.target());
    let shown = screenshot::tilde(&to, &util::home());
    let mut place = vec![pick_row(ic::SAVE_TO, shown.clone(), Msg::Choose(For::Out), "st_out", &shown).expand(true)];
    if made.is_some() {
        place.push(button(ic::WATCH, 34.0, Look::Raised, Some(Msg::OpenOut), "st_out_open", tr("Ver", "Play")));
        place.push(button(ic::COPY_FILE, 34.0, Look::Raised, Some(Msg::CopyOut), "st_out_copy", tr("Copiar", "Copy")));
        place.push(button(ic::FOLDER, 34.0, Look::Raised, Some(Msg::OutFolder), "st_out_folder", tr("Abrir la carpeta", "Open the folder")));
    }
    all.push(ui::row(place).spacing(6.0).halign(Align::Fill));
    all.push(outgoing::copies(st));
    all.push(outgoing::weight(st, made.map(|p| p.as_path())));
    all.push(match &st.exporting {
        Some(j) => working(j.done, INSIDE, 40.0, Msg::ExportStop, "st_export_stop2"),
        None => named_button(Action::Export.icon(), Action::Export.name(), 40.0, Look::On, (!st.holed()).then_some(Msg::Export), "st_export_go", "").halign(Align::Fill),
    });
    card(tab_name(Tab::Export), Some(dim(label(format!("{w} × {h}"), 13.0)).valign(Align::Center)), all)
}

// ---------------------------------------------------------------- what is picked

/// What can be done with it, in a row.
fn acts(st: &Studio, v: &[Action]) -> Element<Msg> {
    let cells = v.iter().map(|a| action(st, *a, 36.0, Look::Raised).halign(Align::Fill).with(|s| s.width = None));
    ui::row(cells.collect()).spacing(6.0).homogeneous(true).halign(Align::Fill)
}

fn volume(icon: &str, name: &str, v: f32, key: &'static str, set: impl Fn(&mut Project, f32) + Clone + Send + Sync + 'static) -> Element<Msg> {
    // Whole as recorded is easy to come back to.
    knob(icon, name, v, (0.0, 2.0), percent(v), key, move |p, v| set(p, if (v - 1.0).abs() < 0.04 { 1.0 } else { v }))
}

fn voice_of(p: &mut Project, clip: u32, f: &dyn Fn(&mut Voice)) {
    p.clips.iter_mut().filter(|c| c.id == clip).for_each(|c| f(&mut c.voice));
}

/// What is behind the voice of a recording: for all of its pieces.
fn noise(c: &Clip) -> Vec<Element<Msg>> {
    let id = c.id;
    let v = &c.voice;
    let mut all = vec![turn(ic::NOISE, tr("Quitar ruido", "Remove noise"), v.clean, "st_noise", move |p, on| voice_of(p, id, &|v| v.clean = on))];
    if v.clean {
        let set = move |p: &mut Project, s: f32| voice_of(p, id, &|v| v.strength = (s * 20.0).round() / 20.0);
        all.push(knob(ic::NOISE_STRENGTH, tr("Fuerza", "Strength"), v.strength, (0.05, 1.0), percent(v.strength), "st_noise_strength", set));
    }
    all
}

fn piece(st: &Studio, i: usize) -> Element<Msg> {
    let x = &st.p.timeline[i];
    let clip = st.p.clips.iter().find(|c| c.id == x.clip);
    const SPEEDS: [(&str, f32); 5] = [("0.5×", 0.5), ("1×", 1.0), ("1.5×", 1.5), ("2×", 2.0), ("4×", 4.0)];
    let chosen = SPEEDS.iter().position(|s| (s.1 - x.speed).abs() < 1e-3);
    let cells = SPEEDS.iter().map(|(n, v)| (choice_text(n), "", edit("speed", { let v = *v; move |p| cut::set_speed(p, i, v) }))).collect();
    // Half and double are as far from each other as double and four times.
    let speed = knob(ic::SPEED, tr("Velocidad", "Speed"), x.speed.log2(), (-2.0, 3.0), lanes::times(x.speed), "st_speed", move |p, v| cut::set_speed(p, i, v.exp2()));
    let still = clip.is_some_and(|c| c.still.is_some());
    let mut all = if still {
        let long = cut::dur(x) as f32;
        vec![knob(ic::DURATION, tr("Duración", "Duration"), long, (500.0, 10_000.0), seconds(f64::from(long)), "st_hold", move |p, v| cut::hold(p, i, f64::from((v / 100.0).round() * 100.0)))]
    } else {
        vec![speed, choice("st_speeds", INSIDE, 34.0, cells, chosen)]
    };
    let mut sound = Vec::new();
    if clip.is_some_and(|c| c.system.is_some()) {
        sound.push(volume(ic::SYSTEM_SOUND, tr("Sistema", "System"), x.system_volume, "st_v_system", move |p, v| p.timeline[i].system_volume = v));
    }
    if clip.is_some_and(|c| c.mic.is_some()) {
        sound.push(volume(ic::MIC, tr("Micrófono", "Microphone"), x.mic_volume, "st_v_mic", move |p, v| p.timeline[i].mic_volume = v));
        sound.extend(clip.filter(|c| !c.dir.is_empty()).map(noise).into_iter().flatten());
    }
    let heard = !sound.is_empty();
    if heard {
        all.push(rows(sound));
    }
    let mut v = vec![Action::Split, Action::Duplicate];
    if heard {
        v.push(Action::Mute);
    }
    v.push(Action::Delete);
    all.push(acts(st, &v));
    let long = dim(label(seconds(cut::dur(x)), 13.0)).valign(Align::Center);
    let name = if still { Action::Freeze.name().to_string() } else { clip.map(clip_name).unwrap_or_default() };
    card(&name, Some(long), all)
}

/// How zoom `i` moves, and the way to have all of them like it. A project
/// from before there was a choice has one more: as it was.
fn motions(st: &Studio, i: usize) -> [Element<Msg>; 2] {
    let (all, own) = (&st.p.motion, &st.p.zooms[i].motion);
    let now = if own.is_empty() { all } else { own }.clone();
    let mut name = vec![sign(ic::ZOOM_MOTION), label(tr("Movimiento", "Motion"), 13.0).valign(Align::Center).expand(true)];
    let odd = |m: &String| !m.is_empty() && *m != now;
    if st.p.zooms.len() > 1 && (*all != now || st.p.zooms.iter().any(|z| odd(&z.motion))) {
        let now = now.clone();
        let set = edit("st_z_motion_all", move |p| {
            p.motion.clone_from(&now);
            p.zooms.iter_mut().for_each(|z| z.motion.clear());
        });
        name.push(aside(ic::ZOOM_KEEP_ALL, tr("En todos", "In all of them"), false, set, "st_z_motion_all"));
    }
    let mut ways = vec![(tr("Calmado", "Calm"), "calm"), (tr("Normal", "Normal"), "normal"), (tr("Rápido", "Quick"), "quick")];
    if all.is_empty() {
        ways.insert(0, (tr("Clásico", "Classic"), ""));
    }
    [
        ui::row(name).spacing(4.0).halign(Align::Fill).with(|s| s.height = Some(26.0)),
        named("st_z_motion", INSIDE, &ways, &now, move |p, v| {
            let own = if v == p.motion { String::new() } else { v };
            let z = &mut p.zooms[i];
            (z.motion, z.auto) = (own, false);
        }),
    ]
}

fn zoom(st: &Studio, i: usize) -> Element<Msg> {
    let z = &st.p.zooms[i];
    let mut all = vec![knob(ic::ZOOM_AMOUNT, tr("Aumento", "Magnification"), z.scale, (1.0, 5.0), lanes::times((z.scale * 10.0).round() / 10.0), "st_z_scale", move |p, v| {
        let z = &mut p.zooms[i];
        (z.scale, z.auto) = ((v * 20.0).round() / 20.0, false);
    })];
    if st.p.clips.iter().any(|c| c.id == z.clip && c.cursor) {
        all.push(turn(ic::ZOOM_FOLLOW, tr("Seguir el puntero", "Follow the pointer"), z.follow, "st_z_follow", move |p, v| {
            let z = &mut p.zooms[i];
            (z.follow, z.auto) = (v, false);
        }));
    }
    all.extend(motions(st, i));
    if z.auto {
        all.push(
            ui::row(vec![
                named_button(ic::ZOOM_KEEP, Action::Keep.name(), 34.0, Look::On, Some(Msg::Do(Action::Keep)), "st_z_keep", &st.keys.says(Action::Keep)).halign(Align::Fill),
                named_button(ic::ZOOM_DROP, tr("Quitar", "Remove"), 34.0, Look::Raised, Some(Msg::Do(Action::Delete)), "st_z_drop", &st.keys.says(Action::Delete)).halign(Align::Fill),
            ])
            .spacing(6.0)
            .homogeneous(true)
            .halign(Align::Fill),
        );
    } else {
        all.push(acts(st, &[Action::Duplicate, Action::Delete]));
    }
    let n = st.p.zooms.iter().filter(|z| z.auto).count();
    if n > 1 {
        let all_of = |a: Action, name: &str, key: &str| named_button(a.icon(), &format!("{name} {n}"), 34.0, Look::Raised, Some(Msg::Do(a)), key, &st.keys.tip(a)).halign(Align::Fill);
        all.push(
            ui::row(vec![all_of(Action::KeepAll, Action::Keep.name(), "st_z_keep_all"), all_of(Action::DropAll, tr("Quitar", "Remove"), "st_z_drop_all")]).spacing(6.0).homogeneous(true).halign(Align::Fill),
        );
    }
    if st.p.zooms.len() > n.max(1) {
        let a = Action::Empty;
        let name = format!("{} {}", tr("Quitar todos", "Remove all"), st.p.zooms.len());
        all.push(named_button(a.icon(), &name, 34.0, Look::Raised, Some(Msg::Do(a)), "st_z_clear", &st.keys.tip(a)).halign(Align::Fill));
    }
    let sparkle = z.auto.then(|| glyph(ic::ZOOM_SUGGESTED, 15.0).with(|s| s.color = Some(kit::violet())));
    card(Action::Zoom.name(), sparkle.or_else(|| Some(dim(label(seconds(z.len as f64), 13.0)).valign(Align::Center))), all)
}

fn moment(st: &Studio, i: usize) -> Element<Msg> {
    let m = &st.p.moments[i];
    let one = |icon: &str, name: &str| both(glyph(icon, 16.0), name);
    let there = if super::moments::stacked(&st.p, m.clip) { one(ic::WEBCAM, tr("A la vista", "Shown")) } else { one(ic::CAMERA_FULL, tr("Completa", "Full")) };
    let how = [(there, MomentKind::Full), (one(ic::WEBCAM_OFF, tr("Oculta", "Hidden")), MomentKind::Hidden)];
    let on = how.iter().position(|h| h.1 == m.how);
    let cells = how.into_iter().map(|(what, how)| (what, "", edit("st_w_how", move |p| p.moments[i].how = how))).collect();
    let long = dim(label(seconds(m.len as f64), 13.0)).valign(Align::Center);
    card(tab_name(Tab::Camera), Some(long), vec![choice("st_w_how", INSIDE, 38.0, cells, on), acts(st, &[Action::Duplicate, Action::Delete])])
}

/// The blur of the picture while the camera moves, for all of the video.
fn sweep(st: &Studio) -> Element<Msg> {
    knob(ic::ZOOM_BLUR, tr("Barrido", "Motion blur"), st.p.blur, (0.0, 1.0), percent(st.p.blur), "st_blur", |p, v| p.blur = (v * 50.0).round() / 50.0)
}

fn annot(st: &Studio, i: usize) -> Element<Msg> {
    let a = &st.p.annots[i];
    let (name, mut all) = match a.kind {
        AnnotKind::Text => (
            Action::Text.name(),
            vec![
                field("st_text", &a.text, "", move |s| {
                    edit("st_text", move |p| {
                        if let Some(a) = p.annots.get_mut(i) {
                            a.text = s.clone();
                        }
                    })
                }),
                font_row(&a.font, false),
                knob(ic::TEXT_SIZE, tr("Tamaño", "Size"), a.size, (0.02, 0.3), percent(a.size), "st_a_size", move |p, v| p.annots[i].size = (v * 200.0).round() / 200.0),
                inks(st, Ink::Annot),
            ],
        ),
        AnnotKind::Arrow => (Action::Arrow.name(), vec![inks(st, Ink::Annot)]),
        AnnotKind::Image => (Action::Image.name(), vec![dim(label(file_name(&a.file), 13.0))]),
        AnnotKind::Blur => (
            Action::Blur.name(),
            vec![knob(ic::BLUR_STRENGTH, tr("Fuerza", "Strength"), a.strength, (0.05, 1.0), percent(a.strength), "st_a_strength", move |p, v| p.annots[i].strength = v)],
        ),
    };
    all.push(lasts(st, i));
    all.push(acts(st, &[Action::Duplicate, Action::Delete]));
    let long = if a.all { cut::length(&st.p) } else { a.len as f64 };
    card(name, Some(dim(label(seconds(long), 13.0)).valign(Align::Center)), all)
}

/// A stretch, all of its clip or all of the video.
fn lasts(st: &Studio, i: usize) -> Element<Msg> {
    use cut::Lasts;
    let one = cut::playing(&st.p).len() < 2;
    let mut all = vec![(tr("Un tramo", "A range"), Lasts::Some), (tr("El clip", "The clip"), Lasts::Clip), (tr("Todo el video", "Whole video"), Lasts::Video)];
    let mut now = cut::lasts(&st.p, i);
    if one {
        // The clip is the video.
        all.remove(1);
        now = if now == Lasts::Clip { Lasts::Video } else { now };
    }
    let (on, at) = (all.iter().position(|o| o.1 == now), st.at);
    let cells = all.into_iter().map(|(name, how)| (choice_text(name), "", edit("st_a_lasts", move |p| cut::set_lasts(p, i, how, at)))).collect();
    choice(if one { "st_a_lasts" } else { "st_a_lasts3" }, INSIDE, 34.0, cells, on)
}

fn caption(st: &Studio, i: usize) -> Element<Msg> {
    let l = &st.p.captions.lines[i];
    let was = Arc::new(st.line_was(i));
    let row = |n: usize, key: &'static str| {
        let was = was.clone();
        field(key, &two_rows(&l.text)[n], "", move |s| {
            let was = was.clone();
            edit("st_line", move |p| {
                if let Some(l) = p.captions.lines.get_mut(i) {
                    let mut rows = two_rows(&l.text);
                    rows[n] = s.clone();
                    spoken::rewrite(l, &was, one_text(rows));
                }
            })
        })
    };
    let text = ui::column(vec![row(0, "st_line"), row(1, "st_line2")]).spacing(6.0).halign(Align::Fill);
    let long = dim(label(seconds(l.len as f64), 13.0)).valign(Align::Center);
    card(tr("Línea", "Line"), Some(long), vec![text, acts(st, &[Action::Duplicate, Action::Delete])])
}

/// The one that is picked.
fn key_card(st: &Studio) -> Element<Msg> {
    let name = st.stroke(st.sel).map_or(String::new(), |s| s.whole().says());
    card(&name, None, vec![acts(st, &[Action::HideKey, Action::Delete])])
}

/// How the keys are seen, all of them.
fn keys_look(st: &Studio) -> Element<Msg> {
    let k = &st.p.keys;
    let on = ui::row(vec![kit::switch("editor/st_keys", k.show)]).on_click(edit("st_keys", |p| p.keys.show = !p.keys.show)).key("st_keys_on").valign(Align::Center);
    let mut all = vec![];
    if k.show {
        const PLACES: [(&str, &str); 6] = [
            (ic::PRESSED_TOP_LEFT, "top-left"),
            (ic::PRESSED_TOP, "top"),
            (ic::PRESSED_TOP_RIGHT, "top-right"),
            (ic::PRESSED_BOTTOM_LEFT, "bottom-left"),
            (ic::PRESSED_BOTTOM, "bottom"),
            (ic::PRESSED_BOTTOM_RIGHT, "bottom-right"),
        ];
        let now = if PLACES.iter().any(|p| p.1 == k.place) { k.place.as_str() } else { "bottom" };
        let places = PLACES.into_iter().map(|(icon, v)| (glyph(icon, 17.0), "", v)).collect();
        all.push(drawn("st_keys_place", 34.0, places, now, |p, v| p.keys.place = v));
        all.push(knob(ic::TEXT_SIZE, tr("Tamaño", "Size"), k.size, (0.02, 0.08), percent(k.size), "st_keys_size", |p, v| p.keys.size = (v * 500.0).round() / 500.0));
        let stay = f64::from(k.stay);
        all.push(knob(ic::DURATION, tr("Duración", "Duration"), k.stay as f32, (400.0, 4000.0), seconds(stay), "st_keys_stay", |p, v| p.keys.stay = (v / 100.0).round() as u32 * 100));
    }
    all.push(named_button(ic::PRESSED_DROP, st.name(Action::DropKeys), 36.0, Look::Raised, Some(Msg::Do(Action::DropKeys)), "st_keys_drop", &st.keys.tip(Action::DropKeys)).halign(Align::Fill));
    card(tr("Teclas", "Keys"), Some(on), all)
}

fn sound(st: &Studio, i: usize) -> Element<Msg> {
    let s = &st.p.sounds[i];
    let name = PathBuf::from(&s.file).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let long = dim(label(seconds(s.to.saturating_sub(s.from) as f64), 13.0)).valign(Align::Center);
    card(
        &name,
        Some(long),
        vec![
            volume(ic::VOLUME, tr("Volumen", "Volume"), s.volume, "st_v_sound", move |p, v| p.sounds[i].volume = v),
            acts(st, &[Action::Duplicate, Action::Mute, Action::Delete]),
        ],
    )
}

/// `width` of it showing.
pub fn panel(st: &Studio, width: f32) -> Element<Msg> {
    let on = TABS.iter().position(|t| t.0 == st.tab).filter(|_| !inspected(st));
    let cells = TABS.iter().map(|(t, icon)| (glyph(icon, 18.0), tab_name(*t), Msg::Tab(*t))).collect();
    let tabs = choice("st_tabs", SIDE, 40.0, cells, on);
    let cards = match st.sel {
        _ if st.crop.is_some() => vec![super::crop::page(st)],
        _ if st.silences.is_some() => st.silences.iter().map(|s| super::silences::page(st, s)).collect(),
        Sel::Piece(i) => vec![piece(st, i)],
        Sel::Zoom(i) => vec![zoom(st, i), card(tr("Todos los zooms", "All zooms"), None, vec![sweep(st)])],
        Sel::Moment(i) => vec![moment(st, i)],
        Sel::Annot(i) => vec![annot(st, i)],
        Sel::Line(i) => vec![caption(st, i)],
        Sel::Sound(i) => vec![sound(st, i)],
        Sel::Key { .. } => vec![key_card(st), keys_look(st)],
        Sel::None => match st.tab {
            Tab::Background => vec![super::looks::row(st), format(st), background(st), shape(st)],
            Tab::Pointer => pointer(st),
            Tab::Camera => vec![camera(st)],
            Tab::Captions => {
                let mut all = captions(st);
                if !st.strokes().is_empty() {
                    all.push(keys_look(st));
                }
                all
            }
            Tab::Export => vec![formats_row(st), export(st)],
        },
    };
    let key = format!("st_side_{:?}", (!inspected(st)).then_some(st.tab));
    let cards = ui::scroll(key, ui::column(cards).spacing(EDGE).halign(Align::Start).with(|s| s.width = Some(SIDE))).expand(true).valign(Align::Fill);
    ui::column(vec![tabs, cards]).spacing(EDGE).valign(Align::Fill).clipped().with(|s| {
        s.width = Some((width - EDGE).max(0.0));
        s.margin.left = EDGE;
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_noise_is_one_thing_for_the_whole_recording() {
        let mut p = super::super::cut::tests::project();
        let clip = p.clips[0].clone();
        p.clips.push(Clip { id: 99, ..clip.clone() });
        let set = |p: &mut Project, f: &dyn Fn(&mut Voice)| voice_of(p, clip.id, f);
        set(&mut p, &|v| v.clean = true);
        assert_eq!(p.clips.iter().map(|c| c.voice.clean && c.id == clip.id).collect::<Vec<_>>().iter().filter(|on| **on).count(), 1);
        assert!(!p.clips.last().unwrap().voice.clean);
        // Its strength shows only while it is on.
        assert_eq!((noise(&clip).len(), noise(&p.clips[0]).len()), (1, 2));
    }

    #[test]
    fn a_part_grows_from_its_middle_and_stays_inside() {
        let mut c = [0.0, 0.0, 1.0, 1.0];
        resize(&mut c, 0, 0.5);
        assert_eq!(c, [0.25, 0.0, 0.5, 1.0]);
        c[0] = 0.5;
        resize(&mut c, 0, 0.8);
        assert!((c[0] - 0.2).abs() < 1e-6);
    }

    #[test]
    fn the_camera_follows_its_margin_only_from_a_corner() {
        let mut p = super::super::cut::tests::project();
        p.camera.margin = 0.03;
        let half = |p: &Project| p.camera.size * 1080.0 / 2.0;
        p.camera.x = 1.0 - (half(&p) + 0.03 * 1080.0) / 1920.0;
        p.camera.y = 0.5;
        set_margin(&mut p, 0.1);
        assert!((p.camera.x - (1.0 - (half(&p) + 108.0) / 1920.0)).abs() < 1e-4);
        assert_eq!((p.camera.y, p.camera.margin), (0.5, 0.1));
    }
}
