//! What floats over the canvas: the tools, the options of the one in use,
//! the zoom and the color picker.

use super::app::{Editor, Msg, Slot};
use super::canvas::CROP_ASPECTS;
use super::frame::{self, Rgba};
use super::picker::{self, Area, Target};
use super::tools::{self, FontKind, Tool};
use super::view::{
    button, choice, choice_text, coming, dim, fill, floating, g, glyph, grid, hash_of, label, named_button, slider, strong, swatch,
    ui_color, vline, Look, EDGE, HEADER, SIDE,
};
use super::view_side::{more_colors, reading};
use crate::settings::tr;
use crate::ui::{self, tween, Align, Edges, Element, Radius, Style};
use crate::views::notch::kit::{self, common, common_hover, text};

/// Tool buttons, and the space between them.
const TOOL: f32 = 40.0;
const GAP: f32 = 2.0;
/// Room inside the bars, and what their buttons are apart from the canvas.
const PAD: f32 = 4.0;
const OFF: f32 = 12.0;
/// Things on the options bar.
const ITEM: f32 = 32.0;
const PICK_W: f32 = 256.0;
/// From the sides of the color areas to where their handle reaches.
pub const PICK_EDGE: f32 = 9.0;
/// Canvases narrower than this have short options.
const SHORT: f32 = 720.0;

const CROP: &str = "\u{e1d4}";
const RESET: &str = "\u{e096}";
const COPIES: &str = "\u{e1cc}";
const PAINT: &str = "\u{e392}";
const BEHIND: &str = "\u{eaf8}";
const AROUND: &str = "\u{e69a}";
const RING: &str = "\u{e18a}";
const BLOCKS: &str = "\u{e8c4}";
const BLUR: &str = "\u{e566}";

/// Bars hug their buttons: same distance on every side.
fn bar(items: Vec<Element<Msg>>, spacing: f32, inner: f32) -> Element<Msg> {
    floating(ui::row(items).spacing(spacing), PAD, inner)
}

// ---------------------------------------------------------------- tools

fn tools(ed: &Editor) -> Element<Msg> {
    let now = tools::ALL.iter().position(|t| *t == ed.tools.tool).unwrap_or(0);
    // Where the buttons are, in whole screen pixels like they are. The crop
    // is after a line.
    let k = ui::scale::global();
    let step = k.px(TOOL) + k.px(GAP);
    let after = tools::ALL.len() as f32 * step + k.px(1.0) + 2.0 * k.px(4.0) + k.px(GAP);
    let at = if ed.crop.is_some() { after } else { now as f32 * step } / k.factor();
    let mark = ui::row(vec![]).halign(Align::Start).valign(Align::Fill).with(|s| {
        s.width = Some(TOOL);
        s.margin.left = tween::value("editor/tool", at, 200);
        s.radius = Radius::all((TOOL * 0.4).round());
        s.fill(kit::here());
    });
    let one = |icon: &str, on: bool, msg: Msg, key: String, tip: &str| {
        let e = button(icon, TOOL, Look::Ghost, (!on).then_some(msg), key, tip);
        if on {
            e.with(|s| {
                s.opacity = 1.0;
                s.color = Some(kit::on_row());
            })
        } else {
            e
        }
    };
    let mut v: Vec<_> = tools::ALL
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let on = ed.crop.is_none() && i == now;
            one(t.icon(), on, Msg::Tool(*t), format!("ed_tool_{i}"), &format!("{}  {}", t.name(), t.letter()))
        })
        .collect();
    v.push(vline(20.0, 4.0));
    let crop = one(CROP, ed.crop.is_some(), Msg::Crop, "ed_crop".into(), &format!("{}  Ctrl+R", tr("Recortar", "Crop")));
    v.push(crop);
    floating(ui::overlay(vec![mark, ui::row(v).spacing(GAP)]), PAD, 16.0).key("ed_dock")
}

// ---------------------------------------------------------------- options

