//! Battery: charge, time left and power profile.

use super::super::rog::short_profile;
use super::super::{Msg, State};
use super::hold::Hold;
use super::kit::{self as k, ic};
use super::pieces::{self as p, size, Cell, Is, Level, Over, Track};
use super::{bar, rog, Act as Notch, Page};
use crate::services::rog::CHARGE_LIMITS;
use crate::services::{power::profile_label, sys};
use crate::settings::tr;
use crate::ui::{self, tween, Align, Edges, Element, FontWeight, KeyPress, Pointer, PointerPhase, Radius, Screen, ScrollDir};

const WIDTH: f32 = 258.0;
const STATUS: f32 = 60.0;

/// The limit of the charge: a percent of it is a percent of the track, and it
/// only stops at the ones the firmware honors.
const LIMIT: Track = Track::new().reads(p::READS);
const LIMIT_GLIDE: &str = "notch_pop/limit";
/// Some time after, what asusd says counts even if it said nothing new.
const SETTLE: &str = "notch/pop_battery/settle";
const SETTLE_MS: u64 = 2300;

#[derive(Default)]
pub struct Model {
    /// The profile just picked, until the daemon says it.
    picked: Option<String>,
    /// The limit under the pointer, until asusd says it.
    limit: Hold,
}

#[derive(Clone, Debug)]
pub enum Act {
    Profile(String),
    /// The pointer on the limit of the charge.
    Limit(Pointer),
}

pub fn size(st: &State, _screen: Screen) -> (f32, f32) {
    let (least, gap) = (ui::whole(size::MAIN), ui::whole(size::BETWEEN));
    let rows = usize::from(!facts(st).is_empty() || rog::available(st)) + usize::from(limit(st).is_some()) + usize::from(!profiles(st).0.is_empty());
    (WIDTH, ui::whole(STATUS) + rows as f32 * (least + gap))
}

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    let mut rows = vec![status(st)];
    let line = |parts: Vec<Element<Msg>>| ui::row(parts).spacing(size::BETWEEN).with(|s| s.height = Some(size::MAIN));
    // By itself it has the corners of a card.
    let alone = |e: Element<Msg>| e.with(|s| s.radius = Radius::all(size::CARD_R));
    let mut row = tiles(st);
    if rog::available(st) {
        let e = p::button(Over::Window, Is::Plain, ic::ROG, Msg::Notch(Notch::Open(Page::Rog)));
        row.push(alone(e).tooltip("ROG Control Center").key("battery-rog"));
    }
    if !row.is_empty() {
        rows.push(line(row));
    }
    if let Some(level) = charge_limit(st) {
        let once = p::button(Over::Window, Is::Plain, ic::CHARGE_FULL, run(&["full-charge"]));
        rows.push(line(vec![level.expand(true), alone(once).tooltip(tr("Carga completa una vez", "Charge to full once")).key("battery-full")]));
    }
    let (list, now) = profiles(st);
    if !list.is_empty() {
        let at = list.iter().position(|p| p.id == now);
        let cell = |p: Profile| Cell { key: format!("profile-{}", p.id), icon: Some(p.icon), name: p.name.clone(), msg: pick(p) };
        // On glass they are the segments of the rest of the menus, and not some tabs.
        let over = if crate::theme::is_glass() { Over::Card } else { Over::Window };
        rows.push(p::cells(over, "notch_pop/profile", at, false, list.into_iter().map(cell).collect()));
    }
    ui::column(rows).spacing(size::BETWEEN)
}

