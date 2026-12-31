//! Pildora: calendar. Clock and date, the month (today an accent circle)
//! and a strip with the weather and the uptime, in the 12a language.

use chrono::{Datelike, Duration, Local, NaiveDate};

use super::super::{Msg, State};
use super::kit::{self, vstr};
use super::tokens as t;
use super::widgets as w;
use crate::i18n;
use crate::ui::{self, Align, Edges, Element, FontWeight, Radius, Screen};

/// Day initials.
const INITIALS: [&str; 7] = ["D", "L", "M", "M", "J", "V", "S"];
const INITIALS_EN: [&str; 7] = ["S", "M", "T", "W", "T", "F", "S"];


const CELL_W: f32 = 48.0;
const CELL_H: f32 = 40.0;
const WIDTH: f32 = 7.0 * CELL_W + 2.0 * t::PANEL_PAD;

pub fn view(st: &State, screen: Screen) -> Element<Msg> {
    let panel = || kit::panel(vec![clock(st), month(st), footer(st)], WIDTH);
    // Beside the clock, in the middle of the bar (inside the screen).
    w::place_on(st, screen, "pl_bar_clock", panel).unwrap_or_else(|| w::place(st, Align::End, 0.0, panel()))
}

/// Big time, and the day and date beside it.
fn clock(st: &State) -> Element<Msg> {
    let sys = st.topic("sys");
    let clock = &sys["clock"];
    let today = Local::now().date_naive();
    let (hour, minutes) = match (vstr(clock, "hour"), vstr(clock, "minutes")) {
        ("", _) | (_, "") => {
            let now = Local::now();
            (now.format("%H").to_string(), now.format("%M").to_string())
        }
        (h, m) => (h.to_owned(), m.to_owned()),
    };
    // 12 or 24 hours like the bar's clock, with its "a. m." / "p. m.".
    let h12 = crate::settings::with(|s| s.clock_shows_12h(true));
    let (hour, meridiem) = match hour.parse::<u32>() {
        Ok(h) if h12 => (format!("{:02}", crate::settings::hour12(h)), Some(w::meridiem(h >= 12))),
        _ => (hour, None),
    };
    let date = ui::column(vec![
        w::label(
            i18n::day(today.weekday()),
            t::BODY_L,
            FontWeight::Medium,
        )
        .halign(Align::End),
        kit::dim(w::label(
            crate::settings::format_clock(crate::i18n::tr("%-d de %B %Y", "%B %-d, %Y"), &Local::now()).unwrap_or_default(),
            t::BODY,
            FontWeight::Normal,
        ))
        .halign(Align::End),
    ])
    .spacing(2.0)
    .valign(Align::Center);
    let mut time = vec![w::label(format!("{hour}:{minutes}"), 40.0, FontWeight::Medium).valign(Align::Center)];
    if let Some(m) = meridiem {
        time.push(kit::dim(w::label(m, t::BODY, FontWeight::Normal)).valign(Align::Center));
    }
    ui::row(vec![
        ui::row(time).spacing(8.0),
        ui::spacer().expand(true),
        date,
    ])
    .with(|s| s.padding = Edges::vh(0.0, 4.0))
}

