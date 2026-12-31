//! Brightness, volume and microphone, a slider each (`pieces::level`). Drag it
//! or press anywhere, the wheel in steps of 5, and the icon mutes, a button of
//! its own; the sun does nothing by itself, so it is dragged with the rest. The
//! player's own volume, with its outputs, goes through here too.
//!
//! What is on screen follows the pointer, and glides to what comes from
//! anywhere else. The services get the value in turns (`Msg::Latest`), and
//! what they say back doesn't count until it is let go (`hold.rs`).

use super::super::hold::{percent, stepped, Hold};
use super::super::kit as k;
use super::super::pieces::{self as p, size, Track};
use super::super::Pop;
use super::{act, player, section, Act, State};
use crate::ui::tween;
use crate::ui::{self, Align, Element, FontWeight, Pointer, PointerPhase, ScrollDir};
use crate::views::Msg;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Level {
    Light,
    Volume,
    Mic,
    Player,
}

const ALL: [Level; 4] = [Level::Light, Level::Volume, Level::Mic, Level::Player];

/// Between two commands while a value moves.
const EVERY_MS: u64 = 40;
/// The same for the backlight on GNOME, which is only a message: the steps of
/// the screen can be seen.
const LIGHT_MS: u64 = 16;
/// How long the value waits for the service to say the same.
const SETTLE_MS: u64 = 900;
const SEND: &str = "notch/widgets/send";
const SETTLE: &str = "notch/widgets/settle";

#[derive(Default)]
pub struct Model {
    all: [Hold; 4],
    /// `SEND` is armed.
    waiting: bool,
}

impl Model {
    fn of(&mut self, l: Level) -> &mut Hold {
        &mut self.all[l as usize]
    }
}

/// Its icon silences it: a button.
fn mutes(l: Level) -> bool {
    matches!(l, Level::Volume | Level::Mic)
}
fn track(l: Level) -> Track {
    if mutes(l) { Track::button() } else { Track::new() }.reads(34.0)
}

/// What the service says, 0..=1. None = the machine has none.
fn now(st: &State, l: Level) -> Option<f32> {
    let v = match l {
        Level::Light => st.topic("brightness")["level"].as_f64(),
        Level::Volume => st.topic("volume")["level"].as_f64(),
        Level::Mic => st.topic("volume")["mute"]["level"].as_f64(),
        Level::Player => {
            let p = player::now(st)?;
            p["volumeWritable"].as_bool().filter(|w| *w).and(p["volume"].as_f64())
        }
    }?;
    Some((v as f32 / 100.0).clamp(0.0, 1.0))
}

pub fn muted(st: &State, l: Level) -> bool {
    let v = st.topic("volume");
    match l {
        Level::Volume => v["muted"] == true,
        Level::Mic => v["mute"]["state"] == "on",
        _ => false,
    }
}

fn key(l: Level) -> &'static str {
    match l {
        Level::Light => "notch/level-light",
        Level::Volume => "notch/level-volume",
        Level::Mic => "notch/level-mic",
        Level::Player => "notch/level-player",
    }
}

/// Where it goes on screen: something silent is at 0, whatever its level.
fn aim(st: &State, l: Level, level: f32) -> f32 {
    st.notch.widgets.levels.all[l as usize].aim(level, muted(st, l))
}

/// The value to draw.
fn shown(st: &State, l: Level, level: f32) -> f32 {
    st.notch.widgets.levels.all[l as usize].shown(key(l), aim(st, l, level))
}

/// Where its eyes are: the way it goes, and ahead when it has arrived.
fn look(st: &State, l: Level, level: f32, v: f32) -> f32 {
    st.notch.widgets.levels.all[l as usize].eyes(key(l), aim(st, l, level) - v)
}

// ---------------------------------------------------------------- gestures

