//! Pildora: app launcher. A centered card with the search field and the
//! apps; the keyboard selection is an accent-soft box that slides between
//! rows (same names and motion as the other styles).

use serde_json::Value;

use super::super::{tools, Msg, State, LAUNCHER_LIST};
use super::kit::{self, vstr};
use super::tokens as t;
use super::widgets as w;
use crate::ui::{self, Align, Edges, Element, FontWeight, Radius, Screen};

const WIDTH: f32 = 560.0;
const ROW_H: f32 = 56.0;
/// Rows are back to back: the pitch is the row.
const PITCH: f32 = ROW_H;
/// The list shows as many rows as the keyboard navigation expects.
const LIST_H: f32 = PITCH * tools::LAUNCHER_VISIBLE as f32;

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    let search = kit::search("launcher", &st.launcher_query);
    let list = if LAUNCHER_LIST.rows(st).is_empty() {
        kit::empty(kit::MAGNIFIER)
    } else {
        let rows = tools::nav_above(st, LAUNCHER_LIST)
            .map(|app| row(app, false).with(|s| s.margin.top -= PITCH))
            .into_iter()
            .chain(tools::nav_rows(st, LAUNCHER_LIST).map(|(sel, app)| row(app, sel)))
            .collect();
        let pill = tools::nav_slot(st, LAUNCHER_LIST)
            .map(|slot| kit::list_selection("app-selection", slot, PITCH, 0.0, ROW_H));
        tools::nav_scroll(LAUNCHER_LIST, pill, rows, None)
    }
    .with(|s| s.height = Some(LIST_H));
    kit::dialog("app_launcher", kit::panel(vec![search, list], WIDTH))
}

fn row(app: &Value, selected: bool) -> Element<Msg> {
    let desktop = vstr(app, "desktop");
    let mut texts = vec![w::line(vstr(app, "name"), t::BODY_L, FontWeight::Medium)];
    let description = vstr(app, "description");
    if !description.is_empty() && description != "null" {
        texts.push(kit::dim(w::line(description, t::BODY, FontWeight::Normal)));
    }
    let content = ui::row(vec![
        ui::icon(vstr(app, "icon"), 36.0).valign(Align::Center).with(|s| s.margin.right = 14.0),
        ui::column(texts).spacing(2.0).valign(Align::Center).expand(true),
    ])
    .with(|s| {
        s.height = Some(ROW_H);
        s.padding = Edges::vh(0.0, 12.0);
        s.radius = Radius::all(kit::ROW_RADIUS);
    })
    .on_click(Msg::Many(vec![kit::run(&["apps", "launch", desktop]), Msg::Close("app_launcher")]));
    kit::on_selection(kit::row_states(content), selected).transition(format!("app-{desktop}"))
}