/// Month name with its arrows, the day initials and six weeks.
fn month(st: &State) -> Element<Msg> {
    let today = Local::now().date_naive();
    let off = st.ui("calendar_month");
    let total = today.year() as i64 * 12 + today.month0() as i64 + off;
    let (year, month0) = (total.div_euclid(12) as i32, total.rem_euclid(12) as u32);
    let first = NaiveDate::from_ymd_opt(year, month0 + 1, 1).unwrap_or(today);

    // The title goes back to today; the arrows move a month.
    let title = w::label(format!("{} {year}", i18n::capital(i18n::month(month0))), t::BODY_L, FontWeight::Medium)
        .valign(Align::Center)
        .with(|s| {
            s.padding = Edges::vh(0.0, 12.0);
            s.height = Some(32.0);
            s.radius = Radius::all(16.0);
        })
        .on_click(Msg::SetUi("calendar_month", 0))
        .key("calendar_title");
    let arrow = |glyph: &str, delta: i64, key: &'static str| {
        w::circle_button(key, glyph, 32.0, t::ICON_SMALL, None, Msg::SetUi("calendar_month", off + delta))
    };
    // The arrows stay over the page while it slides.
    let arrows = ui::row(vec![
        arrow(kit::CARET_LEFT, -1, "calendar_prev_month"),
        arrow(kit::CARET_RIGHT, 1, "calendar_next_month"),
    ])
    .spacing(4.0)
    .halign(Align::End)
    .valign(Align::Start)
    .transition("cal-arrows");

    let start = crate::services::agenda::week_of(first);
    let names = if i18n::english() { INITIALS_EN } else { INITIALS };
    let initials = ui::row(
        start
            .iter_days()
            .take(7)
            .map(|d| {
                kit::dim(w::label(names[d.weekday().num_days_from_sunday() as usize], t::SMALL, FontWeight::Medium)).with(|s| {
                    s.width = Some(CELL_W);
                    s.height = Some(24.0);
                })
            })
            .collect(),
    );

    let weeks = (0..6)
        .map(|week| {
            ui::row(
                (0..7)
                    .map(|d| {
                        let date = start + Duration::days(week * 7 + d);
                        day(date, date.month0() == month0, date == today)
                    })
                    .collect(),
            )
        })
        .collect();
    // The page that slides when the month or the year changes
    // (popup_motion): the month's name with its days, so the two names
    // never show one over the other.
    let page = ui::column(vec![
        ui::row(vec![w::flat_states(title)]).with(|s| s.height = Some(32.0)),
        initials,
        ui::column(weeks),
    ])
    .spacing(8.0)
    .transition(super::super::popup_motion::CAL_DAYS)
    .on_scroll(move |d| Msg::SetUi("calendar_month", off + if d == ui::ScrollDir::Up { -1 } else { 1 }));
    ui::overlay(vec![page, arrows])
}

fn day(date: NaiveDate, in_month: bool, today: bool) -> Element<Msg> {
    let n = w::label(date.day().to_string(), t::BODY, if today { FontWeight::Medium } else { FontWeight::Normal })
        .with(|s| {
            s.width = Some(CELL_H);
            s.height = Some(CELL_H);
            s.radius = Radius::all(CELL_H / 2.0);
            if today {
                s.background = Some(t::accent());
                s.color = Some(t::on_accent());
            } else if !in_month {
                // Text 2 as is: readable (4.5:1), told apart from the
                // month's days by their main ink.
                s.color = Some(t::text2());
            }
        });
    // The 40 px circle centered in its 48 px column, under its initial.
    ui::row(vec![n]).with(|s| {
        s.width = Some(CELL_W);
        s.height = Some(CELL_H);
        s.padding = Edges::vh(0.0, (CELL_W - CELL_H) / 2.0);
    })
}

/// Weather and uptime, on the surface like the 12a's footer.
fn footer(st: &State) -> Element<Msg> {
    let sys = st.topic("sys");
    let weather = st.topic("weather");
    let mut left = Vec::new();
    if let Some(temp) = weather["temp"].as_i64() {
        let glyph = w::weather_glyph(weather["code"].as_i64().unwrap_or(3), weather["is_day"] != false);
        left.push(kit::icon_text(glyph, format!("{temp}°"), t::BODY));
        let city = &super::super::weather::city(weather);
        if !city.is_empty() {
            left.push(kit::dim(w::line(city, t::BODY, FontWeight::Normal)).expand(true));
        }
    }
    if left.is_empty() {
        left.push(ui::spacer());
    }
    let mut children = vec![ui::row(left).spacing(8.0).expand(true).valign(Align::Center)];
    // Written like the panel's ("1 d 13 h").
    let uptime = super::quicksettings::uptime(vstr(sys, "uptime"));
    if !uptime.is_empty() {
        children.push(kit::dim(kit::icon_text(w::CLOCK, uptime, t::BODY)).valign(Align::Center));
    }
    let strip = kit::strip(children);
    if weather["temp"].is_null() {
        return strip;
    }
    strip.on_click(Msg::Run(vec!["weather".into(), "refresh".into()]))
}