fn palette(tool: Tool, slot: Slot) -> &'static [Rgba] {
    match (tool, slot) {
        (Tool::Text, Slot::Color) => &tools::TEXT,
        (Tool::Text, Slot::Fill) => &tools::TEXT_BG,
        (Tool::Highlighter, _) => &tools::HIGHLIGHT,
        (Tool::Number, Slot::Color | Slot::Fill) | (_, Slot::Color) => &tools::PRIMARY,
        _ => &tools::SECONDARY,
    }
}

/// The color the bar shows first: a number is mostly its circle.
fn main_slot(tool: Tool) -> Slot {
    if tool == Tool::Number { Slot::Fill } else { Slot::Color }
}

fn slot_look(tool: Tool, slot: Slot) -> (&'static str, &'static str) {
    match (tool, slot) {
        (Tool::Number, Slot::Color) => (Tool::Number.icon(), tr("Número", "Number")),
        (Tool::Number, Slot::Outline) => (RING, tr("Borde", "Border")),
        (Tool::Text, Slot::Fill) => (BEHIND, tr("Fondo", "Background")),
        (_, Slot::Outline) => (AROUND, tr("Contorno", "Outline")),
        _ => (PAINT, tr("Relleno", "Fill")),
    }
}

fn color_of(o: &tools::Opts, slot: Slot) -> Rgba {
    match slot {
        Slot::Color => o.color,
        Slot::Fill => o.fill,
        Slot::Outline => o.outline,
    }
}

/// Another color of the tool: what it's for, and the color.
fn slot_chip(ed: &Editor, tool: Tool, slot: Slot, c: Rgba) -> Element<Msg> {
    let (icon, name) = slot_look(tool, slot);
    let open = ed.picker.as_ref().is_some_and(|p| p.target == Target::Tool(slot));
    let clear = c[3] == 0;
    let dot = ui::row(clear.then(|| dim(glyph(g::PROHIBIT, 15.0)).expand(true)).into_iter().collect()).valign(Align::Center).with(|s| {
        s.width = Some(15.0);
        s.height = Some(15.0);
        s.radius = Radius::all(7.5);
        if !clear {
            s.background = Some(ui_color(c));
            s.border_width = 1.0;
            s.border_color = Some(text().alpha(0.16));
        }
    });
    ui::row(vec![glyph(icon, 15.0), dot])
        .spacing(7.0)
        .valign(Align::Center)
        .with(|s| {
            s.height = Some(ITEM);
            s.padding = Edges::vh(0.0, 9.0);
            s.radius = Radius::all((ITEM * 0.4).round());
            s.background = Some(if open { common_hover() } else { common() });
        })
        .hover(fill(common_hover()))
        .on_click(Msg::PickOpen(Target::Tool(slot)))
        .key(format!("ed_slot_{slot:?}"))
        .tooltip(name)
}

fn crop_options(ed: &Editor, short: bool) -> Option<Element<Msg>> {
    let ce = ed.crop.as_ref()?;
    let names = [tr("Libre", "Free"), "1:1", "4:3", "3:2", "5:4", "16:9"];
    let on = CROP_ASPECTS.iter().position(|a| (ce.aspect - a).abs() < 1e-3);
    let ratios = names.iter().zip(CROP_ASPECTS).map(|(n, a)| (choice_text(n), "", Msg::CropAspect(a))).collect();
    let apply = tr("Aplicar", "Apply");
    Some(bar(
        vec![
            choice("crop_ratio", if short { 288.0 } else { 324.0 }, ITEM, ratios, on),
            vline(18.0, 5.0),
            button(RESET, ITEM, Look::Ghost, Some(Msg::CropReset), "ed_crop_reset", &format!("{}  Ctrl+Shift+R", tr("Sin recorte", "No crop"))),
            button(g::X, ITEM, Look::Ghost, Some(Msg::CropBack), "ed_crop_back", &format!("{}  Esc", tr("Cancelar", "Cancel"))),
            named_button(g::CHECK, apply, ITEM, Look::On, Some(Msg::CropApply), "ed_crop_apply", "Enter").with(|s| s.margin.left = 4.0),
        ],
        4.0,
        13.0,
    ))
}

