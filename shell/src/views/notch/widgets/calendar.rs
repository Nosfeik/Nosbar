//! The month under the clock (`pop_clock`): today in the accent, its week
//! marked and a dot for each event.

use chrono::{Datelike, Days, Local, Months, NaiveDate};
use std::time::{Duration, Instant};

use super::super::pieces::{self as p, size, Is, Over};
use super::super::{kit as k, pop_clock};
use super::State;
use crate::i18n;
use crate::services::agenda;
use crate::theme;
use crate::ui::{self, Align, Color, Edges, Element, FontWeight, Nav, Radius, ScrollDir, Style};
use crate::views::Msg;


/// What is clicked of a day, and what is seen of the one that is marked.
const DAY: f32 = size::LEAST;
const DISC: f32 = 37.0;

pub fn first(today: NaiveDate, offset: i32) -> NaiveDate {
    let month = today.with_day(1).unwrap_or(today);
    let by = Months::new(offset.unsigned_abs());
    if offset < 0 { month.checked_sub_months(by) } else { month.checked_add_months(by) }.unwrap_or(month)
}

/// The six weeks shown for the month `offset` months from `today`.
fn weeks(today: NaiveDate, offset: i32) -> Vec<[NaiveDate; 7]> {
    let start = agenda::week_of(first(today, offset));
    (0..6u64)
        .map(|w| std::array::from_fn(|d| start.checked_add_days(Days::new(w * 7 + d as u64)).unwrap_or(start)))
        .collect()
}

pub struct Month<'a> {
    /// Months from today's.
    pub months: &'a k::Reel,
    /// How they glide from one to the next.
    pub glide: &'static str,
    /// The day whose events show, besides today.
    pub picked: Option<NaiveDate>,
    /// What the keys of its controls start with.
    pub keys: &'static str,
    /// This many months later.
    pub go: fn(i32) -> Msg,
    pub wheel: fn(i32) -> Msg,
    pub day: fn(NaiveDate) -> Msg,
    /// Under the days.
    pub below: Option<Element<Msg>>,
}

/// Around its two boxes and between them; in the one of the days, over and
/// under them and at their sides.
const PAD: f32 = 6.0;
const BODY: f32 = 6.0;
const SIDES: f32 = 8.0;
const NAMES: f32 = 24.0;
/// Over and under the line.
const LINE: (f32, f32) = (4.0, 5.0);

/// `n` days in a line, or weeks in a column: on whole pixels, as they are laid.
fn run(n: f32) -> f32 {
    n * ui::whole(DAY) + (n - 1.0) * ui::whole(size::SEAM)
}
/// How wide a month is.
pub fn wide() -> f32 {
    run(7.0) + 2.0 * (ui::whole(PAD) + ui::whole(SIDES))
}
/// How tall, without what is `below`.
pub fn tall() -> f32 {
    [PAD, size::MAIN, PAD, BODY, NAMES, LINE.0, 1.0, LINE.1, BODY, PAD].map(ui::whole).iter().sum::<f32>() + run(6.0)
}

/// Its boxes on one surface.
fn tray(children: Vec<Element<Msg>>) -> Element<Msg> {
    p::card(PAD, PAD, children)
}

/// What a box in the card is made of: the ink of the window. On glass there is no card in another
/// one: what is in it goes straight on it.
fn hollow() -> ui::Fill {
    if theme::is_glass() { Color::TRANSPARENT.into() } else { k::bg().into() }
}

/// The big one.
fn body(child: Element<Msg>) -> Element<Msg> {
    ui::column(vec![child.expand(true)]).with(|s| {
        s.fill(hollow());
        s.radius = Radius::all(size::BOX_R);
        s.padding = Edges::vh(BODY, SIDES);
    })
}

/// The one of the name, and a button beside it.
fn titled(name: Element<Msg>) -> Element<Msg> {
    ui::row(vec![name.expand(true)]).with(|s| {
        s.height = Some(size::MAIN);
        s.radius = Radius::all(size::BOX_R);
        s.fill(hollow());
        s.color = Some(k::text());
    })
}
fn arrow(icon: &str, msg: Msg) -> Element<Msg> {
    let icon = k::glyph(icon, 19.0).with(|s| s.color = Some(k::accent_glyph()));
    p::faced(Over::Window, Is::Plain, icon, msg).with(|s| s.fill(if theme::is_glass() { k::clear() } else { hollow() }))
}

