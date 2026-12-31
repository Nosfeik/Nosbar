//! Under the clock: the time, the month with its events, a pomodoro that is
//! also a countdown and a stopwatch, and the weather of the week.

use super::super::{Msg, State};
use super::kit::{self as k, g, ic, vnum, vstr};
use super::pieces::{self as p, size, Cell, Is, Over};
use super::widgets::{calendar, draw};
use super::{bar, pop, Act as Notch, Pop, POP};
use crate::i18n;
use crate::services::agenda;
use crate::settings::{self as cfg, tr, Val};
use crate::ui::{self, tween, Align, Color, Edges, Element, FontWeight, KeyPress, Radius, Screen, ScrollDir, Transition};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveTime, TimeZone, Timelike, Utc};
use serde_json::Value;
use std::time::Instant;

/// Width of the weather. The month says the one of its column.
const COLUMN: f32 = 296.0;
/// Around what is in the weather.
const INNER: f32 = COLUMN - 2.0 * size::CARD_AIR;
const HEAD: f32 = 76.0;
const EVENT: f32 = 32.0;
/// Events of a day on screen; the rest scroll.
const EVENTS: usize = 4;
/// Around the timer, and what starts it: a square with what is gone around it.
const PAD: f32 = 8.0;
const RING: f32 = 58.0;
const RING_R: f32 = 21.0;
const HOURS: usize = 7;
/// How far the wheel moves the hours.
const LAST_HOUR: i64 = 24;
const DAYS: usize = 6;
const DAY_ROW: f32 = 30.0;
const DAYS_GROUP: &str = "notch-clock-days";
/// The glides of the months, of the hours and of the events of a day, which
/// make the popup grow.
const MONTHS_GLIDE: &str = "notch_pop/month";
const HOURS_GLIDE: &str = "notch_pop/hours";
const EVENTS_GLIDE: &str = "notch_pop/fold/events";

#[derive(Default)]
pub struct Model {
    /// Months from the current one.
    month: k::Reel,
    wheel: Option<Instant>,
    /// The day whose events show (None = today), and the one before it.
    day: Option<NaiveDate>,
    list: k::Swap,
    /// First hour of the forecast, from now.
    hour: i64,
    /// The mode of the timer; what it said now, and in the mode before.
    mode: k::Swap,
    time: String,
    was: String,
}

#[derive(Clone, Debug)]
pub enum Act {
    Month(i32),
    Wheel(i32),
    Day(NaiveDate),
    Hours(i64),
    /// More or fewer minutes.
    Minutes(i64),
}

fn msg(a: Act) -> Msg {
    Msg::Notch(Notch::PopClock(a))
}
fn motion(t: Transition) -> Msg {
    Msg::Motion(POP, t.resize(super::frame::POP_CARD))
}
fn run(words: &[&str]) -> Msg {
    Msg::Run(words.iter().map(|w| (*w).to_owned()).collect())
}
fn h12() -> bool {
    cfg::with(|s| s.clock_shows_12h(false))
}

fn weekday(d: NaiveDate) -> String {
    i18n::capital(i18n::day(d.weekday()))
}
/// Its first letters ("Wed", "Mié").
fn short_day(d: NaiveDate) -> String {
    i18n::start(&weekday(d), 3).to_owned()
}
/// "3:05 PM" or "15:05"; `whole`: "3 PM" for an hour in point.
fn clock<Tz: TimeZone>(t: DateTime<Tz>, whole: bool) -> String {
    let time = cfg::day_time(t.hour(), t.minute());
    if whole { time.replacen(":00 ", " ", 1) } else { time }
}

// ---------------------------------------------------------------- time and date

fn now_card() -> Element<Msg> {
    let now = Local::now();
    let today = now.date_naive();
    let mut time = vec![k::label(now.format(if h12() { "%-I:%M" } else { "%H:%M" }).to_string(), 46.0, FontWeight::Bold)];
    if h12() {
        time.push(p::dimmed(k::label(now.format("%p").to_string(), size::COUNT, FontWeight::Bold)).valign(Align::End).with(|s| s.margin.bottom = 9.0));
    }
    let date = i18n::day_of_month(today, i18n::english());
    let date = ui::column(vec![
        k::label(weekday(today), k::TITLE, FontWeight::Bold).halign(Align::End),
        p::dimmed(k::label(date, size::NAME, FontWeight::Normal)).halign(Align::End),
    ])
    .spacing(2.0)
    .valign(Align::Center);
    let row = ui::row(vec![ui::row(time).spacing(5.0).valign(Align::Center), ui::spacer().expand(true), date]);
    k::card(row, 0.0).with(|s| {
        s.height = Some(HEAD);
        s.padding = Edges::vh(0.0, 16.0);
    })
}

// ---------------------------------------------------------------- month

