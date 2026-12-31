//! Pildora: clipboard history. A centered card: search, the filters as a
//! segmented row, the entries (selection box sliding between them like in
//! the other styles) and the preview of the one in use.

use serde_json::Value;

use super::super::{tools, Msg, State, CLIPBOARD_LIST};
use super::kit::{self, vbool, vstr};
use super::tokens as t;
use super::widgets as w;
use crate::settings::tr;
use crate::ui::{self, Align, Edges, Element, Font, FontWeight, Radius, Screen};

const ROW_H: f32 = 56.0;
const ROW_GAP: f32 = 4.0;
const PITCH: f32 = ROW_H + ROW_GAP;
/// As many rows as the keyboard navigation expects.
const LIST_H: f32 = PITCH * tools::CLIPBOARD_VISIBLE as f32;
const LIST_W: f32 = 520.0;
const PREVIEW_W: f32 = 300.0;
const TILE: f32 = 40.0;
/// The card with an empty history.
const EMPTY_W: f32 = 400.0;

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    let data = st.topic("clipboard");
    let clear = kit::pill_button("clip_clear", Some(crate::ui::icons::CLEAR_ALL), tr("Limpiar", "Clear"), false, kit::run(&["clipboard", "clear"])).on_release();
    if data["count"].as_u64() == Some(0) {
        // Nothing copied yet: the header and the state, nothing to search
        // or preview, and nothing to clear.
        let header = kit::header(crate::ui::icons::CLIPBOARD, tr("Portapapeles", "Clipboard"), vec![kit::disabled(clear)]);
        let state = kit::empty_state(crate::ui::icons::CLIPBOARD, tr("Historial vacío", "History is empty"));
        return kit::dialog("clipboard", kit::panel(vec![header, state.halign(Align::Center)], EMPTY_W));
    }
    let rows: Vec<_> = tools::nav_above(st, CLIPBOARD_LIST)
        .map(|item| row(st, false, item).with(|s| s.margin.top -= PITCH))
        .into_iter()
        .chain(tools::nav_rows(st, CLIPBOARD_LIST).map(|(sel, item)| row(st, sel, item)))
        .collect();
    let body = if rows.is_empty() {
        kit::empty(crate::ui::icons::CLIPBOARD)
    } else {
        let pill = tools::nav_slot(st, CLIPBOARD_LIST)
            .map(|slot| kit::list_selection("clip-selection", slot, PITCH, ROW_GAP / 2.0, ROW_H));
        tools::nav_scroll(CLIPBOARD_LIST, pill, rows, None)
    }
    // Same height with or without rows: the card does not jump on a filter.
    .with(|s| s.height = Some(LIST_H));

    let list = ui::column(vec![kit::search("clipboard", &st.clipboard_query), filters(vstr(data, "filter")), body])
        .spacing(12.0)
        .with(|s| s.width = Some(LIST_W));
    let width = LIST_W + kit::GAP + PREVIEW_W + 2.0 * t::PANEL_PAD;
    kit::dialog(
        "clipboard",
        kit::panel(
            vec![
                kit::header(crate::ui::icons::CLIPBOARD, tr("Portapapeles", "Clipboard"), vec![clear]),
                ui::row(vec![list, preview(tools::clipboard_focus(st))]).spacing(kit::GAP),
            ],
            width,
        ),
    )
}

fn filters(current: &str) -> Element<Msg> {
    let names = [
        ("all", tr("Todo", "All")),
        ("text", tr("Texto", "Text")),
        ("images", tr("Imágenes", "Images")),
        ("pinned", tr("Fijados", "Pinned")),
    ];
    let opts = names
        .into_iter()
        .map(|(name, title)| {
            let on = current == name || (current.is_empty() && name == "all");
            let msg = Msg::Many(vec![
                Msg::SetUi(CLIPBOARD_LIST.sel, 0),
                Msg::SetUi(CLIPBOARD_LIST.top, 0),
                kit::run(&["clipboard", "filter", name]),
            ]);
            (title.to_owned(), on, msg, 1.0)
        })
        .collect();
    w::segmented(LIST_W, opts)
}

fn kind_glyph(item: &Value) -> &'static str {
    match vstr(item, "kind") {
        "URL" => kit::LINK,
        "HEX" => kit::PALETTE,
        "IMG" => kit::IMAGE_SQUARE,
        _ => kit::TEXT_T,
    }
}

