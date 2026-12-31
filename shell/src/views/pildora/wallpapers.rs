//! Pildora: wallpaper picker beside the bar. The grid keeps the geometry
//! the keyboard navigation counts on; the cursor is an accent-soft box and
//! the wallpaper in use gets a 2 px accent ring, both sliding between cells.

use serde_json::Value;

use super::super::{tools, wallpaper_cursor, Msg, State, WALLPAPER_GRID};
use super::kit::{self, items, vbool, vstr};
use super::tokens as t;
use super::widgets as w;
use crate::settings::tr;
use crate::ui::{self, Align, Edges, Element, Radius, Screen, Shadow, Style};

const THUMB_H: f32 = 108.0;
const THUMB_W: f32 = THUMB_H * 16.0 / 9.0;
/// Padding and margin of each cell (the cursor box shows in the padding).
const CELL_PAD: f32 = 4.0;
const PITCH: f32 = THUMB_H + 4.0 * CELL_PAD;
const LIST_H: f32 = PITCH * tools::WALLPAPER_VISIBLE as f32;
const CELL_W: f32 = THUMB_W + 2.0 * CELL_PAD;
const THUMB_RADIUS: f32 = 12.0;
/// The card without wallpapers.
const EMPTY_W: f32 = 400.0;

/// Centered on the bar's wallpaper button, like Pantalla; at the end of
/// the bar when the tools are hidden. A click beside it closes it.
pub fn view(st: &State, screen: Screen) -> Element<Msg> {
    let placed = w::place_on(st, screen, "bar-tool-wallpapers", || card(st))
        .unwrap_or_else(|| w::place(st, Align::End, 0.0, card(st)));
    ui::overlay(vec![ui::spacer().on_click(Msg::Close("wallpapers")), placed])
}

fn card(st: &State) -> Element<Msg> {
    let rescan = w::circle_button("wp_rescan", kit::ARROW_CLOCKWISE, 36.0, t::ICON_SMALL, None, kit::run(&["wallpaper", "list"]));
    let header = kit::header(crate::ui::icons::WALLPAPERS, tr("Fondos", "Wallpapers"), vec![rescan]);
    let (sel_row, sel_col, top) = wallpaper_cursor(st);
    let mut active = None;
    let mut grid_row = |r: Option<usize>, row: &Value| {
        ui::row(
            items(row)
                .iter()
                .enumerate()
                .map(|(c, wp)| {
                    if let (true, Some(r)) = (vbool(wp, "active"), r) {
                        active = Some((r, c));
                    }
                    let thumb = ui::image(vstr(wp, "thumb"), true).with(|s| {
                        s.width = Some(THUMB_W);
                        s.height = Some(THUMB_H);
                        s.radius = Radius::all(THUMB_RADIUS);
                        s.background = Some(t::surface());
                    });
                    let index = wp["index"].as_i64().unwrap_or(-1);
                    ui::row(vec![thumb])
                        .with(|s| {
                            s.padding = Edges::all(CELL_PAD);
                            s.margin = Edges::all(CELL_PAD);
                            s.radius = Radius::all(THUMB_RADIUS + CELL_PAD);
                        })
                        .on_click(Msg::Run(vec!["wallpaper".into(), "set".into(), index.to_string()]))
                        .tooltip(vstr(wp, "name").to_owned())
                        .transition(format!("wp-{index}"))
                })
                .collect(),
        )
    };
    let above = tools::nav_above(st, WALLPAPER_GRID).map(|row| grid_row(None, row).with(|s| s.margin.top -= PITCH));
    let shown: Vec<_> = tools::nav_rows(st, WALLPAPER_GRID).enumerate().map(|(r, (_, row))| grid_row(Some(r), row)).collect();
    let has_above = above.is_some();
    let rows: Vec<_> = above.into_iter().chain(shown).collect();
    // The cursor behind the thumbnails and the ring over them, apart from
    // the cells so they slide from one to another.
    let cell = |name: &str, at: (usize, usize), style: Style| {
        tools::grid_slider(name, at, has_above, (THUMB_W, THUMB_H), CELL_PAD, Some(style))
    };
    let in_view = top..top + WALLPAPER_GRID.visible + tools::NAV_EXTRA;
    let cursor = (!rows.is_empty() && in_view.contains(&sel_row)).then(|| {
        let mut s = kit::selection_style();
        s.radius = Radius::all(THUMB_RADIUS + CELL_PAD);
        cell("wp-cursor", (sel_row - top, sel_col), s)
    });
    let ring = active.map(|at| {
        let s = Style {
            radius: Radius::all(THUMB_RADIUS + CELL_PAD),
            shadows: vec![Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: t::THUMB_LINE, color: t::accent(), inset: true }],
            ..Style::new()
        };
        cell("wp-active", at, s)
    });
    if rows.is_empty() {
        // No pictures in the folder: a compact card with the state.
        let state = kit::empty_state(kit::IMAGES, tr("Sin fondos en la carpeta", "No wallpapers in the folder"));
        return kit::panel(vec![header, state.halign(Align::Center)], EMPTY_W);
    }
    let body = tools::nav_scroll(WALLPAPER_GRID, cursor, rows, ring).with(|s| s.height = Some(LIST_H));
    let width = 3.0 * (CELL_W + 2.0 * CELL_PAD) + 2.0 * t::PANEL_PAD;
    // A focused dialog so the arrow keys reach it.
    kit::panel(vec![header, body], width)
}