fn shown_month(st: &State) -> NaiveDate {
    calendar::first(Local::now().date_naive(), st.notch.pop_clock.month.page())
}
pub fn midnight(d: NaiveDate) -> i64 {
    Local.from_local_datetime(&d.and_time(NaiveTime::MIN)).earliest().map_or(0, |t| t.timestamp())
}
/// The events of a day, the ones that take all of it first.
fn events(st: &State, day: NaiveDate) -> Vec<&Value> {
    let (from, to) = (midnight(day), midnight(day + Duration::days(1)));
    k::items(st.topic("agenda"))
        .iter()
        .filter(|e| {
            let (a, b) = (e["from"].as_i64().unwrap_or(0), e["to"].as_i64().unwrap_or(0));
            a < to && (b > from || a >= from)
        })
        .collect()
}
fn selected(st: &State) -> NaiveDate {
    st.notch.pop_clock.day.unwrap_or_else(|| Local::now().date_naive())
}

/// The dashboard's calendar, and under it what the day has.
fn month(st: &State) -> Element<Msg> {
    let m = &st.notch.pop_clock;
    calendar::month(st, calendar::Month {
        months: &m.month,
        glide: MONTHS_GLIDE,
        picked: m.day,
        keys: "clock",
        go: |by| msg(Act::Month(by)),
        wheel: |by| msg(Act::Wheel(by)),
        day: |d| msg(Act::Day(d)),
        below: day_events(st),
    })
    .with(|s| s.height = Some(month_height(st)))
}
fn month_height(st: &State) -> f32 {
    calendar::tall() + events_height(st)
}

/// One for each event of the day, up to three, at the foot of its circle. They
/// are known after the day is there: they come little by little. `glide` is
/// the one of the calendar.
pub fn dots(st: &State, date: NaiveDate, ink: Color, glide: &str) -> Option<Element<Msg>> {
    let dot = |_| {
        ui::row(vec![]).with(|s| {
            s.width = Some(3.0);
            s.height = Some(3.0);
            s.radius = Radius::all(1.5);
            s.background = Some(ink);
        })
    };
    let n = events(st, date).len().min(3);
    let dots = ui::row((0..n).map(dot).collect()).spacing(2.0).halign(Align::Center).valign(Align::End);
    let shown = k::lit(&format!("{glide}/{date}"), n > 0);
    (n > 0).then(|| dots.with(|s| s.opacity = shown))
}

/// Around the line over the events of a day.
const LINE: Edges = Edges { top: 6.0, right: 0.0, bottom: 2.0, left: 0.0 };
/// Height of the events of a day, and with the line over them.
fn listed(st: &State, date: NaiveDate) -> f32 {
    events(st, date).len().min(EVENTS) as f32 * ui::whole(EVENT)
}
fn tall(st: &State, date: NaiveDate) -> f32 {
    match listed(st, date) {
        0.0 => 0.0,
        list => ui::whole(LINE.top) + ui::whole(1.0) + ui::whole(LINE.bottom) + list,
    }
}
/// What they take now: from one day to another the popup grows or shrinks.
fn events_height(st: &State) -> f32 {
    tween::value(EVENTS_GLIDE, tall(st, selected(st)), k::MS)
}
fn day_events(st: &State) -> Option<Element<Msg>> {
    let room = events_height(st);
    if room <= 0.0 {
        return None;
    }
    let line = k::hline().with(|s| s.margin = LINE);
    let list = st.notch.pop_clock.list.draw("notch_pop/events", &selected(st).to_string(), true, |date| {
        let date = date.parse().unwrap_or_else(|_| selected(st));
        ui::column(vec![events_of(st, date)]).valign(Align::Start)
    });
    Some(ui::overlay(vec![ui::column(vec![line, list]).valign(Align::Start)]).clipped().with(|s| s.height = Some(room)))
}
fn events_of(st: &State, date: NaiveDate) -> Element<Msg> {
    let row = |e: &&Value| {
        let at = |key: &str| Local.timestamp_opt(e[key].as_i64().unwrap_or(0), 0).earliest();
        let all_day = e["from"].as_i64() <= Some(midnight(date)) && e["to"].as_i64() >= Some(midnight(date + Duration::days(1)));
        let when = at("from").filter(|_| !all_day).map(|t| clock(t, false)).unwrap_or_default();
        let bar = ui::row(vec![]).valign(Align::Center).with(|s| {
            s.width = Some(3.0);
            s.height = Some(16.0);
            s.radius = Radius::all(1.5);
            s.background = Some(k::accent());
        });
        ui::row(vec![
            bar,
            k::label(vstr(e, "title"), size::NAME, FontWeight::Normal).valign(Align::Center).expand(true),
            p::dimmed(k::label(when, size::SMALL, FontWeight::Normal)).valign(Align::Center),
        ])
        .spacing(10.0)
        .with(|s| {
            s.height = Some(EVENT);
            s.padding = Edges::vh(0.0, 10.0);
        })
    };
    let rows = ui::column(events(st, date).iter().map(row).collect()).rows();
    ui::scroll(format!("clock-events-{date}"), rows).with(|s| s.height = Some(listed(st, date)))
}

// ---------------------------------------------------------------- timer