/// Options of the tool in use, or of the drawing picked.
fn options(ed: &Editor, short: bool) -> Option<Element<Msg>> {
    if ed.crop.is_some() {
        return crop_options(ed, short);
    }
    let (tool, o) = ed.option_target();
    let mut groups: Vec<Vec<Element<Msg>>> = Vec::new();
    if tool.has_color() {
        let main = main_slot(tool);
        let now = color_of(&o, main);
        let list = palette(tool, main);
        let one = |c: Rgba, key: String| swatch(c, c == now, Msg::Color(main, c), key, tools::color_name(c), 26.0);
        let mut v: Vec<_> = list.iter().enumerate().map(|(i, c)| one(*c, format!("ed_col_{i}"))).collect();
        if !list.contains(&now) {
            v.push(one(now, "ed_col_own".into()));
        }
        v.push(more_colors(ed, Target::Tool(main), "ed_col_more", 28.0).with(|s| s.margin = Edges::vh(0.0, 2.0)));
        groups.push(v);
        let rest: Vec<_> = Editor::slots(tool).iter().filter(|s| **s != main).map(|s| slot_chip(ed, tool, *s, color_of(&o, *s))).collect();
        if !rest.is_empty() {
            groups.push(rest);
        }
    }
    if tool == Tool::Text {
        let on = FontKind::ALL.iter().position(|f| *f == o.font);
        groups.push(vec![if short {
            let next = FontKind::ALL[(on.unwrap_or(0) + 1) % FontKind::ALL.len()];
            named_button("", o.font.label(), ITEM, Look::Raised, Some(Msg::Font(next)), "ed_font_next", tr("Letra", "Font"))
        } else {
            choice("font", 236.0, ITEM, FontKind::ALL.iter().map(|f| (choice_text(f.label()), "", Msg::Font(*f))).collect(), on)
        }]);
    }
    if tool == Tool::Censor {
        let looks = vec![
            (glyph(BLOCKS, 16.0), tr("Pixelar", "Pixelate"), Msg::Soft(false)),
            (glyph(BLUR, 16.0), tr("Difuminar", "Blur"), Msg::Soft(true)),
        ];
        groups.push(vec![choice("soft", 84.0, ITEM, looks, Some(o.soft as usize))]);
    }
    if let Some((lo, hi, _)) = tool.sizes() {
        groups.push(vec![
            slider(o.size, lo, hi, "ed_size", Msg::Size).with(|s| s.width = Some(if short { 72.0 } else { 104.0 })),
            reading(format!("{:.0}", o.size), 20.0),
        ]);
    }
    if ed.selected.is_some() && ed.text.is_none() {
        groups.push(vec![
            button(COPIES, ITEM, Look::Ghost, Some(Msg::Duplicate), "ed_duplicate", &format!("{}  Ctrl+D", tr("Duplicar", "Duplicate"))),
            button(g::TRASH, ITEM, Look::Ghost, Some(Msg::Delete), "ed_delete", &format!("{}  {}", tr("Borrar", "Delete"), tr("Supr", "Del"))),
        ]);
    }
    if groups.is_empty() {
        return None;
    }
    let mut v = Vec::new();
    for (i, items) in groups.into_iter().enumerate() {
        if i > 0 {
            v.push(vline(18.0, 6.0));
        }
        v.extend(items);
    }
    Some(bar(v, 4.0, 13.0).with(|s| {
        s.padding = Edges::vh(PAD, PAD + 4.0);
        s.min_height = Some(ITEM + 2.0 * (PAD + 1.0));
    }))
}

// ---------------------------------------------------------------- zoom

