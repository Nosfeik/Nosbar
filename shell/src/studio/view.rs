//! The window: its title bar, the preview over the timeline, and what goes
//! over it all. The widgets are the image editor's (`editor::view`).

use super::app::{Msg, Of, Sel, Studio, Tab};
use super::keys::{Action, Group};
use super::{cut, lanes, looks, shelf, side, stage};
use crate::editor::view::{
    ground,
    button, cap, choice, choice_text, coming, dim, fill, floating, g, glyph, kit_line, label, made, menu_item, named_button, scrim, sees, strong, toast, vline, window_buttons, Look,
    EDGE, HEADER, INNER, SIDE,
};
use crate::services::recorder::library;
use crate::services::recorder::render::Quality;
use crate::settings::tr;
use crate::ui::{self, tween, Align, Cursor, Direction, Edges, Element, Ellipsize, Font, FontWeight, Radius, Screen, Style};
use crate::views::notch::kit::{self, common, common_hover, ic, line, pane, text};

const HEAD_BUTTON: f32 = 34.0;
/// The row of tools between the preview and the timeline.
const TOOLS: f32 = 46.0;
const TOOL: f32 = 34.0;
/// Around the timeline, inside its card.
const PAD: f32 = 10.0;
/// The least the preview is left with.
const STAGE_LEAST: f32 = 180.0;
/// Under this the panel leaves on its own.
const NARROW: f32 = 860.0;

/// `e` with its corner at (`x`, `y`) of what it is over.
pub fn at_place<M>(e: Element<M>, x: f32, y: f32) -> Element<M> {
    e.halign(Align::Start).valign(Align::Start).with(|s| {
        s.margin.left = x;
        s.margin.top = y;
    })
}

/// `1:02`, `1:02.3`, `1:00:00`.
pub fn clock(ms: f64, tenths: bool) -> String {
    let t = (ms.max(0.0) / 100.0).round() as u64;
    // Whole seconds are the ones that have passed.
    let s = if tenths { t / 10 } else { (ms.max(0.0) / 1000.0 + 1e-6) as u64 };
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    let mut out = if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") };
    if tenths {
        out += &format!(".{}", t % 10);
    }
    out
}

/// A small text over a picture.
pub fn tag<M>(s: &str) -> Element<M> {
    ui::row(vec![strong(label(s, 11.0))]).with(|s| {
        s.padding = Edges::vh(2.0, 6.0);
        s.radius = Radius::all(6.0);
        s.background = Some(ui::Color::rgba(0, 0, 0, 160));
        s.color = Some(ui::Color::rgb(255, 255, 255));
    })
}

/// A button that does `a`, with its keys in the tooltip.
pub fn action(st: &Studio, a: Action, size: f32, look: Look) -> Element<Msg> {
    button(st.icon(a), size, look, st.can(a).then_some(Msg::Do(a)), format!("st_{}", a.id()), &st.keys.tip_as(a, st.name(a)))
}

/// How far a piece of work is, filling the button that stops it.
pub fn working(done: f32, width: f32, height: f32, stop: Msg, key: &str) -> Element<Msg> {
    let v = tween::value(&format!("editor/{key}"), done, 120);
    ui::row(vec![
        strong(label(format!("{:.0}%", done * 100.0), kit::BODY)).halign(Align::Center).valign(Align::Center).expand(true),
        glyph(g::X, 14.0),
    ])
    .valign(Align::Center)
    .with(|s| {
        s.width = Some(width);
        s.height = Some(height);
        s.padding = Edges::vh(0.0, 12.0);
        s.radius = Radius::all((height * 0.4).round());
        s.background = Some(common());
        s.meter = Some((v, kit::accent().alpha(0.45)));
    })
    .hover(Style { opacity: 0.85, ..Style::new() })
    .on_click(stop)
    .on_release()
    .key(key.to_string())
    .tooltip(tr("Cancelar", "Cancel"))
}

fn title(st: &Studio, room: f32) -> Element<Msg> {
    ui::text_with(st.title(), Ellipsize::Middle, false, None).halign(Align::Center).valign(Align::Center).visible(room > 60.0).with(|s| {
        s.font_weight = Some(FontWeight::Medium);
        s.color = Some(kit::text().alpha(if st.win.active { 0.75 } else { 0.5 }));
        s.max_width = Some(room.max(0.0));
    })
}