/// Mode, its icon and its minutes in Ajustes.
const TIMERS: [(&str, &str, Option<&str>); 4] = [
    ("focus", ic::POMODORO, Some("notch.focus_min")),
    ("break", ic::CAFFEINE, Some("notch.break_min")),
    ("timer", "\u{e2b2}", Some("notch.timer_min")),
    ("watch", "\u{e492}", None),
];
fn timer_name(mode: &str) -> &'static str {
    match mode {
        "focus" => tr("Concentración", "Focus"),
        "break" => tr("Descanso", "Break"),
        "timer" => tr("Temporizador", "Timer"),
        _ => tr("Cronómetro", "Stopwatch"),
    }
}
/// "24:59", or "1:02:03" from an hour on.
pub fn span(secs: i64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") }
}
/// One step of − and +: by one below five minutes, by five above.
fn stepped(min: i64, up: i64) -> i64 {
    match (up > 0, min) {
        (true, ..5) | (false, ..=5) => min + up,
        (true, _) => (min / 5 + 1) * 5,
        (false, _) => (min - 1) / 5 * 5,
    }
}

fn timer_card(st: &State) -> Element<Msg> {
    let t = st.topic("timer");
    let mode = if t.is_null() { "focus" } else { vstr(t, "mode") };
    let running = k::vbool(t, "running");
    let tabs = TIMERS.iter().map(|(id, icon, _)| Cell {
        key: format!("timer-{id}"),
        icon: Some(icon),
        name: timer_name(id).into(),
        msg: run(&["timer", "mode", id]),
    });
    let at = TIMERS.iter().position(|t| t.0 == mode);
    let tabs = p::cells(Over::Card, "notch_pop/timer-mode", at, false, tabs.collect());

    let (left, total) = (vnum(t, "left"), vnum(t, "total"));
    let done = match (mode, total) {
        // The stopwatch goes around once a minute.
        ("watch", _) => (left % 60.0) / 60.0,
        (_, 0.0) => 0.0,
        _ => 1.0 - left / total,
    };
    let done = ui::tween::value("notch_pop/timer", done as f32, if running { 0 } else { k::MS });
    let play = k::either("notch_pop/timer-play", running, (g::PAUSE, g::PLAY), size::ICON);
    let hue = k::green().mix(bar::bare_tint(), k::lit("notch_pop/timer-rest", mode == "break"));
    let fill = |c| ui::Style { background: Some(c), ..ui::Style::new() };
    let ring = ui::overlay(vec![dial(done, hue), ui::row(vec![play.expand(true)])]).with(|s| {
        (s.width, s.height) = (Some(RING), Some(RING));
        s.radius = Radius::all(ring_r());
        s.color = Some(hue);
    });
    let ring = ring.hover(fill(p::raised())).pressed(fill(k::pane())).key("timer-play").on_click(run(&["timer", "toggle"]));
    let m = &st.notch.pop_clock;
    let time = m.mode.draw("notch_pop/timer-time", mode, true, |of| {
        let text = if of == mode { span(left as i64) } else { m.was.clone() };
        k::label(text, 34.0, FontWeight::Bold).with(|s| {
            if of == mode && !running && t["fresh"] == false {
                (s.color, s.raw_color) = (Some(p::dim()), true);
            }
        })
    });
    let time = time.valign(Align::Center).expand(true).with(|s| s.margin.left = size::SIDES);
    let button = |icon: &str, m: Msg| p::button(Over::Card, Is::Plain, icon, m).valign(Align::Center);
    let (counts, room, gap) = (mode != "watch", size::MAIN, size::BETWEEN);
    let mut cells = vec![ring, time];
    cells.extend(k::comes("notch_pop/timer-less", counts, room, gap, || button(MINUS, msg(Act::Minutes(-1)))));
    cells.extend(k::comes("notch_pop/timer-more", counts, room, gap, || button(PLUS, msg(Act::Minutes(1)))));
    cells.extend(k::comes("notch_pop/timer-reset", t["fresh"] == false, room, gap, || {
        button(g::UNDO, run(&["timer", "reset"])).on_release().tooltip(tr("Reiniciar", "Reset"))
    }));
    let row = ui::row(cells).spacing(gap).on_scroll(|d| msg(Act::Minutes(if d == ScrollDir::Up { 1 } else { -1 })));
    p::card(PAD, size::BETWEEN, vec![tabs, row])
}
/// How much of the time is gone, around what starts and stops it.
fn dial(done: f32, hue: Color) -> Element<Msg> {
    let (track, steps) = (k::common(), (done.clamp(0.0, 1.0) * 2000.0).round() as u32);
    let round = ring_r();
    ui::canvas(draw::gen(("dial", steps, track, hue, round.to_bits())), move |w, h| draw_dial(w, h, (steps as f32 / 2000.0, round), track, hue))
}

/// Its corners: on glass a button is round.
fn ring_r() -> f32 {
    if crate::theme::is_glass() { RING / 2.0 } else { RING_R }
}