fn zoom(ed: &Editor, cw: f32, shown: f32) -> Option<Element<Msg>> {
    let full = cw >= 776.0;
    if cw < 644.0 {
        return None;
    }
    let b = |icon, f: f32, key: &str, tip: &str| button(icon, 28.0, Look::Ghost, Some(Msg::Zoom(f)), key, tip);
    let shown = ui::row(vec![strong(label(format!("{:.0}%", shown * 100.0), 13.0)).halign(Align::Center).expand(true)])
        .valign(Align::Center)
        .with(|s| {
            s.width = Some(46.0);
            s.height = Some(28.0);
            s.radius = Radius::all(11.0);
        })
        .hover(fill(common_hover()))
        .pressed(fill(common()))
        .on_click(if ed.cam.zoom == 1.0 { Msg::ZoomReal } else { Msg::ZoomFit })
        .key("ed_zoom")
        .tooltip(if ed.cam.zoom == 1.0 { tr("Tamaño real  Ctrl+1", "Actual size  Ctrl+1") } else { tr("Ajustar  Ctrl+0", "Fit  Ctrl+0") });
    let items = if full {
        vec![
            b(g::MINUS, 0.8, "ed_zoom_out", &format!("{}  Ctrl+-", tr("Alejar", "Zoom out"))),
            shown,
            b(g::PLUS, 1.25, "ed_zoom_in", &format!("{}  Ctrl++", tr("Acercar", "Zoom in"))),
        ]
    } else {
        vec![shown]
    };
    Some(bar(items, 0.0, 11.0).halign(Align::End).valign(Align::End).key("ed_zoom_bar").with(|s| {
        // In the middle of the tools' height.
        s.margin = Edges::trbl(0.0, OFF, OFF + (TOOL - 28.0) / 2.0, 0.0);
    }))
}

/// Everything over a canvas `cw` wide that shows the picture at `shown`.
pub fn dock(ed: &Editor, cw: f32, shown: f32) -> impl IntoIterator<Item = Element<Msg>> {
    let mut stack: Vec<_> = options(ed, cw < SHORT).map(|o| o.halign(Align::Center).key("ed_options")).into_iter().collect();
    stack.push(tools(ed).halign(Align::Center));
    let stack = ui::column(stack).spacing(kit::GAP).halign(Align::Center).valign(Align::End).with(|s| s.margin.bottom = OFF);
    std::iter::once(stack).chain(zoom(ed, cw, shown))
}

// ---------------------------------------------------------------- colors

/// Where a color is picked: saturation and brightness, `square_h` high, and
/// the hues. `to` gets the pointer over each.
pub fn color_areas<T, M>(
    pk: &picker::Picker<T>,
    k: f32,
    square_h: f32,
    to: impl Fn(Area, ui::Pointer) -> M + Clone + Send + Sync + 'static,
) -> [Element<M>; 2] {
    let (hue, sat, val) = (pk.h, pk.s, pk.v);
    let on_square = to.clone();
    let ring = move |pm: &mut tiny_skia::Pixmap, x: f32, y: f32, c: Rgba| {
        let fill_with = tiny_skia::FillRule::Winding;
        for (r, c) in [(9.0, [0, 0, 0, 70]), (8.0, [255, 255, 255, 255]), (5.5, c)] {
            if let Some(p) = tiny_skia::PathBuilder::from_circle(x, y, r * k) {
                pm.fill_path(&p, &frame::paint(c), fill_with, tiny_skia::Transform::identity(), None);
            }
        }
    };
    let solid = |h: f32, s: f32, v: f32| {
        let [r, g, b] = picker::from_hsv(h, s, v);
        [r, g, b, 255]
    };
    let square = ui::canvas(hash_of([hue, sat, val, k].map(f32::to_bits)), move |w, h| {
        let mut pm = tiny_skia::Pixmap::new(w, h)?;
        super::pixels::copy_rounded(&mut pm, &picker::square(hue, w, h)?, 0, 0, 12.0 * k);
        let edge = PICK_EDGE * k;
        let at = |t: f32, len: u32| edge + t * (len as f32 - 2.0 * edge);
        ring(&mut pm, at(sat, w), at(1.0 - val, h), solid(hue, sat, val));
        Some(pm)
    })
    .on_pointer(move |p| on_square(Area::Square, p))
    .key("ed_pick_square")
    .expand(false)
    .halign(Align::Fill)
    .with(|s| s.height = Some(square_h));
    let hues = ui::canvas(hash_of([hue, k].map(f32::to_bits)), move |w, h| {
        let mut pm = tiny_skia::Pixmap::new(w, h)?;
        let thick = (12.0 * k).round();
        super::pixels::copy_rounded(&mut pm, &picker::hues(w, thick as u32)?, 0, ((h as f32 - thick) / 2.0).round() as i32, thick / 2.0);
        let edge = PICK_EDGE * k;
        ring(&mut pm, edge + hue / 360.0 * (w as f32 - 2.0 * edge), h as f32 / 2.0, solid(hue, 1.0, 1.0));
        Some(pm)
    })
    .on_pointer(move |p| to(Area::Hue, p))
    .key("ed_pick_hue")
    .expand(false)
    .halign(Align::Fill)
    .with(|s| s.height = Some(20.0));
    [square, hues]
}