/// The bar on top of the window; `start` and `end` are its sides.
pub fn header(st: &Studio, start: Vec<Element<Msg>>, mut end: Vec<Element<Msg>>, room: f32) -> Element<Msg> {
    let on = st.menu.is_some_and(|m| m.of == Of::More);
    let at = (st.screen.get().width as f32 - EDGE - 120.0, HEADER);
    end.push(button(ic::MORE, HEAD_BUTTON, if on { Look::Raised } else { Look::Ghost }, Some(Msg::MenuAt(Of::More, at)), "st_more", tr("Más", "More")));
    if ui::App::decorated(st, crate::editor::app::WINDOW) {
        end.push(window_buttons(st.win, [Msg::Minimize, Msg::Maximize, Msg::Do(Action::Close)]));
    }
    let side = |n: Vec<Element<Msg>>| ui::row(n).spacing(4.0).valign(Align::Center);
    ui::center_box(Direction::Row, Some(side(start)), Some(title(st, room)), Some(side(end)))
        .halign(Align::Fill)
        .with(|s| {
            s.height = Some(HEADER);
            s.padding = Edges::vh(0.0, EDGE + 1.0);
        })
        .titlebar()
}

fn editor_header(st: &Studio, width: f32) -> Element<Msg> {
    let start = vec![
        button(ic::BACK_TO_LIBRARY, HEAD_BUTTON, Look::Ghost, Some(Msg::Do(Action::Library)), "st_back", &st.keys.tip(Action::Library)),
        action(st, Action::Undo, HEAD_BUTTON, Look::Ghost),
        action(st, Action::Redo, HEAD_BUTTON, Look::Ghost),
    ];
    let export = match &st.exporting {
        // The page has its own.
        Some(j) if !(st.panel && st.tab == Tab::Export) => working(j.done, 118.0, HEAD_BUTTON, Msg::ExportStop, "st_export_stop"),
        _ => {
            let a = Action::Export;
            named_button(a.icon(), a.name(), HEAD_BUTTON, Look::On, st.can(a).then_some(Msg::Do(a)), "st_export", &st.keys.says(a))
        }
    };
    let panel = action(st, Action::Panel, HEAD_BUTTON, if st.panel { Look::Raised } else { Look::Ghost });
    header(st, start, vec![export, panel], width - 2.0 * 310.0)
}

/// What can be added and the playhead's own.
fn tools(st: &Studio, width: f32) -> Element<Msg> {
    // The panel has some of them too, with their plain name.
    let small = |a: Action| action(st, a, TOOL, Look::Ghost).key(format!("st_t_{}", a.id()));
    let mut start = vec![
        small(Action::Split),
        vline(18.0, 5.0),
        small(Action::Suggest),
        small(Action::Text),
        small(Action::Arrow),
        small(Action::Image),
        small(Action::Blur),
        vline(18.0, 5.0),
        small(Action::Sound),
        small(Action::Clip),
        small(Action::Captions),
    ];
    // The rest are in the menu, for when there is no room.
    if width > 1100.0 {
        start.insert(1, small(Action::Silences));
        start.insert(1, small(Action::Freeze));
    }
    let play = button(st.icon(Action::Play), 38.0, Look::On, st.can(Action::Play).then_some(Msg::Do(Action::Play)), "st_play", &st.keys.tip(Action::Play));
    let time = |t: f64| strong(label(clock(t, true), 13.0)).with(|s| s.font = Some(Font::Condensed));
    let long = cut::length(&st.p);
    let middle = ui::row(vec![
        ui::row(vec![ui::spacer(), time(st.at)]).valign(Align::Center).with(|s| s.width = Some(62.0)),
        small(Action::Home),
        play,
        small(Action::End),
        ui::row(vec![dim(time(long))]).valign(Align::Center).with(|s| s.width = Some(62.0)),
    ])
    .spacing(6.0)
    .valign(Align::Center)
    .nav(ui::Nav::Grid("st_play".into()));
    let eye = st.eye();
    let fit = f64::from((st.lane_w.get() - lanes::RIGHT).max(50.0)) / long.max(1000.0);
    // By its proportion, like the wheel.
    let (lo, hi) = (fit.ln() as f32, 0.6_f32.ln());
    let zoom = crate::editor::view::slider((eye.per.ln() as f32).min(hi), lo, hi.max(lo + 0.01), "st_line_zoom", |v| Msg::Scale(v.exp()))
        .with(|s| s.width = Some(90.0));
    let end = vec![
        button(g::MINUS, 28.0, Look::Ghost, Some(Msg::ZoomIn(false)), "st_further", &st.keys.tip(Action::Further)),
        zoom,
        button(g::PLUS, 28.0, Look::Ghost, Some(Msg::ZoomIn(true)), "st_closer", &st.keys.tip(Action::Closer)),
    ];
    // Tab goes by each group once.
    let side = |v| ui::row(v).spacing(2.0).valign(Align::Center).nav(ui::Nav::Grid("".into()));
    // Too narrow for all: the zoom has its keys and its wheel.
    let end = (width > 860.0).then(|| side(end));
    ui::center_box(Direction::Row, Some(side(start)), Some(middle), end).halign(Align::Fill).with(|s| {
        s.height = Some(TOOLS);
        s.padding = Edges::vh(0.0, 6.0);
    })
}