pub fn month(st: &State, m: Month) -> Element<Msg> {
    let Month { months, glide, keys, go, wheel, .. } = m;
    let (offset, today) = (months.page(), Local::now().date_naive());
    let (pad, main) = (ui::whole(PAD), ui::whole(size::MAIN));
    // The name and the days are pushed at once, each in its own box.
    let named = months.draw(glide, wide() - 4.0 * pad - 2.0 * main, |offset, _| {
        let shown = first(today, offset);
        ui::row(vec![cell(&format!("{} {}", i18n::capital(i18n::month(shown.month0())), shown.year())).expand(true)])
    });
    let mut title = titled(named);
    if offset != 0 {
        let fill = |c| Style { background: Some(c), ..Style::new() };
        if theme::is_glass() {
            title = title.with(|s| s.fill(k::clear()));
        }
        title = title.hover(fill(p::raised())).pressed(fill(k::pane())).on_click(go(-offset)).key(format!("{keys}-today"));
    }
    // The right button goes by years.
    let arrow = |icon: &str, by: i32| arrow(icon, go(by)).on_right_click(go(12 * by)).key(format!("{keys}-month{by}"));
    let head = ui::row(vec![title.expand(true), arrow(k::g::CARET_LEFT, -1), arrow(k::g::CARET_RIGHT, 1)]).spacing(PAD);

    // The days of the week stay where they are.
    let here = k::lit(&format!("{glide}/now"), offset == 0);
    let week = weeks(today, offset)[0];
    let names = week.iter().map(|d| {
        let ink = if d.weekday() == today.weekday() { k::text().mix(p::dim(), here) } else { p::dim() };
        let name = cell(i18n::start(&i18n::capital(i18n::day(d.weekday())), 2)).with(|s| s.color = Some(ink));
        ui::row(vec![name.expand(true)]).with(|s| s.width = Some(DAY))
    });
    let names = ui::row(names.collect()).spacing(size::SEAM).with(|s| s.height = Some(NAMES));
    let line = k::hline().with(|s| s.margin = Edges { top: LINE.0, bottom: LINE.1, ..Edges::ZERO });
    let grid = months.draw(glide, run(7.0), |offset, used| days(st, &m, today, offset, used));
    let mut parts = vec![names, line, grid.with(|s| s.height = Some(run(6.0)))];
    parts.extend(m.below);
    tray(vec![head, body(ui::column(parts)).expand(true)]).on_scroll(move |d| wheel(if d == ScrollDir::Up { -1 } else { 1 }))
}

fn cell(t: &str) -> Element<Msg> {
    k::label(t, size::NAME, FontWeight::Bold).halign(Align::Center).valign(Align::Center)
}

/// The six weeks of the month `offset` from today's; not `used`, it is on
/// its way out.
fn days(st: &State, m: &Month, today: NaiveDate, offset: i32, used: bool) -> Element<Msg> {
    let shown = first(today, offset);
    let key = |d: NaiveDate| format!("{}-{d}", m.keys);
    let day = |d: NaiveDate| {
        let this = offset == 0 && d == today;
        // The one that is marked, in the middle of what is clicked.
        let marked = if this { Some(k::accent()) } else { (m.picked == Some(d)).then(k::common) };
        let disc = marked.map(|c| {
            ui::row(vec![]).halign(Align::Center).valign(Align::Center).with(|s| {
                (s.width, s.height) = (Some(DISC), Some(DISC));
                (s.radius, s.background) = (Radius::all(DISC / 2.0), Some(c));
            })
        });
        let dots = pop_clock::dots(st, d, if this { k::on_accent() } else { k::accent_glyph() }, m.glide);
        // At the foot of its circle.
        let dots = dots.map(|e| e.with(|s| s.margin.bottom = 4.0 + (DAY - DISC) / 2.0));
        let number = cell(&d.day().to_string());
        // On glass the dim ink is nearly the first one, so that it reads over anything.
        let away = theme::is_glass() && !this && d.month() != shown.month();
        let number = if away { k::faint(number) } else { number };
        let e = ui::overlay(disc.into_iter().chain([number]).chain(dots).collect()).with(|s| {
            (s.width, s.height) = (Some(DAY), Some(DAY));
            s.radius = Radius::all(DAY / 2.0);
            s.color = Some(match this {
                true => k::on_accent(),
                false if d.month() == shown.month() => k::text(),
                false => p::dim(),
            });
        });
        if used {
            let fill = |c| Style { background: Some(c), ..Style::new() };
            e.hover(fill(k::common())).pressed(fill(p::raised())).on_click((m.day)(d)).key(key(d))
        } else {
            e
        }
    };
    let rows = weeks(today, offset).into_iter().map(|week| {
        let now = offset == 0 && week.contains(&today);
        // The strip hugs the day at its ends.
        ui::row(week.map(day).into()).spacing(size::SEAM).with(|s| {
            s.height = Some(DAY);
            s.radius = Radius::all(DAY / 2.0);
            if now {
                // On glass as what some side by side are in.
                s.fill(if theme::is_glass() { ui::Fill::drop(k::container(), 1.0) } else { k::pane().into() });
            }
        })
    });
    let grid = ui::column(rows.collect()).spacing(size::SEAM);
    if used { grid.nav(Nav::Grid(key(m.picked.unwrap_or(shown.max(today))).into())) } else { grid }
}

/// A touchpad sends many steps in one swipe: one month at a time.
pub fn turns(last: &mut Option<Instant>) -> bool {
    const EVERY: Duration = Duration::from_millis(140);
    let now = Instant::now();
    if last.is_some_and(|t| now.duration_since(t) < EVERY) {
        return false;
    }
    *last = Some(now);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn six_weeks_from_the_one_of_the_first() {
        // December 2026 starts on a Tuesday.
        let w = weeks(day(2026, 12, 19), 0);
        assert_eq!(w.len(), 6);
        assert_eq!((w[0][0], w[0][2]), (day(2026, 11, 29), day(2026, 12, 1)));
        assert_eq!(w[5][6], day(2027, 1, 9));
        assert!(w[2].contains(&day(2026, 12, 19)));
        // March 2026 starts on a Sunday, August 2026 on a Saturday.
        assert_eq!(weeks(day(2026, 3, 1), 0)[0][0], day(2026, 3, 1));
        assert_eq!(weeks(day(2026, 8, 30), 0)[0][6], day(2026, 8, 1));
    }

    #[test]
    fn months_move_over_the_year_and_from_the_31st() {
        assert_eq!(first(day(2026, 12, 31), 1), day(2027, 1, 1));
        assert_eq!(first(day(2026, 3, 31), -1), day(2026, 2, 1));
        assert_eq!(first(day(2026, 1, 15), -13), day(2024, 12, 1));
        assert_eq!(first(day(2026, 1, 15), 0), day(2026, 1, 1));
    }
}
