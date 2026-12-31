//! Tray icons moved by hand: along the pill to put them in order, out of the
//! bar to keep them behind its arrow, and from the popup back to the bar.
//! While one is carried both show how they would be if it were let go there
//! (`plan`), and the icon goes in a window of its own, over everything.

use super::super::{bar as sides, left_dock, left_reserved, BarPos, Msg, State};
use super::bar_tray::{self, Kept, CELL, ICON, PAD, PILL};
use super::kit::{self as k, vstr};
use super::{bar, frame, pop_tray, tray_own, Act as Notch, CARRY, POP, ZONE};
use crate::services::tray::Action;
use crate::ui::{self, transition, tween, Align, Cursor, Drag, DragPhase, Element, Radius, Screen};
use serde_json::Value;

/// The pointer moves this far before a press is a drag.
const SLOP: f32 = 5.0;
/// It leaves the bar this far past its room.
const EDGE: f32 = 6.0;
/// A place of the pill also takes what is let go this far from its ends.
const NEAR: f32 = CELL;
/// The carried icon and what is around it, and the same on the arrow, which
/// takes it inside a ring.
const LIFTED: (f32, f32) = (24.0, 36.0);
const TUCKED: (f32, f32) = (16.0, 30.0);
const RING: f32 = 3.0;
const LIFT_MS: u32 = 140;

/// It got to its place; its window goes away a bit after the icon shows
/// there, or there would be a frame without it.
const LAND: &str = "notch/tray/land";
const HANDOVER_MS: u64 = 60;
/// The click that ends a drag has gone by.
const OVER: &str = "notch/tray/over";
/// The popup that opened for a drag closes after showing where it went.
const SHUT: &str = "notch/tray/shut";
const SHUT_MS: u64 = 900;

/// An icon that can be picked up, and where it is drawn.
#[derive(Clone, Debug)]
pub struct Grip {
    /// `bar_tray::key`.
    key: String,
    /// Where its window starts on the screen.
    from: (f32, f32),
    screen: Screen,
    out: String,
    in_bar: bool,
}

#[derive(Clone, Debug)]
pub enum Act {
    Drag(Grip, Drag),
    Click(String),
    /// The pointer came to the popup.
    Inside,
}
pub(super) fn act(a: Act) -> Msg {
    Msg::Notch(Notch::TrayDrag(a))
}

/// Where the icon would go.
#[derive(Clone, Copy, Debug, PartialEq)]
enum To {
    /// Before this one of the others in the bar.
    Bar(usize),
    /// Behind the arrow.
    Away,
    /// Where it came from.
    Back,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    Pressed,
    Carried,
    /// Let go, on its way to its place.
    Landing,
    Landed,
}

struct Carry {
    grip: Grip,
    stage: Stage,
    to: To,
    /// The pointer on the screen, where it was pressed, and the middle of the
    /// icon from it.
    at: (f32, f32),
    pressed: (f32, f32),
    middle: (f32, f32),
    lane: Option<Lane>,
    /// The pointer is on the arrow, and its middle.
    tucked: bool,
    arrow: (f32, f32),
    /// Cells of the popup it was taken from: it keeps its size meanwhile, the
    /// pointer's position counts from it.
    cells: usize,
    /// It was let go over the popup.
    over: bool,
}

#[derive(Default)]
pub struct Model {
    carry: Option<Carry>,
    /// This press was a drag.
    lifted: bool,
    /// The click that comes with its release is still to come.
    spent: bool,
    /// The popup opened for the drag.
    opened: bool,
}

/// The pill along the bar, with the carried icon in it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lane {
    start: f32,
    arrow: f32,
    end: f32,
    /// The other icons in it.
    others: usize,
}

impl Lane {
    fn on_arrow(&self, at: f32) -> bool {
        (self.arrow..=self.end).contains(&at)
    }
}

/// `at` is the pointer along the bar, and `middle` the icon's.
fn aim(lane: Option<&Lane>, on_bar: bool, at: f32, middle: f32, in_bar: bool) -> To {
    let away = if in_bar { To::Away } else { To::Back };
    match lane {
        _ if !on_bar => away,
        Some(l) if l.on_arrow(at) => away,
        Some(l) if (l.start - NEAR..l.arrow).contains(&at) => {
            let n = ((middle - l.start - PAD) / CELL - 0.5).round().max(0.0);
            To::Bar((n as usize).min(l.others))
        }
        _ => To::Back,
    }
}

// ---------------------------------------------------------------- what the others see