/// What the battery tells of itself, each on its own card; the first takes the
/// room there is.
fn tiles(st: &State) -> Vec<Element<Msg>> {
    let facts = facts(st);
    let of = |letters: f32| -> Vec<Element<Msg>> {
        let tile = |(icon, value, tip): &(&'static str, String, &'static str)| {
            let mut parts = vec![p::dimmed(k::glyph(icon, k::ICON))];
            // Another percent is right under it: the limit of the charge.
            let says = *icon == ic::BATTERY_HEALTH;
            if says {
                parts.push(k::label(*tip, letters, FontWeight::Normal).valign(Align::Center));
            }
            parts.push(k::label(value, letters, FontWeight::Bold).valign(Align::Center));
            let tile = ui::row(parts).spacing(size::BETWEEN).with(|s| {
                s.fill(k::well());
                s.radius = Radius::all(size::CARD_R);
                s.padding = Edges::vh(0.0, 9.0);
            });
            if says { tile } else { tile.tooltip(*tip) }
        };
        facts.iter().map(tile).collect()
    };
    // A full battery and a long word need smaller letters than the rest.
    let taken = if rog::available(st) { ui::whole(size::MAIN) + ui::whole(size::BETWEEN) } else { 0.0 };
    let room = WIDTH - taken - facts.len().saturating_sub(1) as f32 * ui::whole(size::BETWEEN);
    let all = of(size::NAME);
    let wide: f32 = all.iter().map(|e| ui::width_of(e, WIDTH, size::MAIN)).sum();
    let all = if wide <= room { all } else { of(size::SMALL) };
    all.into_iter().enumerate().map(|(i, e)| e.expand(i == 0)).collect()
}

fn run(words: &[&str]) -> Msg {
    Msg::Run(std::iter::once("rog").chain(words.iter().copied()).map(str::to_owned).collect())
}

// ---------------------------------------------------------------- the limit

/// The limit asusd has, None: it cannot be set.
fn limit(st: &State) -> Option<i64> {
    st.topic("rog")["charge_limit"].as_i64()
}
fn share(percent: i64) -> f32 {
    (percent as f32 / 100.0).clamp(0.0, 1.0)
}
/// The nearest one the firmware honors.
fn stop(v: f32) -> i64 {
    let far = |n: i64| (share(n) - v).abs();
    CHARGE_LIMITS.into_iter().min_by(|a, b| far(*a).total_cmp(&far(*b))).unwrap_or(100)
}

fn charge_limit(st: &State) -> Option<Element<Msg>> {
    let now = share(limit(st)?);
    let hold = &st.notch.pop_battery.limit;
    let aim = hold.aim(now, false);
    let v = hold.shown(LIMIT_GLIDE, aim);
    let says = hold.held.map_or_else(|| limit(st).unwrap_or(100), stop);
    let icon = p::level_icon(ic::CHARGE_LIMIT).tooltip(tr("Límite de carga", "Charge limit"));
    let level = Level {
        over: Over::Window,
        icon: Some(icon),
        value: Some(v),
        look: hold.eyes(LIMIT_GLIDE, aim - v),
        says: &format!("{says}%"),
        id: LIMIT_GLIDE,
        ..Level::new(LIMIT)
    };
    Some(p::level(level).key("rog-charge-limit").on_pointer(|p| Msg::Notch(Notch::PopBattery(Act::Limit(p)))))
}

/// What is under the pointer is what it sets, in the steps there are; let go,
/// the ghost goes to the one it set.
fn slide(st: &mut State, p: Pointer) -> Vec<Msg> {
    let Some(now) = limit(st) else { return Vec::new() };
    let at = LIMIT.at(&p);
    let hold = &mut st.notch.pop_battery.limit;
    let aim = hold.aim(share(now), false);
    let to = match (p.phase, hold.grab) {
        (PointerPhase::Down, _) if p.button == 1 => {
            let seen = tween::shown(LIMIT_GLIDE).unwrap_or(aim);
            hold.down(at.value, (seen, aim), at.on_head || at.on_ghost(seen))
        }
        (PointerPhase::Move, true) => hold.moved(at.value),
        (PointerPhase::Up, true) => {
            hold.up();
            hold.held = hold.held.map(|v| share(stop(v)));
            return vec![Msg::Arm(SETTLE, SETTLE_MS)];
        }
        (PointerPhase::Scroll(dir), false) => {
            let i = CHARGE_LIMITS.iter().position(|n| *n == stop(aim)).unwrap_or(0);
            let to = if dir == ScrollDir::Up { i + 1 } else { i.saturating_sub(1) };
            CHARGE_LIMITS.get(to).map(|n| share(*n))
        }
        _ => None,
    };
    let Some(v) = to.map(|v| v.clamp(share(CHARGE_LIMITS[0]), 1.0)) else { return Vec::new() };
    hold.put(v, aim);
    // Where it already is there is nothing to say, unless it was told otherwise.
    let due = Some(stop(v)).filter(|n| hold.sent.is_some() || *n != now);
    let told = hold.tell(due).map(|n| Msg::Notch(Notch::Rog(rog::Act::Set(rog::LIMIT, n))));
    std::iter::once(Msg::Arm(SETTLE, SETTLE_MS)).chain(told).collect()
}