/// Put `v` on `l`: on screen now and to the service in turns.
fn put(st: &mut State, l: Level, v: f32) -> Vec<Msg> {
    let least = match l {
        // GNOME's scale is even: its 1 % can be seen.
        Level::Light if crate::session::is_gnome() => 0.01,
        Level::Light => 0.1,
        _ => 0.0,
    };
    let v = v.clamp(least, 1.0);
    let from = aim(st, l, now(st, l).unwrap_or(v));
    let wakes = muted(st, l) && !st.notch.widgets.levels.of(l).woke;
    if wakes && v <= 0.0 {
        return Vec::new();
    }
    // One number at a time.
    for other in ALL.into_iter().filter(|o| *o != l) {
        st.notch.widgets.levels.of(other).calm();
    }
    let hold = st.notch.widgets.levels.of(l);
    hold.put(v, from);
    let mut out = vec![Msg::Arm(SETTLE, SETTLE_MS)];
    if wakes {
        hold.woke = true;
        // First how loud, and in the same line: it isn't heard as it was.
        out.extend(send(st, l, true));
        let word = if l == Level::Mic { "mic-unmute" } else { "unmute" };
        out.push(Msg::Latest(vec!["volume".into(), word.into()]));
    }
    if !st.notch.widgets.levels.waiting {
        out.extend(flush(st));
    }
    out
}

/// Where the service has to be now, in tenths of a percent. The light of the
/// screen goes along with the slider; a sound goes straight there.
fn due(hold: Hold, l: Level, last: bool) -> Option<i64> {
    let v = hold.held?;
    Some(match l {
        Level::Light if !last => (tween::shown(key(l)).unwrap_or(v) * 1000.0).round() as i64,
        Level::Light => (v * 1000.0).round() as i64,
        _ => percent(v) * 10,
    })
}

fn send(st: &mut State, l: Level, last: bool) -> Option<Msg> {
    let bus = player::now(st).map(|p| k::vstr(p, "busName").to_owned());
    let hold = st.notch.widgets.levels.of(l);
    let v = (hold.tell(due(*hold, l, last))? as f64 / 10.0).to_string();
    let words = match l {
        Level::Light => vec!["brightness", "set-quiet", &v],
        Level::Volume => vec!["volume", "set", &v],
        Level::Mic => vec!["volume", "mic-set", &v],
        Level::Player => vec!["player", bus.as_deref()?, "volume", &v],
    };
    Some(Msg::Latest(words.into_iter().map(str::to_owned).collect()))
}

/// The next command of every value on its way.
fn flush(st: &mut State) -> Vec<Msg> {
    let light = send(st, Level::Light, false);
    let m = &mut st.notch.widgets.levels;
    let hold = *m.of(Level::Light);
    let lit = light.is_some() || hold.sent != due(hold, Level::Light, true);
    let mut out: Vec<Msg> = ALL.iter().filter_map(|l| send(st, *l, false)).chain(light).collect();
    st.notch.widgets.levels.waiting = lit || !out.is_empty();
    if lit && crate::session::is_gnome() {
        out.push(Msg::Arm(SEND, LIGHT_MS));
    } else if lit || !out.is_empty() {
        out.push(Msg::Arm(SEND, EVERY_MS));
    }
    out
}

/// The services had time to answer: what they say is the truth.
fn settle(st: &mut State) {
    st.notch.widgets.levels.all.iter_mut().for_each(Hold::settle);
}

/// A new `volume`, `brightness` or `media`: values it confirms are let go.
pub fn confirm(st: &mut State) {
    for l in ALL {
        let (now, muted) = (now(st, l), muted(st, l));
        let hold = st.notch.widgets.levels.of(l);
        hold.confirm(now, muted, due(*hold, l, true));
    }
}

pub fn pointer(st: &mut State, l: Level, p: Pointer) -> Vec<Msg> {
    let Some(level) = now(st, l) else { return Vec::new() };
    let at = track(l).at(&p);
    let (v, on_icon) = (at.value, at.on_head);
    let aim = aim(st, l, level);
    let seen = tween::shown(key(l)).unwrap_or(aim);
    // On the ghost, or on the sun, it is taken where it is.
    let taken = on_icon || at.on_ghost(seen);
    let hold = st.notch.widgets.levels.of(l);
    match (p.phase, hold.grab) {
        (PointerPhase::Down, _) if p.button == 1 && on_icon && mutes(l) => mute(l),
        (PointerPhase::Down, _) if p.button == 1 => {
            let to = hold.down(v, (seen, aim), taken);
            to.map(|v| put(st, l, v)).unwrap_or_default()
        }
        (PointerPhase::Down, false) if p.button == 3 && l != Level::Player => behind(l),
        (PointerPhase::Move, true) => {
            let to = hold.moved(v);
            to.map(|v| put(st, l, v)).unwrap_or_default()
        }
        (PointerPhase::Up, true) => {
            hold.up();
            let mut out = vec![Msg::Arm(SETTLE, SETTLE_MS)];
            // The light may still be on its way.
            if l != Level::Light {
                out.extend(send(st, l, true));
            }
            out
        }
        (PointerPhase::Scroll(dir), _) => step(st, l, dir),
        _ => Vec::new(),
    }
}