fn carry(st: &State) -> Option<&Carry> {
    st.notch.tray_drag.carry.as_ref()
}
fn carried(st: &State) -> Option<&Carry> {
    carry(st).filter(|c| c.stage == Stage::Carried)
}
/// The window with the icon is up.
pub fn shown(st: &State) -> bool {
    carry(st).is_some_and(|c| c.stage != Stage::Pressed)
}
/// The cell of this icon is empty: the pointer has it, or it is on its way.
pub fn out(st: &State, key: &str) -> bool {
    carry(st).is_some_and(|c| matches!(c.stage, Stage::Carried | Stage::Landing) && c.grip.key == key)
}
/// Letting it go now keeps it behind the arrow of the bar being drawn.
pub fn leaving(st: &State) -> bool {
    carried(st).is_some_and(|c| c.to == To::Away && bar::here(&c.grip.out))
}
/// Cells the popup keeps.
pub fn cells(st: &State) -> usize {
    carried(st).map_or(0, |c| c.cells)
}
/// The arrangement if it were let go now.
pub fn plan(st: &State) -> Option<Kept> {
    carried(st).map(|c| after(st, c))
}
fn after(st: &State, c: &Carry) -> Kept {
    let mut kept = Kept::now();
    let items = k::items(&st.topic("tray")["items"]);
    let Some(app) = items.iter().find(|i| bar_tray::key(i) == c.grip.key).map(|i| vstr(i, "app")) else { return kept };
    match c.to {
        To::Back => {}
        To::Away => kept.hide(app, true),
        To::Bar(at) => {
            let (shown, rest) = bar_tray::arranged(items, &kept, bar::on_output(&c.grip.out, bar_tray::room));
            // Back where it was: nothing to put in order.
            if shown.get(at).is_some_and(|i| bar_tray::key(i) == c.grip.key) {
                return kept;
            }
            // The ones put there that don't fit come after what does.
            let more = rest.into_iter().filter(|i| kept.waits(i));
            let others: Vec<&str> = shown.into_iter().chain(more).filter(|i| bar_tray::key(i) != c.grip.key).map(|i| vstr(i, "app")).collect();
            kept.hide(app, false);
            kept.place(app, at, &others);
        }
    }
    kept
}

/// Make `e`, the icon `i`, something to pick up. Its click still works.
pub fn grip(st: &State, e: Element<Msg>, i: &Value, screen: Screen, in_bar: bool) -> Element<Msg> {
    if !bar_tray::pill() || vstr(i, "app").is_empty() {
        return e;
    }
    let from = if in_bar && bar::window() == "bar_right" { (screen.width as f32 - left_dock(), 0.0) } else { (0.0, 0.0) };
    let grip = Grip { key: bar_tray::key(i), from, screen, out: bar::output(), in_bar };
    let mut e = e.on_drag(move |d| act(Act::Drag(grip.clone(), d)));
    if carried(st).is_some() {
        // Nothing lights up under what is carried.
        (e.hover, e.pressed, e.tooltip) = (None, None, None);
    }
    hold(st, e)
}
/// `e` has the icons: the hand is closed while it carries one of them.
pub fn hold(st: &State, e: Element<Msg>) -> Element<Msg> {
    if carried(st).is_some() { e.cursor(Cursor::Grabbing) } else { e }
}
/// The place of the icon while it is `out`.
pub fn hole(st: &State, size: f32, name: String) -> Element<Msg> {
    let fill = carried(st).is_some().then(k::common);
    ui::row(vec![]).key(name).with(|s| {
        s.width = Some(size);
        s.height = Some(size);
        s.radius = Radius::all((size * 0.36).round());
        s.background = fill;
    })
}

// ---------------------------------------------------------------- the drag

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    match act {
        Act::Click(_) if st.notch.tray_drag.spent => Vec::new(),
        Act::Click(key) => vec![Msg::Tray(key, Action::Activate)],
        Act::Inside => {
            st.notch.tray_drag.opened = false;
            vec![Msg::Disarm(SHUT)]
        }
        Act::Drag(grip, d) => {
            let at = (d.at.0 + grip.from.0, d.at.1 + grip.from.1);
            match d.phase {
                DragPhase::Start => press(st, grip, at, d),
                DragPhase::Move => moved(st, at),
                DragPhase::End => let_go(st),
            }
        }
    }
}

fn press(st: &mut State, grip: Grip, at: (f32, f32), d: Drag) -> Vec<Msg> {
    let side = if grip.in_bar { CELL } else { pop_tray::CELL };
    let cells = if grip.in_bar { 0 } else { bar::on_output(&grip.out, || pop_tray::cells(st)) };
    let middle = ((0.5 - d.x) * side, (0.5 - d.y) * side);
    let m = &mut st.notch.tray_drag;
    (m.lifted, m.spent) = (false, false);
    m.carry = Some(Carry { grip, stage: Stage::Pressed, to: To::Back, at, pressed: at, middle, lane: None, tucked: false, arrow: at, cells, over: false });
    vec![Msg::Disarm(LAND)]
}