fn row(st: &State, selected: bool, item: &Value) -> Element<Msg> {
    let id = item["id"].as_i64().unwrap_or(-1);
    let pinned = vbool(item, "pinned");
    let tile = match item["image"].as_str() {
        Some(path) => ui::image(path, true).with(|s| {
            s.width = Some(TILE);
            s.height = Some(TILE);
            s.radius = Radius::all(12.0);
        }),
        None => ui::row(vec![w::icon(kind_glyph(item), t::ICON).expand(true)]).with(|s| {
            s.width = Some(TILE);
            s.height = Some(TILE);
            s.radius = Radius::all(12.0);
            s.background = Some(t::surface());
        }),
    }
    .valign(Align::Center);
    let preview = w::line(vstr(item, "preview"), t::BODY, FontWeight::Normal).with(|s| {
        if vbool(item, "mono") {
            s.font = Some(Font::Mono);
        }
    });
    let main = ui::row(vec![
        tile,
        ui::column(vec![preview, kit::dim(w::line(vstr(item, "meta"), t::TINY, FontWeight::Normal))])
            .spacing(2.0)
            .valign(Align::Center)
            .expand(true),
    ])
    .spacing(12.0)
    .on_click(Msg::Many(vec![
        Msg::Run(vec!["clipboard".into(), "copy".into(), id.to_string()]),
        Msg::Close("clipboard"),
    ]))
    .expand(true);
    // The buttons show on the row in use; the others keep the room, with the
    // pin when it is pinned, so the text does not move.
    let in_use = selected || st.ui(tools::CLIPBOARD_HOVER) == id;
    let actions = if in_use {
        ui::row(vec![
            w::circle_button(
                format!("clip_pin_{id}"),
                if pinned { kit::PUSH_PIN_SLASH } else { kit::PUSH_PIN },
                32.0,
                t::ICON_SMALL,
                pinned.then(t::accent),
                Msg::Run(vec!["clipboard".into(), "pin".into(), id.to_string()]),
            )
            .with(|s| {
                if pinned {
                    s.color = Some(t::on_accent());
                }
            }),
            w::circle_button(
                format!("clip_del_{id}"),
                w::TRASH,
                32.0,
                t::ICON_SMALL,
                None,
                Msg::Run(vec!["clipboard".into(), "delete".into(), id.to_string()]),
            )
            .on_release(),
        ])
        .spacing(4.0)
    } else if pinned {
        ui::row(vec![kit::dim(w::icon(kit::PUSH_PIN, t::ICON_SMALL)).with(|s| s.width = Some(32.0))])
    } else {
        ui::row(vec![])
    }
    .valign(Align::Center)
    .with(|s| s.width = Some(68.0));
    let r = ui::row(vec![main, actions])
        .with(|s| {
            s.height = Some(ROW_H);
            s.padding = Edges::vh(0.0, 8.0);
            s.margin = Edges::vh(ROW_GAP / 2.0, 0.0);
            s.radius = Radius::all(kit::ROW_RADIUS);
        })
        .on_hover(move |h| Msg::SetUi(tools::CLIPBOARD_HOVER, if h { id } else { -1 }));
    kit::on_selection(kit::row_states(r), selected).transition(format!("clip-{id}"))
}

fn preview(item: Option<&Value>) -> Element<Msg> {
    let inner = PREVIEW_W - 2.0 * 16.0;
    let body = match item {
        None => kit::empty(kit::EYE),
        Some(i) => match i["image"].as_str() {
            Some(path) => ui::row(vec![ui::image(path, false)
                .with(|s| s.radius = Radius::all(12.0))
                .halign(Align::Center)
                .valign(Align::Center)
                .expand(true)]),
            None => ui::scroll(
                format!("clipboard_preview_{}", i["id"].as_i64().unwrap_or(0)),
                ui::column(vec![ui::text_with(vstr(i, "text"), ui::Ellipsize::None, true, None)
                    .halign(Align::Start)
                    .with(|s| {
                        if vbool(i, "mono") {
                            s.font = Some(Font::Mono);
                        }
                        s.font_size = Some(t::BODY);
                        s.max_width = Some(inner);
                    })]),
            ),
        },
    }
    .expand(true);
    let meta = item.map_or(String::new(), |i| match vstr(i, "kind") {
        "IMG" => format!("{} · {}", vstr(i, "preview"), vstr(i, "meta")),
        _ => vstr(i, "meta").to_owned(),
    });
    ui::column(vec![body, kit::dim(w::line(meta, t::TINY, FontWeight::Normal))])
        .spacing(8.0)
        .with(|s| {
            s.width = Some(PREVIEW_W);
            s.padding = Edges::all(16.0);
            s.radius = Radius::all(kit::STRIP_RADIUS);
            s.background = Some(t::surface());
        })
}
