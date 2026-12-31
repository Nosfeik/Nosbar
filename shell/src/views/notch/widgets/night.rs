//! The night light in the place of the notifications: when, and how warm.

use super::super::kit as k;
use super::super::pieces::{self as p, size, Is, Over};
use super::{act, back, leaf, section, Act, State};
use crate::settings::{self as cfg, tr, Val};
use crate::ui::{self, tween, Align, Element, FontWeight, Nav, Pointer, PointerPhase, ScrollDir};
use crate::views::Msg;

const TEMP: (f32, f32) = (2500.0, 6500.0);
const SUN_HORIZON: &str = "\u{e5b6}";
const DAY: i64 = 1440;
const HALF: i64 = 30;

fn minutes(key: &'static str, or: i64) -> i64 {
    cfg::with(|s| s.get(key).as_int()).unwrap_or(or).clamp(0, DAY - 1)
}

/// The next half hour, around midnight.
fn step(now: i64, by: i64) -> i64 {
    let to = if by > 0 { now.div_euclid(HALF) + 1 } else { (now + HALF - 1).div_euclid(HALF) - 1 };
    (to * HALF).rem_euclid(DAY)
}

fn hhmm(m: i64) -> String {
    crate::settings::day_time((m / 60) as u32, (m % 60) as u32)
}

fn mode(value: &'static str, icon: &'static str, text: &str) -> p::Cell {
    let msg = Msg::Setting("display.night_light", Val::Str(value.into()));
    p::Cell { key: format!("widgets-night-{value}"), icon: Some(icon), name: text.into(), msg }
}

/// The sun is one more place to take it by, and it says how many kelvins.
const WARMTH: p::Track = p::Track::new().reads(52.0);

/// How warm it is in the settings, in kelvins.
fn temp() -> f32 {
    cfg::with(|s| s.get("display.night_temp").as_float()).unwrap_or(4000.0) as f32
}
fn warm(to: f32) -> Vec<Msg> {
    let to = ((to / STEP).round() * STEP).clamp(TEMP.0, TEMP.1);
    if to == temp() { Vec::new() } else { vec![Msg::Setting("display.night_temp", Val::Float(f64::from(to)))] }
}
const STEP: f32 = 100.0;

/// The pointer over the level of the warmth: to the right, warmer.
pub fn pointer(st: &mut State, p: Pointer) -> Vec<Msg> {
    let grab = &mut st.notch.widgets.warming;
    let to = TEMP.1 - WARMTH.at(&p).value * (TEMP.1 - TEMP.0);
    match p.phase {
        PointerPhase::Down if p.button == 1 => {
            *grab = true;
            warm(to)
        }
        PointerPhase::Move if *grab => warm(to),
        PointerPhase::Up => {
            *grab = false;
            Vec::new()
        }
        PointerPhase::Scroll(dir) => warm(temp() + if dir == ScrollDir::Up { -STEP } else { STEP }),
        _ => Vec::new(),
    }
}

/// An hour with a button on each side.
fn hour(icon: &str, tip: &str, key: &'static str, now: i64) -> Element<Msg> {
    let side = |g: &str, by: i64| p::button(Over::Card, Is::Plain, g, Msg::Setting(key, Val::Int(step(now, by)))).valign(Align::Center);
    let time = k::label(hhmm(now), size::COUNT, FontWeight::Bold).halign(Align::Center).valign(Align::Center).expand(true);
    let stepper = ui::row(vec![side(k::g::MINUS, -1), time, side(k::g::PLUS, 1)]).expand(true).key(key).nav(Nav::Step);
    ui::row(vec![k::glyph(icon, size::TILE_ICON).tooltip(tip).with(|s| s.color = Some(p::dim())), stepper])
        .spacing(size::AIR)
        .with(|s| (s.height, s.padding.left) = (Some(size::MAIN), size::ENDS))
        .on_scroll(move |d| Msg::Setting(key, Val::Int(step(now, if d == ScrollDir::Up { 1 } else { -1 }))))
}

pub fn view(st: &State) -> Element<Msg> {
    let now = super::quick::night_mode();
    let mut modes = vec![
        mode("off", k::g::SUN, tr("Apagada", "Off")),
        mode("on", k::g::MOON, tr("Encendida", "On")),
        mode("schedule", k::g::CLOCK, tr("Horario", "Schedule")),
    ];
    // Where somebody knows where the sun is; elsewhere the hours are given.
    if crate::services::gnome::offers("luz.poner") {
        modes.push(mode("auto", SUN_HORIZON, tr("Con el sol", "Sunset")));
    }
    let on = ["off", "on", "schedule", "auto"].iter().position(|m| *m == now);
    let modes = p::cells(Over::Card, "notch/night/mode", on, true, modes);
    let to = (TEMP.1 - temp()) / (TEMP.1 - TEMP.0);
    const GLIDE: &str = "notch/night/warm";
    let v = if st.notch.widgets.warming { tween::follow(GLIDE, to, 120) } else { tween::value(GLIDE, to, k::MS) };
    let warmth = p::level(p::Level { icon: Some(p::level_icon(k::g::THERMOMETER)), value: Some(v), says: &format!("{:.0} K", temp()), ..p::Level::new(WARMTH) })
        .key("widgets-night-temp")
        .tooltip(tr("Temperatura", "Temperature"))
        .on_pointer(|p| act(Act::Warm(p)));
    let mut rows = vec![modes, warmth];
    let hours = k::lit("notch/night/hours", now == "schedule");
    if hours > 0.0 {
        let (from, to) = (minutes("display.night_start", 1200), minutes("display.night_end", 420));
        let both = ui::row(vec![
            hour(k::g::MOON, tr("Empieza", "Starts"), "display.night_start", from),
            hour(k::g::SUN, tr("Termina", "Ends"), "display.night_end", to),
        ]);
        rows.push(both.spacing(size::BETWEEN).homogeneous(true).with(|s| s.opacity = hours));
    }
    let gear = p::button(Over::Card, Is::Plain, k::ic::SETTINGS, Msg::Many(section("display"))).tooltip(tr("Ajustes", "Settings"));
    leaf(back(tr("Luz nocturna", "Night light"), vec![gear]), ui::column(rows).spacing(size::BETWEEN))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hours_go_by_halves_around_midnight() {
        assert_eq!(step(1200, 1), 1230);
        assert_eq!(step(1200, -1), 1170);
        assert_eq!(step(1410, 1), 0);
        assert_eq!(step(0, -1), 1410);
        // From an odd minute, to the closest half on that side.
        assert_eq!(step(1210, 1), 1230);
        assert_eq!(step(1210, -1), 1200);
        assert_eq!(hhmm(425), "07:05");
    }
}
