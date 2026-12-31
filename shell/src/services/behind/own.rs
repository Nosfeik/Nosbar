//! Where an ordinary window of ours is (the editor of screenshots, the studio), for its glass:
//! Wayland does not tell a window its place, and without it nobody knows what is behind. A
//! panel knows its own, so none of this is of the shell: those windows have a process each.
//!
//! Hyprland is asked, and tells that some window did something; one that is dragged says
//! nothing, so it is looked at now and then, and closely while it moves (`MOVES`). The first
//! time it is only told (`spot`) once what is behind it is made: the window goes from solid
//! to glass in one frame, and never through the picture of something else.
//!
//! None: nobody can say (another compositor, a wallpaper of somebody else, a theme of ink),
//! and the window is solid.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::RwLock;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{ask, asked, known, looked, vistas, wall, Ask, Desk, Events, Key, Known, Place, Source, BUDGET, MARGIN};
use crate::services::{glass_wall, hyprland, wallpaper, wallpaper_wl};
use crate::ui::glass::{self, Recipe};
use crate::ui::shape::Px;

/// Between two looks while it moves, and while it doesn't.
const MOVES: Duration = Duration::from_millis(200);
const STILL: Duration = Duration::from_millis(500);
/// How long what is behind it is waited for the first time, and the pictures of the windows
/// that are there.
const READY: Duration = Duration::from_millis(1500);
const PICTURES: Duration = Duration::from_millis(600);
/// What is known of what is around it goes by steps of this, px: it is not another place each
/// time that it moves a bit.
const STEP: i32 = 256;

/// A window of ours on the screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub output: String,
    /// Its corner, and how big it and the output are, px of the output.
    pub at: (i32, i32),
    pub size: (i32, i32),
    pub screen: (i32, i32),
    pub scale: f32,
    /// How round the compositor cuts it, logical px.
    pub radius: f32,
}

impl Spot {
    /// Of `pid`, by what the compositor says.
    fn of(pid: i64, monitors: &[Value], clients: &[Value], rounding: f32) -> Option<Self> {
        let f = |v: &Value| v.as_f64().unwrap_or(0.0) as f32;
        let c = ours(pid, clients)?;
        let m = monitors.iter().find(|m| m["id"] == c["monitor"])?;
        let scale = Some(f(&m["scale"])).filter(|s| *s > 0.0).unwrap_or(1.0);
        let px = |v: f32| (v * scale).round() as i32;
        let (w, h) = (f(&m["width"]) as i32, f(&m["height"]) as i32);
        let turned = m["transform"].as_i64().unwrap_or(0) % 2 == 1;
        Some(Self {
            output: m["name"].as_str()?.to_owned(),
            at: (px(f(&c["at"][0]) - f(&m["x"])), px(f(&c["at"][1]) - f(&m["y"]))),
            size: (px(f(&c["size"][0])), px(f(&c["size"][1]))),
            screen: if turned { (h, w) } else { (w, h) },
            scale,
            // In full screen it goes from edge to edge.
            radius: if f(&c["fullscreen"]) >= 2.0 { 0.0 } else { rounding },
        })
    }

    /// The part of the output whose picture it needs. `had`: the one that it has, that is as
    /// good while it is within it. None: nothing of it is on the output.
    pub fn area(&self, had: Option<Px>) -> Option<Px> {
        let screen = Px { x0: 0, y0: 0, x1: self.screen.0, y1: self.screen.1 };
        let own = Px { x0: self.at.0, y0: self.at.1, x1: self.at.0 + self.size.0, y1: self.at.1 + self.size.1 }.and(&screen);
        if own.is_empty() {
            return None;
        }
        let (down, up) = (|v: i32| v.div_euclid(STEP) * STEP, |v: i32| (v + STEP - 1).div_euclid(STEP) * STEP);
        let holds = |a: &Px| a.x0 <= own.x0 && a.y0 <= own.y0 && a.x1 >= own.x1 && a.y1 >= own.y1;
        // (One that was much bigger does not pay for it for good.)
        let near = |a: &Px| (a.x1 - a.x0) <= up(own.x1 - own.x0) + 2 * STEP && (a.y1 - a.y0) <= up(own.y1 - own.y0) + 2 * STEP;
        let all = Px { x0: down(own.x0), y0: down(own.y0), x1: up(own.x1), y1: up(own.y1) }.and(&screen);
        Some(had.filter(|a| holds(a) && near(a)).unwrap_or(all))
    }
}

