//! Pildora: resolution menu beside the bar. The modes as a choice list
//! (the one in use on the sliding accent-soft box) and, in a VM, the
//! switch that follows the window's size. Each row names its output and
//! mode; while the list is still another output's the rows are dimmed.

use super::super::{Msg, State};
use super::kit::{self, items, vbool, vstr};
use super::tokens as t;
use super::widgets as w;
use crate::settings::tr;
use crate::ui::{self, Align, Element, Font, FontWeight, Radius, Screen};

const WIDTH: f32 = 400.0;

/// Centered on the bar's monitor button; at the end of the bar when the
/// tools are hidden.
pub fn view(st: &State, screen: Screen) -> Element<Msg> {
    w::place_on(st, screen, "bar-tool-display", || card(st)).unwrap_or_else(|| w::place(st, Align::End, 0.0, card(st)))
}

fn card(st: &State) -> Element<Msg> {
    let data = st.topic("display");
    let modes = items(&data["modes"]);
    let output = vstr(data, "output");
    // Older states have no `ready`: their list is the one shown.
    let ready = data["ready"].as_bool().unwrap_or(true);
    let current = modes.iter().position(|m| vbool(m, "current"));
    let rows = modes
        .iter()
        .map(|m| {
            let active = vbool(m, "current");
            let px = |key| vstr(m, key).trim_end_matches("px").parse::<f32>().unwrap_or(16.0).clamp(0.0, 100.0);
            // The mode's shape, to scale.
            let shape = ui::row(vec![])
                .with(|s| {
                    s.min_width = Some(px("w"));
                    s.min_height = Some(px("h"));
                    s.border_width = 2.0;
                    s.border_color = Some(if active { t::accent() } else { t::text2() });
                    s.radius = Radius::all(3.0);
                })
                .halign(Align::Center)
                .valign(Align::Center);
            let i = m["index"].as_i64().unwrap_or(-1);
            let row = kit::choice(
                vec![
                    ui::overlay(vec![shape]).with(|s| s.width = Some(32.0)).valign(Align::Center),
                    w::line(vstr(m, "res"), t::BODY_L, if active { FontWeight::Medium } else { FontWeight::Normal })
                        .with(|s| s.font = Some(Font::Mono))
                        .valign(Align::Center)
                        .expand(true),
                ],
                Msg::Run(vec!["display".into(), "set".into(), output.to_string(), vstr(m, "name").to_string()]),
                active,
                format!("display-{i}"),
            )
            .key(format!("display_mode_{i}"));
            if ready {
                row
            } else {
                kit::disabled(row)
            }
        })
        .collect();
    let trailing = if output.is_empty() { vec![] } else { vec![w::badge(output, t::SMALL, 24.0, 10.0)] };
    let list_h = (modes.len().max(1) as f32 * (kit::CHOICE_H + 2.0 * kit::CHOICE_GAP)).min(6.0 * (kit::CHOICE_H + 2.0 * kit::CHOICE_GAP));
    let mut children = vec![
        kit::header(w::MONITOR, tr("Pantalla", "Display"), trailing),
        ui::scroll("display_modes", kit::choices("display-active", current, rows)).with(|s| s.height = Some(list_h)),
    ];
    if vbool(&data["auto"], "available") {
        let on = vbool(&data["auto"], "enabled");
        children.push(kit::strip(vec![
            w::icon(kit::FRAME_CORNERS, t::ICON).valign(Align::Center),
            w::line(tr("Ajustar a la ventana", "Fit to window"), t::BODY, FontWeight::Normal).valign(Align::Center).expand(true),
            kit::switch("display-auto", kit::ARROWS_OUT, on, 32.0, Some(kit::run(&["display", "auto-toggle"]))),
        ]));
    }
    kit::panel(children, WIDTH).key("pl_display_card")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{self, ColorStyle, Theme};

    /// A row sends its output and mode; the rows of a list that is not the
    /// opened output's yet do nothing.
    #[test]
    fn rows_name_their_output_and_wait_for_the_list() {
        theme::scoped(Some((Theme::Dark, ColorStyle::Pildora)));
        let mut st = super::super::popup_shots::sample(super::super::super::BarPos::Left, 1600, 1000);
        let topic = |ready: bool| {
            serde_json::json!({"output": "HDMI-A-1", "ready": ready, "current": "1920 × 1080", "auto": {"available": false},
                "modes": [{"index": 0, "name": "1920x1080", "res": "1920 × 1080", "current": true, "w": "24px", "h": "14px"},
                          {"index": 1, "name": "1600x900_60.00", "res": "1600 × 900", "current": false, "w": "20px", "h": "11px"}]})
        };
        fn find<'a>(e: &'a Element<Msg>, key: &str) -> Option<&'a Element<Msg>> {
            if e.key.as_deref() == Some(key) {
                return Some(e);
            }
            match &e.kind {
                ui::Kind::Box { children, .. } | ui::Kind::Overlay { children } => children.iter().find_map(|c| find(c, key)),
                ui::Kind::Scroll { child, .. } => find(child, key),
                _ => None,
            }
        }
        st.topics.insert("display", topic(true));
        let card_ready = card(&st);
        let row = find(&card_ready, "display_mode_1").expect("row");
        assert!(matches!(&row.on_click, Some(Msg::Run(a)) if a == &["display", "set", "HDMI-A-1", "1600x900_60.00"]));
        st.topics.insert("display", topic(false));
        let card_waiting = card(&st);
        let row = find(&card_waiting, "display_mode_1").expect("row");
        theme::scoped(None);
        assert!(row.on_click.is_none() && row.style.opacity < 1.0);
    }

    /// Beside a vertical bar the card centers on the monitor button.
    #[test]
    fn opens_at_its_button() {
        theme::scoped(Some((Theme::Dark, ColorStyle::Pildora)));
        let mut st = super::super::popup_shots::sample(super::super::super::BarPos::Left, 1600, 1000);
        st.open.insert("display");
        let screen = Screen { width: 1600, height: 1000 };
        let (at, len) = w::bar_anchor(&st, screen, "bar-tool-display").unwrap();
        let card = ui::locate(&view(&st, screen), 1600.0, 1000.0, "pl_display_card");
        theme::scoped(None);
        let (_, y, _, h) = card.unwrap();
        assert!((y + h / 2.0 - (at + len / 2.0)).abs() < 1.0, "button at {at}+{len}, card at {y}+{h}");
    }
}