/// Instead of the tools while the picture is cropped.
fn crop_tools(st: &Studio) -> Element<Msg> {
    let c = st.crop.unwrap_or_default();
    let clip = super::size(&st.seen());
    let size = format!("{:.0} × {:.0}", c[2] * clip.0 as f32, c[3] * clip.1 as f32);
    ui::center_box(
        Direction::Row,
        None,
        Some(
            ui::row(vec![
                dim(label(size, 13.0)).valign(Align::Center).with(|s| s.margin.right = 8.0),
                named_button(ic::CROP_ALL, tr("Todo", "All"), TOOL, Look::Ghost, Some(Msg::Crop(false)), "st_crop_all", ""),
                button(g::X, TOOL, Look::Ghost, Some(Msg::CropDone(false)), "st_crop_no", &format!("{}  Esc", tr("Cancelar", "Cancel"))),
                named_button(g::CHECK, tr("Recortar", "Crop"), TOOL, Look::On, Some(Msg::CropDone(true)), "st_crop_yes", "Enter"),
            ])
            .spacing(6.0)
            .valign(Align::Center),
        ),
        None,
    )
    .halign(Align::Fill)
    .with(|s| s.height = Some(TOOLS))
}

fn editor(st: &Studio, w: f32, h: f32) -> Element<Msg> {
    let open = st.panel && w >= NARROW;
    let v = tween::value("editor/side", if open { 1.0 } else { 0.0 }, 200);
    let side = ((SIDE + EDGE) * v).round();
    let (cw, ch) = (w - 2.0 * EDGE - side, h - HEADER - EDGE);
    let room = ch - TOOLS - STAGE_LEAST - 2.0 * PAD;
    let plan = lanes::plan_with(&st.p, &st.strokes(), room);
    // A new lane pushes the preview up little by little, not in one jump.
    let high = tween::value("editor/lanes", plan.high, 160).round();
    let line_h = high + 2.0 * PAD;
    let stage_h = (ch - TOOLS - line_h).max(60.0);
    st.stage_at.set((EDGE + PAD, HEADER + PAD));
    st.lanes_at.set((EDGE + PAD + lanes::GUTTER, HEADER + stage_h + TOOLS + PAD));
    let stage = ui::column(vec![stage::view(st, cw - 2.0 * PAD, stage_h - 2.0 * PAD)]).with(|s| {
        s.width = Some(cw);
        s.height = Some(stage_h);
        s.padding = Edges::all(PAD);
        // Around the video there is nothing to see through.
        s.background = Some(if sees() { crate::theme::laid(pane(), ground()) } else { pane() });
        s.radius = Radius::all(INNER);
    });
    let tools = if st.crop.is_some() { crop_tools(st) } else { tools(st, cw) };
    let line = ui::column(vec![lanes::view(st, cw - 2.0 * PAD, &plan)]).clipped().with(|s| {
        s.width = Some(cw);
        s.height = Some(line_h);
        s.padding = Edges::all(PAD);
        if sees() {
            s.fill(kit::well());
        } else {
            s.background = Some(pane().mix(ground(), 0.5));
        }
        s.radius = Radius::all(INNER);
    });
    *st.plan.borrow_mut() = plan;
    let mut body = vec![ui::column(vec![stage, tools, line]).with(|s| s.width = Some(cw))];
    if v > 0.0 {
        body.push(side::panel(st, side));
    }
    ui::column(vec![editor_header(st, w), ui::row(body).halign(Align::Fill).with(|s| s.margin = Edges::trbl(0.0, EDGE, EDGE, EDGE))])
        .halign(Align::Fill)
        .valign(Align::Fill)
}

