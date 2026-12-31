//! Pildora: the tray. The overflow popup is a small card of round icon
//! buttons beside the bar's chevron; an item's menu takes its place, with
//! rows like the other lists of the style. Same messages and view
//! transitions as the other styles.

use serde_json::Value;

use super::super::{popup_motion, tray, Msg, State};
use super::kit;
use super::tokens as t;
use super::widgets as w;
use crate::services::tray::{Action, Item};
use crate::settings::tr;
use crate::ui::{self, Align, Edges, Element, FontWeight, Radius, Screen};

const CELL: f32 = 40.0;
const PAD: f32 = 8.0;
const COLUMNS: usize = 5;
const CHEVRON_KEY: &str = "tray-chevron";

/// Move a panel of main-axis size `size` so its middle lines up with the
/// bar's chevron (or the end of the bar without one).
fn beside_chevron(st: &State, screen: Screen, size: f32, panel: Element<Msg>) -> Element<Msg> {
    let horizontal = st.pos.horizontal();
    let length = if horizontal { screen.width as f32 } else { screen.height as f32 };
    match w::bar_anchor(st, screen, CHEVRON_KEY) {
        Some((at, len)) => {
            let g = w::popup_gap();
            let max = (length - size - 2.0 * g).max(0.0);
            let offset = (at + len / 2.0 - size / 2.0 - g).clamp(0.0, max);
            w::place(st, Align::Start, offset, panel)
        }
        None => w::place(st, Align::End, 0.0, panel),
    }
}

pub fn popup(st: &State, screen: Screen) -> Element<Msg> {
    let items = tray::items(st);
    let cols = items.len().clamp(1, COLUMNS);
    let rows = items.len().div_ceil(cols).max(1);
    let mut it = items.into_iter();
    let grid = (0..rows).map(|_| ui::row(it.by_ref().take(cols).map(item).collect())).collect();
    let panel = w::card(ui::column(grid), Edges::all(PAD), CELL / 2.0)
        .on_click(Msg::Many(vec![]))
        .transition(tray::PANEL);
    let size = if st.pos.horizontal() { cols as f32 } else { rows as f32 } * CELL + 2.0 * PAD;
    beside_chevron(st, screen, size, panel).on_click(Msg::Close(tray::POPUP))
}

fn item(i: Item) -> Element<Msg> {
    let key = format!("{}{}", i.service, i.path);
    let scroll_key = key.clone();
    let b = ui::row(vec![tray::icon(&i).halign(Align::Center).valign(Align::Center).expand(true)]).with(|s| {
        s.width = Some(CELL);
        s.height = Some(CELL);
        s.radius = Radius::all(CELL / 2.0);
    });
    w::flat_states(b)
        .tooltip(i.title)
        .key(format!("tray-{key}"))
        .transition(format!("tray-item-{key}"))
        .on_click(Msg::Tray(key.clone(), Action::Activate))
        .on_middle_click(Msg::Tray(key.clone(), Action::Secondary))
        .on_right_click(Msg::Tray(key, Action::Menu(0)))
        .on_scroll(move |d| Msg::Tray(scroll_key.clone(), Action::Scroll(if d == ui::ScrollDir::Up { 120 } else { -120 })))
}

