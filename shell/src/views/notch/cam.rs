//! Oneself in a small window, as in a mirror: from the capture bar on, to get
//! in the frame, and while it records. It stays where it is left, and it is
//! never in the video: the extension leaves the window with this name out of
//! it (`modulos/grabadora.js`). Hyprland can't, so there it goes beside what
//! is recorded (`recorder::take::apart`). The picture is
//! `recorder::take::look`'s.

use super::super::snip::{self, Device};
use super::super::{Msg, State};
use super::kit::{self as k, ic};
use super::{rec, Act as Notch};
use crate::services::recorder::take::{self, apart, look};
use crate::services::screenshot::{geom::Rect, snip as session};
use crate::settings::{self as cfg, tr, Val};
use crate::ui::transition::scaled_ms;
use crate::ui::{self, tween, Align, Color, Cursor, Drag, DragPhase, Edges, Element, Radius, Screen, ScrollDir};

const GONE: &str = "notch/cam/gone";
const OUT: &str = "notch_cam/out";
const WIDE: &str = "notch_cam/wide";

use apart::{place, step, AIR, PLACE, SIZE, SIZES};
const ROUND: f32 = 16.0;
/// Its buttons; on glass, as big as what is clicked anywhere.
fn button_side() -> f32 {
    if crate::theme::is_glass() { 45.0 } else { 32.0 }
}
/// While it records only this much of it, from the top, takes the pointer: the
/// rest is the app's underneath.
fn grip() -> f32 {
    button_side() + 16.0
}
/// The pointer moves this far before a press is a drag.
const SLOP: f32 = 4.0;

#[derive(Default)]
pub struct Model {
    up: bool,
    leaving: bool,
    over: bool,
    held: Option<Held>,
    /// What the capture bar has asked for.
    asked: Option<look::Want>,
}

/// It is being moved.
struct Held {
    /// Of the pointer, from its corner.
    grip: (f32, f32),
    from: (f32, f32),
    moved: bool,
    /// Its corner now.
    at: (f32, f32),
}

#[derive(Clone, Debug)]
pub enum Act {
    Over(bool),
    Drag(Drag, Screen),
    /// Bigger or smaller, or the next one of them.
    Size(Option<bool>),
    Hide,
}

fn act(a: Act) -> Msg {
    Msg::Notch(Notch::Cam(a))
}

/// It is wanted, in the capture bar and while it records.
pub fn wanted() -> bool {
    cfg::with(|s| s.get(take::PREVIEW).as_bool()).unwrap_or(false)
}

/// The capture bar is for a recording with this camera.
fn bar_camera(st: &State) -> Option<look::Want> {
    if !st.open.contains(snip::WINDOW) || !wanted() || take::recording() {
        return None;
    }
    let c = snip::config(st);
    let project = c.kind == crate::services::screenshot::snip::Kind::Video && c.project && c.camera;
    let all = Device::Camera.all(st);
    let device = snip::cameras().get(Device::Camera.current(st, &all).filter(|_| project)?)?.path.clone();
    let mode = cfg::with(|s| take::modes::Mode::of(&s.s(super::super::settings_rec::CAMERA_SIZE), s.get(super::super::settings_rec::CAMERA_FPS).as_int().unwrap_or(0)));
    Some(look::Want { device, mode })
}

/// The camera has something to show, and nothing is in its way.
fn due(st: &State) -> bool {
    let bar = st.open.contains(snip::WINDOW);
    st.topic(look::TOPIC)["on"] == true && wanted() && super::on() && !(bar && (rec::on(st) || st.notch.cam.asked.is_none()))
}

/// After any change: the camera the capture bar needs, and whether this is up.
pub fn sync(st: &mut State) -> Vec<Msg> {
    let camera = bar_camera(st);
    if st.notch.cam.asked != camera {
        st.notch.cam.asked.clone_from(&camera);
        look::want(camera, !st.open.contains(snip::WINDOW));
    }
    let on = due(st);
    let m = &mut st.notch.cam;
    if m.up == on {
        return Vec::new();
    }
    m.up = on;
    look::watch(on);
    let shown = tween::shown(OUT).unwrap_or(f32::from(u8::from(!on)));
    tween::glide(OUT, shown, f32::from(u8::from(on)), k::MS);
    let left = std::mem::replace(&mut m.leaving, !on);
    match (on, left) {
        (true, true) => vec![Msg::Disarm(GONE)],
        (true, false) => {
            tween::forget(WIDE);
            Vec::new()
        }
        (false, _) => {
            (m.held, m.over) = (None, false);
            session::camera_at(None);
            vec![Msg::Arm(GONE, u64::from(scaled_ms(k::MS)) + 30)]
        }
    }
}

/// Its window is up.
pub fn shown(st: &State) -> bool {
    st.notch.cam.up || st.notch.cam.leaving
}