// ---------------------------------------------------------------- the charge

/// The charge, what it is doing and for how long.
fn status(st: &State) -> Element<Msg> {
    let b = &st.topic("sys")["battery"];
    let percent = k::vnum(b, "percent");
    let state = k::vstr(b, "status");
    let charging = state == "Charging";
    let color = match percent {
        _ if percent < 20.0 && !charging => k::red(),
        _ if percent < 35.0 => k::pink(),
        _ if charging => k::green(),
        _ => bar::bare_tint(),
    };
    let icon = match percent {
        _ if charging => CHARGING,
        p if p < 10.0 => EMPTY,
        p if p < 35.0 => LOW,
        p if p < 65.0 => MEDIUM,
        p if p < 90.0 => HIGH,
        _ => FULL,
    };
    let title = match state {
        "Charging" => tr("Cargando", "Charging"),
        "Discharging" => tr("Descargando", "Discharging"),
        "Full" => tr("Llena", "Full"),
        _ => tr("Conectada", "Plugged in"),
    };
    let mut lines = vec![k::label(title, size::NAME, FontWeight::Bold)];
    if let Some(s) = b["seconds_remaining"].as_u64().filter(|s| *s >= 60) {
        let t = duration(s);
        let line = crate::i18n::with(if charging { tr("Llena en {}", "Full in {}") } else { tr("Quedan {}", "{} left") }, &t);
        lines.push(p::dimmed(k::label(line, size::SMALL, FontWeight::Normal)));
    }
    ui::row(vec![
        k::glyph(icon, 26.0).with(|s| s.color = Some(color)),
        ui::column(lines).spacing(1.0).valign(Align::Center).expand(true),
        k::label(format!("{percent:.0}%"), k::TITLE, FontWeight::Bold).valign(Align::Center).with(|s| s.color = Some(color)),
    ])
    .spacing(12.0)
    .with(|s| {
        s.height = Some(STATUS);
        s.padding = Edges::vh(0.0, 14.0);
        s.fill(k::well());
        s.radius = Radius::all(size::CARD_R);
    })
}
const CHARGING: &str = "\u{e0bc}";
const EMPTY: &str = "\u{e7c6}";
const LOW: &str = "\u{e7be}";
const MEDIUM: &str = "\u{e7c0}";
const HIGH: &str = "\u{e7c2}";
const FULL: &str = "\u{e7c4}";
const LIGHTNING: &str = "\u{e2de}";

/// `38m`, `2h 05m`.
fn duration(secs: u64) -> String {
    let m = secs / 60;
    match m / 60 {
        0 => format!("{m}m"),
        h => format!("{h}h {:02}m", m % 60),
    }
}

/// Watts and health, when the battery tells them: (icon, value, name).
fn facts(st: &State) -> Vec<(&'static str, String, &'static str)> {
    let b = &st.topic("sys")["battery"];
    let mut out = Vec::new();
    if let Some(w) = b["watts"].as_f64() {
        out.push((LIGHTNING, format!("{w:.1} W"), tr("Consumo", "Power")));
    }
    if let Some(h) = b["health"].as_f64() {
        out.push((ic::BATTERY_HEALTH, format!("{h:.0}%"), tr("Salud", "Health")));
    }
    out
}

pub struct Profile {
    pub id: String,
    pub icon: &'static str,
    pub name: String,
    run: Vec<String>,
}

/// The dial of one of asusd's profiles.
pub fn profile_icon(id: u64) -> &'static str {
    match id {
        2 => ic::PROFILE_QUIET,
        1 => ic::PROFILE_FAST,
        _ => ic::PROFILE_BALANCED,
    }
}