fn ours(pid: i64, clients: &[Value]) -> Option<&Value> {
    clients.iter().find(|c| c["pid"].as_i64() == Some(pid) && c["mapped"] != false && c["size"][0].as_f64().unwrap_or(0.0) > 0.0)
}
/// The window of this process, as the compositor calls it.
pub(super) fn address(clients: &[Value]) -> Option<u64> {
    ours(i64::from(std::process::id()), clients).and_then(|c| u64::from_str_radix(c["address"].as_str()?.trim_start_matches("0x"), 16).ok())
}

/// This process is an ordinary window: its name for the engine, and the size it opens at.
type Apart = (&'static str, (u32, u32));
static APART: RwLock<Option<Apart>> = RwLock::new(None);
static SPOT: RwLock<(u64, Option<Spot>)> = RwLock::new((0, None));
static WATCHES: AtomicBool = AtomicBool::new(false);

pub(super) fn apart() -> bool {
    APART.read().unwrap_or_else(|e| e.into_inner()).is_some()
}
/// Where it is, if it is known and there is something to show behind it.
pub fn spot() -> Option<Spot> {
    SPOT.read().unwrap_or_else(|e| e.into_inner()).1.clone()
}
/// Another number each time that `spot` is another.
pub fn turn() -> u64 {
    SPOT.read().unwrap_or_else(|e| e.into_inner()).0
}
fn set(new: Option<Spot>) {
    let mut s = SPOT.write().unwrap_or_else(|e| e.into_inner());
    if s.1 != new {
        *s = (s.0 + 1, new);
        drop(s);
        glass::elsewhere();
    }
}
/// For a test: the thread that paints has a window there.
#[cfg(test)]
pub fn pretend(new: Option<Spot>) {
    set(new);
}

/// At the start of a process that is the ordinary window `name` and nothing else, that opens
/// `size` big. As soon as the theme is known: what is behind it is made while it opens.
pub fn start(name: &'static str, size: (u32, u32)) {
    if !crate::session::is_hyprland() {
        return;
    }
    *APART.write().unwrap_or_else(|e| e.into_inner()) = Some((name, size));
    super::init();
    look();
}

/// The theme may be another one.
pub fn look() {
    if !apart() {
        return;
    }
    glass_wall::look();
    super::look();
    if !wears() || WATCHES.swap(true, Relaxed) {
        return;
    }
    if std::thread::Builder::new().name("own place".into()).spawn(watch).is_err() {
        WATCHES.store(false, Relaxed);
    }
}

/// A theme whose windows let something through. With more contrast they are solid.
fn wears() -> bool {
    super::worn().is_some() && !crate::theme::contrasted()
}

/// None: it did not answer. Some(None): there is no window.
fn read() -> Option<Option<Spot>> {
    let monitors: Vec<Value> = hyprland::query("monitors").ok()?;
    let clients: Vec<Value> = hyprland::query("clients").ok()?;
    Some(Spot::of(i64::from(std::process::id()), &monitors, &clients, Desk::rounding()))
}

/// The window closed, or it is solid from now on, and its process may go on for hours (what was
/// copied in it is still there to be pasted): nothing stays of what was behind it.
fn forget() {
    set(None);
    let panes: Vec<Key> = asked().panes.keys().cloned().collect();
    panes.iter().for_each(super::close);
    glass_wall::shows(None, Vec::new(), Duration::ZERO);
    *known() = Known::default();
}

fn watch() {
    let mut events = Events::connect();
    let mut wall_is: Option<(PathBuf, String, (i32, i32))> = None;
    let mut last: Option<Spot> = None;
    let mut opens = true;
    // Somebody else draws the wallpaper: looked at once.
    let foreign = wallpaper_wl::other_daemon().is_some();
    loop {
        if !wears() {
            forget();
            (last, wall_is) = (None, None);
            WATCHES.store(false, Relaxed);
            // (It may have come back between the two.)
            if !wears() || WATCHES.swap(true, Relaxed) {
                return;
            }
        }
        let Some(now) = read().map(|s| s.filter(|_| !foreign)) else {
            std::thread::sleep(STILL);
            continue;
        };
        // It opens in the middle of the monitor in use (`hyprland/session.lua`), most likely.
        let there = now.clone().or_else(|| if opens && !foreign { soon() } else { None });
        let paper = there.as_ref().and_then(|s| Some((wallpaper::current()?, s.output.clone(), s.screen)));
        if paper.is_some() && paper != wall_is {
            if let (Some((path, output, size)), Some(s)) = (&paper, &there) {
                let size = (size.0.max(1) as u32, size.1.max(1) as u32);
                let shown = glass_wall::Shown { output: output.clone(), size, scale: s.scale, px: wallpaper_wl::first(path, size) };
                glass_wall::shows(Some(path), vec![shown], Duration::ZERO);
            }
            wall_is = paper;
        }
        if now.is_none() && opens {
            if let Some(s) = &there {
                asks(s);
            }
            // (The event of its window wakes it up.)
        }
        opens &= now.is_none();
        let known = now.clone().filter(|_| wall_is.is_some());
        let moved = known != last;
        if moved {
            if let Some(s) = known.as_ref().filter(|s| last.as_ref().is_none_or(|l| l.output != s.output)) {
                comes(s);
            }
            if known.is_none() {
                forget();
                wall_is = None;
            }
            set(known.clone());
            last = known;
        }
        let mut fd = libc::pollfd { fd: events.fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: one descriptor of ours (or -1, that is none), for as long as the call lasts.
        unsafe { libc::poll(&mut fd, 1, if moved { MOVES } else { STILL }.as_millis() as i32) };
        if events.heard() && !moved {
            // What it says comes in many lines, and the window is on its way.
            std::thread::sleep(Duration::from_millis(16));
            events.heard();
        }
    }
}

/// Where it is going to be, before it is there.
fn soon() -> Option<Spot> {
    let (_, size) = (*APART.read().unwrap_or_else(|e| e.into_inner()))?;
    let monitors: Vec<Value> = hyprland::query("monitors").ok()?;
    let m = monitors.iter().find(|m| m["focused"] == true)?;
    let f = |k: &str| m[k].as_f64().unwrap_or(0.0);
    let (wide, high) = (f("width") / f("scale").max(0.1), f("height") / f("scale").max(0.1));
    let (wide, high) = if m["transform"].as_i64().unwrap_or(0) % 2 == 1 { (high, wide) } else { (wide, high) };
    let (w, h) = (f64::from(size.0).min(wide), f64::from(size.1).min(high));
    let one = serde_json::json!({"pid": 0, "monitor": m["id"], "at": [f("x") + (wide - w) / 2.0, f("y") + (high - h) / 2.0], "size": [w, h]});
    Spot::of(0, &monitors, &[one], 0.0)
}

/// Asks for what is behind it there, as the engine is going to.
fn asks(s: &Spot) -> Option<Key> {
    let (name, _) = (*APART.read().unwrap_or_else(|e| e.into_inner()))?;
    let area = s.area(None)?;
    let key: Key = (s.output.clone(), name.to_owned());
    let place = Place { output: s.output.clone(), x: area.x0, y: area.y0, w: area.x1 - area.x0, h: area.y1 - area.y0 }.with(MARGIN * s.scale);
    let has = asked().panes.get(&key).is_some_and(|a| a.scale == s.scale && a.place.holds(&place));
    if !has {
        ask(key.clone(), Ask { place, scale: s.scale }, None);
    }
    Some(key)
}

/// The same, and waits until it is there, with the windows and not only the light of the room.
fn comes(s: &Spot) {
    let from = Instant::now();
    let wait = |most: Duration, there: &dyn Fn() -> bool| {
        while !there() && from.elapsed() < most {
            std::thread::sleep(Duration::from_millis(4));
        }
    };
    wait(READY, &|| wall(&s.output).is_some());
    let Some(key) = asks(s) else { return };
    // It was not going to be there after all.
    let others: Vec<Key> = asked().panes.keys().filter(|k| **k != key).cloned().collect();
    others.iter().for_each(super::close);
    let is = Recipe::now();
    let own = || glass::own(&key.0, &key.1).filter(|b| !b.soon && is.is_none_or(|r| b.is_of(&r))).map(|b| b.id);
    wait(READY, &|| own().is_some());
    let place = asked().panes.get(&key).map(|a| a.place.clone());
    let seen = || {
        let known = known();
        let (Some(place), Some(desk)) = (&place, known.desks.get(&s.output)) else { return true };
        looked(place, desk, BUDGET).into_iter().all(|i| vistas::thumb(&Source::Window(desk.windows[i].address)).is_some())
    };
    if !seen() {
        wait(PICTURES, &seen);
        // The one that has them.
        let had = own();
        let since = from.elapsed();
        wait(since + Duration::from_millis(120), &|| own() != had);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn monitors() -> Vec<Value> {
        vec![
            json!({"id": 0, "name": "eDP-1", "x": 0, "y": 0, "width": 2560, "height": 1600, "scale": 1.25, "transform": 0}),
            json!({"id": 1, "name": "DP-1", "x": 2048, "y": 100, "width": 1920, "height": 1080, "scale": 1.0, "transform": 1}),
        ]
    }
    fn client(pid: i64, monitor: i64, at: [i32; 2], size: [i32; 2]) -> Value {
        json!({"pid": pid, "address": "0x1f", "monitor": monitor, "at": at, "size": size, "mapped": true, "fullscreen": 0})
    }

    #[test]
    fn it_is_where_the_compositor_says() {
        let all = [client(7, 0, [10, 10], [500, 400]), client(9, 0, [100, 60], [1280, 820])];
        let s = Spot::of(9, &monitors(), &all, 12.0).unwrap();
        assert_eq!((s.output.as_str(), s.at, s.size, s.screen, s.radius), ("eDP-1", (125, 75), (1600, 1025), (2560, 1600), 12.0));
        // From the corner of its monitor, that is turned on its side.
        let s = Spot::of(9, &monitors(), &[client(9, 1, [2148, 160], [800, 600])], 12.0).unwrap();
        assert_eq!((s.at, s.size, s.screen, s.scale), ((100, 60), (800, 600), (1080, 1920), 1.0));
        // In full screen it has no corners; and one that is not there yet has no place.
        let mut full = client(9, 0, [0, 0], [2048, 1280]);
        full["fullscreen"] = json!(2);
        assert_eq!(Spot::of(9, &monitors(), &[full], 12.0).unwrap().radius, 0.0);
        assert_eq!(Spot::of(8, &monitors(), &all, 12.0), None);
        assert_eq!(Spot::of(9, &monitors(), &[client(9, 0, [0, 0], [0, 0])], 12.0), None);
        assert_eq!(Spot::of(9, &monitors(), &[client(9, 5, [0, 0], [10, 10])], 12.0), None);
    }

    #[test]
    fn what_it_asks_for_is_the_same_while_it_moves_a_bit() {
        let at = |x: i32, y: i32| Spot { output: "a".into(), at: (x, y), size: (1600, 1025), screen: (2560, 1600), scale: 1.25, radius: 12.0 };
        let first = at(300, 200).area(None).unwrap();
        assert_eq!(first, Px { x0: 256, y0: 0, x1: 2048, y1: 1280 });
        assert_eq!(at(340, 240).area(Some(first)), Some(first));
        // Past it, another one, and never more than there is of the screen.
        let next = at(600, 700).area(Some(first)).unwrap();
        assert_eq!(next, Px { x0: 512, y0: 512, x1: 2304, y1: 1600 });
        assert_eq!(at(-100, -50).area(None).unwrap(), Px { x0: 0, y0: 0, x1: 1536, y1: 1024 });
        assert_eq!(at(3000, 0).area(None), None);
        // A window that got small does not keep the one it had when it was big.
        let small = Spot { size: (300, 200), ..at(300, 200) };
        assert_eq!(small.area(Some(first)), Some(Px { x0: 256, y0: 0, x1: 768, y1: 512 }));
    }
}
