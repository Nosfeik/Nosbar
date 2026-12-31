//! Launcher and tool menus, matching the eww yuck and i3.scss overrides.
use super::{BarPos, Msg, State};
use crate::settings::tr;
use crate::theme as t;
use crate::ui::{self, Align, Color, Edges, Element, Ellipsize, Font, FontWeight, Radius, Shadow};
use serde_json::Value;

fn string<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
fn flag(v: &Value, key: &str) -> bool {
    v[key].as_bool().unwrap_or(false)
}
fn items(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn run(words: &[&str]) -> Msg {
    Msg::Run(words.iter().map(|s| (*s).into()).collect())
}
fn indexed(topic: &str, action: &str, v: &Value, key: &str) -> Msg {
    Msg::Run(vec![
        topic.into(),
        action.into(),
        v[key].as_i64().unwrap_or(0).to_string(),
    ])
}
fn label(s: impl Into<String>) -> Element<Msg> {
    ui::text(s).halign(Align::Start)
}
fn muted(s: impl Into<String>, size: f32) -> Element<Msg> {
    label(s).with(|s| {
        s.font_size = Some(size);
        s.color = Some(t::muted());
    })
}
fn glyph(s: &str, size: f32, color: Color) -> Element<Msg> {
    ui::text(s).with(|s| {
        s.font_size = Some(size);
        s.color = Some(color);
    })
}
fn button(child: Element<Msg>, msg: Msg, flat: bool) -> Element<Msg> {
    let (normal, hover, pressed) = t::button(flat, t::BUTTON_RADIUS);
    ui::row(vec![child.expand(true)])
        .style(normal)
        .hover(hover)
        .pressed(pressed)
        .on_click(msg)
}
/// Text color of the keyboard selection; its background is the list's
/// `slider` behind the rows.
fn selected_text(el: Element<Msg>, on: bool) -> Element<Msg> {
    if !on {
        return el;
    }
    let hover = t::button(true, t::BUTTON_RADIUS).1;
    el.with(|s| s.color = hover.color)
}
/// Rows past the viewport that stay in the tree: a row that scrolls out or
/// in keeps its name, so its transition slides it instead of popping.
pub(super) const NAV_EXTRA: usize = 2;
/// Rows from the list's `top` on (those that can show), with the selected
/// one marked. Wheel scrolling goes through the app so the keyboard can
/// follow it.
pub(super) fn nav_rows<'a>(
    st: &'a State,
    list: super::NavList,
) -> impl Iterator<Item = (bool, &'a Value)> + 'a {
    let (sel, top) = nav_window(st, list);
    list.rows(st)
        .iter()
        .enumerate()
        .skip(top)
        .take(list.visible + NAV_EXTRA)
        .map(move |(i, v)| (i == sel, v))
}
fn nav_window(st: &State, list: super::NavList) -> (usize, usize) {
    if list == super::WALLPAPER_GRID {
        let (row, _, top) = super::wallpaper_cursor(st);
        (row, top)
    } else {
        list.window_of(st)
    }
}
/// The row just above the shown ones. Laid out above the viewport (a
/// negative margin of one pitch), a scroll slides it out or back in
/// instead of fading it where it was.
pub(super) fn nav_above(st: &State, list: super::NavList) -> Option<&Value> {
    let (_, top) = nav_window(st, list);
    list.rows(st).get(top.checked_sub(1)?)
}
/// Row of the selection among the rows shown, if it is one of them.
pub(super) fn nav_slot(st: &State, list: super::NavList) -> Option<usize> {
    let (sel, top) = list.window_of(st);
    (!list.rows(st).is_empty() && sel >= top && sel < top + list.visible + NAV_EXTRA).then(|| sel - top)
}
/// A box behind (or over) the rows of a list, `slot` rows down: the
/// selection or the active entry. Named, so it slides from row to row,
/// keeping its place among them (behind, it never covers a row).
pub(super) fn slider(name: &str, slot: usize, pitch: f32, y0: f32, h: f32, style: ui::Style) -> Element<Msg> {
    ui::row(vec![])
        .style(style)
        .with(|s| {
            s.height = Some(h);
            s.margin.top = y0 + slot as f32 * pitch;
        })
        .valign(Align::Start)
        .transition_under(name.to_string())
}
/// A box over the padding of cell `at` (row, column) of a grid whose cells
/// are a `size` item with `pad` of padding and of margin. It is built like
/// the cells, from empty ones, instead of from `row × pitch`: each length
/// is rounded on its own at fractional scales, so only the same boxes land
/// on the same pixels. `above`: the grid has the row above the shown ones,
/// pulled up by its pitch. Like `slider`, it slides in its place: the
/// cursor behind the thumbnails never covers them.
pub(super) fn grid_slider(
    name: &str,
    (r, c): (usize, usize),
    above: bool,
    (w, h): (f32, f32),
    pad: f32,
    style: Option<ui::Style>,
) -> Element<Msg> {
    let ghost = |style: Option<ui::Style>| {
        let item = ui::row(vec![]).with(|s| {
            s.width = Some(w);
            s.height = Some(h);
        });
        ui::row(vec![item]).style(style.unwrap_or_else(ui::Style::new)).with(|s| {
            s.padding = Edges::all(pad);
            s.margin = Edges::all(pad);
        })
    };
    let pitch = h + 4.0 * pad;
    let before = above.then(|| ui::row(vec![ghost(None)]).with(|s| s.margin.top -= pitch));
    let mut last: Vec<_> = (0..c).map(|_| ghost(None)).collect();
    last.push(ghost(style).transition_under(name.to_string()));
    let rows = before.into_iter().chain((0..r).map(|_| ui::row(vec![ghost(None)]))).chain([ui::row(last)]);
    ui::column(rows.collect()).halign(Align::Start).valign(Align::Start)
}
/// The pointer-over look of a flat button, as a box of its own.
fn selection_style() -> ui::Style {
    let hover = t::button(true, t::BUTTON_RADIUS).1;
    ui::Style {
        radius: Radius::all(t::BUTTON_RADIUS),
        background: hover.background,
        shadows: hover.shadows,
        ..ui::Style::new()
    }
}
/// A row over the selection box: its own pointer-over background would
/// darken the box.
fn on_slider(el: Element<Msg>, on: bool) -> Element<Msg> {
    if !on {
        return el;
    }
    let mut el = el;
    if let Some(h) = el.hover.as_mut() {
        h.background = Some(Color::TRANSPARENT);
        h.shadows.clear();
    }
    el
}
/// The rows of a list with `under` behind them and `over` on top.
pub(super) fn nav_scroll(
    list: super::NavList,
    under: Option<Element<Msg>>,
    rows: Vec<Element<Msg>>,
    over: Option<Element<Msg>>,
) -> Element<Msg> {
    let window = list.window;
    let layers = under.into_iter().chain([ui::column(rows)]).chain(over).collect();
    ui::scroll(format!("{window}_list"), ui::overlay(layers))
        .on_scroll(move |d| Msg::ScrollList(window, if d == ui::ScrollDir::Up { -1 } else { 1 }))
}

/// Launcher rows have a fixed height so the view knows how many fit.
const LAUNCHER_ROW_H: f32 = 52.0;
/// Separator line (1px + 2px margins) + row.
const LAUNCHER_PITCH: f32 = LAUNCHER_ROW_H + 5.0;
/// Panel height minus padding, search box and its margin.
const LAUNCHER_LIST_H: f32 = 614.0 - 2.0 * 42.0 - 89.0 - 42.0;
pub const LAUNCHER_VISIBLE: usize = (LAUNCHER_LIST_H / LAUNCHER_PITCH) as usize;
const CLIPBOARD_ROW_H: f32 = 57.0;
/// Margin above and below each row.
const CLIPBOARD_GAP: f32 = 2.0;
const CLIPBOARD_PITCH: f32 = CLIPBOARD_ROW_H + 2.0 * CLIPBOARD_GAP;
const CLIPBOARD_LIST_H: f32 = 364.0;
pub const CLIPBOARD_VISIBLE: usize = (CLIPBOARD_LIST_H / CLIPBOARD_PITCH) as usize;
const WALLPAPER_THUMB_H: f32 = 108.0;
const WALLPAPER_THUMB_W: f32 = WALLPAPER_THUMB_H * 16.0 / 9.0;
/// Padding and margin of each cell.
const WALLPAPER_CELL_PAD: f32 = 4.0;
/// Thumbnail + 4px padding and 4px margin on each side.
const WALLPAPER_PITCH: f32 = WALLPAPER_THUMB_H + 4.0 * WALLPAPER_CELL_PAD;
const WALLPAPER_LIST_H: f32 = 372.0;
pub const WALLPAPER_VISIBLE: usize = (WALLPAPER_LIST_H / WALLPAPER_PITCH) as usize;

fn outline(el: Element<Msg>, active: bool, width: f32) -> Element<Msg> {
    if !active {
        return el;
    }
    el.with(|s| {
        s.shadows.push(Shadow {
            x: 0.0,
            y: 0.0,
            blur: 0.0,
            spread: width,
            color: t::accent(),
            inset: true,
        })
    })
}
fn panel(children: Vec<Element<Msg>>, width: f32, padding: f32) -> Element<Msg> {
    ui::column(children)
        .style(t::floating_widget(true, padding))
        .with(|s| {
            s.width = Some(width);
            s.font_size = Some(t::FONT_SIZE);
        })
        .halign(Align::Start)
        .valign(Align::Start)
}
fn dialog(name: &'static str, panel: Element<Msg>) -> Element<Msg> {
    ui::overlay(vec![
        ui::spacer().on_click(Msg::Toggle(name)),
        panel.halign(Align::Center).valign(Align::Center),
    ])
}
/// Beside the bar, at its end: the room the bar takes and the corner.
fn corner(pos: BarPos) -> (Edges, Align, Align) {
    // popup_layout.yuck deliberately reserves 69px, even though i3's gap is 53px.
    let (side, top) = (super::popup_spacer_left(), super::popup_spacer_top());
    match pos {
        BarPos::Left => (Edges::trbl(0.0, 0.0, 0.0, side), Align::Start, Align::End),
        BarPos::Right => (Edges::trbl(0.0, side, 0.0, 0.0), Align::End, Align::End),
        BarPos::Top => (Edges::trbl(top, 0.0, 0.0, 0.0), Align::End, Align::Start),
        BarPos::Bottom => (Edges::trbl(0.0, 0.0, top, 0.0), Align::End, Align::End),
    }
}
fn popup(st: &State, panel: Element<Msg>) -> Element<Msg> {
    let (room, h, v) = corner(st.pos);
    ui::overlay(vec![panel.halign(h).valign(v)]).with(|s| s.padding = room)
}
/// `popup` placement for a focused dialog: the window covers the monitor, so
/// a click anywhere outside the panel (bar strip included) closes it.
fn popup_dialog(st: &State, name: &'static str, panel: Element<Msg>) -> Element<Msg> {
    let (room, h, v) = corner(st.pos);
    ui::overlay(vec![
        ui::spacer().on_click(Msg::Close(name)),
        panel.halign(h).valign(v).with(|s| {
            s.margin.top += room.top;
            s.margin.right += room.right;
            s.margin.bottom += room.bottom;
            s.margin.left += room.left;
        }),
    ])
}
fn header(icon: &str, title: &str, trailing: Option<Element<Msg>>) -> Element<Msg> {
    let mut children = vec![
        glyph(icon, 21.0, t::accent()).with(|s| s.margin.right = 8.4),
        label(title).with(|s| s.font_size = Some(19.6)),
    ];
    if let Some(end) = trailing {
        children.push(ui::spacer());
        children.push(end);
    }
    ui::row(children).with(|s| s.margin.bottom = 8.0)
}
fn search(key: &'static str, value: &str, launcher: bool) -> Element<Msg> {
    let icon = glyph("", 14.0, t::fg()).valign(Align::Fill).style({
        let mut s = t::button(false, t::RADII).0;
        s.min_width = Some(33.6);
        s.margin.right = 8.0;
        s
    });
    let input = ui::input(
        key,
        value,
        "",
        move |s| Msg::Input(key, s),
        Some(Msg::Submit(key)),
    )
    .style(t::button(false, t::RADII).0)
    .with(|s| {
        s.padding = Edges::vh(8.4, 11.2);
    })
    .expand(true);
    let mut row = ui::row(vec![icon, input]);
    if launcher {
        if let ui::Kind::Box { children, .. } = &mut row.kind {
            for child in children {
                child.style.background = Some(t::bg().alpha(0.9));
                child.style.shadows = vec![Shadow {
                    x: 0.0,
                    y: 0.0,
                    blur: 5.0,
                    spread: 0.0,
                    color: Color::rgba(0, 0, 0, 102),
                    inset: false,
                }];
            }
        }
    }
    row
}

pub fn app_launcher(st: &State) -> Element<Msg> {
    let fallback = super::assets_dir().join("wallpaper.png");
    let background = match string(st.topic("wallpaper_background"), "path") {
        "" => fallback.as_path(),
        p => std::path::Path::new(p),
    };
    let search = ui::overlay(vec![
        // SCSS: background-size: cover; background-position: right bottom
        ui::image(background, true).with(|s| {
            s.radius = Radius::all(t::RADII);
            s.image_position = Some((1.0, 1.0));
        }),
        search("launcher", &st.launcher_query, true).with(|s| s.margin = Edges::all(28.0)),
    ])
    .with(|s| {
        s.height = Some(89.0);
        s.margin.bottom = 42.0;
    });
    let app_row = |is_selected: bool, app: &Value| {
        let desktop = string(app, "desktop");
        let mut texts = vec![label(string(app, "name")).with(|s| s.font_size = Some(15.4))];
        let description = string(app, "description");
        if !description.is_empty() && description != "null" {
            texts.push(
                ui::text_with(description, Ellipsize::End, true, Some(60))
                    .halign(Align::Start)
                    .with(|s| s.color = Some(t::fg().alpha(0.7))),
            );
        }
        let content = ui::row(vec![
            ui::icon(string(app, "icon"), 33.6).with(|s| s.margin.right = 14.0),
            ui::column(texts).valign(Align::Center).expand(true),
        ])
        .with(|s| {
            s.padding = Edges::all(8.4);
            s.height = Some(LAUNCHER_ROW_H);
        });
        ui::column(vec![
            ui::row(vec![]).with(|s| {
                s.height = Some(1.0);
                s.margin = Edges::all(2.0);
                s.background = Some(t::widget_bg());
            }),
            selected_text(
                on_slider(
                    button(
                        content,
                        Msg::Many(vec![
                            run(&["apps", "launch", desktop]),
                            Msg::Close("app_launcher"),
                        ]),
                        true,
                    ),
                    is_selected,
                ),
                is_selected,
            ),
        ])
        .transition(format!("app-{desktop}"))
    };
    let apps = nav_above(st, super::LAUNCHER_LIST)
        .map(|app| app_row(false, app).with(|s| s.margin.top -= LAUNCHER_PITCH))
        .into_iter()
        .chain(nav_rows(st, super::LAUNCHER_LIST).map(|(is_selected, app)| app_row(is_selected, app)))
        .collect();
    let pill = nav_slot(st, super::LAUNCHER_LIST).map(|slot| {
        slider("app-selection", slot, LAUNCHER_PITCH, LAUNCHER_PITCH - LAUNCHER_ROW_H, LAUNCHER_ROW_H, selection_style())
    });
    dialog(
        "app_launcher",
        panel(
            vec![search, nav_scroll(super::LAUNCHER_LIST, pill, apps, None).expand(true)],
            604.0,
            42.0,
        )
        .with(|s| s.height = Some(614.0)),
    )
}

pub fn wallpapers(st: &State) -> Element<Msg> {
    let data = st.topic("wallpapers");
    let title = ui::row(vec![
        label(tr("Fondos", "Wallpapers")).with(|s| s.font_size = Some(19.6)),
        ui::spacer(),
        button(ui::text("󰑐"), run(&["wallpaper", "list"]), false)
            .with(|s| s.padding = Edges::vh(2.8, 9.8))
            .tooltip(crate::i18n::with(tr("Volver a buscar en {}", "Scan {} again"), &string(data, "dir"))),
    ])
    .with(|s| s.margin.bottom = 8.0);
    let (sel_row, sel_col, top) = super::wallpaper_cursor(st);
    let mut active = None;
    // `r`: row among the shown ones (None: the one above them).
    let mut grid_row = |r: Option<usize>, row: &Value| {
        ui::row(
            items(row)
                .iter()
                .enumerate()
                .map(|(c, w)| {
                    if let (true, Some(r)) = (flag(w, "active"), r) {
                        active = Some((r, c));
                    }
                    button(
                        ui::image(string(w, "thumb"), true).with(|s| {
                            s.width = Some(WALLPAPER_THUMB_W);
                            s.height = Some(WALLPAPER_THUMB_H);
                            s.radius = Radius::all(10.4);
                            s.background = Some(t::widget_bg());
                        }),
                        indexed("wallpaper", "set", w, "index"),
                        true,
                    )
                    .with(|s| {
                        s.padding = Edges::all(WALLPAPER_CELL_PAD);
                        s.margin = Edges::all(WALLPAPER_CELL_PAD);
                    })
                    .tooltip(string(w, "name"))
                    .transition(format!("wp-{}", w["index"].as_i64().unwrap_or(-1)))
                })
                .collect(),
        )
    };
    let above = nav_above(st, super::WALLPAPER_GRID)
        .map(|row| grid_row(None, row).with(|s| s.margin.top -= WALLPAPER_PITCH));
    let shown: Vec<_> =
        nav_rows(st, super::WALLPAPER_GRID).enumerate().map(|(r, (_, row))| grid_row(Some(r), row)).collect();
    let has_above = above.is_some();
    let rows: Vec<_> = above.into_iter().chain(shown).collect();
    // The keyboard cursor behind the thumbnails and the active one's ring
    // over them, apart from the cells so they slide from one to another.
    let cell = |name: &str, at: (usize, usize), style: ui::Style| {
        let size = (WALLPAPER_THUMB_W, WALLPAPER_THUMB_H);
        grid_slider(name, at, has_above, size, WALLPAPER_CELL_PAD, Some(style))
    };
    let shown = top..top + super::WALLPAPER_GRID.visible + NAV_EXTRA;
    let cursor = (!rows.is_empty() && shown.contains(&sel_row))
        .then(|| cell("wp-cursor", (sel_row - top, sel_col), selection_style()));
    let ring = active.map(|at| {
        let ring = outline(ui::row(vec![]), true, 2.0).with(|s| s.radius = Radius::all(t::BUTTON_RADIUS));
        cell("wp-active", at, ring.style)
    });
    let body = if rows.is_empty() {
        ui::column(vec![
            glyph("󰸉", 84.0, t::fg().alpha(0.7)),
            ui::text_with(
                crate::i18n::with(tr("Pon imágenes .jpg o .png en {}", "Put .jpg or .png images in {}"), &string(data, "dir")),
                Ellipsize::None,
                true,
                None,
            ),
        ])
        .with(|s| s.padding = Edges::all(28.0))
    } else {
        nav_scroll(super::WALLPAPER_GRID, cursor, rows, ring).with(|s| s.height = Some(WALLPAPER_LIST_H))
    };
    // A focused dialog so the arrow keys reach it.
    popup_dialog(st, "wallpapers", panel(vec![title, body], 652.0, 14.0))
}

/// One field with the magnifier inside, instead of the launcher's two boxes.
fn search_field(key: &'static str, value: &str, placeholder: &str) -> Element<Msg> {
    let input = ui::input(
        key,
        value,
        placeholder,
        move |s| Msg::Input(key, s),
        Some(Msg::Submit(key)),
    )
    .with(|s| s.padding = Edges::vh(8.4, 0.0))
    .expand(true);
    ui::row(vec![
        glyph("", 14.0, t::muted()).with(|s| s.margin.right = 9.8),
        input,
    ])
    .style(t::button(false, t::RADII).0)
    .with(|s| s.padding = Edges::vh(0.0, 12.6))
}

/// Quick filters under the search field; the service applies them.
fn clipboard_filters(current: &str) -> Element<Msg> {
    let chips = [
        ("all", tr("Todo", "All")),
        ("text", tr("Texto", "Text")),
        ("images", tr("Imágenes", "Images")),
        ("pinned", tr("Fijados", "Pinned")),
    ]
    .into_iter()
    .map(|(name, title)| {
        let on = current == name || (current.is_empty() && name == "all");
        button(
            ui::text(title),
            Msg::Many(vec![
                Msg::SetUi(super::CLIPBOARD_LIST.sel, 0),
                Msg::SetUi(super::CLIPBOARD_LIST.top, 0),
                run(&["clipboard", "filter", name]),
            ]),
            false,
        )
        .key(format!("clip_filter_{name}"))
        .with(|s| {
            s.padding = Edges::vh(4.2, 12.6);
            s.margin.right = 6.0;
            s.font_size = Some(12.6);
            if on {
                s.background = Some(t::accent());
                s.color = Some(t::accent_fg());
            } else {
                s.color = Some(t::fg().alpha(0.75));
            }
        })
    })
    .collect();
    ui::row(chips).halign(Align::Start)
}

const CLIPBOARD_TILE: f32 = CLIPBOARD_ROW_H - 2.0 * 7.0;
const CLIPBOARD_ACTION: f32 = 30.8;

/// Pin or delete button of a row. Its hover is a lighter square, since the
/// row under it already has the hover background.
fn clipboard_action(icon: &str, msg: Msg, color: Color, hover: Color) -> Element<Msg> {
    ui::row(vec![ui::text(icon).expand(true)])
        .with(|s| {
            s.width = Some(CLIPBOARD_ACTION);
            s.height = Some(CLIPBOARD_ACTION);
            s.margin.left = 2.0;
            s.radius = Radius::all(8.0);
            s.color = Some(color);
        })
        .hover(ui::Style {
            background: Some(t::fg().alpha(0.12)),
            color: Some(hover),
            ..ui::Style::new()
        })
        .valign(Align::Center)
        .on_click(msg)
}

fn clipboard_row(st: &State, is_selected: bool, item: &Value) -> Element<Msg> {
    let id = item["id"].as_i64().unwrap_or(-1);
    let pinned = flag(item, "pinned");
    let tile_box = |s: &mut ui::Style| {
        s.margin.right = 14.6;
        s.radius = Radius::all(9.1);
        s.background = Some(t::widget_bg());
    };
    let tile = match item["image"].as_str() {
        // The image itself, cropped to the square.
        Some(path) => ui::image(path, true)
            .with(|s| {
                s.width = Some(CLIPBOARD_TILE);
                s.height = Some(CLIPBOARD_TILE);
                tile_box(s);
            })
            .valign(Align::Center),
        None => {
            let color = match string(item, "kind") {
                "URL" => t::green(),
                "HEX" => t::magenta(),
                _ => t::accent(),
            };
            glyph(string(item, "icon"), 18.2, color).with(|s| {
                s.min_width = Some(CLIPBOARD_TILE);
                s.min_height = Some(CLIPBOARD_TILE);
                tile_box(s);
            })
        }
    };
    let preview = ui::text_with(string(item, "preview"), Ellipsize::End, false, Some(52))
        .halign(Align::Start)
        .with(|s| {
            if flag(item, "mono") {
                s.font = Some(Font::Mono);
            }
        });
    let main = ui::row(vec![
        tile,
        ui::column(vec![preview, muted(string(item, "meta"), 11.9)])
            .valign(Align::Center)
            .expand(true),
    ])
    .on_click(Msg::Many(vec![
        indexed("clipboard", "copy", item, "id"),
        Msg::Close("clipboard"),
    ]))
    .expand(true);
    // The buttons show on the row in use (pointer or keyboard). The others
    // keep the same room, with the pin mark when the entry is pinned, so the
    // text does not move.
    let actions = if is_selected || st.ui(CLIPBOARD_HOVER) == id {
        ui::row(vec![
            clipboard_action(
                "󰐃",
                indexed("clipboard", "pin", item, "id"),
                if pinned {
                    t::accent()
                } else {
                    t::muted()
                },
                t::accent(),
            )
            .tooltip(if pinned { tr("Desfijar", "Unpin") } else { tr("Fijar", "Pin") }),
            clipboard_action(
                "󰆴",
                indexed("clipboard", "delete", item, "id"),
                t::muted(),
                t::red(),
            )
            .on_release()
            .tooltip(tr("Borrar", "Delete")),
        ])
    } else {
        ui::row(vec![ui::text(if pinned { "󰐃" } else { "" }).with(|s| {
            s.width = Some(CLIPBOARD_ACTION);
            s.margin.left = 2.0;
            s.color = Some(t::accent());
        })])
        .halign(Align::Start)
    }
    .with(|s| s.width = Some(2.0 * (CLIPBOARD_ACTION + 2.0)));
    let (normal, hover, _) = t::button(true, t::BUTTON_RADIUS);
    let row = ui::row(vec![main, actions])
        .style(normal)
        .hover(hover)
        .with(|s| {
            s.padding = Edges::trbl(7.0, 6.0, 7.0, 8.4);
            s.margin = Edges::vh(CLIPBOARD_GAP, 0.0);
            s.height = Some(CLIPBOARD_ROW_H);
            // Selected: the selection box behind it shows instead.
            if pinned && !is_selected {
                s.background = Some(t::widget_bg());
            }
        })
        .on_hover(move |h| Msg::SetUi(CLIPBOARD_HOVER, if h { id } else { -1 }));
    selected_text(on_slider(row, is_selected), is_selected).transition(format!("clip-{id}"))
}

pub fn clipboard(st: &State) -> Element<Msg> {
    let data = st.topic("clipboard");
    let rows: Vec<_> = nav_above(st, super::CLIPBOARD_LIST)
        .map(|item| clipboard_row(st, false, item).with(|s| s.margin.top -= CLIPBOARD_PITCH))
        .into_iter()
        .chain(nav_rows(st, super::CLIPBOARD_LIST).map(|(is_selected, item)| clipboard_row(st, is_selected, item)))
        .collect();
    let body = if rows.is_empty() {
        ui::column(vec![
            glyph("󰅇", 70.0, t::muted()).with(|s| s.margin.top = 96.0),
            ui::text(if data["count"].as_u64().unwrap_or(0) == 0 {
                tr("El historial está vacío", "History is empty")
            } else {
                tr("Sin resultados", "No results")
            }),
        ])
        .with(|s| s.color = Some(t::muted()))
    } else {
        let pill = nav_slot(st, super::CLIPBOARD_LIST).map(|slot| {
            slider("clip-selection", slot, CLIPBOARD_PITCH, CLIPBOARD_GAP, CLIPBOARD_ROW_H, selection_style())
        });
        nav_scroll(super::CLIPBOARD_LIST, pill, rows, None)
    }
    // Same height with or without rows: the panel does not jump on a filter.
    .with(|s| s.height = Some(CLIPBOARD_LIST_H));
    let footer = ui::row(vec![
        ui::spacer(),
        button(ui::text(tr("Limpiar", "Clear")), run(&["clipboard", "clear"]), false)
            .with(|s| s.padding = Edges::vh(4.2, 12.6))
            .on_release()
            .tooltip(tr("Borra todo menos lo fijado", "Clears everything that isn't pinned")),
    ])
    .with(|s| s.margin.top = 8.0);
    let list = ui::column(vec![
        search_field("clipboard", &st.clipboard_query, tr("Buscar en el historial", "Search history"))
            .with(|s| s.margin.bottom = 8.0),
        clipboard_filters(string(data, "filter")).with(|s| s.margin.bottom = 8.0),
        body,
    ])
    .expand(true);
    dialog(
        "clipboard",
        panel(
            vec![
                header("󰅇", tr("Portapapeles", "Clipboard"), None),
                ui::row(vec![list, clipboard_preview(clipboard_focus(st))]),
                footer,
            ],
            576.0 + CLIPBOARD_PREVIEW_W + CLIPBOARD_PREVIEW_GAP,
            28.0,
        ),
    )
}

/// `State::ui` key: id of the row under the pointer, -1 for none. The
/// arrow keys clear it, so the last one used (pointer or keyboard) wins.
pub(super) const CLIPBOARD_HOVER: &str = "clipboard_hover";
const CLIPBOARD_PREVIEW_W: f32 = 340.0;
const CLIPBOARD_PREVIEW_GAP: f32 = 16.0;
const CLIPBOARD_PREVIEW_PAD: f32 = 12.0;
/// Image or text area of the pane; the meta line goes under it.
const CLIPBOARD_PREVIEW_BODY_H: f32 = 391.0;

/// The row the preview shows: the one under the pointer, else the keyboard
/// selection.
pub(super) fn clipboard_focus(st: &State) -> Option<&Value> {
    let hover = st.ui(CLIPBOARD_HOVER);
    super::CLIPBOARD_LIST
        .rows(st)
        .iter()
        .find(|i| hover >= 0 && i["id"].as_i64() == Some(hover))
        .or_else(|| super::CLIPBOARD_LIST.selected(st))
}

/// Side pane with the focused entry at full size: the image fitted to the
/// pane, or the text wrapped and scrollable.
fn clipboard_preview(item: Option<&Value>) -> Element<Msg> {
    let inner_w = CLIPBOARD_PREVIEW_W - 2.0 * CLIPBOARD_PREVIEW_PAD;
    let body = match item {
        None => ui::row(vec![muted(tr("Nada seleccionado", "Nothing selected"), 13.0)
            .halign(Align::Center)
            .valign(Align::Center)
            .expand(true)]),
        Some(i) => match i["image"].as_str() {
            Some(path) => ui::row(vec![ui::image(path, false)
                .halign(Align::Center)
                .valign(Align::Center)
                .expand(true)]),
            // In a column: the scroll stretches its child to the viewport,
            // and a column packs the text at the top.
            None => ui::scroll(
                format!("clipboard_preview_{}", i["id"].as_i64().unwrap_or(0)),
                ui::column(vec![ui::text_with(string(i, "text"), Ellipsize::None, true, None)
                    .halign(Align::Start)
                    .with(|s| {
                        if flag(i, "mono") {
                            s.font = Some(Font::Mono);
                        }
                        s.font_size = Some(12.6);
                        s.width = Some(inner_w);
                    })]),
            ),
        },
    }
    .with(|s| s.height = Some(CLIPBOARD_PREVIEW_BODY_H));
    let meta = item.map_or(String::new(), |i| match string(i, "kind") {
        "IMG" => format!("{} · {}", string(i, "preview"), string(i, "meta")),
        _ => string(i, "meta").to_string(),
    });
    ui::column(vec![
        body,
        muted(meta, 11.9).with(|s| s.margin.top = 8.0),
    ])
    .with(|s| {
        s.width = Some(CLIPBOARD_PREVIEW_W);
        s.padding = Edges::all(CLIPBOARD_PREVIEW_PAD);
        s.margin.left = CLIPBOARD_PREVIEW_GAP;
        s.radius = Radius::all(t::RADII);
        s.background = Some(t::widget_bg());
    })
    .valign(Align::Start)
}

/// Rows of the display and keyboard lists (fixed, so the box of the
/// active one can sit behind them) and the gap above and below each.
const CHOICE_ROW_H: f32 = 34.0;
const CHOICE_GAP: f32 = 1.0;

/// The active entry of a short list: a box behind its rows that slides to
/// the new one.
fn choices(name: &str, active: Option<usize>, rows: Vec<Element<Msg>>) -> Element<Msg> {
    let style = outline(ui::row(vec![]), true, 1.0)
        .with(|s| {
            s.radius = Radius::all(t::BUTTON_RADIUS);
            s.background = Some(t::hover());
        })
        .style;
    let under = active.map(|i| slider(name, i, CHOICE_ROW_H + 2.0 * CHOICE_GAP, CHOICE_GAP, CHOICE_ROW_H, style));
    ui::overlay(under.into_iter().chain([ui::column(rows)]).collect())
}
/// A row that can't be used yet: no click, dimmed.
fn waiting(mut el: Element<Msg>) -> Element<Msg> {
    el.on_click = None;
    el.hover = None;
    el.pressed = None;
    el.with(|s| s.opacity = 0.4)
}
/// A row of `choices`.
fn choice(content: Element<Msg>, msg: Msg, active: bool, name: String) -> Element<Msg> {
    on_slider(
        button(content, msg, true).with(|s| {
            s.padding = Edges::vh(0.0, 9.8);
            s.margin = Edges::vh(CHOICE_GAP, 0.0);
            s.height = Some(CHOICE_ROW_H);
        }),
        active,
    )
    .transition(name)
}

pub fn display(st: &State) -> Element<Msg> {
    let data = st.topic("display");
    let modes = items(&data["modes"]);
    let current = modes.iter().position(|m| flag(m, "current"));
    // A row names its output and mode; until the list is the one of the
    // output the menu opened on, its rows wait (older states: no `ready`).
    let output = string(data, "output");
    let ready = data["ready"].as_bool().unwrap_or(true);
    let rows: Vec<_> = modes
        .iter()
        .map(|m| {
            let active = flag(m, "current");
            let px = |key| {
                string(m, key)
                    .trim_end_matches("px")
                    .parse::<f32>()
                    .unwrap_or(16.0)
                    .clamp(0.0, 100.0)
            };
            let shape = ui::row(vec![])
                .with(|s| {
                    s.min_width = Some(px("w"));
                    s.min_height = Some(px("h"));
                    s.border_width = 2.0;
                    s.border_color = Some(if active {
                        t::accent()
                    } else {
                        t::muted()
                    });
                    s.radius = Radius::all(3.0);
                })
                .halign(Align::Center)
                .valign(Align::Center);
            let content = ui::row(vec![
                ui::overlay(vec![shape]).with(|s| {
                    s.width = Some(30.0);
                    s.margin.right = 11.2;
                }),
                label(string(m, "res"))
                    .with(|s| {
                        s.font = Some(Font::Mono);
                        s.font_size = Some(15.4);
                    })
                    .expand(true),
                glyph("󰄬", 16.8, t::accent()).visible(active),
            ]);
            let i = m["index"].as_i64().unwrap_or(-1);
            let row = choice(content, run(&["display", "set", output, string(m, "name")]), active, format!("display-{i}"))
                .key(format!("display_mode_{i}"));
            if ready {
                row
            } else {
                waiting(row)
            }
        })
        .collect();
    // Seven rows at most; until the list arrives, room for them.
    let shown = if rows.is_empty() { 7 } else { rows.len().min(7) };
    let tall = shown as f32 * (CHOICE_ROW_H + 2.0 * CHOICE_GAP);
    let mut children = vec![
        header(
            "󰍹",
            tr("Pantalla", "Display"),
            Some(muted(
                format!("{} · {}", string(data, "output"), string(data, "current")),
                14.0,
            )),
        ),
        ui::scroll("display_modes", choices("display-active", current, rows)).with(|s| s.height = Some(tall)),
    ];
    if flag(&data["auto"], "available") {
        let on = flag(&data["auto"], "enabled");
        let knob = ui::row(vec![])
            .with(|s| {
                s.width = Some(16.8);
                s.height = Some(16.8);
                s.radius = Radius::all(14.0);
                s.background = Some(if on { t::accent_fg() } else { t::fg() });
            })
            .halign(if on { Align::End } else { Align::Start })
            .transition("display-knob");
        let switch = ui::overlay(vec![knob])
            .with(|s| {
                s.min_width = Some(39.2);
                s.min_height = Some(21.0);
                s.padding = Edges::all(2.0);
                s.radius = Radius::all(14.0);
                s.background = Some(if on { t::accent() } else { t::button_bg() });
            })
            .valign(Align::Center)
            .on_click(run(&["display", "auto-toggle"]));
        children.push(
            ui::row(vec![
                glyph("󰁌", 18.2, t::accent()).with(|s| s.margin.right = 10.9),
                label(tr("Ajustar al tamaño de la ventana de la VM", "Fit to the VM window")).expand(true),
                switch.with(|s| s.margin.left = 8.0),
            ])
            .style(t::widget(t::RADII))
            .with(|s| {
                s.padding = Edges::vh(8.4, 11.2);
                s.margin.top = 8.0;
            }),
        );
    }
    popup(st, panel(children, 416.0, 14.0))
}

pub fn keyboard(st: &State) -> Element<Msg> {
    let data = st.topic("keyboard");
    let layouts = items(&data["layouts"]);
    // The pill is on the row the arrow keys are on (the active one until
    // they move); the check and the accent stay on the active layout.
    let cursor = super::keyboard_cursor(st);
    let mut rows = Vec::new();
    for (n, layout) in layouts.iter().enumerate() {
        let active = flag(layout, "active");
        let i = layout["index"].as_i64().unwrap_or(-1);
        rows.push(
            choice(
                ui::row(vec![
                    glyph(
                        "󰌌",
                        16.8,
                        if active {
                            t::accent()
                        } else {
                            t::muted()
                        },
                    )
                    .with(|s| s.margin.right = 10.1),
                    ui::text(string(layout, "code")).with(|s| {
                        s.min_width = Some(
                            42.0_f32.max(string(layout, "code").chars().count() as f32 * 8.0 + 8.0),
                        );
                        s.font_weight = Some(FontWeight::Bold);
                    }),
                    label(crate::services::input::layout_name(string(layout, "code"))).expand(true),
                    glyph("󰄬", 16.8, t::accent()).visible(active),
                ]),
                indexed("keyboard", "set", layout, "index"),
                cursor == Some(n),
                format!("keyboard-{i}"),
            )
            .key(format!("keyboard_layout_{i}")),
        );
    }
    let mut children = vec![header("󰌌", tr("Teclado", "Keyboard"), None), choices("keyboard-active", cursor, rows)];
    let locks = [("caps", "󰘲", tr("Bloq Mayús", "Caps Lock")), ("num", "󰎠", tr("Bloq Num", "Num Lock"))]
        .into_iter()
        .map(|(key, icon, text)| {
            let on = flag(data, key);
            ui::row(vec![
                glyph(
                    icon,
                    16.8,
                    if on {
                        t::accent_fg()
                    } else {
                        t::muted()
                    },
                )
                .with(|s| s.margin.right = 6.7),
                label(text),
            ])
            .style(t::widget(t::RADII))
            .with(|s| {
                s.padding = Edges::vh(7.0, 9.8);
                s.margin = Edges::vh(0.0, 4.0);
                s.color = Some(if on {
                    t::accent_fg()
                } else {
                    t::muted()
                });
                if on {
                    s.background = Some(t::yellow());
                }
            })
            .expand(true)
        })
        .collect();
    children.push(
        ui::row(locks)
            .homogeneous(true)
            .with(|s| s.margin.top = 8.0),
    );
    popup(st, panel(children, 453.0, 14.0))
}

#[cfg(test)]
mod tests {
    use super::super::ShellApp;
    use crate::ui;

    /// Review PNGs of the clipboard dialog. Uses `target/clipboard/live.json`
    /// (`nosbar dump clipboard`) when it is there.
    #[test]
    fn render_clipboard_review_pngs() {
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/clipboard");
        let Some(data) = std::fs::read(out.join("live.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
        else {
            return;
        };
        let mut app = ShellApp::new();
        app.st.topics.insert("clipboard", data);
        let scale = ui::scale::Scale::new(1.55);
        let shot = |app: &ShellApp, pointer, name: &str| {
            ui::render_to_png_scaled(
                super::clipboard(&app.st),
                1100,
                700,
                scale,
                pointer,
                &out.join(name),
            )
            .unwrap();
        };
        shot(&app, None, "clipboard.png");
        // third row under the pointer, over its delete button
        let hovered = super::super::CLIPBOARD_LIST.rows(&app.st).get(2).map(|i| i["id"].clone());
        if let Some(id) = hovered.and_then(|v| v.as_i64()) {
            app.st.ui.insert(super::CLIPBOARD_HOVER, id);
            shot(&app, Some((946.0, 552.0)), "clipboard-hover.png");
        }
    }

    /// Aylur and Midnight: a row sends its output and mode (not an index
    /// the next list could read on another output), and waits while the
    /// list is not the opened output's yet.
    #[test]
    fn display_rows_name_their_output_and_wait_for_the_list() {
        use crate::ui::{Element, Kind};
        fn find<'a>(e: &'a Element<super::Msg>, key: &str) -> Option<&'a Element<super::Msg>> {
            if e.key.as_deref() == Some(key) {
                return Some(e);
            }
            match &e.kind {
                Kind::Box { children, .. } | Kind::Overlay { children } => children.iter().find_map(|c| find(c, key)),
                Kind::Scroll { child, .. } => find(child, key),
                _ => None,
            }
        }
        let topic = |ready: bool| {
            serde_json::json!({"output": "HDMI-A-1", "ready": ready, "current": "1920 × 1080", "auto": {"available": false},
                "modes": [{"index": 0, "name": "1920x1080", "res": "1920 × 1080", "current": true, "w": "24px", "h": "14px"},
                          {"index": 1, "name": "1600x900_60.00", "res": "1600 × 900", "current": false, "w": "20px", "h": "11px"}]})
        };
        let mut app = ShellApp::new();
        app.st.topics.insert("display", topic(true));
        let menu = super::display(&app.st);
        let row = find(&menu, "display_mode_1").expect("row");
        assert!(matches!(&row.on_click, Some(super::Msg::Run(a)) if a == &["display", "set", "HDMI-A-1", "1600x900_60.00"]));
        app.st.topics.insert("display", topic(false));
        let menu = super::display(&app.st);
        let row = find(&menu, "display_mode_1").expect("row");
        assert!(row.on_click.is_none() && row.style.opacity < 1.0);
    }
}