pub fn menu(st: &State, screen: Screen) -> Element<Msg> {
    let data = st.topic("tray_menu");
    let key = kit::vstr(data, "key");
    let mut children = vec![w::line(kit::vstr(data, "title"), t::BODY_L, FontWeight::Medium).with(|s| {
        s.padding = Edges::vh(8.0, 12.0);
    })];
    if data["root"]["id"].as_i64().unwrap_or(0) != 0 {
        let back = ui::row(vec![
            w::icon(kit::ARROW_LEFT, t::ICON_SMALL).valign(Align::Center),
            w::label(tr("Atrás", "Back"), t::BODY, FontWeight::Normal).valign(Align::Center),
        ])
        .spacing(12.0)
        .with(|s| {
            s.height = Some(36.0);
            s.padding = Edges::vh(0.0, 12.0);
            s.radius = Radius::all(kit::ROW_RADIUS);
        })
        .on_click(Msg::Tray(key.into(), Action::Menu(0)))
        .key("tray_menu_back");
        children.push(kit::row_states(back));
    }
    rows(&data["root"], key, 0, &mut children);
    let content = ui::column(children).spacing(2.0);
    let count = data["root"]["children"].as_array().map_or(0, Vec::len);
    let content = if count > 12 {
        ui::scroll("tray-menu-scroll", content).with(|s| s.height = Some((screen.height as f32 - 130.0).max(120.0)))
    } else {
        content
    }
    .transition(popup_motion::TRAY_PAGE);
    let panel = w::card(ui::row(vec![content.expand(true)]), Edges::all(PAD), kit::ROW_RADIUS)
        .with(|s| {
            s.min_width = Some(240.0);
            s.max_width = Some(420.0);
        })
        .on_click(Msg::Many(vec![]))
        .transition(popup_motion::TRAY_PANEL);
    // Its size on the main axis, to line its middle up with the chevron:
    // the rows have fixed heights (title 35, rows 36, separators 9, 2 apart).
    let size = if st.pos.horizontal() {
        240.0
    } else {
        let shown = (count.min(12) + 1 + usize::from(data["root"]["id"].as_i64().unwrap_or(0) != 0)) as f32;
        shown * 38.0 + 2.0 * PAD
    };
    beside_chevron(st, screen, size, panel).on_click(Msg::Close("tray_menu"))
}

fn rows(node: &Value, key: &str, depth: usize, out: &mut Vec<Element<Msg>>) {
    if depth > 16 {
        return;
    }
    for n in super::super::notch::pop_tray::entries(node) {
        if n["separator"] == true {
            out.push(ui::row(vec![]).with(|s| {
                s.height = Some(1.0);
                s.background = Some(t::line());
                s.margin = Edges::vh(4.0, 12.0);
            }));
            continue;
        }
        let id = n["id"].as_i64().unwrap_or(0) as i32;
        let enabled = n["enabled"] != false;
        let checked = n["checked"] == true;
        let mark = match (checked, n["toggle"].as_str().unwrap_or("")) {
            (true, "radio") => Some(kit::RADIO),
            (true, _) => Some(kit::CHECK),
            _ => None,
        };
        let label = kit::vstr(n, "label").replace("__", "\0").replace('_', "").replace('\0', "_");
        let submenu = n["submenu"] == true || n["children"].as_array().is_some_and(|a| !a.is_empty());
        let mut cells = vec![
            match mark {
                Some(g) => w::icon(g, t::ICON_SMALL),
                None => ui::row(vec![]),
            }
            .valign(Align::Center)
            .with(|s| s.width = Some(t::ICON_SMALL)),
            w::line(label, t::BODY, FontWeight::Normal).valign(Align::Center).expand(true),
        ];
        if submenu {
            cells.push(kit::dim(w::icon(kit::CARET_RIGHT, t::ICON_SMALL)).valign(Align::Center));
        }
        let mut row = ui::row(cells)
            .spacing(12.0)
            .with(|s| {
                s.height = Some(36.0);
                s.padding = Edges::trbl(0.0, 12.0, 0.0, 12.0 + depth as f32 * 12.0);
                s.radius = Radius::all(kit::ROW_RADIUS);
                if !enabled {
                    s.color = Some(t::text2());
                }
            })
            .key(format!("tray_menu_item_{id}"));
        if enabled {
            row = kit::row_states(row).on_click(if submenu {
                Msg::Tray(key.into(), Action::Menu(id))
            } else {
                Msg::Many(vec![Msg::Tray(key.into(), Action::Click(id)), Msg::Close("tray_menu")])
            });
            row = if submenu { row } else { row.on_release() };
        }
        out.push(row);
    }
}