pub fn timer(st: &mut State, _id: &'static str) -> Vec<Msg> {
    st.notch.cam.leaving = false;
    look::forget();
    tween::forget(OUT);
    Vec::new()
}

/// How big a picture is shown on `screen`.
fn size(long: f32, picture: (f32, f32), screen: Screen) -> (f32, f32) {
    apart::size(long, picture, (screen.width as f32, screen.height as f32))
}

/// How long it can be, `long` at most, and its corner: where it was left, or
/// near it if that is in the video.
fn free(long: f32, picture: (f32, f32), screen: Screen) -> (f32, (f32, f32)) {
    let all = (screen.width as f32, screen.height as f32);
    let at = |own| corner(place(), own, screen);
    apart::camera_fits(look::kept_out(), picture, long, all, at).unwrap_or_else(|| (long, at(size(long, picture, screen))))
}

fn corner(at: (f32, f32), own: (f32, f32), screen: Screen) -> (f32, f32) {
    apart::corner(at, own, (screen.width as f32, screen.height as f32))
}

fn parts((x, y): (f32, f32), (w, h): (f32, f32), screen: Screen) -> (f32, f32) {
    let of = |v: f32, all: f32, own: f32| {
        let room = (all - own - 2.0 * AIR).max(1.0);
        let inside = (v - AIR).clamp(0.0, room);
        inside / room + (v - AIR - inside) / AIR
    };
    (of(x, screen.width as f32, w), of(y, screen.height as f32, h))
}

fn picture_size(st: &State) -> (f32, f32) {
    let v = st.topic(look::TOPIC);
    let side = |k: &str, usual: f32| v[k].as_f64().filter(|n| *n > 0.0).map_or(usual, |n| n as f32);
    (side("w", 16.0), side("h", 9.0))
}

pub fn update(st: &mut State, a: Act) -> Vec<Msg> {
    match a {
        Act::Over(on) => {
            st.notch.cam.over = on;
            Vec::new()
        }
        Act::Hide => {
            take::own_click();
            vec![Msg::Setting(take::PREVIEW, Val::Bool(false))]
        }
        Act::Size(to) => {
            let now = step();
            let next = match to {
                // A click, not the wheel.
                None => {
                    take::own_click();
                    (now + 1) % SIZES.len()
                }
                Some(true) => (now + 1).min(SIZES.len() - 1),
                Some(false) => now.saturating_sub(1),
            };
            if next == now { Vec::new() } else { vec![Msg::Setting(SIZE, Val::Str(SIZES[next].0.into()))] }
        }
        Act::Drag(d, screen) => drag(st, d, screen),
    }
}

fn drag(st: &mut State, d: Drag, screen: Screen) -> Vec<Msg> {
    let (long, at) = free(SIZES[step()].1, picture_size(st), screen);
    let own = size(long, picture_size(st), screen);
    let m = &mut st.notch.cam;
    if d.phase == DragPhase::Start {
        // Not a click in the video.
        take::own_click();
        m.held = Some(Held { grip: (d.at.0 - at.0, d.at.1 - at.1), from: d.at, moved: false, at });
        return Vec::new();
    }
    let Some(h) = &mut m.held else { return Vec::new() };
    h.moved |= (d.at.0 - h.from.0).hypot(d.at.1 - h.from.1) > SLOP;
    if h.moved {
        let inside = |v: f32, all: u32, own: f32| v.clamp(0.0, (all as f32 - own).max(0.0)).round();
        h.at = (inside(d.at.0 - h.grip.0, screen.width, own.0), inside(d.at.1 - h.grip.1, screen.height, own.1));
    }
    if d.phase != DragPhase::End {
        return Vec::new();
    }
    let h = m.held.take().filter(|h| h.moved);
    h.map(|h| parts(h.at, own, screen)).map(|(x, y)| Msg::Setting(PLACE, Val::Str(format!("{x:.4},{y:.4}")))).into_iter().collect()
}

fn button(icon: &str, tip: &str, name: &str, a: Act) -> Element<Msg> {
    k::ghost(icon, false, button_side(), act(a)).on_press().tooltip(tip).key(name.to_owned()).with(|s| {
        s.radius = Radius::all(button_side() / 2.0);
        s.background = Some(k::bg().alpha(0.78));
        s.color = Some(k::text());
    })
}