fn draw_dial(w: u32, h: u32, (done, round): (f32, f32), track: Color, hue: Color) -> Option<tiny_skia::Pixmap> {
    use tiny_skia::{LineCap, Paint, PathBuilder, Pixmap, Stroke, StrokeDash, Transform};
    const THICK: f32 = 4.0;
    // A corner of 90 degrees as a curve.
    const BEND: f32 = 0.552_28;
    let mut pm = Pixmap::new(w, h)?;
    let s = w.min(h) as f32 / RING;
    let (a, r) = (THICK / 2.0 * s, (round - THICK / 2.0) * s);
    let (x, y, b) = (w as f32 - a, h as f32 - a, r * (1.0 - BEND));
    // From the middle of the top, as a clock goes.
    let mut p = PathBuilder::new();
    p.move_to(w as f32 / 2.0, a);
    p.line_to(x - r, a);
    p.cubic_to(x - b, a, x, a + b, x, a + r);
    p.line_to(x, y - r);
    p.cubic_to(x, y - b, x - b, y, x - r, y);
    p.line_to(a + r, y);
    p.cubic_to(a + b, y, a, y - b, a, y - r);
    p.line_to(a, a + r);
    p.cubic_to(a, a + b, a + b, a, a + r, a);
    p.close();
    let path = p.finish()?;
    let long = 2.0 * (x - a + y - a) - 8.0 * r + std::f32::consts::TAU * r;
    let mut draw = |c: Color, dash: Option<StrokeDash>| {
        let mut paint = Paint { anti_alias: true, ..Paint::default() };
        paint.set_color_rgba8(c.r, c.g, c.b, c.a);
        let stroke = Stroke { width: THICK * s, line_cap: LineCap::Round, dash, ..Stroke::default() };
        pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    };
    draw(track, None);
    if done >= 1.0 {
        draw(hue, None);
    } else if done > 0.0 {
        draw(hue, StrokeDash::new(vec![long * done, long * 2.0], 0.0));
    }
    Some(pm)
}
const MINUS: &str = "\u{e32a}";
const PLUS: &str = "\u{e3d4}";

// ---------------------------------------------------------------- weather

/// The same sky as the bar's.
fn sky(v: &Value, is_day: bool, size: f32) -> Element<Msg> {
    super::sky::icon(v["code"].as_i64().unwrap_or(3), is_day, size)
}
fn weather(st: &State) -> Option<&Value> {
    Some(st.topic("weather")).filter(|w| w["temp"].is_i64())
}
fn degrees(v: &Value) -> String {
    v.as_i64().map(|t| format!("{t}°")).unwrap_or_else(|| "–".into())
}
/// The city's clock.
fn there(w: &Value, at: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(at.saturating_add(w["offset"].as_i64().unwrap_or(0)), 0).unwrap_or_default()
}
/// The days from today on: the cache may be from before midnight.
fn days(w: &Value, now: i64) -> &[Value] {
    let all = k::items(&w["days"]);
    &all[all.iter().take_while(|d| d["at"].as_i64().unwrap_or(0).saturating_add(86_400) <= now).count()..]
}

/// The part of the day or the night now: how much of it went by, whether it
/// is day, and the moments it goes from and to.
fn sun(days: &[Value], now: i64) -> Option<(f32, bool, i64, i64)> {
    let of = |i: usize| Some((days.get(i)?["sunrise"].as_i64()?, days[i]["sunset"].as_i64()?));
    let (rise, set) = of(0)?;
    let (day, from, to) = if now < rise {
        (false, set.saturating_sub(86_400), rise)
    } else if now < set {
        (true, rise, set)
    } else {
        (false, set, of(1).map_or(rise.saturating_add(86_400), |t| t.0))
    };
    let (gone, all) = (now.saturating_sub(from), to.saturating_sub(from));
    Some(((gone as f32 / all.max(1) as f32).clamp(0.0, 1.0), day, from, to))
}

const ARC: f32 = 104.0;

/// The way of the sun (or the moon) over the horizon.
fn arc(at: f32, is_day: bool) -> Element<Msg> {
    let (track, hue) = (p::dots(), if is_day { k::yellow() } else { bar::bare_tint() });
    let floor = k::line();
    // Redrawn when it moves a pixel or the theme changes.
    let step = (at * INNER) as u64;
    let gen = step << 33 | u64::from(is_day) << 32 | u64::from(u32::from_le_bytes([track.r, track.g, track.b, hue.b]));
    ui::canvas(gen, move |w, h| draw_arc(w, h, at, track, hue, floor)).with(|s| {
        s.width = Some(INNER);
        s.height = Some(ARC);
    })
}

