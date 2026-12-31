//! The workspaces as live pictures, on Super+Tab (Hyprland; on
//! GNOME the extension paints it, `modulos/cambiador.js`, and this one does
//! the same). The pictures are `services/hypr/vistas.rs`'s, a few a second
//! and only while it is up.
//!
//! With Super held, Tab goes from one to the next and letting go of it takes
//! you there; after a short tap it stays, for the arrows, the numbers, the
//! wheel or the pointer. A window is dragged from one to another.
//!
//! The shell calls these from the places every window has (`views/mod.rs`).

use std::collections::{BTreeSet, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tiny_skia::Pixmap;

use super::super::bar::{json_f64, json_list, json_str, workspace_icon};
use super::super::{Msg, State};
use super::kit as k;
use crate::services::hypr::vistas::{self, Source, Thumb, Want};
use crate::services::hypr::espacios;
use crate::services::hyprland::{self, Desk, Placed};
use crate::theme;
use crate::ui::{self, tween, Align, Color, Cursor, Edges, Element, Font, FontWeight, KeyPress, Pointer, PointerPhase, Radius, Screen, ScrollDir, Transition, WindowKind, WindowSpec};

pub const WINDOW: &str = "switcher";

/// How much of the monitor's width a picture takes, and how many go in a row.
const WIDE: f32 = 0.17;
const ROW: usize = 5;
/// Between one and the next, inside the box and inside each one.
const APART: f32 = 12.0;
const PAD: f32 = 14.0;
const EDGE: f32 = 8.0;
/// The number and the icons under a picture.
const FOOT: f32 = 24.0;
const NUMBER: f32 = 15.0;
const GHOST: f32 = 18.0;
const ICON: f32 = 20.0;
const ICONS: usize = 5;
/// Corners of the box, of what marks the chosen one and of a picture.
const BOX: f32 = 28.0;
const MARK: f32 = 20.0;
const PICTURE: f32 = 14.0;
const MS: u32 = 180;
/// The pointer moves this far before a press is a drag.
const SLOP: f32 = 6.0;
/// The one on screen moves; the rest hardly ever do.
const SEEN: Duration = Duration::from_millis(250);
const HIDDEN: Duration = Duration::from_millis(1000);

#[derive(Clone, Debug, Default)]
pub struct Model {
    desk: Desk,
    /// The workspace that is chosen.
    chosen: i64,
    /// A shortcut opened it, and its keys are still down.
    held: bool,
    /// Another one was chosen since.
    changed: bool,
    /// Where the pointer was when it came: until it moves it chooses nothing.
    rested: Option<(f32, f32)>,
    moved: bool,
    press: Option<Press>,
    /// Where it left for.
    going: Option<i64>,
    /// The last picture of each one and the windows it had: what shows the
    /// next time until there is another, if they are still the same.
    kept: HashMap<i64, (Boxes, Arc<Thumb>)>,
}

/// The windows of a workspace and where they are, whichever was used last.
type Boxes = Vec<(u64, [i32; 4])>;

fn boxes(desk: &Desk, workspace: i64) -> Boxes {
    let its = desk.windows.iter().filter(|w| w.workspace == workspace);
    let mut all: Boxes = its.map(|w| (w.address, [w.at.0, w.at.1, w.size.0, w.size.1].map(|v| v as i32))).collect();
    all.sort_unstable();
    all
}

/// A button went down on a window of a picture.
#[derive(Clone, Copy, Debug)]
struct Press {
    window: Placed,
    /// Where it was, from the corner of its box, and where the pointer is.
    grip: (f32, f32),
    from: (f32, f32),
    at: (f32, f32),
    carried: bool,
}

#[derive(Clone, Debug)]
pub enum Act {
    /// `Msg::Arm("switcher/…", ms)` went off.
    Timer(&'static str),
    /// Over the pictures.
    Pointer(Pointer),
}

fn up(st: &State) -> bool {
    st.open.contains(WINDOW)
}

/// Its window while it is up. Whoever closed it, its pictures and its keys end
/// here.
pub fn windows(st: &State) -> Vec<WindowSpec> {
    let up = up(st);
    if crate::session::is_hyprland() && !cfg!(test) {
        espacios::keyboard(up);
        // Of every window of `st.open`, but the capture bar has the keyboard.
        hyprland::popup_open(st.open.iter().any(|w| *w != super::super::snip::WINDOW));
        if !up {
            vistas::look(WINDOW, Vec::new());
        }
    }
    let spec = WindowSpec { name: WINDOW.into(), kind: WindowKind::Dialog { rect: None } };
    up.then_some(spec).into_iter().collect()
}

// ---------------------------------------------------------------- where all is

/// Its places, in logical px that are whole pixels of the monitor.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Grid {
    picture: (f32, f32),
    tile: (f32, f32),
    apart: f32,
    row: usize,
    count: usize,
}

impl Grid {
    fn new(desk: &Desk, count: usize) -> Self {
        let whole = |v: f32| (v * desk.scale).round() / desk.scale;
        let wide = desk.size.0 * WIDE;
        let picture = (whole(wide), whole(wide * desk.size.1 / desk.size.0.max(1.0)));
        let edge = whole(EDGE);
        let tile = (picture.0 + 2.0 * edge, picture.1 + 3.0 * edge + whole(FOOT));
        let row = if count > 2 * ROW { ROW } else if count > ROW { count.div_ceil(2) } else { count };
        Self { picture, tile, apart: whole(APART), row: row.max(1), count }
    }

    fn at(&self, n: usize) -> (f32, f32) {
        let line = n / self.row;
        // The last line goes in the middle.
        let last = (self.count.max(1) - 1) / self.row;
        let missing = if line == last { (last + 1) * self.row - self.count.max(1) } else { 0 };
        let step = self.tile.0 + self.apart;
        ((n % self.row) as f32 * step + missing as f32 * step / 2.0, line as f32 * (self.tile.1 + self.apart))
    }

    fn size(&self) -> (f32, f32) {
        let lines = self.count.div_ceil(self.row).max(1) as f32;
        let along = |n: f32, each: f32| n * each + (n - 1.0) * self.apart;
        (along(self.row as f32, self.tile.0), along(lines, self.tile.1))
    }

    /// The one under a point, and the point from its picture's corner.
    fn under(&self, (x, y): (f32, f32)) -> Option<(usize, (f32, f32))> {
        (0..self.count).find_map(|n| {
            let (left, top) = self.at(n);
            let (dx, dy) = (x - left, y - top);
            let inside = (0.0..self.tile.0).contains(&dx) && (0.0..self.tile.1).contains(&dy);
            let edge = (self.tile.0 - self.picture.0) / 2.0;
            inside.then_some((n, (dx - edge, dy - edge)))
        })
    }
}

/// The ones with windows, and the one on screen.
fn shown(desk: &Desk) -> Vec<i64> {
    let used = desk.windows.iter().map(|w| w.workspace).filter(|n| *n > 0);
    used.chain((desk.active > 0).then_some(desk.active)).collect::<BTreeSet<_>>().into_iter().collect()
}

/// The window at a point of its monitor: the floating ones are on top, and the
/// last used of those that share a place.
fn window_at(desk: &Desk, workspace: i64, (x, y): (f32, f32)) -> Option<&Placed> {
    desk.windows
        .iter()
        .filter(|w| w.workspace == workspace)
        .filter(|w| (w.at.0..w.at.0 + w.size.0).contains(&x) && (w.at.1..w.at.1 + w.size.1).contains(&y))
        .min_by_key(|w| (!w.floating, w.used))
}

impl Model {
    fn grid(&self) -> (Vec<i64>, Grid) {
        let list = shown(&self.desk);
        let grid = Grid::new(&self.desk, list.len());
        (list, grid)
    }

    fn step(&mut self, by: i64) {
        let list = shown(&self.desk);
        if list.is_empty() {
            return;
        }
        let at = list.iter().position(|n| *n == self.chosen).unwrap_or(0) as i64;
        self.chosen = list[(at + by).rem_euclid(list.len() as i64) as usize];
    }

    fn choose(&mut self, by: i64) {
        self.changed = true;
        self.step(by);
    }

    /// Its picture, or the one it had the last time.
    fn thumb(&self, n: i64) -> Option<Arc<Thumb>> {
        vistas::thumb(&of(n)).or_else(|| self.kept.get(&n).map(|(_, t)| t.clone()))
    }

    fn carried(&self) -> Option<Press> {
        self.press.filter(|p| p.carried)
    }

    /// Ask for the pictures of what there is now.
    fn watch(&self) {
        if cfg!(test) {
            return;
        }
        let (mut list, grid) = self.grid();
        // The one on screen first.
        list.sort_by_key(|n| *n != self.desk.active);
        let px = |v: f32| (v * self.desk.scale).round() as u32;
        let fit = (px(grid.picture.0), px(grid.picture.1));
        let want = |n: i64| Want::new(of(n), fit).every(if n == self.desk.active { SEEN } else { HIDDEN });
        vistas::look(WINDOW, list.into_iter().map(want).collect());
    }
}

// ---------------------------------------------------------------- what happens

fn open(st: &mut State, by: i64, held: bool) -> Result<Vec<Msg>, String> {
    if !crate::session::is_hyprland() {
        return Err("switcher: only on Hyprland".into());
    }
    let output = hyprland::focused_monitor().ok_or("switcher: Hyprland has said nothing yet")?;
    let desk = hyprland::desk(&output).ok_or("switcher: that monitor is gone")?;
    let mut kept = std::mem::take(&mut st.notch.switcher.kept);
    kept.retain(|n, (was, _)| *was == boxes(&desk, *n));
    let mut m = Model { chosen: desk.active, desk, held, kept, ..Model::default() };
    m.step(by);
    st.notch.switcher = m;
    // Windows move and grow without a word: `thumbs` brings where they are.
    std::thread::spawn(|| match hyprland::look_again() {
        Ok(()) => vistas::news(),
        Err(e) => eprintln!("nosbar: {e}"),
    });
    Ok(vec![Msg::Motion(WINDOW, Transition::fade().ms(MS)), Msg::Show(WINDOW)])
}

fn close() -> Vec<Msg> {
    vec![Msg::Motion(WINDOW, Transition::fade().ms(MS * 7 / 10)), Msg::Close(WINDOW)]
}

fn go(m: &mut Model, to: i64) -> Vec<Msg> {
    m.going = Some(to);
    if !cfg!(test) {
        espacios::leave_to(to);
    }
    close()
}

/// It opened there, if it isn't where it was thought.
pub fn opened_on(st: &mut State, output: &str) {
    let m = &mut st.notch.switcher;
    if m.desk.output != output {
        if let Some(desk) = hyprland::desk(output) {
            m.chosen = desk.active;
            m.desk = desk;
            m.step(1);
        }
    }
    m.watch();
}

pub fn topic(st: &mut State, name: &str) -> Vec<Msg> {
    if !matches!(name, vistas::TOPIC | "wm") || !up(st) || cfg!(test) {
        return Vec::new();
    }
    let m = &mut st.notch.switcher;
    let msgs = told(m, hyprland::desk(&m.desk.output));
    for n in shown(&m.desk) {
        if let Some(t) = vistas::thumb(&of(n)) {
            m.kept.insert(n, (boxes(&m.desk, n), t));
        }
    }
    msgs
}

fn of(workspace: i64) -> Source {
    Source::Workspace(workspace.to_string())
}

/// How its monitor is now.
fn told(m: &mut Model, desk: Option<Desk>) -> Vec<Msg> {
    let Some(desk) = desk.filter(|d| (d.size, d.scale) == (m.desk.size, m.desk.scale)) else {
        // It went, or it is another size.
        return close();
    };
    if desk == m.desk {
        return Vec::new();
    }
    let before = shown(&m.desk);
    let at = before.iter().position(|n| *n == m.chosen).unwrap_or(0);
    m.desk = desk;
    let list = shown(&m.desk);
    if !list.contains(&m.chosen) {
        m.chosen = list.get(at.min(list.len().saturating_sub(1))).copied().unwrap_or(0);
    }
    if m.press.is_some_and(|p| !m.desk.windows.iter().any(|w| w.address == p.window.address)) {
        m.press = None;
    }
    m.watch();
    if !cfg!(test) {
        vistas::hurry();
    }
    Vec::new()
}

/// `nosbar switcher …`: `next` and `prev` are the shortcuts (open, and one more
/// each time), `open` the pill of the bar.
pub fn command(st: &mut State, args: &[&str]) -> Result<Vec<Msg>, String> {
    let is_up = up(st);
    let m = &mut st.notch.switcher;
    match args {
        ["next" | "prev" | "open"] if st.topics.get("locked").is_some_and(|l| *l == true) => Ok(Vec::new()),
        ["next"] if is_up => {
            m.choose(1);
            Ok(Vec::new())
        }
        ["prev"] if is_up => {
            m.choose(-1);
            Ok(Vec::new())
        }
        ["open"] if is_up => Ok(Vec::new()),
        ["next"] => open(st, 1, true),
        ["prev"] => open(st, -1, true),
        ["open"] => open(st, 1, false),
        // After a tap it stays, to choose at ease.
        ["release", how @ ("tap" | "held")] => {
            let held = std::mem::take(&mut m.held) && is_up && m.carried().is_none();
            let to = m.chosen;
            Ok(if held && (m.changed || *how == "held") { go(m, to) } else { Vec::new() })
        }
        ["pick"] if is_up => Ok(go(m, m.chosen)),
        ["close"] if is_up => Ok(close()),
        ["pick" | "close"] => Ok(Vec::new()),
        _ => Err("switcher: expected next | prev | open | pick | close".into()),
    }
}

/// A key on it. None: Escape, or a click out of it.
pub fn key(st: &mut State, key: Option<KeyPress>) -> Vec<Msg> {
    let split = !json_is_empty(&st.topic("wm")["monitors"]);
    let m = &mut st.notch.switcher;
    let Some(key) = key else {
        // Escape drops what is carried first.
        return if m.press.take().is_some_and(|p| p.carried) { Vec::new() } else { close() };
    };
    match key {
        KeyPress::Escape => return close(),
        KeyPress::Tab | KeyPress::Right => m.choose(1),
        KeyPress::BackTab | KeyPress::Left => m.choose(-1),
        KeyPress::Up | KeyPress::Down => {
            let (list, grid) = m.grid();
            let at = list.iter().position(|n| *n == m.chosen).unwrap_or(0) as i64;
            let to = at + if key == KeyPress::Up { -(grid.row as i64) } else { grid.row as i64 };
            if (0..list.len() as i64).contains(&to) {
                m.choose(to - at);
            }
        }
        KeyPress::Enter => return go(m, m.chosen),
        KeyPress::Char(c) if c == " " => return go(m, m.chosen),
        KeyPress::Char(c) => {
            let Some(n) = c.parse::<i64>().ok().filter(|n| (0..=9).contains(n)) else { return Vec::new() };
            let n = if n == 0 { 10 } else { n };
            // One of the other monitor too.
            if split || shown(&m.desk).contains(&n) {
                return go(m, n);
            }
        }
        _ => {}
    }
    Vec::new()
}

fn json_is_empty(v: &Value) -> bool {
    v.as_object().is_none_or(serde_json::Map::is_empty)
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    match act {
        Act::Timer(_) => Vec::new(),
        Act::Pointer(p) => pointer(&mut st.notch.switcher, &p),
    }
}

fn pointer(m: &mut Model, p: &Pointer) -> Vec<Msg> {
    let (list, grid) = m.grid();
    let size = grid.size();
    let at = (p.x / p.w.max(1.0) * size.0, p.y / p.h.max(1.0) * size.1);
    let under = grid.under(at).map(|(n, inside)| (list[n], inside));
    match p.phase {
        PointerPhase::Scroll(dir) => m.choose(if dir == ScrollDir::Up { -1 } else { 1 }),
        PointerPhase::Down if p.button == 1 => {
            let Some((n, inside)) = under else { return Vec::new() };
            m.chosen = n;
            let part = m.desk.size.0 / grid.picture.0.max(1.0);
            let there = (inside.0 * part, inside.1 * part);
            let Some(w) = window_at(&m.desk, n, there).copied() else { return go(m, n) };
            // It may be a drag: it goes when the button is let go.
            let grip = ((there.0 - w.at.0) / part, (there.1 - w.at.1) / part);
            m.press = Some(Press { window: w, grip, from: at, at, carried: false });
        }
        PointerPhase::Up if p.button == 1 => {
            let Some(press) = m.press.take() else { return Vec::new() };
            if !press.carried {
                return go(m, press.window.workspace);
            }
            if let Some((to, _)) = under.filter(|(n, _)| *n != press.window.workspace) {
                let id = press.window.address;
                // Until Hyprland says so.
                for w in m.desk.windows.iter_mut().filter(|w| w.address == id) {
                    w.workspace = to;
                }
                m.chosen = to;
                m.watch();
                if !cfg!(test) {
                    std::thread::spawn(move || {
                        let sent = hyprland::send_window(id, to).and_then(|()| hyprland::look_again());
                        if let Err(e) = sent {
                            eprintln!("nosbar: {e}");
                        }
                        vistas::news();
                    });
                }
            }
        }
        PointerPhase::Move => {
            if let Some(press) = &mut m.press {
                press.at = at;
                press.carried |= (at.0 - press.from.0).hypot(at.1 - press.from.1) > SLOP;
                if !press.carried {
                    return Vec::new();
                }
                m.moved = true;
            }
            // Where it was when this came up says nothing.
            let rested = *m.rested.get_or_insert(at);
            m.moved |= (at.0 - rested.0).abs().max((at.1 - rested.1).abs()) > 1.0;
            if let Some((n, _)) = under.filter(|_| m.moved) {
                m.changed |= n != m.chosen;
                m.chosen = n;
            }
        }
        _ => {}
    }
    Vec::new()
}

// ---------------------------------------------------------------- how it looks

/// A workspace in small: the wallpaper and its windows over it, but for the
/// one that is being carried (`hole`: left, top, right and bottom, in shares).
fn picture(m: &Model, n: i64, grid: &Grid, hole: Option<[f32; 4]>) -> Element<Msg> {
    let scale = m.desk.scale;
    let px = |v: f32| (v * scale).round() as u32;
    let wall = vistas::wallpaper(px(grid.picture.0), px(grid.picture.1));
    let shot = m.thumb(n);
    let mut h = DefaultHasher::new();
    let gen = |t: &Option<Arc<Thumb>>| t.as_ref().map(|t| t.gen);
    (n, gen(&wall), gen(&shot), hole.map(|r| r.map(f32::to_bits)), scale.to_bits()).hash(&mut h);
    let mut el = ui::canvas(h.finish(), move |w, h| painted(wall.as_deref(), shot.as_deref(), hole, (w, h), PICTURE * scale));
    el.style.background = Some(k::pane());
    el.style.radius = Radius::all(PICTURE);
    el
}

fn painted(wall: Option<&Thumb>, shot: Option<&Thumb>, hole: Option<[f32; 4]>, (w, h): (u32, u32), radius: f32) -> Option<Pixmap> {
    let mut all = match wall {
        Some(t) => vistas::stretched(&t.pixmap, w, h)?.into_owned(),
        None => Pixmap::new(w, h)?,
    };
    if let Some(t) = shot {
        let mut windows = vistas::stretched(&t.pixmap, w, h)?.into_owned();
        if let Some([left, top, right, bottom]) = hole {
            let clear = tiny_skia::Paint { blend_mode: tiny_skia::BlendMode::Clear, ..Default::default() };
            let (w, h) = (w as f32, h as f32);
            // And the line its border leaves.
            let rect = tiny_skia::Rect::from_ltrb(left * w - 1.0, top * h - 1.0, right * w + 1.0, bottom * h + 1.0)?;
            windows.fill_rect(rect, &clear, tiny_skia::Transform::identity(), None);
        }
        all.draw_pixmap(0, 0, windows.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
    }
    let mut out = Pixmap::new(w, h)?;
    crate::editor::pixels::copy_rounded(&mut out, &all, 0, 0, radius);
    Some(out)
}

/// The box of a window as shares of its monitor, with its border.
fn share(desk: &Desk, w: &Placed) -> [f32; 4] {
    const BORDER: f32 = 2.0;
    let (x, y) = (w.at.0 / desk.size.0, w.at.1 / desk.size.1);
    let (bx, by) = (BORDER / desk.size.0, BORDER / desk.size.1);
    let part = |v: f32| v.clamp(0.0, 1.0);
    [part(x - bx), part(y - by), part(x + w.size.0 / desk.size.0 + bx), part(y + w.size.1 / desk.size.1 + by)]
}

/// The window the pointer carries, cut out of the picture it was in.
fn carried(m: &Model, grid: &Grid, press: &Press) -> Option<Element<Msg>> {
    let shot = m.thumb(press.window.workspace);
    let [left, top, right, bottom] = share(&m.desk, &press.window);
    let size = ((right - left) * grid.picture.0, (bottom - top) * grid.picture.1);
    let mut h = DefaultHasher::new();
    (press.window.address, shot.as_ref().map(|t| t.gen)).hash(&mut h);
    let el = ui::canvas(h.finish(), move |w, h| {
        let t = shot.as_deref()?;
        let (x, y) = (left * t.pixmap.width() as f32, top * t.pixmap.height() as f32);
        let mut out = Pixmap::new(w, h)?;
        crate::editor::pixels::copy_rounded(&mut out, &t.pixmap, -x.round() as i32, -y.round() as i32, 0.0);
        Some(out)
    });
    let box_of = |s: &mut ui::Style| {
        (s.width, s.height) = (Some(size.0), Some(size.1));
        s.margin.left = press.at.0 - press.grip.0;
        s.margin.top = press.at.1 - press.grip.1;
        s.radius = Radius::all(4.0);
        s.shadows = k::shadows();
    };
    (size.0 >= 1.0 && size.1 >= 1.0).then(|| el.halign(Align::Start).valign(Align::Start).with(box_of).untouched())
}

/// The number (the ghost on the one on screen, as in the bar) and its apps.
fn foot(st: &State, n: i64, active: bool, ink: Color) -> Element<Msg> {
    let name = if active { k::glyph(super::frame::GHOST, GHOST) } else { k::label(n.to_string(), NUMBER, FontWeight::Bold) };
    let mut all = vec![name.with(|s| s.color = Some(ink))];
    let mut seen = BTreeSet::new();
    let space = json_list(st.topic("wm"), "workspaces").iter().find(|w| json_f64(w, "id") as i64 == n);
    let apps = space.map(|w| json_list(w, "apps")).unwrap_or_default().iter().filter(|a| seen.insert(json_str(a, "class")));
    for app in apps.take(ICONS) {
        // As the bar asks for the one of a workspace: the app on top of it.
        if let Some(icon) = workspace_icon(st, &json!({"apps": [app], "top": 0}), ICON, ink) {
            all.push(ui::image(icon, false).valign(Align::Center).with(|s| (s.width, s.height) = (Some(ICON), Some(ICON))));
        }
    }
    ui::row(all).spacing(6.0).halign(Align::Center).with(|s| s.height = Some(FOOT))
}

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    let m = &st.notch.switcher;
    let (list, grid) = m.grid();
    let placed = |e: Element<Msg>, (x, y): (f32, f32), (w, h): (f32, f32)| {
        e.halign(Align::Start).valign(Align::Start).with(|s| {
            (s.margin.left, s.margin.top) = (x, y);
            (s.width, s.height) = (Some(w), Some(h));
        })
    };
    let at = list.iter().position(|n| *n == m.chosen).unwrap_or(0);
    let glide = |what: &str, to: f32| tween::value(&format!("{WINDOW}/{what}"), to, MS);
    let to = grid.at(at);
    let glass = theme::is_glass();
    // On glass its ends go apart as it moves along its row, as the lens of the tabs.
    let (x, y) = match glass {
        true => (k::leans(&format!("{WINDOW}/x"), to.0, 0.25), k::leans(&format!("{WINDOW}/y"), to.1, 0.25).1),
        false => { let x = glide("x", to.0); ((x, x), glide("y", to.1)) }
    };
    // Under the pictures: it slides from one to the next and covers nothing.
    let mark = placed(ui::row(vec![]), (x.0, y), (grid.tile.0 + (x.1 - x.0), grid.tile.1)).with(|s| {
        s.fill(k::here());
        s.radius = Radius::all(MARK);
    });
    // How much of the number of one it is under.
    let under = |(px, py): (f32, f32)| {
        let part = |a: f32, b: f32, from: f32, to: f32| ((b.min(to) - a.max(from)) / (to - from)).clamp(0.0, 1.0);
        let (middle, low) = (px + grid.tile.0 / 2.0, py + grid.tile.1);
        part(x.0, x.1 + grid.tile.0, middle - NUMBER, middle + NUMBER) * part(y, y + grid.tile.1, low - EDGE - FOOT, low - EDGE)
    };
    let drag = m.carried();
    let mut all = vec![mark];
    for (i, n) in list.iter().enumerate() {
        let ink = match glass {
            true => k::on_row().mix(k::text2(), under(grid.at(i))),
            false if i == at => k::on_accent(),
            false => k::text2(),
        };
        let hole = drag.filter(|p| p.window.workspace == *n).map(|p| share(&m.desk, &p.window));
        let shot = picture(m, *n, &grid, hole).with(|s| (s.width, s.height) = (Some(grid.picture.0), Some(grid.picture.1)));
        let edge = (grid.tile.0 - grid.picture.0) / 2.0;
        let tile = ui::column(vec![shot, foot(st, *n, *n == m.desk.active, ink)]).spacing(edge).with(|s| s.padding = Edges::all(edge));
        all.push(placed(tile, grid.at(i), grid.tile).key(format!("{WINDOW}-{n}")));
    }
    all.extend(drag.and_then(|p| carried(m, &grid, &p)));
    let size = grid.size();
    let inside = ui::overlay(all)
        .with(|s| (s.width, s.height) = (Some(size.0), Some(size.1)))
        .on_pointer(|p| Msg::Switcher(Act::Pointer(p)))
        .cursor(if drag.is_some() { Cursor::Grabbing } else { Cursor::Default });
    let card = ui::row(vec![inside]).with(|s| {
        s.fill(k::surface());
        s.color = Some(k::text());
        s.border_width = 2.0;
        s.border_color = Some(k::line());
        s.radius = Radius::all(BOX);
        s.padding = Edges::all(PAD);
        s.shadows = k::shadows();
        s.font = Some(Font::Condensed);
    });
    // The background of the outer one would be the whole monitor's.
    ui::row(vec![card]).halign(Align::Center).valign(Align::Center)
}

#[cfg(test)]
#[path = "switcher_tests.rs"]
pub(super) mod tests;
