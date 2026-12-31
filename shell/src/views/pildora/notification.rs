//! Pildora notification (12a): app icon in a circle, app name and age, the
//! title, the body and a round dismiss button. Toasts float in the top
//! right corner; the same card sits in quick settings' list.

use serde_json::Value;

use super::super::{BarPos, Msg, State};
use super::tokens as t;
use super::widgets::{self as w, icon, label, line};
use crate::ui::{self, Align, Edges, Element, Ellipsize, FontWeight, Radius, Style};

fn run(args: &[&str]) -> Msg {
    Msg::Run(args.iter().map(|s| (*s).into()).collect())
}

fn picture(n: &Value) -> Element<Msg> {
    let s = |k: &str| n[k].as_str().unwrap_or("");
    let inner = if let Some(path) = n["image"].as_str().filter(|p| !p.is_empty()) {
        return w::round_image(path, 40.0).valign(Align::Start);
    } else if n["local"] == true && s("app_name") == crate::services::screenshot::app() {
        icon(w::SCAN, t::ICON)
    } else if !s("app_icon").is_empty() {
        ui::icon(s("app_icon"), 24.0)
    } else {
        icon(w::BELL, t::ICON)
    };
    ui::row(vec![inner.expand(true)])
        .with(|st| {
            st.width = Some(40.0);
            st.height = Some(40.0);
            st.radius = Radius::all(20.0);
            st.background = Some(t::surface());
        })
        .valign(Align::Start)
}

/// One notification. `popup`: a toast (its own floating card) instead of
/// a row of the quick settings list.
pub fn card_of(n: &Value, popup: bool, hovered: bool) -> Element<Msg> {
    let id = n["id"].as_i64().unwrap_or(0);
    let id_s = id.to_string();
    let s = |k: &str| n[k].as_str().unwrap_or("").to_owned();
    let age = super::super::notification::relative_time(n, chrono::Local::now().timestamp());
    let meta = ui::row(vec![
        label(s("app_name"), t::SMALL, FontWeight::Normal),
        label(age, t::TINY, FontWeight::Normal).with(|st| {
            st.padding = Edges::vh(2.0, 8.0);
            st.radius = Radius::all(10.0);
            st.background = Some(t::surface());
        }),
    ])
    .spacing(8.0)
    .halign(Align::Start)
    .with(|st| {
        st.height = Some(20.0);
        st.color = Some(t::text2());
    });
    let title = line(s("summary"), t::BODY_L, FontWeight::Medium).with(|st| st.margin.top = 4.0);
    let mut text = vec![meta, title];
    let body = s("body");
    if !body.is_empty() {
        // The toast scrolls a long body; the panel's list shows three
        // lines and "…".
        let cut = if popup { Ellipsize::None } else { Ellipsize::EndThirdLine };
        let body = ui::text_with(body, cut, true, None)
            .halign(Align::Start)
            .valign(Align::Start)
            .with(|st| {
                st.font_size = Some(t::BODY);
                st.color = Some(t::text2());
            });
        text.push(if popup {
            ui::scroll(format!("pl_note_body_popup_{id}"), body).with(|st| {
                st.max_height = Some(48.0);
                st.margin.top = 4.0;
            })
        } else {
            body.with(|st| st.margin.top = 4.0)
        });
    }
    let close = w::circle_button(
        format!("notification_close_{id}"),
        w::X,
        32.0,
        t::ICON_SMALL,
        Some(t::surface()),
        run(&["notify", "close", &id_s]),
    )
    .with(|st| st.color = Some(t::text2()))
    .valign(Align::Start)
    .tooltip(crate::settings::tr("Descartar", "Dismiss"));
    let mut parts = vec![ui::row(vec![picture(n), ui::column(text).expand(true), close]).spacing(16.0)];
    if let Some(actions) = n["actions"].as_array().filter(|a| !a.is_empty()) {
        let buttons = actions
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let idx = a["index"].as_u64().unwrap_or(i as u64).to_string();
                let (fill, ink) = if i == 0 { (t::accent(), t::on_accent()) } else { (t::surface(), t::text()) };
                label(a["label"].as_str().unwrap_or(""), t::BODY, FontWeight::Medium)
                    .expand(true)
                    .with(|st| {
                        st.height = Some(32.0);
                        st.radius = Radius::all(16.0);
                        st.padding = Edges::vh(0.0, 12.0);
                        st.background = Some(fill);
                        st.color = Some(ink);
                    })
                    .hover(Style { background: Some(fill.mix(t::text(), 0.9)), ..Style::new() })
                    .on_click(run(&["notify", "action", &id_s, &idx]))
                    .key(format!("notification_action_{id}_{i}"))
            })
            .collect();
        parts.push(ui::row(buttons).homogeneous(true).spacing(8.0).with(|st| st.margin.left = 56.0));
    }
    let hover_key = if popup { "notifications_popup_hover" } else { "quicksettings_hover" };
    let col = ui::column(parts).spacing(12.0);
    let col = if popup {
        w::card(col, Edges::all(16.0), 8.0).with(|st| {
            st.width = Some(t::TOAST_WIDTH);
            if !ui::translucent() {
                // No compositor, no shadow under the toast: a stronger
                // continuous 1 px outline keeps it apart from the desktop.
                if let Some(line) = st.shadows.last_mut() {
                    line.color = t::text2().alpha(0.35);
                }
            }
        })
    } else {
        col.with(|st| {
            st.padding = Edges::all(12.0);
            st.radius = Radius::all(20.0);
            st.background = Some(if hovered { t::surface2() } else { t::surface() });
        })
    };
    col.on_click(run(&["notify", if popup { "dismiss" } else { "close" }, &id_s]))
        .on_release()
        .on_hover(move |h| Msg::SetUi(hover_key, if h { id } else if popup { 0 } else { -1 }))
}

/// Card of the quick settings list.
pub fn card(n: &Value, popup: bool, hovered: bool) -> Element<Msg> {
    card_of(n, popup, hovered)
}

/// The toasts window (`notifications_popup`): top right, under a top bar
/// and away from a right bar.
pub fn popups(st: &State) -> Element<Msg> {
    let hovered = st.ui("notifications_popup_hover");
    let cards: Vec<Element<Msg>> = st.topic("notifications")["popups"]
        .as_array()
        .map(|l| l.as_slice())
        .unwrap_or(&[])
        .iter()
        .map(|n| {
            let id = n["id"].as_i64().unwrap_or(0);
            card_of(n, true, hovered != 0 && id == hovered).transition(format!("note-{id}"))
        })
        .collect();
    // 24 px from the screen's edges (the 12a), 12 from a bar; beside the
    // notch, in line with the bar and its popups.
    let g = if super::super::notch::on() { super::super::EDGE } else { 2.0 * t::GAP };
    // Ajustes → Notificaciones → Posición; the 12a's top right otherwise.
    let ((h, v), pad) = match super::super::note_align() {
        Some(align) => (align, super::super::edge_room(st.pos, t::GAP)),
        None => (
            (Align::End, Align::Start),
            match st.pos {
                BarPos::Top => Edges::trbl(super::super::popup_spacer_top(), g, g, g),
                BarPos::Right => Edges::trbl(g, super::super::popup_spacer_left(), g, g),
                BarPos::Left | BarPos::Bottom => Edges::trbl(g, g, g, g),
            },
        ),
    };
    let list = ui::column(cards).spacing(12.0).halign(h).valign(v);
    ui::overlay(vec![list]).with(|s| s.padding = pad)
}