fn draw_arc(w: u32, h: u32, at: f32, track: Color, hue: Color, floor: Color) -> Option<tiny_skia::Pixmap> {
    use tiny_skia::{
        FillRule, GradientStop, LineCap, LinearGradient, Paint, PathBuilder, Pixmap, Point, Shader, SpreadMode, Stroke, StrokeDash,
        Transform,
    };
    let mut pm = Pixmap::new(w, h)?;
    let s = w as f32 / INNER;
    let base = h as f32 - 10.0 * s;
    let (cx, rx, ry) = (w as f32 / 2.0, w as f32 / 2.0 - 26.0 * s, base - 14.0 * s);
    let point = |t: f32| {
        let a = std::f32::consts::PI * (1.0 - t);
        (cx + rx * a.cos(), base - ry * a.sin())
    };
    let way = |from: f32, to: f32| {
        let mut p = PathBuilder::new();
        for i in 0..=64 {
            let (x, y) = point(from + (to - from) * i as f32 / 64.0);
            if i == 0 { p.move_to(x, y) } else { p.line_to(x, y) }
        }
        p.finish()
    };
    let color = |c: Color, a: f32| tiny_skia::Color::from_rgba8(c.r, c.g, c.b, (a * f32::from(c.a)) as u8);
    let fill = |c: tiny_skia::Color| Paint { shader: Shader::SolidColor(c), anti_alias: true, ..Paint::default() };
    let no = Transform::identity();
    let stroke = Stroke { width: 2.5 * s, line_cap: LineCap::Round, dash: StrokeDash::new(vec![0.1, 7.0 * s], 0.0), ..Stroke::default() };
    // What is left of it, from its end: the dots stay where they are.
    if at < 0.99 {
        pm.stroke_path(&way(1.0, if at > 0.01 { at } else { 0.0 })?, &fill(color(track, 1.0)), &stroke, no, None);
    }
    let mut line = PathBuilder::new();
    line.move_to(s, base);
    line.line_to(w as f32 - s, base);
    let ground = Stroke { width: 2.0 * s, line_cap: LineCap::Round, ..Stroke::default() };
    pm.stroke_path(&line.finish()?, &fill(color(floor, 1.0)), &ground, no, None);
    let (x, y) = point(at);
    if at > 0.01 {
        // What it has gone, brighter towards where it is.
        let start = point(0.0);
        let shader = LinearGradient::new(
            Point::from_xy(start.0, start.1),
            Point::from_xy(x.max(start.0 + 1.0), y),
            vec![GradientStop::new(0.0, color(hue, 0.15)), GradientStop::new(1.0, color(hue, 1.0))],
            SpreadMode::Pad,
            no,
        )?;
        let paint = Paint { shader, anti_alias: true, ..Paint::default() };
        let solid = Stroke { width: 3.0 * s, line_cap: LineCap::Round, ..Stroke::default() };
        pm.stroke_path(&way(0.0, at)?, &paint, &solid, no, None);
    }
    for (r, a) in [(13.0, 0.18), (9.5, 0.3), (6.0, 1.0)] {
        pm.fill_path(&PathBuilder::from_circle(x, y, r * s)?, &fill(color(hue, a)), FillRule::Winding, no, None);
    }
    Some(pm)
}

fn weather_now(w: &Value, now: i64) -> Element<Msg> {
    let is_day = w["is_day"] != false;
    let center = ui::column(vec![
        sky(w, is_day, 30.0),
        k::label(degrees(&w["temp"]), 36.0, FontWeight::Bold).halign(Align::Center),
    ])
    .halign(Align::Center)
    .valign(Align::End)
    .with(|s| s.margin.bottom = 6.0);
    let mut rows = Vec::new();
    let small = |icon: Element<Msg>, text: String, first: bool| {
        let text = p::dimmed(k::label(text, size::SMALL, FontWeight::Bold)).valign(Align::Center);
        ui::row(if first { vec![icon, text] } else { vec![text, icon] }).spacing(4.0).valign(Align::Center)
    };
    let city = k::label(super::super::weather::city(w), size::NAME, FontWeight::Bold).valign(Align::Center).halign(Align::Center).expand(true);
    match sun(days(w, now), now) {
        Some((at, day, from, to)) => {
            rows.push(ui::overlay(vec![arc(at, day), center]).with(|s| s.height = Some(ARC)));
            // The sun beside the time it rises, the moon beside the other.
            let mark = |sun, at, first| small(super::sky::icon(0, sun, 17.0), clock(there(w, at), false), first);
            rows.push(ui::row(vec![mark(day, from, true), city, mark(!day, to, false)]).with(|s| s.height = Some(20.0)));
        }
        None => {
            rows.push(center.with(|s| s.height = Some(ARC - 20.0)));
            rows.push(ui::row(vec![city]).with(|s| s.height = Some(20.0)));
        }
    }
    let sky = p::dimmed(k::label(super::super::weather::description(w), size::NAME, FontWeight::Normal)).valign(Align::Center).expand(true);
    let feels = small(p::dimmed(k::glyph(THERMOMETER, 16.0)), degrees(&w["feels_like"]), true).tooltip(tr("Sensación térmica", "Feels like"));
    rows.push(ui::row(vec![sky, feels]).with(|s| s.height = Some(22.0)));
    // All of it asks for it again.
    let fill = |c| ui::Style { background: Some(c), ..ui::Style::new() };
    let e = p::card(size::CARD_AIR, 4.0, rows).hover(fill(p::row_over())).pressed(fill(k::pane()));
    let e = e.on_click(run(&["weather", "refresh"])).key("clock-weather");
    // It is asked for every 15 minutes: only what is old says of when it is.
    let age = chrono::Utc::now().timestamp() - w["updated"].as_i64().unwrap_or_default();
    if age > 30 * 60 { e.tooltip(super::super::weather::updated(w)) } else { e }
}
const THERMOMETER: &str = "\u{e5c6}";

/// Hours from the next one on: (all of them, the first shown).
fn hours(w: &Value, now: i64) -> &[Value] {
    let all = k::items(&w["hours"]);
    &all[all.iter().take_while(|h| h["at"].as_i64().unwrap_or(0) <= now).count()..]
}