fn moved(st: &mut State, at: (f32, f32)) -> Vec<Msg> {
    let (mut out, mut closes) = (Vec::new(), false);
    let Some(c) = st.notch.tray_drag.carry.as_mut() else { return out };
    match c.stage {
        Stage::Pressed if (at.0 - c.pressed.0).hypot(at.1 - c.pressed.1) <= SLOP => return out,
        Stage::Pressed => {
            c.stage = Stage::Carried;
            st.notch.tray_drag.lifted = true;
            tween::forget(CARRY);
            tween::glide(&format!("{CARRY}/up"), 0.0, 1.0, LIFT_MS);
            measure(st);
            out.push(Msg::Disarm(SHUT));
            out.extend(pop_tray::lifted(st));
            // It hangs from an icon that moves.
            closes = tray_own::on_icon(st);
            if closes {
                out.push(Msg::Close(POP));
            }
        }
        Stage::Carried => {}
        Stage::Landing | Stage::Landed => return out,
    }
    let flat = super::top();
    let along = |p: (f32, f32)| if flat { p.0 } else { p.1 };
    let right = st.pos == BarPos::Right;
    let Some(c) = st.notch.tray_drag.carry.as_mut() else { return out };
    c.at = at;
    let on_bar = match (flat, right) {
        (true, _) => at.1 < ZONE + EDGE,
        (_, false) => at.0 < left_reserved() + EDGE,
        _ => at.0 > c.grip.screen.width as f32 - left_reserved() - EDGE,
    };
    c.to = aim(c.lane.as_ref(), on_bar, along(at), along(at) + along(c.middle), c.grip.in_bar);
    let was = std::mem::replace(&mut c.tucked, on_bar && c.lane.is_some_and(|l| l.on_arrow(along(at))));
    if c.tucked && !was {
        let c = &*c;
        let (screen, name) = (c.grip.screen, c.grip.out.clone());
        let arrow = bar::on_output(&name, || place(st, screen, "tray"));
        if let (Some(c), Some((x, y, w, h))) = (st.notch.tray_drag.carry.as_mut(), arrow) {
            c.arrow = (x + w / 2.0, y + h / 2.0);
        }
    }
    let Some(c) = carry(st) else { return out };
    if c.to == To::Away && !closes && !pop_tray::on_rest(st) {
        st.notch.tray_drag.opened = super::pop(st) != Some(super::Pop::Tray);
        out.extend(pop_tray::show_rest(st));
    }
    out
}

/// Where the places of the pill are.
fn measure(st: &mut State) {
    let flat = super::top();
    let Some(c) = st.notch.tray_drag.carry.as_mut() else { return };
    c.to = To::Bar(0);
    let Some(c) = carry(st) else { return };
    let along = |b: (f32, f32, f32, f32)| if flat { (b.0, b.2) } else { (b.1, b.3) };
    let lane = bar::on_output(&c.grip.out, || {
        let (start, len) = along(place(st, c.grip.screen, PILL)?);
        let (arrow, _) = along(place(st, c.grip.screen, "tray")?);
        Some(Lane { start, arrow, end: start + len, others: bar_tray::split(st).0.len().saturating_sub(1) })
    });
    if let Some(c) = st.notch.tray_drag.carry.as_mut() {
        (c.lane, c.to) = (lane, To::Back);
    }
}
/// Where a piece of the bar rests.
fn place(st: &State, screen: Screen, name: &str) -> Option<(f32, f32, f32, f32)> {
    if super::top() { bar::pill_box(st, screen, name) } else { sides::item_box(st, screen, name) }
}

fn let_go(st: &mut State) -> Vec<Msg> {
    let m = &mut st.notch.tray_drag;
    let mut out = Vec::new();
    if std::mem::take(&mut m.lifted) {
        m.spent = true;
        out.push(Msg::Arm(OVER, 1));
    }
    let Some(c) = &m.carry else { return out };
    match c.stage {
        Stage::Pressed => {
            m.carry = None;
            // The click stopped it from closing.
            if m.opened {
                out.push(Msg::Arm(SHUT, SHUT_MS));
            }
        }
        Stage::Carried => {
            let Some(c) = carry(st) else { return out };
            let kept = after(st, c);
            if kept != Kept::now() {
                out.push(kept.save());
            }
            let over = pop_tray::on_rest(st) && over_popup(st, c);
            out.extend(land(st, over));
        }
        Stage::Landing | Stage::Landed => {}
    }
    out
}
fn over_popup(st: &State, c: &Carry) -> bool {
    in_popup(st, c.grip.screen, pop_tray::GRID).is_some_and(|(x, y, w, h)| {
        let away = |v: f32, from: f32, len: f32| (from - v).max(v - from - len);
        away(c.at.0, x, w).max(away(c.at.1, y, h)) <= k::PAD
    })
}
fn in_popup(st: &State, screen: Screen, key: &str) -> Option<(f32, f32, f32, f32)> {
    tween::at_rest(|| ui::locate(&frame::popup(st, screen), screen.width as f32, screen.height as f32, key))
}

fn land(st: &mut State, over: bool) -> Vec<Msg> {
    let Some(c) = st.notch.tray_drag.carry.as_mut() else { return Vec::new() };
    c.stage = Stage::Landing;
    c.over = over;
    vec![Msg::Arm(LAND, u64::from(transition::scaled_ms(k::MS)) + 20)]
}