/// The profiles from quiet to fast and the current one: asusd's, else
/// power-profiles-daemon's.
pub fn profiles(st: &State) -> (Vec<Profile>, String) {
    let words = |w: &[&str]| w.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    let rog = st.topic("rog");
    let power = st.topic("power");
    let (list, now): (Vec<Profile>, String) = if k::vbool(rog, "available") {
        let has = |id: u64| k::items(&rog["profiles"]).iter().any(|p| p["id"] == id);
        let list = [2, 0, 1].into_iter().filter(|id| has(*id)).map(|id| Profile {
            id: id.to_string(),
            icon: profile_icon(id),
            name: short_profile(id),
            run: words(&["rog", "profile", &id.to_string()]),
        });
        (list.collect(), rog["profile"].to_string())
    } else {
        let list = k::items(&power["profiles"]).iter().filter_map(|p| p.as_str()).filter_map(|id| {
            let icon = match id {
                "power-saver" => ic::PROFILE_QUIET,
                "balanced" => ic::PROFILE_BALANCED,
                "performance" => ic::PROFILE_FAST,
                _ => return None,
            };
            Some(Profile { id: id.into(), icon, name: profile_label(id).into(), run: words(&["power", "profile", id]) })
        });
        (list.collect(), k::vstr(power, "profile").to_owned())
    };
    (list, st.notch.pop_battery.picked.clone().unwrap_or(now))
}

pub fn pick(p: Profile) -> Msg {
    Msg::Many(vec![Msg::Notch(Notch::PopBattery(Act::Profile(p.id))), Msg::Run(p.run)])
}

pub fn opened(st: &mut State) -> Vec<Msg> {
    st.notch.pop_battery = Model::default();
    sys::watch(sys::BATTERY, true);
    Vec::new()
}

/// Nothing stays grabbed.
pub fn closed(st: &mut State) -> Vec<Msg> {
    st.notch.pop_battery.limit = Hold::default();
    sys::watch(sys::BATTERY, false);
    Vec::new()
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    match act {
        Act::Profile(id) => st.notch.pop_battery.picked = Some(id),
        Act::Limit(p) => return slide(st, p),
    }
    Vec::new()
}

pub fn timer(st: &mut State, _id: &'static str) -> Vec<Msg> {
    st.notch.pop_battery.limit.settle();
    Vec::new()
}

/// None = not handled (Escape then closes).
pub fn key(_st: &mut State, _key: &KeyPress) -> Option<Vec<Msg>> {
    None
}

pub fn typed(_st: &mut State, _text: String) -> Vec<Msg> {
    Vec::new()
}