// ---------------------------------------------------------------- over it all

fn menu(st: &Studio, w: f32, h: f32) -> Option<Element<Msg>> {
    let m = st.menu?;
    let groups: Vec<Vec<Action>> = match m.of {
        Of::Picked => {
            let mut v = st.offers();
            let last: Vec<_> = v.extract_if(.., |a| matches!(a, Action::Delete | Action::DropAll | Action::Empty)).collect();
            vec![v, last]
        }
        Of::Tile if st.shelf.marked().len() > 1 => vec![vec![Action::Export, Action::MoveTo], vec![Action::Delete]],
        Of::Tile => vec![vec![Action::Open, Action::AddOpen, Action::Rename, Action::Duplicate, Action::Looks], vec![Action::Export, Action::MoveTo], vec![Action::Delete]],
        Of::Groups | Of::MoveTo => vec![],
        Of::More if st.library => vec![vec![Action::New, Action::Import], vec![Action::Keys, Action::Settings]],
        Of::More => vec![vec![Action::Suggest, Action::Silences, Action::Freeze, Action::Captions, Action::Looks, Action::Fit, Action::Panel, Action::Full], vec![Action::Library, Action::Keys, Action::Settings]],
    };
    let mut rows = Vec::new();
    let mut high = 14.0;
    for g in groups.iter().filter(|g| !g.is_empty()) {
        if !rows.is_empty() {
            rows.push(kit_line());
            high += 11.0;
        }
        for a in g {
            high += 38.0;
            let row = menu_item(st.icon(*a), st.name(*a), &st.keys.says(*a), st.can(*a).then_some(Msg::Do(*a)), &format!("st_m_{}", a.id()));
            // Undone with a key, but it is what is at the end of a list.
            rows.push(if *a == Action::Delete { row.on_release() } else { row });
        }
    }
    if matches!(m.of, Of::Groups | Of::MoveTo) {
        rows = super::shelf::folders(st, m.of == Of::MoveTo);
        high += rows.len() as f32 * 38.0;
    }
    const WIDE: f32 = 280.0;
    if m.of == Of::More && !st.library {
        rows.push(kit_line());
        rows.push(preview_quality(st, WIDE - 12.0));
        high += 11.0 + 78.0;
    }
    let (x, y) = (m.at.0.min(w - WIDE - 8.0).max(8.0), m.at.1.min(h - high - 8.0).max(8.0));
    let card = floating(ui::column(rows).spacing(2.0), 6.0, 12.0).key("st_menu").with(|s| s.width = Some(WIDE));
    let around = ui::row(vec![]).halign(Align::Fill).valign(Align::Fill).cursor(Cursor::Default).on_click(Msg::MenuClose).on_right_click(Msg::MenuClose).key("st_menu_around");
    Some(ui::overlay(vec![around, coming(at_place(card, x, y), "menu", true)]).halign(Align::Fill).valign(Align::Fill))
}

pub(super) fn quality_name(q: Quality) -> &'static str {
    match q {
        Quality::Light => tr("Ligera", "Light"),
        Quality::Normal => tr("Normal", "Normal"),
        Quality::Sharp => tr("Nítida", "Sharp"),
    }
}