fn hours_card(st: &State, w: &Value, now: i64) -> Element<Msg> {
    const AROUND: f32 = 4.0;
    let list = hours(w, now);
    // Each hour as wide as the next, and what is left at both ends.
    let room = ui::whole(COLUMN) - 2.0 * ui::whole(AROUND);
    let hour = ui::within(room / HOURS as f32);
    let end = ui::within((room - HOURS as f32 * hour) / 2.0);
    let first = (st.notch.pop_clock.hour as usize).min(list.len().saturating_sub(HOURS));
    // The wheel rolls them under the edges of the card.
    let at = tween::value(HOURS_GLIDE, first as f32, k::TURN_MS);
    let (skip, shown) = (at.floor() as usize, if at.fract() > 0.0 { HOURS + 1 } else { HOURS });
    let cells = list.iter().skip(skip).take(shown).map(|h| {
        let at = clock(there(w, h["at"].as_i64().unwrap_or(0)), true);
        ui::column(vec![
            p::dimmed(k::label(at, 13.0, FontWeight::Bold)).halign(Align::Center),
            sky(h, h["is_day"] != false, 24.0),
            k::label(degrees(&h["temp"]), size::NAME, FontWeight::Bold).halign(Align::Center),
        ])
        .spacing(size::GAP)
        .valign(Align::Center)
        .with(|s| s.width = Some(hour))
    });
    let gone = ui::whole(at.fract() * hour);
    let cells = ui::row(cells.collect()).with(|s| (s.margin.left, s.margin.right) = (end - gone, gone - hour));
    k::card(ui::overlay(vec![cells]).clipped(), 0.0)
        .with(|s| {
            s.height = Some(94.0);
            s.padding = Edges::vh(0.0, AROUND);
        })
        .on_scroll(|d| msg(Act::Hours(if d == ScrollDir::Up { -1 } else { 1 })))
}

fn days_card(w: &Value, now: i64) -> Element<Msg> {
    let list = days(w, now);
    let list = &list[..list.len().min(DAYS)];
    let low = list.iter().filter_map(|d| d["min"].as_f64()).fold(f64::MAX, f64::min);
    let high = list.iter().filter_map(|d| d["max"].as_f64()).fold(f64::MIN, f64::max);
    let rows = list.iter().enumerate().map(|(i, d)| {
        let date = there(w, d["at"].as_i64().unwrap_or(0)).date_naive();
        let name = if i == 0 { tr("Hoy", "Today").to_owned() } else { short_day(date) };
        // A day drawn with rain says how likely it is, however little.
        let wet = d["code"].as_i64().is_some_and(|c| (51..=99).contains(&c));
        let rain = d["rain"].as_i64().filter(|r| *r >= if wet { 1 } else { 20 }).map(|r| format!("{r}%")).unwrap_or_default();
        // A label at the end of a column this wide.
        let cell = |e: Element<Msg>, w: f32, at: Align| {
            ui::row(vec![e.halign(at).valign(Align::Center).expand(true)]).with(|s| s.width = Some(w))
        };
        ui::row(vec![
            // It takes what the others leave.
            k::label(name, size::NAME, FontWeight::Bold).valign(Align::Center).expand(true),
            sky(d, true, 20.0),
            cell(k::label(rain, size::SMALL, FontWeight::Bold).with(|s| s.color = Some(k::sky())), 38.0, Align::End),
            cell(p::dimmed(k::label(degrees(&d["min"]), size::NAME, FontWeight::Normal)), 32.0, Align::End),
            span_bar(d, low, high),
            cell(k::label(degrees(&d["max"]), size::NAME, FontWeight::Bold), 26.0, Align::End),
        ])
        .with(|s| s.height = Some(DAY_ROW))
    });
    // From one end of the card to the other, all as far apart.
    let mut all = Vec::new();
    for e in rows {
        if !all.is_empty() {
            all.push(ui::spacer());
        }
        all.push(e);
    }
    k::card(ui::column(all), 0.0).expand(true).with(|s| s.padding = Edges::vh(6.0, 14.0))
}

/// The day's temperatures within the week's.
fn span_bar(d: &Value, low: f64, high: f64) -> Element<Msg> {
    const WIDE: f32 = 90.0;
    let at = |v: &Value| ((v.as_f64().unwrap_or(low) - low) / (high - low).max(1.0)) as f32 * WIDE;
    let (a, b) = (at(&d["min"]), at(&d["max"]));
    let bar = |x: f32, w: f32, c: Color| {
        ui::row(vec![]).halign(Align::Start).valign(Align::Center).with(|s| {
            s.margin.left = x;
            s.width = Some(w);
            s.height = Some(5.0);
            s.radius = Radius::all(2.5);
            s.background = Some(c);
        })
    };
    ui::overlay(vec![bar(0.0, WIDE, k::common()), bar(a.min(WIDE - 8.0), (b - a).max(8.0), k::accent())]).with(|s| {
        s.width = Some(WIDE);
        s.margin = Edges::vh(0.0, 8.0);
    })
}

// ---------------------------------------------------------------- page

pub fn size(st: &State, _screen: Screen) -> (f32, f32) {
    let timer = [PAD, size::MAIN, size::BETWEEN, RING, PAD].map(ui::whole).iter().sum::<f32>();
    let (left, gap) = (calendar::wide(), ui::whole(size::GAP));
    let w = if weather(st).is_some() { left + gap + ui::whole(COLUMN) } else { left };
    (w, ui::whole(HEAD) + month_height(st) + timer + 2.0 * gap)
}

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    let column = |parts: Vec<Element<Msg>>, w: f32| ui::column(parts).spacing(size::GAP).with(|s| s.width = Some(w));
    let left = column(vec![now_card(), month(st), timer_card(st).expand(true)], calendar::wide());
    let Some(w) = weather(st) else { return left };
    let now = Utc::now().timestamp();
    let mut right = vec![weather_now(w, now)];
    if !hours(w, now).is_empty() {
        right.push(hours_card(st, w, now));
        right.push(days_card(w, now));
    }
    ui::row(vec![left, column(right, COLUMN)]).spacing(size::GAP)
}