/// Escape: it goes back to where it was. None = nothing is carried.
pub fn cancel(st: &mut State) -> Option<Vec<Msg>> {
    let c = st.notch.tray_drag.carry.as_mut().filter(|c| c.stage == Stage::Carried)?;
    c.to = To::Back;
    Some(land(st, false))
}
/// The bar it comes from goes away.
pub fn drop_it(st: &mut State) {
    st.notch.tray_drag.carry = None;
}
/// So does the popup.
pub fn popup_closed(st: &mut State) -> Vec<Msg> {
    st.notch.tray_drag.opened = false;
    let mut out = vec![Msg::Disarm(SHUT)];
    if carried(st).is_some_and(|c| !c.grip.in_bar) {
        out.extend(cancel(st).unwrap_or_default());
    }
    out
}

pub fn timer(st: &mut State, id: &'static str) -> Vec<Msg> {
    match (id, carry(st).map(|c| c.stage)) {
        (OVER, _) => st.notch.tray_drag.spent = false,
        (LAND, Some(Stage::Landing)) => {
            if let Some(c) = st.notch.tray_drag.carry.as_mut() {
                c.stage = Stage::Landed;
            }
            return vec![Msg::Arm(LAND, HANDOVER_MS)];
        }
        (LAND, Some(Stage::Landed)) => {
            let m = &mut st.notch.tray_drag;
            let Some(c) = m.carry.take() else { return Vec::new() };
            m.opened &= !c.over;
            let opened = m.opened;
            if !pop_tray::on_rest(st) {
                return Vec::new();
            }
            if opened && c.to == To::Away {
                return vec![Msg::Arm(SHUT, SHUT_MS)];
            }
            // It was only for this, or nothing is left behind the arrow.
            if opened || bar_tray::split(st).1.is_empty() {
                return vec![Msg::Close(POP)];
            }
        }
        (SHUT, None) if pop_tray::on_rest(st) => return vec![Msg::Close(POP)],
        _ => {}
    }
    Vec::new()
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    match name {
        "locked" if st.topic("locked") == true => drop_it(st),
        "tray" => {
            let Some(c) = carry(st) else { return Vec::new() };
            let here = k::items(&st.topic("tray")["items"]).iter().any(|i| bar_tray::key(i) == c.grip.key && vstr(i, "status") != "Passive");
            match c.stage {
                // Its program is gone.
                _ if !here => drop_it(st),
                Stage::Carried => {
                    let to = c.to;
                    measure(st);
                    if let Some(c) = st.notch.tray_drag.carry.as_mut() {
                        c.to = to;
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
    Vec::new()
}

// ---------------------------------------------------------------- the icon in the hand

/// The middle of its place, and whether it goes out of sight there.
fn home(st: &State, screen: Screen, c: &Carry) -> Option<((f32, f32), bool)> {
    let key = &c.grip.key;
    let (place, gone) = if bar_tray::split(st).0.iter().any(|i| bar_tray::key(i) == *key) {
        (place(st, screen, &format!("tray-{key}")), false)
    } else if pop_tray::on_rest(st) {
        (in_popup(st, screen, &pop_tray::cell_key(key)), false)
    } else {
        (place(st, screen, "tray"), true)
    };
    place.map(|(x, y, w, h)| ((x + w / 2.0, y + h / 2.0), gone))
}

/// The `notch_carry` window.
pub fn view(st: &State, screen: Screen) -> Element<Msg> {
    let Some(c) = carry(st).filter(|c| c.stage != Stage::Pressed) else { return ui::spacer() };
    let Some(i) = k::items(&st.topic("tray")["items"]).iter().find(|i| bar_tray::key(i) == c.grip.key) else {
        return ui::spacer();
    };
    let (w, h) = (screen.width as f32, screen.height as f32);
    let hand = ((c.at.0 + c.middle.0).clamp(0.0, w), (c.at.1 + c.middle.1).clamp(0.0, h));
    let held = c.stage == Stage::Carried;
    let (to, gone) = if held { (hand, false) } else { home(st, screen, c).unwrap_or((hand, true)) };
    let glide = |what: &str, v: f32, ms: u32| tween::value(&format!("{CARRY}/{what}"), v, ms);
    let ms = if held { 0 } else { k::MS };
    let (x, y) = (glide("x", to.0, ms), glide("y", to.1, ms));
    let flag = |on: bool| f32::from(u8::from(on));
    let tucked = glide("tucked", flag(held && c.tucked), LIFT_MS);
    let (x, y) = (x + (c.arrow.0 - x) * tucked, y + (c.arrow.1 - y) * tucked);
    let up = glide("up", flag(held), if held { LIFT_MS } else { k::MS });
    let left = glide("left", flag(!gone), ms);
    // In whole pixels: each size of a picture is made once.
    let size = ICON + (LIFTED.0 - ICON) * up + (TUCKED.0 - LIFTED.0) * tucked;
    let size = (size * (0.5 + 0.5 * left)).round();
    let round = CELL + (LIFTED.1 - CELL) * up + (TUCKED.1 - LIFTED.1) * tucked;
    let back = ui::row(vec![]).halign(Align::Center).valign(Align::Center).with(|s| {
        s.width = Some(round);
        s.height = Some(round);
        s.radius = Radius::all((round * (0.36 + 0.14 * tucked)).round());
        s.fill(k::over(k::bg()));
        s.border_width = RING * tucked;
        s.border_color = Some(k::accent());
        s.shadows = k::shadows();
        s.opacity = up;
    });
    let picture = bar_tray::picture(&i["icon"], size).unwrap_or_else(|| k::glyph(bar_tray::APP, size));
    let e = ui::overlay(vec![back, picture]).halign(Align::Start).valign(Align::Start).with(|s| {
        s.width = Some(LIFTED.1);
        s.height = Some(LIFTED.1);
        s.margin.left = x - LIFTED.1 / 2.0;
        s.margin.top = y - LIFTED.1 / 2.0;
        s.opacity = left;
        k::inked(s, bar_tray::ink(i), 0.0);
    });
    // Under the pointer it only counts while it is held: Mutter shows our
    // cursor over a window of ours alone. Hyprland, with no window to hold the
    // focus, gives the pointer to what shows under it, and the button goes up.
    let e = ui::overlay(vec![e]);
    if held && !crate::session::is_hyprland() { e } else { e.untouched() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{self as cfg, Settings, Val};
    use crate::theme::{scoped, ColorStyle, Theme};
    use crate::views::ShellApp;
    use serde_json::json;

    const WIDE: Screen = Screen { width: 1920, height: 1200 };

    fn set(pos: BarPos, order: &str, hidden: &str) {
        let mut s = Settings::builtin();
        s.set_cli("notch.enabled", "on").unwrap();
        s.set_cli("bar.position", pos.as_str()).unwrap();
        s.set("notch.tray_order", Val::Str(order.into())).unwrap();
        s.set("notch.tray_hidden", Val::Str(hidden.into())).unwrap();
        cfg::install(s);
    }
    fn app(pos: BarPos, icons: usize, order: &str, hidden: &str) -> ShellApp {
        scoped(Some((Theme::Dark, ColorStyle::Nosbar)));
        set(pos, order, hidden);
        let mut app = ShellApp::new();
        app.st.pos = pos;
        // The pointer is there: the bar shows all it has.
        bar::unfold(&mut app.st, true);
        put(&mut app.st, icons);
        app
    }
    fn put(st: &mut State, icons: usize) {
        let item = |n: usize| json!({"service": format!(":1.{n}"), "path": "/x", "app": n.to_string(), "title": "App", "status": "Active"});
        st.topics.insert("tray", json!({"items": (0..icons).map(item).collect::<Vec<_>>()}));
    }
    /// The middle of a piece of the bar, or of a cell of the popup.
    fn middle((x, y, w, h): (f32, f32, f32, f32)) -> (f32, f32) {
        (x + w / 2.0, y + h / 2.0)
    }
    fn on_bar(st: &State, name: &str) -> (f32, f32) {
        middle(place(st, WIDE, name).unwrap_or_else(|| panic!("no {name}")))
    }
    fn key(n: usize) -> String {
        format!(":1.{n}/x")
    }
    fn drag(st: &mut State, n: usize, in_bar: bool, phase: DragPhase, at: (f32, f32)) -> Vec<Msg> {
        drag_key(st, &key(n), in_bar, phase, at)
    }
    fn drag_key(st: &mut State, key: &str, in_bar: bool, phase: DragPhase, at: (f32, f32)) -> Vec<Msg> {
        let grip = Grip { key: key.to_owned(), from: (0.0, 0.0), screen: WIDE, out: String::new(), in_bar };
        update(st, Act::Drag(grip, Drag { phase, x: 0.5, y: 0.5, at }))
    }
    /// Carry icon `n` from its place to `to`, without letting it go.
    fn carry_to(st: &mut State, n: usize, to: (f32, f32)) -> Vec<Msg> {
        carry_key(st, &key(n), to)
    }
    fn carry_key(st: &mut State, key: &str, to: (f32, f32)) -> Vec<Msg> {
        let in_bar = bar_tray::split(st).0.iter().any(|i| bar_tray::key(i) == key);
        let from = if in_bar { on_bar(st, &format!("tray-{key}")) } else { middle(in_popup(st, WIDE, &pop_tray::cell_key(key)).unwrap()) };
        drag_key(st, key, in_bar, DragPhase::Start, from);
        let mut out = drag_key(st, key, in_bar, DragPhase::Move, ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0));
        out.extend(drag_key(st, key, in_bar, DragPhase::Move, to));
        out
    }
    fn open(st: &mut State) {
        st.open.insert(POP);
        st.notch.pop = Some(super::super::Pop::Tray);
        pop_tray::opened(st);
    }
    fn apps(st: &State) -> (String, String) {
        let names = |l: Vec<&Value>| l.into_iter().map(|i| vstr(i, "app")).collect();
        let (shown, rest) = bar_tray::split(st);
        (names(shown), names(rest))
    }
    fn both(shown: &str, rest: &str) -> (String, String) {
        (shown.to_owned(), rest.to_owned())
    }
    /// What letting it go saves: the order, and the ones behind the arrow.
    fn saved(out: &[Msg]) -> Option<(String, String)> {
        out.iter().find_map(|m| match m {
            Msg::Settings(l) => match &l[..] {
                [(_, Val::Str(order)), (_, Val::Str(hidden))] => Some((order.clone(), hidden.clone())),
                _ => None,
            },
            _ => None,
        })
    }
    fn let_it_go(st: &mut State, n: usize) -> Vec<Msg> {
        let_key_go(st, &key(n))
    }
    fn let_key_go(st: &mut State, key: &str) -> Vec<Msg> {
        let c = carry(st).unwrap();
        let (at, in_bar) = (c.at, c.grip.in_bar);
        drag_key(st, key, in_bar, DragPhase::End, at)
    }
    fn done() {
        scoped(None);
        cfg::install(Settings::builtin());
    }

    #[test]
    fn a_shaky_click_is_a_click() {
        let mut app = app(BarPos::Top, 3, "", "");
        let st = &mut app.st;
        let (x, y) = on_bar(st, &format!("tray-{}", key(1)));
        let click = |st: &mut State| update(st, Act::Click(key(1))).len() == 1;
        drag(st, 1, true, DragPhase::Start, (x, y));
        drag(st, 1, true, DragPhase::Move, (x + 3.0, y - 3.0));
        assert!(!shown(st) && plan(st).is_none());
        assert!(drag(st, 1, true, DragPhase::End, (x + 3.0, y)).is_empty());
        assert!(click(st));
        // A drag that comes back to its place is not one, and the next is.
        carry_to(st, 1, (x, y + 200.0));
        drag(st, 1, true, DragPhase::Move, (x, y));
        let out = let_it_go(st, 1);
        assert!(saved(&out).is_none() && !click(st));
        timer(st, OVER);
        assert!(click(st));
        done();
    }

    #[test]
    fn along_the_pill_they_change_places() {
        for pos in [BarPos::Top, BarPos::Left, BarPos::Right] {
            let mut app = app(pos, 4, "", "");
            let st = &mut app.st;
            let last = on_bar(st, &format!("tray-{}", key(3)));
            carry_to(st, 0, last);
            assert_eq!(apps(st), both("1230", ""), "{pos:?}: the others make room");
            assert!(out(st, &key(0)) && !leaving(st));
            assert_eq!(saved(&let_it_go(st, 0)), Some(("1|2|3|0".into(), String::new())), "{pos:?}");
            // A bit before the first one.
            let first = on_bar(st, PILL);
            drop_it(st);
            let (x, y, _, _) = place(st, WIDE, PILL).unwrap();
            let before = if pos == BarPos::Top { (x - 10.0, first.1) } else { (first.0, y - 10.0) };
            carry_to(st, 3, before);
            assert_eq!(saved(&let_it_go(st, 3)), Some(("3|0|1|2".into(), String::new())), "{pos:?}");
        }
        done();
    }

    #[test]
    fn out_of_the_bar_it_stays_behind_the_arrow() {
        for pos in [BarPos::Top, BarPos::Left, BarPos::Right] {
            let mut app = app(pos, 4, "", "2");
            let st = &mut app.st;
            let out = carry_to(st, 1, (900.0, 600.0));
            assert_eq!(apps(st), both("03", "12"), "{pos:?}");
            assert!(leaving(st) && !out.is_empty(), "{pos:?}: the arrow lights up and opens");
            assert_eq!(saved(&let_it_go(st, 1)), Some((String::new(), "2|1".into())));
            // On the arrow too, and not on another pill.
            drop_it(st);
            let arrow = on_bar(st, "tray");
            carry_to(st, 1, arrow);
            assert!(leaving(st) && carry(st).unwrap().arrow == arrow);
            drop_it(st);
            let clock = on_bar(st, "clock");
            carry_to(st, 1, clock);
            assert!(!leaving(st) && saved(&let_it_go(st, 1)).is_none(), "{pos:?}: it goes back");
        }
        done();
    }

    #[test]
    fn from_the_popup_it_comes_back_where_it_is_let_go() {
        for pos in [BarPos::Top, BarPos::Left, BarPos::Right] {
            let mut app = app(pos, 5, "", "3|4");
            let st = &mut app.st;
            open(st);
            assert_eq!(pop_tray::cells(st), 3);
            let second = on_bar(st, &format!("tray-{}", key(1)));
            carry_to(st, 4, (900.0, 600.0));
            assert_eq!(apps(st), both("012", "34"), "{pos:?}: out of the bar it goes back");
            drop_it(st);
            carry_to(st, 4, second);
            let (shown, rest) = apps(st);
            assert!(shown.len() == 4 && shown.contains('4') && rest == "3", "{pos:?}: {shown}");
            assert!(pop_tray::cells(st) == 2 && cells(st) == 3, "the popup doesn't move under the pointer");
            let (order, hidden) = saved(&let_it_go(st, 4)).unwrap();
            assert_eq!((order.replace('|', ""), hidden), (shown, "3".into()), "{pos:?}");
        }
        done();
    }

    /// Wi-Fi and Bluetooth, the bar's own.
    fn radios(st: &mut State, on: bool) {
        st.topics.insert("sys", json!({"network": {"type": "wifi", "style": "high", "ssid": "Home"}}));
        st.topics.insert("wifi", json!({"available": true, "enabled": true}));
        st.topics.insert("bluetooth", json!({"available": on, "powered": on}));
        tray_own::topic(st, "bluetooth");
    }
    const WIFI: &str = "nosbar/wifi";
    const BLUETOOTH: &str = "nosbar/bluetooth";

    #[test]
    fn the_bars_own_go_where_the_others_go() {
        for pos in [BarPos::Top, BarPos::Left, BarPos::Right] {
            let mut a = app(pos, 2, "", "");
            let st = &mut a.st;
            radios(st, true);
            assert_eq!(apps(st), both("01wifibluetooth", ""), "{pos:?}");
            // Behind the arrow, by the setting of all the others.
            carry_key(st, WIFI, (900.0, 600.0));
            assert_eq!(apps(st), both("01bluetooth", "wifi"), "{pos:?}");
            assert_eq!(saved(&let_key_go(st, WIFI)), Some((String::new(), "wifi".into())), "{pos:?}");
            drop_it(st);
            // And back, before a program.
            set(pos, "", "wifi");
            open(st);
            let ((x, y, _, _), pill) = (place(st, WIDE, PILL).unwrap(), on_bar(st, PILL));
            carry_key(st, WIFI, if pos == BarPos::Top { (x - 10.0, pill.1) } else { (pill.0, y - 10.0) });
            assert_eq!(apps(st), both("wifi01bluetooth", ""), "{pos:?}");
            assert_eq!(saved(&let_key_go(st, WIFI)), Some(("wifi|0|1|bluetooth".into(), String::new())), "{pos:?}");
            drop_it(st);
            // A program goes over them too.
            set(pos, "", "");
            let last = on_bar(st, &format!("tray-{BLUETOOTH}"));
            carry_to(st, 0, last);
            assert_eq!(apps(st), both("1wifibluetooth0", ""), "{pos:?}");
            drop_it(st);
        }
        done();
    }

    /// What hangs from an icon closes before it moves, and only that.
    #[test]
    fn an_open_menu_of_the_bars_own_lets_it_go() {
        let mut a = app(BarPos::Top, 2, "", "");
        let st = &mut a.st;
        radios(st, true);
        let closes = |out: &[Msg]| out.iter().any(|m| matches!(m, Msg::Close(POP)));
        let shows = |out: &[Msg]| out.iter().any(|m| matches!(m, Msg::Show(POP)));
        st.open.insert(POP);
        st.notch.pop = Some(super::super::Pop::Bluetooth);
        let away = (900.0, 600.0);
        let from = on_bar(st, &format!("tray-{BLUETOOTH}"));
        drag_key(st, BLUETOOTH, true, DragPhase::Start, from);
        // One closes and the other opens, each in its own move.
        let out = drag_key(st, BLUETOOTH, true, DragPhase::Move, away);
        assert!(closes(&out) && !shows(&out));
        st.open.remove(POP);
        let out = drag_key(st, BLUETOOTH, true, DragPhase::Move, away);
        assert!(!closes(&out) && shows(&out) && st.notch.tray_drag.opened);
        // Its radio goes away: there is nothing to carry.
        radios(st, false);
        assert!(!shown(st));
        // From the arrow it moves with nothing under it.
        set(BarPos::Top, "", "bluetooth");
        radios(st, true);
        st.open.insert(POP);
        st.notch.pop = Some(super::super::Pop::Bluetooth);
        assert!(!closes(&carry_to(st, 0, from)));
        done();
    }

    #[test]
    fn a_full_bar_takes_one_more() {
        // The bar shows six by itself, and the seventh by hand.
        let mut a = app(BarPos::Top, 9, "", "");
        let st = &mut a.st;
        open(st);
        assert_eq!(apps(st), both("012345", "678"));
        let first = on_bar(st, &format!("tray-{}", key(0)));
        carry_to(st, 8, first);
        assert_eq!(apps(st).1, "67");
        let (order, _) = saved(&let_it_go(st, 8)).unwrap();
        assert_eq!(order.split('|').count(), 7);
        // On a short monitor the last one makes room for it, wherever it goes.
        let mut a = app(BarPos::Left, 9, "0|1|2|3|4|5|6|7|8", "");
        let st = &mut a.st;
        let fit = |st: &State, height: u32| sides::item_box(st, Screen { width: 1920, height }, "tray").map(|_| bar_tray::room());
        let height = (400..1200).rev().find(|h| fit(st, *h) == Some(7)).unwrap();
        let short = Screen { width: 1920, height };
        for at in 0..9 {
            let mut kept = Kept::default();
            let all: Vec<String> = (0..8).map(|n| n.to_string()).collect();
            kept.place("8", at, &all.iter().map(String::as_str).collect::<Vec<_>>());
            set(BarPos::Left, &saved(&[kept.save()]).unwrap().0, "");
            assert_eq!(fit(st, height), Some(7));
            let (shown, rest) = apps(st);
            assert_eq!((shown.len(), rest.len(), shown.contains('8')), (7, 2, at < 7));
        }
        // So the last place is the last one that is seen.
        open(st);
        let last = apps(st).0.pop().unwrap().to_string();
        let other = apps(st).1.pop().unwrap().to_digit(10).unwrap() as usize;
        let to = middle(sides::item_box(st, short, &format!("tray-:1.{last}/x")).unwrap());
        let grip = Grip { key: key(other), from: (0.0, 0.0), screen: short, out: String::new(), in_bar: false };
        for (phase, at) in [(DragPhase::Start, (300.0, 600.0)), (DragPhase::Move, (100.0, 600.0)), (DragPhase::Move, to)] {
            update(st, Act::Drag(grip.clone(), Drag { phase, x: 0.5, y: 0.5, at }));
        }
        assert_eq!(carry(st).unwrap().to, To::Bar(6));
        assert!(apps(st).0.ends_with(&other.to_string()), "{:?}", apps(st));
        done();
    }

    #[test]
    fn escape_and_the_rest_lose_nothing() {
        let mut app = app(BarPos::Top, 4, "", "3");
        let st = &mut app.st;
        assert!(cancel(st).is_none(), "nothing to let go");
        carry_to(st, 1, (900.0, 600.0));
        assert!(cancel(st).is_some_and(|out| saved(&out).is_none()));
        assert_eq!(apps(st), both("012", "3"));
        assert!(saved(&let_it_go(st, 1)).is_none(), "the button goes up later");
        assert!(update(st, Act::Click(key(1))).is_empty());
        assert!(shown(st) && out(st, &key(1)), "on its way back");
        timer(st, LAND);
        assert!(shown(st) && !out(st, &key(1)), "in its place, before its window goes");
        timer(st, LAND);
        assert!(!shown(st));
        // The popup closes with one of its icons in the hand.
        open(st);
        carry_to(st, 3, (900.0, 600.0));
        st.open.remove(POP);
        popup_closed(st);
        assert!(carried(st).is_none() && shown(st));
        // Its program closes, and the screen locks.
        put(st, 3);
        topic(st, "tray");
        assert!(!shown(st));
        carry_to(st, 1, (900.0, 600.0));
        put(st, 2);
        topic(st, "tray");
        assert!(shown(st), "another one closes");
        st.topics.insert("locked", json!(true));
        topic(st, "locked");
        assert!(!shown(st));
        done();
    }

    #[test]
    fn the_popup_that_opens_for_it_closes_after() {
        let mut app = app(BarPos::Top, 4, "", "3");
        let st = &mut app.st;
        let lands = |st: &mut State| {
            timer(st, LAND);
            timer(st, LAND)
        };
        let closes = |out: &[Msg]| out.iter().any(|m| matches!(m, Msg::Close(POP)));
        let waits = |out: &[Msg]| out.iter().any(|m| matches!(m, Msg::Arm(SHUT, _)));
        let away = |st: &mut State| {
            carry_to(st, 1, (900.0, 600.0));
            open(st);
            let_it_go(st, 1);
            lands(st)
        };
        assert!(waits(&away(st)));
        assert!(closes(&timer(st, SHUT)));
        // Another one, or a click, only makes it wait.
        assert!(waits(&away(st)));
        let at = on_bar(st, &format!("tray-{}", key(0)));
        drag(st, 0, true, DragPhase::Start, at);
        assert!(timer(st, SHUT).is_empty());
        assert!(waits(&drag(st, 0, true, DragPhase::End, at)));
        // Escape closes it, and it stays for the pointer that goes to it.
        carry_to(st, 1, (900.0, 600.0));
        cancel(st);
        assert!(closes(&lands(st)));
        assert!(waits(&away(st)));
        update(st, Act::Inside);
        assert!(away(st).is_empty());
        // The last one behind the arrow comes back: nothing is left there.
        carry_to(st, 3, at);
        let (order, hidden) = saved(&let_it_go(st, 3)).unwrap();
        set(BarPos::Top, &order, &hidden);
        assert!(closes(&lands(st)));
        done();
    }

    #[test]
    fn the_icon_follows_the_pointer_and_lands_in_its_place() {
        let mut app = app(BarPos::Top, 3, "", "");
        let st = &mut app.st;
        let at = |st: &State| {
            let ui::Kind::Overlay { children } = view(st, WIDE).kind else { return None };
            children.first().map(|e| (e.style.margin.left + LIFTED.1 / 2.0, e.style.margin.top + LIFTED.1 / 2.0))
        };
        assert_eq!(at(st), None);
        carry_to(st, 1, (900.0, 600.0));
        assert_eq!(at(st), Some((900.0, 600.0)));
        drag(st, 1, true, DragPhase::Move, (-40.0, 5000.0));
        assert_eq!(at(st), Some((0.0, 1200.0)), "never out of sight");
        cancel(st);
        let to = tween::at_rest(|| at(st)).unwrap();
        let place = on_bar(st, &format!("tray-{}", key(1)));
        assert!((to.0 - place.0).abs() < 1.0 && (to.1 - place.1).abs() < 1.0, "{to:?} {place:?}");
        done();
    }
}