/// How much the preview is worth, to be chosen in the menu itself.
fn preview_quality(st: &Studio, wide: f32) -> Element<Msg> {
    let cells = Quality::ALL.iter().map(|q| (choice_text(quality_name(*q)), "", Msg::Quality(*q))).collect();
    let on = Quality::ALL.iter().position(|q| *q == st.quality);
    ui::column(vec![
        menu_item(ic::PREVIEW, tr("Vista previa", "Preview"), &st.keys.says(Action::Sharpness), Some(Msg::Do(Action::Sharpness)), "st_m_preview"),
        choice("st_preview", wide, 34.0, cells, on),
    ])
    .spacing(4.0)
}

/// A column of the keys, and what is left between the card and the window.
const KEYS_W: f32 = 292.0;
const AIR: f32 = 24.0;

/// The keys of everything, and where they are changed.
fn shortcuts(st: &Studio, w: f32, h: f32) -> Option<Element<Msg>> {
    if !st.shortcuts {
        return None;
    }
    let one = |a: Action| {
        let asked = st.rebind == Some(a);
        let own = st.keys.of(a) != super::keys::Chord::parse(a.keys());
        let caps: Vec<Element<Msg>> = match (asked, st.keys.of(a)) {
            (true, _) => vec![ui::row(vec![glyph(ic::KEYS, 15.0).expand(true)]).with(|s| {
                s.width = Some(46.0);
                s.height = Some(24.0);
                s.radius = Radius::all(8.0);
                s.fill(kit::gel());
                s.color = Some(kit::on_accent());
            })],
            (_, Some(c)) => c.caps().iter().map(|k| cap(k)).collect(),
            _ => vec![dim(glyph(g::MINUS, 12.0))],
        };
        let caps = ui::row(caps).spacing(4.0).valign(Align::Center);
        let name = label(a.name(), kit::BODY).valign(Align::Center).expand(true);
        let name = if own { name.with(|s| s.color = Some(kit::accent_ink())) } else { name };
        ui::row(vec![name, caps])
            .spacing(14.0)
            .halign(Align::Fill)
            .with(|s| {
                s.height = Some(32.0);
                s.padding = Edges::vh(0.0, 8.0);
                s.radius = Radius::all(10.0);
            })
            // Softer than the caps, which are seen over it.
            .hover(fill(pane()))
            .on_click(Msg::Rebind(a))
            .on_right_click(Msg::Unbind(a))
            .key(format!("st_k_{}", a.id()))
    };
    let group = |g: Group| {
        let mut v = vec![strong(dim(label(g.name(), 13.0))).with(|s| s.margin = Edges::trbl(8.0, 0.0, 2.0, 8.0))];
        v.extend(Action::ALL.iter().filter(|a| a.group() == g).map(|a| one(*a)));
        ui::column(v).halign(Align::Fill)
    };
    let column = |v: Vec<Group>| ui::column(v.into_iter().map(group).collect()).with(|s| s.width = Some(KEYS_W));
    // As many as fit with air at both sides.
    let columns = match ((w - 2.0 * (AIR + kit::PAD + 10.0) + 12.0) / (KEYS_W + 12.0)) as u32 {
        0 | 1 => vec![vec![Group::Edit, Group::Add, Group::Play, Group::View, Group::Library]],
        2 => vec![vec![Group::Edit, Group::Library], vec![Group::Add, Group::Play, Group::View]],
        _ => vec![vec![Group::Edit], vec![Group::Add, Group::Play], vec![Group::View, Group::Library]],
    };
    let columns = ui::row(columns.into_iter().map(column).collect()).spacing(12.0);
    let list = ui::scroll("st_keys", columns.with(|s| s.padding = Edges::all(10.0))).with(|s| s.max_height = Some(h - 110.0));
    let changed = !st.keys.written().is_empty();
    let head = ui::row(vec![
        strong(label(Action::Keys.name(), kit::TITLE)).valign(Align::Center).expand(true),
        button(ic::RESET, 30.0, Look::Ghost, changed.then_some(Msg::KeysReset), "st_keys_reset", tr("Restablecer", "Reset")).on_release(),
        button(g::X, 30.0, Look::Ghost, Some(Msg::Do(Action::Keys)), "st_keys_close", &format!("{}  Esc", tr("Cerrar", "Close"))),
    ])
    .spacing(4.0)
    .halign(Align::Fill)
    .with(|s| s.padding = Edges::trbl(4.0, 6.0, 0.0, 18.0));
    let card = floating(ui::column(vec![head, list]), kit::PAD, kit::RADIUS).halign(Align::Center).valign(Align::Center).key("st_shortcuts");
    Some(coming(scrim(Msg::Do(Action::Keys), card), "keys", false))
}