/// Follow the events of the month on screen.
fn watch(st: &State) {
    let start = agenda::week_of(shown_month(st));
    agenda::watch(DAYS_GROUP, midnight(start), midnight(start + Duration::days(42)));
}

/// Months from one date to another.
fn months(from: NaiveDate, to: NaiveDate) -> i32 {
    (to.year() - from.year()) * 12 + to.month() as i32 - from.month() as i32
}

fn fresh(st: &State) -> Model {
    let mut m = Model::default();
    m.mode.put(vstr(st.topic("timer"), "mode"));
    m.time = span(vnum(st.topic("timer"), "left") as i64);
    m.list.put(&Local::now().date_naive().to_string());
    m
}

pub fn opened(st: &mut State) -> Vec<Msg> {
    st.notch.pop_clock = fresh(st);
    watch(st);
    Vec::new()
}

pub fn closed(_st: &mut State) -> Vec<Msg> {
    agenda::stop(DAYS_GROUP);
    Vec::new()
}

/// This many months later.
fn turn(st: &mut State, by: i32) {
    let month = &mut st.notch.pop_clock.month;
    month.turn(MONTHS_GLIDE, month.page() + by, by);
    watch(st);
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    let m = &mut st.notch.pop_clock;
    match act {
        Act::Month(by) => {
            turn(st, by);
            // Back to today: its events too.
            if st.notch.pop_clock.month.page() == 0 {
                st.notch.pop_clock.day = None;
                let day = selected(st).to_string();
                st.notch.pop_clock.list.put(&day);
            }
            Vec::new()
        }
        Act::Wheel(by) => if calendar::turns(&mut m.wheel) { update(st, Act::Month(by)) } else { Vec::new() },
        Act::Day(date) => {
            let today = Local::now().date_naive();
            m.day = Some(date).filter(|d| *d != today && m.day != Some(*d));
            // A day of the month beside.
            let by = months(calendar::first(today, m.month.page()), date);
            let day = selected(st).to_string();
            st.notch.pop_clock.list.put(&day);
            if by != 0 {
                turn(st, by);
            }
            Vec::new()
        }
        Act::Hours(by) => {
            let last = LAST_HOUR - HOURS as i64;
            m.hour = (m.hour + by).clamp(0, last);
            Vec::new()
        }
        Act::Minutes(by) => {
            let t = st.topic("timer");
            if t["fresh"] == false {
                return vec![run(&["timer", "add", &by.to_string()])];
            }
            let key = TIMERS.iter().find(|x| x.0 == vstr(t, "mode")).and_then(|x| x.2);
            let Some(key) = key else { return Vec::new() };
            let min = cfg::with(|s| s.get(key).as_int()).unwrap_or(1);
            let new = cfg::def(key).and_then(|d| d.coerce(Val::Int(stepped(min, by).max(1))));
            new.map(|v| Msg::Setting(key, v)).into_iter().collect()
        }
    }
}

/// None = not handled (Escape then closes).
pub fn key(st: &mut State, key: &KeyPress) -> Option<Vec<Msg>> {
    let act = match key {
        KeyPress::Left | KeyPress::PageUp => Act::Month(-1),
        KeyPress::Right | KeyPress::PageDown => Act::Month(1),
        KeyPress::Up => Act::Minutes(1),
        KeyPress::Down => Act::Minutes(-1),
        KeyPress::Char(c) if c == " " => return Some(vec![run(&["timer", "toggle"])]),
        _ => return None,
    };
    Some(update(st, act))
}

pub fn typed(_st: &mut State, _text: String) -> Vec<Msg> {
    Vec::new()
}

pub fn submit(_st: &mut State) -> Vec<Msg> {
    Vec::new()
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    let open = pop(st) == Some(Pop::Clock);
    match name {
        // It comes later than the popup and makes it grow.
        "weather" if open => vec![motion(Transition::fade().yielding())],
        "timer" => {
            let t = st.topic("timer");
            let (mode, time) = (vstr(t, "mode").to_owned(), span(vnum(t, "left") as i64));
            let m = &mut st.notch.pop_clock;
            let was = std::mem::replace(&mut m.time, time);
            if m.mode.now() != mode {
                m.was = was;
                m.mode.put(&mode);
            }
            Vec::new()
        }
        _ => Vec::new(),
    }
}