/// The `notch_cam` window.
pub fn view(st: &State, screen: Screen) -> Element<Msg> {
    let m = &st.notch.cam;
    if !shown(st) {
        return ui::spacer();
    }
    let v = st.topic(look::TOPIC);
    let (long, _) = free(SIZES[step()].1, picture_size(st), screen);
    let long = tween::value(WIDE, long, k::MS);
    let (w, h) = size(long, picture_size(st), screen);
    let (x, y) = m.held.as_ref().map_or_else(|| free(long, picture_size(st), screen).1, |h| h.at);
    if m.up && st.open.contains(snip::WINDOW) {
        let px = |v: f32| v.round() as i32;
        session::camera_at(Some(Rect::new(px(x), px(y), px(w), px(h))));
    }
    // The last one stays while it goes.
    let picture = ui::canvas(v["n"].as_u64().unwrap_or(0), move |pw, ph| look::picture(pw, ph, ROUND * pw as f32 / w)).with(|s| {
        (s.width, s.height) = (Some(w), Some(h));
    });
    let lit = k::lit("notch_cam/over", m.over && m.held.is_none());
    let through = take::recording() || cfg!(test) && st.topic(look::TOPIC)["recording"] == true;
    let mut all = Vec::new();
    if through {
        // Where it is held by.
        all.push(ui::row(vec![]).halign(Align::Center).valign(Align::Start).with(|s| {
            (s.width, s.height) = (Some(36.0), Some(4.0));
            s.margin.top = 6.0;
            s.radius = Radius::all(2.0);
            s.background = Some(Color::hex(0xffffff).alpha(0.75));
        }));
    }
    if lit > 0.0 {
        let buttons = vec![
            button(ic::SELF_VIEW_SIZE, tr("Tamaño", "Size"), "notch-cam-size", Act::Size(None)),
            ui::spacer(),
            button(ic::SELF_VIEW_OFF, tr("Ocultar", "Hide"), "notch-cam-hide", Act::Hide),
        ];
        all.push(ui::row(buttons).valign(Align::Start).with(|s| {
            s.padding = Edges::all(8.0);
            s.opacity = lit;
        }));
    }
    // With the bar, while a selection is dragged under both.
    let seen = tween::value(OUT, f32::from(u8::from(m.up)), k::MS) * snip::presence(st);
    let placed = |e: Element<Msg>, tall: f32| {
        e.halign(Align::Start).valign(Align::Start).with(|s| {
            (s.width, s.height) = (Some(w), Some(tall));
            s.opacity = seen;
            s.margin = Edges { left: x, top: y, ..Edges::ZERO };
        })
    };
    let framed = |s: &mut ui::Style| {
        s.radius = Radius::all(ROUND);
        s.shadows = k::shadows();
    };
    let under = through.then(|| placed(ui::overlay(vec![]), h).with(framed).untouched());
    let picture = if through { placed(picture, h).untouched() } else { picture };
    let grip = if through {
        placed(ui::overlay(all), grip().min(h))
    } else {
        all.insert(0, picture);
        return ui::column(vec![handled(m, screen, placed(ui::overlay(all), h).with(framed))]);
    };
    ui::overlay(under.into_iter().chain([picture, handled(m, screen, grip)]).collect())
}

