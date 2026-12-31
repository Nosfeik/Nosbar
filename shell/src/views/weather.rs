//! Weather card at the bottom of the calendar popup, after Aylur's AGS
//! dashboard: "City / Sensación X°" on the left, "temp° / description" on
//! the right and a square button with the weather glyph (click: refresh).
//! Hidden while the `weather` topic is null.

use chrono::{Local, TimeZone, Timelike};
use serde_json::Value;

use super::{Msg, State};
use crate::theme::{self, *};
use crate::ui::{self, Align, Edges, Element};

const EM: f32 = FONT_SIZE;

fn label(t: impl Into<String>, size: f32) -> Element<Msg> {
    ui::text(t).with(|s| s.font_size = Some(size))
}

pub fn updated(w: &Value) -> String {
    w["updated"]
        .as_i64()
        .and_then(|t| Local.timestamp_opt(t, 0).single())
        .map_or_else(String::new, |t| {
            format!("{} {}", crate::settings::tr("Actualizado", "Updated"), crate::settings::day_time(t.hour(), t.minute()))
        })
}

/// The sky, by its WMO code.
pub fn description(w: &Value) -> String {
    let code = w["code"].as_u64().and_then(|c| u32::try_from(c).ok()).unwrap_or(u32::MAX);
    crate::services::weather::describe(code, true).0.to_owned()
}

/// The city: the one of an empty setting has a name in each language.
pub fn city(w: &Value) -> String {
    crate::services::weather::city_name(w["city"].as_str().unwrap_or("")).to_owned()
}

/// The card, or an invisible element when there is no data.
pub fn card(st: &State) -> Element<Msg> {
    let w = st.topic("weather");
    let (Some(temp), Some(feels)) = (w["temp"].as_i64(), w["feels_like"].as_i64()) else {
        return ui::row(Vec::new()).visible(false);
    };
    let text = |k: &str| w[k].as_str().unwrap_or("").to_owned();
    let dim = fg().transparentize(0.3);

    let left = ui::column(vec![
        label(city(w), 1.2 * EM).halign(Align::Start),
        label(format!("{} {feels}°", crate::settings::tr("Sensación", "Feels like")), EM)
            .halign(Align::Start)
            .with(|s| s.color = Some(dim)),
    ])
    .valign(Align::Center);

    let right = ui::column(vec![
        label(format!("{temp}°"), 1.2 * EM).halign(Align::End),
        label(description(w), EM)
            .halign(Align::End)
            .with(|s| s.color = Some(dim)),
    ])
    .valign(Align::Center)
    .with(|s| s.margin.right = SPACING * 1.5);

    let (normal, hover, active) = theme::button(false, BUTTON_RADIUS);
    let icon = ui::row(vec![label(text("icon"), 1.8 * EM).expand(true)])
        .style(normal)
        .hover(hover)
        .pressed(active)
        .on_click(Msg::Run(vec!["weather".into(), "refresh".into()]))
        .tooltip(updated(w))
        .valign(Align::Center)
        .with(|s| {
            s.min_width = Some(3.4 * EM);
            s.min_height = Some(3.4 * EM);
        });

    ui::row(vec![left, ui::spacer(), right, icon])
        .style(widget(WIDGET_RADIUS))
        .with(|s| {
            s.margin = Edges::all(SPACING);
            s.padding = Edges::trbl(SPACING, SPACING, SPACING, 1.2 * EM);
        })
}