pub fn timer(_st: &mut State, _id: &'static str) -> Vec<Msg> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn months_from_the_current_one() {
        let d = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        assert_eq!(months(d(2026, 12, 23), d(2027, 2, 1)), 2);
        assert_eq!(months(d(2027, 1, 1), d(2025, 12, 31)), -13);
    }

    #[test]
    fn minutes_step_by_one_and_by_five() {
        let up: Vec<i64> = [1, 4, 5, 7, 25].iter().map(|m| stepped(*m, 1)).collect();
        assert_eq!(up, [2, 5, 10, 10, 30]);
        let down: Vec<i64> = [2, 5, 7, 10, 25].iter().map(|m| stepped(*m, -1)).collect();
        assert_eq!(down, [1, 4, 5, 5, 20]);
        assert_eq!((span(59), span(3723)), ("00:59".into(), "1:02:03".into()));
    }

    #[test]
    fn day_and_night_go_along_the_arc() {
        let day = |at: i64| json!({"at": at, "sunrise": at + 25_000, "sunset": at + 65_000});
        let days = [day(0), day(86_400)];
        assert_eq!(sun(&days, 45_000), Some((0.5, true, 25_000, 65_000)));
        let (at, is_day, from, to) = sun(&days, 70_000).unwrap();
        assert!(at > 0.0 && at < 0.2 && !is_day);
        assert_eq!((from, to), (65_000, 111_400));
        assert_eq!(sun(&days, 1000).unwrap().2, 65_000 - 86_400);
        assert_eq!(sun(&[], 0), None);
        // Hours no day has.
        for (rise, set, now) in [(i64::MIN, 0, 5), (0, i64::MIN, -5), (i64::MAX, i64::MIN, 5), (i64::MAX, i64::MAX, i64::MAX), (5, i64::MIN, i64::MAX)] {
            let (at, ..) = sun(&[json!({"sunrise": rise, "sunset": set})], now).unwrap();
            assert!((0.0..=1.0).contains(&at), "{rise} {set} {now}: {at}");
        }
        // Yesterday's row of an old cache is skipped.
        assert_eq!(super::days(&json!({"days": days}), 90_000).len(), 1);
    }

    #[test]
    fn events_of_a_day() {
        let mut st = super::super::super::ShellApp::new().st;
        let day = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        let at = midnight(day);
        let e = |a: i64, b: i64| json!({"title": "x", "from": at + a, "to": at + b});
        // Yesterday's, all day, at nine, of no length, and tomorrow's.
        st.topics.insert("agenda", json!([e(-86_400, 0), e(0, 86_400), e(32_400, 36_000), e(40_000, 40_000), e(86_400, 90_000)]));
        assert_eq!(events(&st, day).len(), 3);
    }

    /// What it says it takes is what it takes, with and without the weather and
    /// the events of a day, on any screen; and a day is a target.
    #[test]
    fn it_is_as_big_as_what_it_has() {
        use crate::ui::scale::{viewing, Scale};
        let screen = Screen { width: 1920, height: 1200 };
        for scale in [1.0, 1.25, 4.0 / 3.0, 1.5, 1.6, 5.0 / 3.0] {
            viewing(Scale::output(scale), || {
                ui::tween::forget("notch_pop");
                let mut app = super::super::super::ShellApp::new();
                super::super::pop_shots::sample(&mut app);
                let st = &mut app.st;
                st.notch.pop_clock = fresh(st);
                for full in [true, false] {
                    if !full {
                        st.topics.remove("weather");
                        st.topics.remove("agenda");
                        ui::tween::forget("notch_pop");
                    }
                    let (w, h) = size(st, screen);
                    let e = view(st, screen);
                    let own = ui::size_of(&e, 4096.0, 4096.0);
                    assert!((own.0 - w).abs() < 0.5 && own.1 <= h + 0.5 && own.1 > h - 2.0, "{own:?} in {w}x{h} at {scale:.2}");
                    // The days are whole, and as far from each other as cells of one box.
                    let today = Local::now().date_naive();
                    let start = agenda::week_of(calendar::first(today, 0));
                    let at = |n: i64| ui::locate(&e, w, h, &format!("clock-{}", start + Duration::days(n))).unwrap();
                    let (a, b, below) = (at(0), at(1), at(7));
                    let px = |v: f32| (v * scale).round();
                    assert_eq!((px(a.2), px(a.3)), (px(size::LEAST), px(size::LEAST)), "at {scale:.2}");
                    assert_eq!((px(b.0 - a.0 - a.2), px(below.1 - a.1 - a.3)), (px(size::SEAM), px(size::SEAM)), "at {scale:.2}");
                }
            });
        }
    }

    /// What is gone of the time goes around from the top, as a clock.
    #[test]
    fn the_dial_goes_around() {
        let (track, hue) = (Color::rgb(0, 0, 255), Color::rgb(255, 0, 0));
        let red = |done: f32, x: f32, y: f32| {
            let pm = draw_dial(116, 116, (done, RING_R), track, hue).unwrap();
            let p = pm.pixel((x * 115.0) as u32, (y * 115.0) as u32).unwrap();
            p.red() > p.blue()
        };
        let sides = |done: f32| [red(done, 0.6, 0.02), red(done, 0.98, 0.5), red(done, 0.5, 0.98), red(done, 0.02, 0.5), red(done, 0.42, 0.02)];
        assert_eq!(sides(0.0), [false; 5]);
        assert_eq!(sides(0.3), [true, true, false, false, false]);
        assert_eq!(sides(0.6), [true, true, true, false, false]);
        assert_eq!(sides(0.9), [true, true, true, true, false]);
        assert_eq!(sides(1.0), [true; 5]);
    }
}