/// The color picker: the window's part it goes over starts at `left` and is
/// `cw` wide.
pub fn picker(ed: &Editor, left: f32, cw: f32, height: f32) -> Option<Element<Msg>> {
    let pk = ed.picker.as_ref()?;
    let k = ed.ui.get();
    // Low windows get a lower square.
    let areas = color_areas(pk, k, (height - HEADER - 330.0).clamp(64.0, 152.0), Msg::PickArea);

    let mut rows = Vec::new();
    // The palette of the first color is already on the bar.
    let (tool, o) = ed.option_target();
    if let Some(slot) = Editor::slots(tool).iter().copied().find(|s| pk.target == Target::Tool(*s) && *s != main_slot(tool)) {
        let now = color_of(&o, slot);
        let cells = palette(tool, slot).iter().enumerate();
        let cells = cells.map(|(i, c)| swatch(*c, *c == now, Msg::Color(slot, *c), format!("ed_pick_{i}"), tools::color_name(*c), 26.0));
        rows.push(grid(cells.collect(), 7, 4.0));
    }
    rows.extend(areas);
    let c = pk.color();
    if pk.alpha {
        rows.push(
            ui::row(vec![
                slider(pk.a, 0.0, 1.0, "ed_pick_alpha", Msg::PickAlpha).expand(true).halign(Align::Fill).tooltip(tr("Opacidad", "Opacity")),
                reading(format!("{:.0}%", pk.a * 100.0), 38.0),
            ])
            .halign(Align::Fill)
            .spacing(4.0),
        );
    }
    let mut hex = ui::input("ed_pick_hex", pk.hex.clone(), "", Msg::PickHex, Some(Msg::PickClose));
    if let ui::Kind::Input { autofocus, .. } = &mut hex.kind {
        *autofocus = false;
    }
    let chosen = ui::row(vec![]).valign(Align::Center).with(|s| {
        s.width = Some(34.0);
        s.height = Some(34.0);
        s.radius = Radius::all(12.0);
        s.background = Some(ui_color(c));
        s.border_width = 1.0;
        s.border_color = Some(text().alpha(0.16));
    });
    let hex = hex.expand(true).halign(Align::Fill).valign(Align::Center).with(|s| {
        s.height = Some(34.0);
        s.padding = Edges::vh(0.0, 12.0);
        s.radius = Radius::all(12.0);
        s.background = Some(common());
    });
    let mut last = vec![chosen, hex];
    if let Target::Stop(i) = pk.target {
        let more = ed.frame.gradient.stops.len() > 2;
        last.push(button(g::TRASH, 34.0, Look::Raised, more.then_some(Msg::StopRemove(i)), "ed_stop_remove", tr("Quitar", "Remove")));
    }
    rows.push(ui::row(last).spacing(8.0).halign(Align::Fill));

    let beside = matches!(pk.target, Target::Solid | Target::Stop(_));
    let card = floating(ui::column(rows).spacing(12.0), 12.0, 12.0).halign(Align::Start).key("ed_picker").hover(Style::new());
    let card = if beside {
        card.valign(Align::Start).with(|s| s.margin = Edges::trbl(HEADER + 6.0, 0.0, 0.0, EDGE + SIDE + 12.0))
    } else {
        // Over the options.
        let below = EDGE + OFF + TOOL + ITEM + 4.0 * (PAD + 1.0) + 2.0 * kit::GAP;
        card.valign(Align::End).with(|s| s.margin = Edges::trbl(0.0, 0.0, below, left + ((cw - PICK_W) / 2.0).round()))
    };
    let card = card.with(|s| s.width = Some(PICK_W));
    Some(coming(card, "picker", beside))
}