/// Where the rest is: the devices and the volume of each app are in the
/// controls of the bar.
fn behind(l: Level) -> Vec<Msg> {
    if l == Level::Light { section("display") } else { vec![Msg::Notch(super::super::Act::Pop(Pop::Controls))] }
}

fn step(st: &mut State, l: Level, dir: ScrollDir) -> Vec<Msg> {
    let Some(now) = now(st, l) else { return Vec::new() };
    // Nothing to lower.
    if dir == ScrollDir::Down && muted(st, l) && !st.notch.widgets.levels.of(l).woke {
        return Vec::new();
    }
    let v = stepped(st.notch.widgets.levels.of(l).held.unwrap_or(now), dir, 5);
    put(st, l, v)
}

pub fn mute(l: Level) -> Vec<Msg> {
    match l {
        Level::Volume => vec![super::run(&["volume", "mute-toggle"])],
        Level::Mic => vec![super::run(&["volume", "mic-toggle"])],
        _ => Vec::new(),
    }
}

// ---------------------------------------------------------------- view

pub fn speaker(muted: bool, v: f32) -> &'static str {
    match percent(v) {
        _ if muted => k::g::SPEAKER_X,
        0 => k::g::SPEAKER_NONE,
        1..=49 => k::g::SPEAKER_LOW,
        _ => k::g::SPEAKER,
    }
}

/// The icon, and in its place the number while the value is moved, if its
/// slider does not say it.
fn face(st: &State, l: Level, v: f32) -> Element<Msg> {
    let hold = st.notch.widgets.levels.all[l as usize];
    let off = muted(st, l);
    let icon = match l {
        Level::Light if v < 0.4 => k::g::SUN_DIM,
        Level::Light => k::g::SUN,
        Level::Mic if off => k::g::MIC_SLASH,
        Level::Mic => k::g::MIC,
        _ => speaker(off, v),
    };
    let wet = |e| if mutes(l) { e } else { p::on_liquid(e) };
    let icon = wet(p::level_icon(icon).tells(format!("off/{}", key(l)), off));
    if p::face() == p::Face::Line {
        return icon;
    }
    let loud = hold.loud(key(l));
    // One goes before the other comes.
    let mut out = vec![icon.with(|s| s.opacity = (1.0 - 2.0 * loud).max(0.0))];
    if loud > 0.5 {
        let n = k::label(percent(hold.held.unwrap_or(v)).to_string(), size::NAME, FontWeight::Bold);
        let n = n.halign(Align::Center).valign(Align::Center);
        out.push(wet(n.with(|s| (s.opacity, s.color) = (2.0 * loud - 1.0, Some(k::text())))));
    }
    ui::overlay(out).with(|s| s.width = Some(size::MAIN))
}

/// The slider of `l`, if the machine, or the player, has it.
pub fn one(st: &State, l: Level) -> Option<Element<Msg>> {
    let level = now(st, l)?;
    let v = shown(st, l, level);
    let says = percent(st.notch.widgets.levels.all[l as usize].held.filter(|_| v > 0.0).unwrap_or(v)).to_string();
    let e = p::level(p::Level {
        icon: Some(face(st, l, v)),
        value: Some(v),
        look: look(st, l, level, v),
        says: &says,
        shy: true,
        silent: muted(st, l),
        ..p::Level::new(track(l))
    });
    // The click is the keyboard's: the pointer's go to `on_pointer`.
    Some(e.key(format!("widgets-{l:?}")).on_click(act(Act::Mute(l))).on_pointer(move |p| act(Act::Slide(l, p))))
}