/// Something is being dragged over the window.
fn dropping(st: &Studio) -> Option<Element<Msg>> {
    st.shelf.dropping.then(|| {
        ui::row(vec![glyph(ic::DROP, 64.0).with(|s| s.color = Some(kit::accent_ink())).expand(true)]).halign(Align::Fill).valign(Align::Fill).with(|s| {
            s.background = Some(ground().alpha(0.9));
            s.border_width = 2.0;
            s.border_color = Some(kit::accent());
            s.radius = Radius::all(INNER);
            s.margin = Edges::all(EDGE);
        })
    })
}

pub fn view(st: &Studio, screen: Screen) -> Element<Msg> {
    st.ui.set(ui::scale::global().factor());
    st.screen.set(screen);
    let (w, h) = (screen.width as f32, screen.height as f32);
    let mut layers = vec![if st.library { shelf::view(st, w, h) } else { editor(st, w, h) }];
    if !st.library {
        layers.extend(side::picker(st, h));
        layers.extend(side::letters(st, h));
        layers.extend(side::tongues(st, h));
    }
    layers.extend(looks::view(st, h));
    layers.extend(toast(st.toast.as_ref()).map(|t| t.with(|s| s.margin.top += HEADER)));
    layers.extend(menu(st, w, h));
    layers.extend(shelf::question(st));
    layers.extend(super::ask::view(st));
    layers.extend(shortcuts(st, w, h));
    layers.extend(dropping(st));
    let mut all = ui::overlay(layers).halign(Align::Fill).valign(Align::Fill).with(|s| {
        made(s);
        s.border_color = Some(line());
        s.color = Some(text());
        s.font = Some(Font::Condensed);
        s.font_size = Some(kit::BODY);
    });
    st.mark_focus(&mut all);
    all
}

/// A line to press with an icon, a name and what it is now.
pub fn pick_row(icon: &str, says: String, msg: Msg, key: &str, tip: &str) -> Element<Msg> {
    ui::row(vec![
        glyph(icon, 16.0),
        ui::text_with(says, Ellipsize::Middle, false, None).halign(Align::Start).valign(Align::Center).expand(true).with(|s| s.font_size = Some(13.0)),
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
    .on_click(msg)
    .key(key.to_string())
    .tooltip(tip)
}

/// The name of a clip: its recording, or its file.
pub fn clip_name(c: &crate::services::recorder::project::Clip) -> String {
    if c.dir.is_empty() {
        std::path::Path::new(&c.file).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    } else {
        library::name(std::path::Path::new(&c.dir))
    }
}

/// Is there something picked that has its own page in the panel?
pub fn inspected(st: &Studio) -> bool {
    st.sel != Sel::None || st.silences.is_some() || st.crop.is_some()
}

pub const TABS: [(Tab, &str); 5] =
    [(Tab::Background, ic::BACKGROUND), (Tab::Pointer, ic::POINTER), (Tab::Camera, ic::WEBCAM), (Tab::Captions, ic::CAPTIONS), (Tab::Export, ic::EXPORT)];

pub fn tab_name(t: Tab) -> &'static str {
    match t {
        Tab::Background => tr("Fondo", "Background"),
        Tab::Pointer => tr("Puntero", "Pointer"),
        Tab::Camera => tr("Cámara", "Camera"),
        Tab::Captions => tr("Subtítulos", "Captions"),
        Tab::Export => tr("Exportar", "Export"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clocks() {
        assert_eq!((clock(0.0, true), clock(62_340.0, true), clock(3_600_000.0, false)), ("0:00.0".into(), "1:02.3".into(), "1:00:00".into()));
        assert_eq!((clock(1_999.0, false), clock(59_960.0, true)), ("0:01".into(), "1:00.0".into()));
    }
}