/// What can be done with it: moved, made bigger with the wheel.
fn handled(m: &Model, screen: Screen, e: Element<Msg>) -> Element<Msg> {
    e.cursor(if m.held.is_some() { Cursor::Grabbing } else { Cursor::Grab })
        .on_hover(|on| act(Act::Over(on)))
        .on_drag(move |d| act(Act::Drag(d, screen)))
        .on_scroll(|dir| act(Act::Size(Some(dir == ScrollDir::Up))))
        .key("notch-cam")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use crate::theme::{self, ColorStyle, Theme};
    use serde_json::json;

    const SCREEN: Screen = Screen { width: 1920, height: 1200 };

    fn seen() -> State {
        let mut s = Settings::builtin();
        s.set("notch.enabled", Val::Str("on".into())).unwrap();
        cfg::install(s);
        theme::scoped(Some((Theme::Dark, ColorStyle::Nosbar)));
        let mut st = crate::views::ShellApp::new().st;
        st.topics.insert(look::TOPIC, json!({"on": true, "w": 1280, "h": 720, "n": 1}));
        st
    }

    /// What the messages change, as the shell would.
    fn save(msgs: Vec<Msg>) -> usize {
        let mut s = cfg::current();
        let n = msgs.len();
        for m in msgs {
            let Msg::Setting(key, v) = m else { panic!("{m:?}") };
            s.set(key, v).unwrap();
        }
        cfg::install(s);
        n
    }

    fn over() {
        cfg::install(Settings::builtin());
        theme::scoped(None);
    }

    #[test]
    fn it_comes_with_the_camera_and_goes_with_it() {
        let mut st = seen();
        assert!(!shown(&st));
        assert!(sync(&mut st).is_empty() && shown(&st));
        assert!(sync(&mut st).is_empty(), "once");
        // Hidden: it goes, and comes back before it is gone.
        save(update(&mut st, Act::Hide));
        assert!(matches!(sync(&mut st)[..], [Msg::Arm(GONE, _)]) && shown(&st));
        save(vec![Msg::Setting(take::PREVIEW, Val::Bool(true))]);
        assert!(matches!(sync(&mut st)[..], [Msg::Disarm(GONE)]));
        st.topics.insert(look::TOPIC, json!({"on": false}));
        assert!(matches!(sync(&mut st)[..], [Msg::Arm(GONE, _)]));
        timer(&mut st, GONE);
        assert!(!shown(&st) && sync(&mut st).is_empty());
        over();
    }

    /// A photo, a quick video or no camera in the bar: nothing to frame. Nor
    /// over the capture of a screen that is being recorded.
    #[test]
    fn not_over_a_capture_that_has_no_camera() {
        let mut st = seen();
        st.open.insert(snip::WINDOW);
        assert!(bar_camera(&st).is_none() && !due(&st));
        st.open.clear();
        assert!(due(&st));
        st.topics.insert(crate::services::screenshot::record::TOPIC, json!({"active": true, "project": true, "elapsed": 1}));
        rec::topic(&mut st, crate::services::screenshot::record::TOPIC);
        assert!(due(&st));
        st.open.insert(snip::WINDOW);
        assert!(!due(&st));
        over();
    }

    #[test]
    fn it_stays_where_it_is_left() {
        let mut st = seen();
        let own = size(288.0, (1280.0, 720.0), SCREEN);
        assert_eq!(own, (288.0, 162.0));
        let home = corner(place(), own, SCREEN);
        assert_eq!(home, (1920.0 - 288.0 - AIR, 1200.0 - 162.0 - AIR));
        let mut go = |phase, x: f32, y: f32| drag(&mut st, Drag { phase, x: 0.0, y: 0.0, at: (x, y) }, SCREEN);
        // A click moves nothing.
        go(DragPhase::Start, home.0 + 10.0, home.1 + 10.0);
        assert!(go(DragPhase::End, home.0 + 12.0, home.1 + 10.0).is_empty());
        go(DragPhase::Start, home.0 + 10.0, home.1 + 10.0);
        assert!(go(DragPhase::Move, 400.0, 300.0).is_empty());
        assert_eq!(save(go(DragPhase::End, 410.0, 310.0)), 1);
        assert_eq!(corner(place(), own, SCREEN), (400.0, 300.0));
        // Never out of the screen, and against its edge if it is taken there.
        go(DragPhase::Start, 410.0, 310.0);
        save(go(DragPhase::End, -500.0, 5000.0));
        assert_eq!((place(), corner(place(), own, SCREEN)), ((-1.0, 2.0), (0.0, 1200.0 - 162.0)));
        // On another screen, in the same corner.
        assert_eq!(corner(place(), own, Screen { width: 1280, height: 800 }), (0.0, 800.0 - 162.0));
        over();
    }

    #[test]
    fn three_sizes() {
        let mut st = seen();
        let mut widths = Vec::new();
        for _ in 0..4 {
            widths.push(size(SIZES[step()].1, picture_size(&st), SCREEN).0);
            save(update(&mut st, Act::Size(None)));
        }
        assert_eq!(widths, [288.0, 416.0, 192.0, 288.0]);
        // The wheel stops at the ends.
        assert_eq!(save(update(&mut st, Act::Size(Some(true)))), 0);
        // A phone that films upright, and a small screen.
        assert_eq!(size(288.0, (720.0, 1280.0), SCREEN), (162.0, 288.0));
        assert_eq!(size(416.0, (1280.0, 720.0), Screen { width: 640, height: 400 }), (320.0, 180.0));
        over();
    }

    /// While it records, what is under most of it gets the clicks.
    #[test]
    fn recording_it_only_takes_the_pointer_at_the_top() {
        let mut st = seen();
        sync(&mut st);
        tween::forget("notch_cam");
        let own = size(288.0, (1280.0, 720.0), SCREEN);
        let (x, y) = corner(place(), own, SCREEN);
        let there = |st: &State, down: f32| {
            let e = view(st, SCREEN);
            ui::under(&e, (1920.0, 1200.0), (x + 100.0, y + down)).is_some_and(|p| !p.is_empty())
        };
        assert!(there(&st, 10.0) && there(&st, 150.0));
        st.topics.insert(look::TOPIC, json!({"on": true, "w": 1280, "h": 720, "n": 1, "recording": true}));
        assert!(there(&st, 10.0) && !there(&st, 60.0) && !there(&st, 150.0));
        over();
    }

    #[test]
    fn its_buttons_act_inside_what_is_dragged() {
        let mut st = seen();
        sync(&mut st);
        update(&mut st, Act::Over(true));
        tween::forget("notch_cam/over");
        let e = view(&st, SCREEN);
        for name in ["notch-cam-hide", "notch-cam-size"] {
            assert_eq!(ui::acts_on(&e, name, 1), ui::Acts::Press, "{name}");
        }
        over();
    }
}