/// The machine, or the player, has it.
pub fn has(st: &State, l: Level) -> bool {
    now(st, l).is_some()
}
/// The two that go with the toggles.
const HERE: [Level; 2] = [Level::Light, Level::Mic];
pub fn many(st: &State) -> usize {
    HERE.iter().filter(|l| has(st, **l)).count()
}
/// One in each line.
pub fn each(st: &State) -> Vec<Element<Msg>> {
    HERE.iter().filter_map(|l| one(st, *l)).collect()
}
/// Side by side.
pub fn both(st: &State) -> Element<Msg> {
    ui::row(each(st)).spacing(size::BETWEEN).homogeneous(true)
}

/// Timers of this file.
pub fn timer(st: &mut State, id: &str) -> Vec<Msg> {
    match id {
        SEND => return flush(st),
        SETTLE => settle(st),
        _ => {}
    }
    Vec::new()
}

/// The page closes: nothing stays grabbed.
pub fn closed(st: &mut State) -> Vec<Msg> {
    let out = ALL.iter().filter_map(|l| send(st, *l, true)).collect();
    st.notch.widgets.levels = Model::default();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::transition::{self, set_now};
    use serde_json::json;
    use std::time::{Duration, Instant};

    const WIDE: f32 = 394.0;
    /// Where the middle of the ghost is at 0 on the ones that are silenced by
    /// their icon, and what it travels.
    const HEAD: f32 = size::MAIN + size::SEAM + 23.0;
    const LONG: f32 = WIDE - HEAD - 23.0;

    fn app() -> crate::views::ShellApp {
        tween::forget("notch");
        let mut app = crate::views::ShellApp::new();
        app.st.topics.insert("brightness", json!({"level": 30}));
        app.st.topics.insert("volume", json!({"level": 40, "muted": false, "mute": {"state": "off", "level": 80}}));
        app
    }

    /// The pointer over a level, where it says `v`.
    fn at(phase: PointerPhase, button: u8, v: f32) -> Pointer {
        Pointer { phase, x: HEAD + v * LONG, y: 3.0, w: WIDE, h: size::MAIN, button, mods: 0 }
    }
    /// The same over the light, which has no seam: its way is that much longer.
    fn lit_at(phase: PointerPhase, button: u8, v: f32) -> Pointer {
        Pointer { x: HEAD - size::SEAM + v * (LONG + size::SEAM), ..at(phase, button, v) }
    }

    fn sent(out: &[Msg]) -> Vec<String> {
        out.iter().filter_map(|m| if let Msg::Latest(w) = m { Some(w.join(" ")) } else { None }).collect()
    }

    #[test]
    fn the_icon_mutes_and_the_right_button_goes_to_the_controls() {
        let mut st = app().st;
        let icon = Pointer { x: 20.0, ..at(PointerPhase::Down, 1, 1.0) };
        let out = pointer(&mut st, Level::Mic, icon);
        assert!(matches!(&out[..], [Msg::Run(w)] if w == &["volume", "mic-toggle"]), "{out:?}");
        // On a screen at twice the size, and wider.
        let out = pointer(&mut st, Level::Volume, Pointer { x: 40.0, w: 1072.0, h: 2.0 * size::MAIN, ..icon });
        assert!(matches!(&out[..], [Msg::Run(w)] if w == &["volume", "mute-toggle"]), "{out:?}");
        let out = pointer(&mut st, Level::Mic, at(PointerPhase::Down, 3, 0.5));
        assert!(matches!(out[..], [Msg::Notch(super::super::super::Act::Pop(Pop::Controls))]), "{out:?}");
    }

    #[test]
    fn a_press_goes_there_and_the_wheel_in_steps_of_five() {
        let mut st = app().st;
        let out = pointer(&mut st, Level::Volume, at(PointerPhase::Down, 1, 0.75));
        assert_eq!(sent(&out), ["volume set 75"]);
        assert!(pointer(&mut st, Level::Volume, at(PointerPhase::Up, 1, 0.75)).len() == 1);
        let x = HEAD + 0.2 * (536.0 - WIDE + LONG);
        let p = Pointer { x, w: 536.0, ..at(PointerPhase::Down, 1, 0.0) };
        // In its turn: the last command was just now.
        assert!(sent(&pointer(&mut st, Level::Mic, p)).is_empty());
        assert_eq!(sent(&flush(&mut st)), ["volume mic-set 20"]);
        settle(&mut st);
        assert!(st.notch.widgets.levels.of(Level::Mic).held.is_some(), "still under the pointer");
        pointer(&mut st, Level::Mic, Pointer { phase: PointerPhase::Up, ..p });
        settle(&mut st);
        st.notch.widgets.levels.waiting = false;
        for want in ["volume set 45", "volume set 50"] {
            let mut out = pointer(&mut st, Level::Volume, at(PointerPhase::Scroll(ScrollDir::Up), 0, 0.0));
            out.extend(flush(&mut st));
            assert_eq!(sent(&out), [want]);
        }
    }

    /// By its ghost it is dragged from where it was taken, as far as the
    /// pointer goes; the sun is one more place to take it.
    #[test]
    fn the_ghost_is_taken_without_moving_it() {
        let mut st = app().st;
        let down = at(PointerPhase::Down, 1, 0.4);
        for (l, x) in [(Level::Volume, down.x + 12.0), (Level::Light, 20.0)] {
            assert!(pointer(&mut st, l, Pointer { x, ..down }).is_empty(), "{l:?}");
            let moved = Pointer { phase: PointerPhase::Move, x: x + 0.1 * LONG, ..down };
            pointer(&mut st, l, moved);
            let (held, from) = (st.notch.widgets.levels.of(l).held.unwrap(), now(&st, l).unwrap());
            // The light has no seam: its way is a little longer.
            assert!((held - from - 0.1).abs() < 0.002, "{l:?}: {held}");
            // Past the end and back to it.
            pointer(&mut st, l, Pointer { x: 9000.0, ..moved });
            assert_eq!(st.notch.widgets.levels.of(l).held, Some(1.0));
            pointer(&mut st, l, Pointer { phase: PointerPhase::Up, ..moved });
        }
        // Out of it, its middle goes under the pointer: at both ends too.
        for v in [0.0, 1.0, 0.0] {
            pointer(&mut st, Level::Mic, at(PointerPhase::Down, 1, v));
            assert_eq!(st.notch.widgets.levels.of(Level::Mic).held, Some(v));
            shown(&st, Level::Mic, 0.8);
            set_now(Some(transition::now() + Duration::from_secs(1)));
            shown(&st, Level::Mic, 0.8);
            pointer(&mut st, Level::Mic, at(PointerPhase::Up, 1, v));
        }
        set_now(None);
    }

    /// Silent it is at 0. Raised, the service hears how loud and only then
    /// that it sounds, once.
    #[test]
    fn something_silent_is_at_nothing_until_it_is_raised() {
        let mut st = app().st;
        let topic = |muted: bool, level: u32| json!({"level": level, "muted": muted, "mute": {"state": "off", "level": 80}});
        st.topics.insert("volume", topic(true, 40));
        let see = |st: &State| aim(st, Level::Volume, now(st, Level::Volume).unwrap());
        assert_eq!(see(&st), 0.0);
        let wheel = at(PointerPhase::Scroll(ScrollDir::Down), 0, 0.0);
        for p in [at(PointerPhase::Down, 1, 0.0), at(PointerPhase::Move, 1, 0.0), at(PointerPhase::Up, 1, 0.0), wheel] {
            assert!(sent(&pointer(&mut st, Level::Volume, p)).is_empty(), "{:?}", p.phase);
        }
        pointer(&mut st, Level::Volume, at(PointerPhase::Down, 1, 0.0));
        let mut out = pointer(&mut st, Level::Volume, at(PointerPhase::Move, 1, 0.1));
        out.extend(pointer(&mut st, Level::Volume, at(PointerPhase::Move, 1, 0.2)));
        out.extend(pointer(&mut st, Level::Volume, at(PointerPhase::Up, 1, 0.2)));
        assert_eq!(sent(&out), ["volume set 10", "volume unmute", "volume set 20"]);
        assert!((see(&st) - 0.2).abs() < 1e-4, "before the service says so");
        // The level first, still silent.
        st.topics.insert("volume", topic(true, 20));
        confirm(&mut st);
        assert!((see(&st) - 0.2).abs() < 1e-4);
        st.topics.insert("volume", topic(false, 20));
        confirm(&mut st);
        assert!(st.notch.widgets.levels.of(Level::Volume).held.is_none() && see(&st) == 0.2);
        st.topics.insert("volume", topic(true, 20));
        confirm(&mut st);
        assert_eq!(see(&st), 0.0, "silenced a moment later");
        // The wheel goes on from its level.
        st.notch.widgets.levels.waiting = false;
        let out = pointer(&mut st, Level::Volume, at(PointerPhase::Scroll(ScrollDir::Up), 0, 0.0));
        assert_eq!(sent(&out), ["volume set 25", "volume unmute"]);
    }

    /// It looks where it goes, also when it is moved from elsewhere, and
    /// ahead when it stops: then nothing moves and the picture is the same.
    #[test]
    fn its_eyes_come_back_and_nothing_moves_at_rest() {
        let t0 = Instant::now();
        let time = |ms: u64| set_now(Some(t0 + Duration::from_millis(ms)));
        time(0);
        let mut st = app().st;
        let eyes = |st: &State| {
            let level = now(st, Level::Light).unwrap();
            let v = shown(st, Level::Light, level);
            look(st, Level::Light, level, v)
        };
        assert_eq!(eyes(&st), 0.0);
        st.topics.insert("brightness", json!({"level": 90}));
        let seen: Vec<f32> = (0..60).map(|i| (time(i * 16), eyes(&st)).1).collect();
        assert!(seen.iter().any(|e| *e > 0.9) && seen.iter().all(|e| *e >= 0.0), "{seen:?}");
        assert!(seen[59] == 0.0 && !tween::moving("notch"));
        // Dragged down: until it has been still for a while.
        pointer(&mut st, Level::Light, lit_at(PointerPhase::Down, 1, 0.5));
        for ms in (1000..1600).step_by(16) {
            time(ms);
            eyes(&st);
        }
        assert_eq!(eyes(&st), -1.0);
        settle(&mut st);
        for ms in (1600..2000).step_by(16) {
            time(ms);
            eyes(&st);
        }
        assert!(eyes(&st) == 0.0 && !tween::moving("notch"));
        set_now(None);
    }

    #[test]
    fn only_what_the_machine_has() {
        let mut st = app().st;
        let seen = |st: &State| (ui::child_count(&both(st)), many(st), one(st, Level::Volume).is_some());
        assert_eq!(seen(&st), (2, 2, true));
        st.topics.remove("brightness");
        assert_eq!(seen(&st), (1, 1, true));
        st.topics.insert("volume", json!({"level": 40, "muted": false}));
        assert_eq!(seen(&st), (0, 0, true));
        st.topics.remove("volume");
        assert_eq!(seen(&st), (0, 0, false));
    }

    /// The service answers late, with where it was: what is dragged doesn't
    /// go back, and the backlight rises evenly up to where it was left.
    #[test]
    fn old_answers_do_not_take_it_back() {
        let t0 = Instant::now();
        let time = |ms: u64| set_now(Some(t0 + Duration::from_millis(ms)));
        time(0);
        let mut st = app().st;
        let see = |st: &State| shown(st, Level::Light, now(st, Level::Light).unwrap());
        assert_eq!(see(&st), 0.3);
        pointer(&mut st, Level::Light, lit_at(PointerPhase::Down, 1, 0.8));
        let (mut last, mut told) = (see(&st), Vec::new());
        for ms in (8..=160).step_by(8) {
            time(ms);
            // Up while it's still catching up.
            if ms == 64 {
                pointer(&mut st, Level::Light, lit_at(PointerPhase::Up, 1, 0.8));
            }
            st.topics.insert("brightness", json!({"level": 31}));
            confirm(&mut st);
            let v = see(&st);
            assert!(v >= last, "{ms}: {last} {v}");
            last = v;
            told.extend(sent(&flush(&mut st)).iter().map(|s| s.rsplit(' ').next().unwrap().parse::<f64>().unwrap()));
        }
        for ms in (168..=400).step_by(8) {
            time(ms);
            last = see(&st);
            told.extend(sent(&flush(&mut st)).iter().map(|s| s.rsplit(' ').next().unwrap().parse::<f64>().unwrap()));
        }
        assert!((last - 0.8).abs() < 1e-4 && !st.notch.widgets.levels.waiting, "{last}");
        assert!(told.is_sorted() && told.last() == Some(&80.0) && told.len() > 10, "{told:?}");
        st.topics.insert("brightness", json!({"level": 80}));
        confirm(&mut st);
        assert!(st.notch.widgets.levels.of(Level::Light).held.is_none());
        set_now(None);
    }
}