pub fn submit(_st: &mut State) -> Vec<Msg> {
    Vec::new()
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    if matches!(name, "rog" | "power") {
        st.notch.pop_battery.picked = None;
    }
    if name == "rog" {
        let now = limit(st).map(share);
        let hold = &mut st.notch.pop_battery.limit;
        hold.confirm(now, false, hold.sent);
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn profiles_come_from_the_daemon_that_is_there() {
        let mut app = super::super::super::ShellApp::new();
        assert!(profiles(&app.st).0.is_empty());
        app.st.topics.insert("power", json!({"available": true, "profile": "balanced", "profiles": ["power-saver", "balanced", "performance"]}));
        let (list, now) = profiles(&app.st);
        assert_eq!((list.len(), now.as_str()), (3, "balanced"));
        assert_eq!(list[0].run, ["power", "profile", "power-saver"]);
        app.st.topics.insert("rog", json!({"available": true, "profile": 2, "profiles": [{"id": 0}, {"id": 1}, {"id": 2}]}));
        let (list, now) = profiles(&app.st);
        assert_eq!(list.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["2", "0", "1"]);
        assert_eq!(now, "2");
        assert_eq!(list[2].run, ["rog", "profile", "1"]);
    }

    #[test]
    fn durations() {
        assert_eq!((duration(2280), duration(7500)), ("38m".into(), "2h 05m".into()));
    }

    use crate::ui::scale::{viewing, Scale};
    const SCREEN: Screen = Screen { width: 1920, height: 1200 };

    fn laptop() -> super::super::super::ShellApp {
        tween::forget("notch_pop");
        let mut app = super::super::super::ShellApp::new();
        super::super::pop_shots::laptop(&mut app);
        app
    }

    /// What it says it takes is what it takes, with all it can have and with
    /// nothing, on any screen.
    #[test]
    fn it_is_as_tall_as_what_it_has() {
        for scale in [1.0, 1.25, 4.0 / 3.0, 1.6] {
            viewing(Scale::output(scale), || {
                let mut app = laptop();
                let fits = |st: &State| {
                    let (w, h) = size(st, SCREEN);
                    let own = ui::size_of(&view(st, SCREEN), w, 4096.0).1;
                    assert!((own - h).abs() < 0.5, "{own} in {h} at {scale:.2}");
                    h
                };
                let all = fits(&app.st);
                app.st.topics.remove("rog");
                let less = fits(&app.st);
                app.st.topics.insert("sys", json!({"battery": {"percent": 50}}));
                assert!(all > less && less > fits(&app.st));
            });
        }
    }

    /// The limit goes with the pointer and stops where the firmware does: it
    /// is told once, and let go it stays there until asusd says so.
    #[test]
    fn the_limit_is_dragged_from_stop_to_stop() {
        const WIDE: f32 = 204.0;
        let mut app = laptop();
        let st = &mut app.st;
        assert_eq!(limit(st), Some(80));
        let at = |phase, x: f32| Pointer { phase, x, y: 20.0, w: WIDE, h: size::MAIN, button: 1, mods: 0 };
        // Where a value is on it, whatever face it has.
        let x_of = |v: f32| (0..=(WIDE as i32 * 4)).map(|x| x as f32 / 4.0).min_by(|a, b| {
            let far = |x: f32| (LIMIT.at(&at(PointerPhase::Move, x)).value - v).abs();
            far(*a).total_cmp(&far(*b))
        }).unwrap();
        let told = |out: &[Msg]| out.iter().filter_map(|m| match m {
            Msg::Notch(Notch::Rog(rog::Act::Set(rog::LIMIT, n))) => Some(*n),
            _ => None,
        }).collect::<Vec<_>>();
        // By its ghost, or its glyph, nothing moves.
        for x in [x_of(0.8), 20.0] {
            assert!(slide(st, at(PointerPhase::Down, x)).is_empty());
            slide(st, at(PointerPhase::Up, x));
            assert_eq!(st.notch.pop_battery.limit.held, None);
        }
        let mut out = slide(st, at(PointerPhase::Down, x_of(0.8)));
        for v in [0.84, 0.88, 0.93, 0.97, 1.0] {
            out.extend(slide(st, at(PointerPhase::Move, x_of(v))));
        }
        assert_eq!(told(&out), [100]);
        // Between two of them it goes to the nearest when it is let go.
        out = slide(st, at(PointerPhase::Move, x_of(0.68)));
        assert_eq!(told(&out), [60]);
        slide(st, at(PointerPhase::Up, x_of(0.68)));
        assert_eq!(st.notch.pop_battery.limit.held, Some(0.6));
        // An old answer does not take it back; the right one lets it go.
        topic(st, "rog");
        assert_eq!(st.notch.pop_battery.limit.held, Some(0.6));
        st.topics.get_mut("rog").unwrap()["charge_limit"] = json!(60);
        topic(st, "rog");
        assert_eq!(st.notch.pop_battery.limit.held, None);
        // The wheel, and the arrows of the keyboard: one stop, and no further.
        let wheel = |st: &mut State, d| told(&slide(st, at(PointerPhase::Scroll(d), 0.0)));
        assert_eq!((wheel(st, ScrollDir::Up), wheel(st, ScrollDir::Up), wheel(st, ScrollDir::Up)), (vec![80], vec![100], vec![]));
        // asusd never said a word: what it has is the truth.
        timer(st, SETTLE);
        assert_eq!(st.notch.pop_battery.limit.held, None);
        assert!(wheel(st, ScrollDir::Down).is_empty());
    }
}
