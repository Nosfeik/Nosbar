//! What is behind the shell where a pane of glass opens over windows: the
//! wallpaper where nothing covers it and the windows where they are, small (a
//! cell for every 4x4 pixels: it is seen frosted), as `ui::glass` wants it.
//!
//! Nobody calls it: `ui::glass` says when a pane opens, moves or goes (`want`),
//! and gets the pictures of what is behind it (`glass::put`).
//!
//! One thread for all of them, only while one is open: it reads where the
//! windows are, looks at the ones that show there (`hypr/vistas.rs`, no more
//! than ten times a second and only when they change), and mixes each new
//! picture in over `MIX`. The UI thread never waits for any of it: it paints
//! what it was given last.
//!
//! A window that can't be looked at (marked not to be shared, no picture yet)
//! is the light of the room, flat and with more frost: never the wallpaper,
//! that would be a hole in it. Where nobody says what windows there are, the
//! compositor blurs what is behind if it knows how (`ext-background-effect-v1`,
//! `ui/wayland/blur.rs`), and all of it is that light if it doesn't.
//!
//! What it sees stays in this process, in memory, as long as the pane is open:
//! never in a file, never told, and the pictures go with the pane. Of a window that
//! was seen one color stays, and how dark and how light it goes (`Known`), for
//! `KEEP`: a pane that opens has the windows from its first frame, as sheets of
//! that color (`stand_in`), until their pictures come.

pub mod own;

use std::collections::BTreeMap;
use std::io::{ErrorKind, Read};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;
use tiny_skia::Pixmap;

use super::hypr::aspecto::Glass;
use super::hypr::cliente::Client;
use super::hypr::vistas::{self, Source, Thumb, Want};
use super::hyprland;
use crate::ui::glass::{self, Behind, Lamp, Recipe, Sheet, Shore};
use crate::ui::shape::Px;

/// Pixels of the screen to a cell, each way.
pub const CELL: i32 = 4;
/// No window is looked at more often than this,
const EVERY: Duration = Duration::from_millis(100);
/// and no more pixels of panes are made in a second than this: a dashboard over a
/// video took a whole processor and more. It is five times a second for one.
const SECOND: u64 = 6_000_000;
/// A new picture takes the place of the one before in this long.
pub const MIX: Duration = Duration::from_millis(120);
/// Between two steps of that: each is a frame of the pane.
const STEP: Duration = Duration::from_millis(20);
/// A window that is dragged says nothing: where they are is read again.
const AGAIN: Duration = Duration::from_millis(500);
/// What the pictures of the windows may take while they come, whole and twice
/// each: two screens of 4K. The ones that show the least go without.
const BUDGET: usize = 132 << 20;
/// The wallpaper's picture may be on its way: how often it is looked for, and
/// for how long. Then nobody has it (another program draws it).
const SOON: Duration = Duration::from_millis(15);
const NEVER: Duration = Duration::from_millis(300);
/// A pane that opens has the light of the room (`want`) until the pictures of its
/// windows are there, all of them, and no longer than this: then they are shown
/// as they come.
const FIRST: Duration = Duration::from_millis(60);
/// Those wait this for each other.
const TOGETHER: Duration = Duration::from_millis(24);
/// How long the color of a window that was seen is known.
const KEEP: Duration = Duration::from_secs(600);
/// From the room of a bar on, in this many logical px a pane goes from the wallpaper, that
/// is what the bar shows, to what it is over.
const SHORE: f32 = 40.0;
/// How long the picture of what was there waits for the one of a window that
/// came: another workspace, one that opened.
const PATIENCE: Duration = Duration::from_millis(120);
/// Around a pane, logical px: its rim shows what is up to 30 outside of it.
const MARGIN: f32 = 40.0;
/// How much light there is in a window that can't be looked at, in the dark and
/// in light.
const LIT: [f32; 2] = [0.16, 0.50];
/// The light of a room nobody knows.
const WHITE: [f32; 3] = [1.0; 3];
/// What is read for minutes has twice the frost, so its own picture also over the
/// bare wallpaper. Its glass is painted with all that is in it, that costs much
/// more than a pane: a new picture is there at once, without steps.
const READ: &[&str] = &["settings", "welcome", crate::editor::app::WINDOW];
/// The ones that come out of the notch and grow in their own window: what is around them is
/// asked for at once, and not again each time that they grow.
const GROWS: &[&str] = &["notch_note", "notch_rec"];
/// Whose looks these are, for `vistas`.
const WHO: &str = "behind";

/// A piece of an output, in its pixels.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub output: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Place {
    /// With its corner on the cells of the output, and whole ones.
    fn on_cells(&self) -> Self {
        let (x, y) = (self.x.div_euclid(CELL) * CELL, self.y.div_euclid(CELL) * CELL);
        let up = |v: i32| (v + CELL - 1).div_euclid(CELL) * CELL;
        Self { output: self.output.clone(), x, y, w: up(self.x + self.w - x).max(CELL), h: up(self.y + self.h - y).max(CELL) }
    }
    /// And that much around it.
    fn with(self, around: f32) -> Self {
        let d = around.ceil() as i32;
        Self { x: self.x - d, y: self.y - d, w: self.w + 2 * d, h: self.h + 2 * d, ..self }
    }
    /// All of the other one is in it.
    fn holds(&self, o: &Self) -> bool {
        self.output == o.output && self.x <= o.x && self.y <= o.y && self.x + self.w >= o.x + o.w && self.y + self.h >= o.y + o.h
    }
    /// With room at its sides for a pane that is on its way to its size: the engine asks by
    /// steps of this (`glass_in`).
    fn wider(self, scale: f32) -> Self {
        const STEP: f32 = 256.0;
        let side = ((160.0 * scale / STEP).ceil() * STEP) as i32;
        Self { x: self.x - side, w: self.w + 2 * side, ..self }
    }
    /// Some of the window is in it.
    fn meets(&self, w: &Win, scale: f32) -> bool {
        let [x, y, wide, high] = w.at.map(|v| v * scale);
        x < (self.x + self.w) as f32 && y < (self.y + self.h) as f32 && x + wide > self.x as f32 && y + high > self.y as f32
    }
    fn cells(&self) -> (usize, usize) {
        ((self.w / CELL) as usize, (self.h / CELL) as usize)
    }
}

// ------------------------------------------------------------ where they are

/// A window on the screen.
#[derive(Clone, Debug, PartialEq)]
struct Win {
    address: u64,
    /// x, y, width, height from the corner of its monitor, logical px.
    at: [f32; 4],
    /// Of its corners.
    radius: f32,
    /// It may be looked at.
    open: bool,
}

impl Win {
    /// The room of its pictures, whole, while they come: two of them.
    fn takes(&self, scale: f32) -> usize {
        (self.at[2] * self.at[3] * scale * scale) as usize * 4 * 2
    }
}

/// The windows of a monitor, the lowest first.
#[derive(Clone, Debug, Default, PartialEq)]
struct Desk {
    scale: f32,
    windows: Vec<Win>,
    /// The room of the bars, from each edge (left, top, right, bottom), and the size of
    /// all of it, logical px.
    bars: ([f32; 4], [f32; 2]),
}

impl Desk {
    /// `clients` come by how they are stacked, but for the ones that float,
    /// that are over the rest, and a special workspace, that is over it all.
    fn of(output: &str, monitors: &[Value], clients: &[Value], radius: f32, open: &mut impl FnMut(u64) -> bool) -> Option<Self> {
        let f = |v: &Value| v.as_f64().unwrap_or(0.0) as f32;
        let m = monitors.iter().find(|m| m["name"] == output)?;
        let scale = Some(f(&m["scale"])).filter(|s| *s > 0.0).unwrap_or(1.0);
        let (x, y) = (f(&m["x"]), f(&m["y"]));
        let named = |v: &Value| v["name"].as_str().filter(|n| !n.is_empty()).map(str::to_owned);
        let (normal, special) = (named(&m["activeWorkspace"]), named(&m["specialWorkspace"]));
        let on = |c: &Value| {
            let of = c["workspace"]["name"].as_str();
            match () {
                _ if special.is_some() && of == special.as_deref() => Some(2),
                _ if c["pinned"] == true => Some(1),
                _ if normal.is_some() && of == normal.as_deref() => Some(0),
                _ => None,
            }
        };
        let full = |c: &Value| f(&c["fullscreen"]) > 0.0;
        // One that takes the whole of its workspace hides the rest of it.
        let hides = |layer: i32| clients.iter().any(|c| c["monitor"] == m["id"] && on(c) == Some(layer) && full(c));
        let hidden = [hides(0), false, hides(2)];
        let mut all: Vec<((i32, bool), Win)> = clients
            .iter()
            .filter(|c| c["monitor"] == m["id"] && c["mapped"] != false && c["hidden"] != true && c["visible"] != false)
            .filter_map(|c| {
                let layer = on(c)?;
                if hidden[layer as usize] && !full(c) && c["allowedOverFullscreen"] != true {
                    return None;
                }
                let address = u64::from_str_radix(c["address"].as_str()?.trim_start_matches("0x"), 16).ok()?;
                let at = [f(&c["at"][0]) - x, f(&c["at"][1]) - y, f(&c["size"][0]), f(&c["size"][1])];
                // 2 is the real one: edge to edge.
                let radius = if f(&c["fullscreen"]) >= 2.0 { 0.0 } else { radius };
                Some(((layer, c["floating"] == true), Win { address, at, radius, open: open(address) }))
            })
            .collect();
        all.sort_by_key(|(k, _)| *k);
        // Turned on its side, what it says of its size is not.
        let turned = m["transform"].as_i64().unwrap_or(0) % 2 == 1;
        let (w, h) = (f(&m["width"]) / scale, f(&m["height"]) / scale);
        // Under a window in full screen there is no bar: nothing goes on from its picture.
        let bare = clients.iter().any(|c| c["monitor"] == m["id"] && c["mapped"] != false && on(c).is_some() && f(&c["fullscreen"]) >= 2.0);
        let bars = (std::array::from_fn(|i| if bare { 0.0 } else { f(&m["reserved"][i]) }), if turned { [h, w] } else { [w, h] });
        Some(Self { scale, windows: all.into_iter().map(|(_, w)| w).collect(), bars })
    }

    /// Its windows are those, all of them and no other (logical px of it).
    fn is_there(&self, windows: &[[f32; 4]]) -> bool {
        let same = |a: &[f32; 4], b: &[f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1.5);
        self.windows.len() == windows.len() && self.windows.iter().all(|w| windows.iter().any(|r| same(&w.at, r)))
    }

    /// Where the bars end, if there are any. One with a window over its room shows it, as
    /// what hangs from it does (`over_a_bar`).
    fn shore(&self) -> Option<Shore> {
        self.shore_beside(&mut self.windows.iter().map(|w| w.at))
    }
    /// The same with its windows there.
    fn shore_beside(&self, windows: &mut dyn Iterator<Item = [f32; 4]>) -> Option<Shore> {
        let (mut rooms, [w, h]) = self.bars;
        for at in windows {
            for (i, room) in rooms.iter_mut().enumerate() {
                *room = if in_a_room(&at, i, *room, (w, h)) { 0.0 } else { *room };
            }
        }
        let [l, t, r, b] = rooms;
        let k = self.scale;
        let at = [(l, l), (t, t), (r, w - r), (b, h - b)].map(|(room, at)| (room > 0.0 && w > 0.0).then_some(at * k));
        at.iter().any(Option::is_some).then_some(Shore { at, reach: SHORE * k })
    }

    /// The size of all of it, px.
    fn px(&self) -> [f32; 2] {
        self.bars.1.map(|v| v * self.scale)
    }

    /// From the compositor. None: it can't say.
    fn read(output: &str) -> Option<Self> {
        let monitors: Vec<Value> = hyprland::query("monitors").ok()?;
        let clients: Vec<Value> = hyprland::query("clients").ok()?;
        let option = |name: &str| hyprland::query::<Value>(&format!("getoption {name}")).unwrap_or(Value::Null);
        // With these on, to look is to have the person asked.
        let asks = option("ecosystem:enforce_permissions");
        let free = asks["bool"] == false || asks["int"] == 0;
        let mut desk = Self::of(output, &monitors, &clients, Self::rounding(), &mut |a| free && may_look(&hyprland::query(&format!("getprop address:0x{a:x} no_screen_share"))))?;
        if own::apart() {
            // Behind this window there is what is under it. On another workspace, what there was;
            // and before it opens, all of it: it is going to be on top.
            if let Some(own) = own::address(&clients) {
                desk.under(own)?;
            }
        }
        Some(desk)
    }
    /// Only what is under that window. None: it is not there.
    fn under(&mut self, address: u64) -> Option<()> {
        self.windows.truncate(self.windows.iter().position(|w| w.address == address)?);
        Some(())
    }
    /// How round the compositor cuts a window, logical px.
    fn rounding() -> f32 {
        let said = hyprland::query::<Value>("getoption decoration:rounding").unwrap_or(Value::Null);
        said["int"].as_f64().or(said["float"].as_f64()).unwrap_or(0.0) as f32
    }
}

/// A window there (logical px of its output, `w`x`h`) goes into the `room` that a bar has at an
/// edge: left, top, right, bottom. The ones that are tiled end where it starts.
fn in_a_room([x, y, wide, high]: &[f32; 4], edge: usize, room: f32, (w, h): (f32, f32)) -> bool {
    /// A pixel of rounding is no window under a bar.
    const BIT: f32 = 1.5;
    let there = *wide > 0.0 && *high > 0.0 && *x < w && *y < h && x + wide > 0.0 && y + high > 0.0;
    let deep = [room - x, room - y, x + wide - (w - room), y + high - (h - room)][edge];
    room > 0.0 && w > 0.0 && there && deep > BIT
}

/// Some window that floats was left over the `room` of the bar at that edge: what is behind the
/// bar there is not the wallpaper. None that takes all of the output: under that there is no bar.
/// On the UI's thread, for each bar that is painted.
pub fn over_a_bar(output: &str, edge: crate::ui::Edge, room: f32) -> bool {
    use crate::ui::Edge;
    if Way::now() != Way::Pictures {
        return false;
    }
    let edge = match edge {
        Edge::Left => 0,
        Edge::Top => 1,
        Edge::Right => 2,
        Edge::Bottom => 3,
    };
    let board = super::hypr::dock::board();
    let Some(on) = board.monitors.iter().find(|m| m.name == output) else { return false };
    let whole = |[x, y, w, h]: &[f32; 4]| *x <= 0.0 && *y <= 0.0 && x + w >= on.size.0 && y + h >= on.size.1;
    !on.windows.iter().any(whole) && on.windows.iter().any(|at| in_a_room(at, edge, room, on.size))
}

/// Past the edges of the output (`size`, its px) there is what is at them. What hangs from one
/// pulls what it shows from there, and over a window in full screen that was a wedge of the
/// wallpaper in each of its arcs.
fn past_the_edges<T: Copy>(cells: &mut [T], place: &Place, size: [f32; 2]) {
    let (w, h) = place.cells();
    if size[0] <= 0.0 || size[1] <= 0.0 || cells.len() != w * h {
        return;
    }
    // The first cell that is on it, and the last.
    let ends = |from: i32, n: usize, long: f32| {
        let first = (-from.div_euclid(CELL)).max(0) as usize;
        let last = (long.round() as i32 - from).div_euclid(CELL) - 1;
        (first, last.min(n as i32 - 1))
    };
    let ((x0, x1), (y0, y1)) = (ends(place.x, w, size[0]), ends(place.y, h, size[1]));
    // (None of it is.)
    if x1 < x0 as i32 || y1 < y0 as i32 {
        return;
    }
    let (x1, y1) = (x1 as usize, y1 as usize);
    for row in cells.chunks_mut(w).skip(y0).take(y1 + 1 - y0) {
        let (a, b) = (row[x0], row[x1]);
        row[..x0].fill(a);
        row[x1 + 1..].fill(b);
    }
    for y in 0..y0 {
        cells.copy_within(y0 * w..(y0 + 1) * w, y * w);
    }
    for y in y1 + 1..h {
        cells.copy_within(y1 * w..(y1 + 1) * w, y * w);
    }
}

/// What the compositor says of `no_screen_share`. Only a plain no is a no: if
/// it can't be known, the window isn't looked at.
fn may_look(said: &Result<Value, String>) -> bool {
    said.as_ref().is_ok_and(|v| v["no_screen_share"] == false)
}

/// Which windows to look at for that place: the ones that show the most of it,
/// while all their pictures together stay within `budget`.
fn looked(place: &Place, desk: &Desk, budget: usize) -> Vec<usize> {
    const GRID: i32 = 24;
    let mut shows = vec![0u32; desk.windows.len()];
    for i in 0..GRID * GRID {
        let part = |i: i32, from: i32, long: i32| (from as f32 + (i as f32 + 0.5) / GRID as f32 * long as f32) / desk.scale;
        let (x, y) = (part(i % GRID, place.x, place.w), part(i / GRID, place.y, place.h));
        let there = desk.windows.iter().enumerate().rev().filter(|(_, w)| x >= w.at[0] && y >= w.at[1] && x < w.at[0] + w.at[2] && y < w.at[1] + w.at[3]);
        // The one under it counts a little: the first may let light through.
        there.take(2).zip([8, 1]).for_each(|((i, _), n)| shows[i] += n);
    }
    let mut order: Vec<usize> = (0..shows.len()).filter(|i| shows[*i] > 0 && desk.windows[*i].open).collect();
    order.sort_by_key(|i| std::cmp::Reverse(shows[*i]));
    let mut left = budget;
    order.retain(|i| {
        let takes = desk.windows[*i].takes(desk.scale);
        let fits = takes <= left;
        left -= if fits { takes } else { 0 };
        fits
    });
    order
}

// ----------------------------------------------------------------- pictures

/// A small picture: opaque, `[r, g, b, 255]` in the bytes of each number.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Small {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
}

/// The wallpaper in that place, from the picture `glass` has of the whole
/// output, that is as good as sharp. Without one it is the light of the room.
fn shrunk(wall: Option<&Behind>, place: &Place, room: u32) -> Small {
    let (w, h) = place.cells();
    let Some(wall) = wall else { return Small { w, h, px: vec![room; w * h] } };
    let mut px = Vec::with_capacity(w * h);
    let most = (wall.w.saturating_sub(2) as i32, wall.h.saturating_sub(2) as i32);
    for j in 0..h as i32 {
        // The four in the middle of the cell.
        let y = (place.y + j * CELL + CELL / 2 - 1 - wall.at.1).clamp(0, most.1) as usize;
        let (a, b) = (&wall.clear[y * wall.w..][..wall.w], &wall.clear[(y + 1) * wall.w..][..wall.w]);
        px.extend((0..w as i32).map(|i| {
            let x = (place.x + i * CELL + CELL / 2 - 1 - wall.at.0).clamp(0, most.0) as usize;
            between(between(a[x], a[x + 1], 128), between(b[x], b[x + 1], 128), 128)
        }));
    }
    Small { w, h, px }
}

/// The two are the same to the eye once they are frosted: none of their
/// patches (a tenth of an inch) changed by a step.
fn alike(a: &Small, b: &Small) -> bool {
    const PATCH: usize = 8;
    if (a.w, a.h) != (b.w, b.h) {
        return false;
    }
    if a.px == b.px {
        return true;
    }
    let mut sums = vec![[0i32; 3]; a.w.div_ceil(PATCH)];
    for rows in 0..a.h.div_ceil(PATCH) {
        sums.fill([0; 3]);
        for y in rows * PATCH..((rows + 1) * PATCH).min(a.h) {
            for (x, (a, b)) in a.px[y * a.w..][..a.w].iter().zip(&b.px[y * a.w..]).enumerate() {
                if a != b {
                    let sum = &mut sums[x / PATCH];
                    [0, 8, 16].iter().zip(sum).for_each(|(s, sum)| *sum += (a >> s & 255) as i32 - (b >> s & 255) as i32);
                }
            }
        }
        if sums.iter().flatten().any(|s| s.unsigned_abs() as usize > PATCH * PATCH) {
            return false;
        }
    }
    true
}

/// `a` to `b`, `k` of 256.
fn between(a: u32, b: u32, k: u32) -> u32 {
    const LANES: u32 = 0x00ff_00ff;
    let i = 256 - k;
    let low = ((a & LANES) * i + (b & LANES) * k + 0x0080_0080) >> 8 & LANES;
    let high = ((a >> 8 & LANES) * i + (b >> 8 & LANES) * k + 0x0080_0080) & !LANES;
    low | high
}

/// How a window is seen: its picture, or only that it is there.
enum Seen<'a> {
    Picture(&'a Pixmap),
    /// The color it had.
    Known(u32),
    Flat,
}

/// The windows over `base`, the picture of the wallpaper in that place, each
/// where it is. `room`: what a window that can't be looked at is.
fn compose(base: &Small, place: &Place, scale: f32, windows: &[(&Win, Seen)], room: u32) -> Small {
    let mut out = base.clone();
    let mut thick = vec![0u8; out.px.len()];
    for (win, seen) in windows {
        let cell = |v: f32, from: i32| (v * scale - from as f32) / CELL as f32;
        let (x0, y0) = (cell(win.at[0], place.x), cell(win.at[1], place.y));
        let (x1, y1) = (cell(win.at[0] + win.at[2], place.x), cell(win.at[1] + win.at[3], place.y));
        let within = |v: f32, most: usize| (v.max(0.0) as usize).min(most);
        let (left, right) = (within(x0.floor(), out.w), within(x1.ceil(), out.w));
        let (top, bottom) = (within(y0.floor(), out.h), within(y1.ceil(), out.h));
        if left >= right || top >= bottom || x1 - x0 < 0.5 || y1 - y0 < 0.5 {
            continue;
        }
        let flat = if let Seen::Known(c) = seen { *c } else { room } | 0xff00_0000;
        let r = (win.radius * scale / CELL as f32).min((x1 - x0) / 2.0).min((y1 - y0) / 2.0);
        // How much of a cell is within two edges.
        let part = |i: usize, a: f32, b: f32| ((i as f32 + 1.0).min(b) - (i as f32).max(a)).clamp(0.0, 1.0);
        // How far into the corners it is.
        let corner = |i: usize, a: f32, b: f32| (a + r - (i as f32 + 0.5)).max(i as f32 + 0.5 - (b - r)).max(0.0);
        // Where it falls in a picture `n` long: two pixels and how much of each.
        let taken = |i: usize, a: f32, b: f32, n: u32| {
            let at = ((i as f32 + 0.5 - a) / (b - a) * n as f32 - 0.5).clamp(0.0, n as f32 - 1.0);
            let first = at as usize;
            (first, (first + 1).min(n as usize - 1), (at.fract() * 256.0) as u32)
        };
        let columns: Vec<_> = (left..right)
            .map(|x| {
                let from = if let Seen::Picture(p) = seen { taken(x, x0, x1, p.width()) } else { (0, 0, 0) };
                (part(x, x0, x1), corner(x, x0, x1), from)
            })
            .collect();
        for y in top..bottom {
            let (tall, dy) = (part(y, y0, y1), corner(y, y0, y1));
            let rows = if let Seen::Picture(p) = seen {
                let (a, b, v) = taken(y, y0, y1, p.height());
                let row = |j: usize| &p.data()[j * p.width() as usize * 4..][..p.width() as usize * 4];
                Some((row(a), row(b), v))
            } else {
                None
            };
            let to = y * out.w + left;
            for ((px, thick), (wide, dx, (i, j, u))) in out.px[to..].iter_mut().zip(&mut thick[to..]).zip(&columns) {
                let mut cover = tall * wide;
                if dy > 0.0 && *dx > 0.0 {
                    cover *= (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
                }
                let cover = (cover * 256.0) as u32;
                if cover == 0 {
                    continue;
                }
                let Some((a, b, v)) = rows else {
                    *px = between(*px, flat, cover);
                    *thick = (*thick).max(cover.min(255) as u8);
                    continue;
                };
                let at = |row: &[u8], i: usize| u32::from_le_bytes([row[i * 4], row[i * 4 + 1], row[i * 4 + 2], row[i * 4 + 3]]);
                let color = between(between(at(a, *i), at(a, *j), *u), between(at(b, *i), at(b, *j), *u), v);
                // Premultiplied: what it lets through is what was there.
                let alpha = color >> 24;
                let over = if alpha == 255 { color } else { over(*px, color) };
                *px = between(*px, over, cover) | 0xff00_0000;
                *thick = (u32::from(*thick) * (256 - cover * alpha / 255) >> 8) as u8;
            }
        }
    }
    if thick.iter().any(|t| *t > 0) {
        thicker(&mut out, &thick, 40.0 * scale / CELL as f32);
    }
    out
}

/// From how dark to how light it goes in each cell: as the wallpaper where there is only
/// that, and as each window where it is. It is of the window and not of the pane, so what
/// two panes that touch have of the same one is the same.
fn levels(place: &Place, scale: f32, wall: (f32, f32), windows: &[(&Win, (f32, f32))]) -> Vec<[f32; 3]> {
    let (w, h) = place.cells();
    let mut out = vec![[wall.0, wall.1, 0.0]; w * h];
    for (win, of) in windows {
        let within = |v: f32, from: i32, most: usize| (((v * scale - from as f32) / CELL as f32).round().max(0.0) as usize).min(most);
        let (left, right) = (within(win.at[0], place.x, w), within(win.at[0] + win.at[2], place.x, w));
        let (top, bottom) = (within(win.at[1], place.y, h), within(win.at[1] + win.at[3], place.y, h));
        for row in top..bottom.max(top) {
            out[row * w + left..row * w + right.max(left)].fill([of.0, of.1, 0.0]);
        }
    }
    out
}

/// `src`, premultiplied, over `dst`.
fn over(dst: u32, src: u32) -> u32 {
    let left = 255 - (src >> 24);
    let one = |s: u32| ((src >> s & 255) + ((dst >> s & 255) * left + 127) / 255).min(255) << s;
    one(0) | one(8) | one(16) | 0xff00_0000
}

/// Frost it so much where `thick` says.
fn thicker(pic: &mut Small, thick: &[u8], sigma: f32) {
    // Three boxes are a Gaussian to the eye.
    let r = ((sigma * 1.88).round() as usize).max(1);
    let mut soft = pic.clone();
    for _ in 0..3 {
        soft = turned(&soft, r);
        soft = turned(&soft, r);
    }
    for ((px, soft), k) in pic.px.iter_mut().zip(&soft.px).zip(thick) {
        *px = between(*px, *soft, u32::from(*k) + u32::from(*k >> 7));
    }
}

/// The mean of `r` to each side along its rows, and rows as columns.
fn turned(pic: &Small, r: usize) -> Small {
    let (w, h) = (pic.w, pic.h);
    let mut out = Small { w: h, h: w, px: vec![0; w * h] };
    let n = 2 * r as u32 + 1;
    for y in 0..h {
        let row = &pic.px[y * w..][..w];
        let at = |i: isize| row[i.clamp(0, w as isize - 1) as usize];
        let mut sum = [0u32; 3];
        let part = |c: u32| [c & 255, c >> 8 & 255, c >> 16 & 255];
        for i in -(r as isize)..=r as isize {
            part(at(i)).iter().zip(&mut sum).for_each(|(c, s)| *s += c);
        }
        for x in 0..w {
            let c = sum.map(|s| (s + n / 2) / n);
            out.px[x * h + y] = c[0] | c[1] << 8 | c[2] << 16 | 0xff00_0000;
            let (come, goes) = (part(at(x as isize + r as isize + 1)), part(at(x as isize - r as isize)));
            (0..3).for_each(|i| sum[i] = sum[i] + come[i] - goes[i]);
        }
    }
    out
}

/// One picture into another.
#[derive(Clone, Debug)]
struct Mix<T> {
    from: Option<T>,
    to: T,
    since: Instant,
}

impl<T> Mix<T> {
    /// How much of the new one there is, 0 to 1. It eases at both ends.
    fn part(&self, now: Instant) -> f32 {
        if self.from.is_none() {
            return 1.0;
        }
        let t = (now.saturating_duration_since(self.since).as_secs_f32() / MIX.as_secs_f32()).min(1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

// --------------------------------------------------------- who asks for what

/// A pane that is open: its output and its window.
type Key = (String, String);

/// What the UI thread says of it.
#[derive(Clone, Debug, PartialEq)]
struct Ask {
    place: Place,
    scale: f32,
}

#[derive(Default)]
struct Asked {
    panes: BTreeMap<Key, Ask>,
    /// What each new one, or in a new place, has until the thread has seen to it.
    firsts: BTreeMap<Key, Arc<Behind>>,
    /// `panes` changed since the thread read them.
    news: bool,
    running: bool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
fn asked() -> MutexGuard<'static, Asked> {
    static ASKED: Mutex<Asked> = Mutex::new(Asked { panes: BTreeMap::new(), firsts: BTreeMap::new(), news: false, running: false });
    lock(&ASKED)
}

/// What stays of what was seen: where the windows were the last time, and of each that was
/// looked at a color. No picture.
#[derive(Clone, Default)]
struct Known {
    desks: BTreeMap<String, Desk>,
    lamps: BTreeMap<u64, Lit>,
}
/// Of a window, by the picture it is of, and until when.
#[derive(Clone)]
struct Lit {
    gen: u64,
    lamp: Lamp,
    until: Instant,
}
impl Known {
    /// That picture of it was seen already, and still is.
    fn had(&mut self, address: u64, gen: u64, now: Instant) -> bool {
        let of = self.lamps.get_mut(&address).filter(|l| l.gen == gen);
        of.map(|l| l.until = now + KEEP).is_some()
    }
    fn keep(&mut self, address: u64, gen: u64, lamp: Lamp, now: Instant) {
        self.lamps.insert(address, Lit { gen, lamp, until: now + KEEP });
    }
    fn forget(&mut self, now: Instant) {
        self.lamps.retain(|_, l| l.until > now);
    }
    fn lamp(&self, address: u64) -> Option<Lamp> {
        self.lamps.get(&address).map(|l| l.lamp)
    }
    /// The windows of an output as sheets of their color, the lowest first. `there`:
    /// where they are now, logical px of it; the ones that were not there the last time
    /// have the light of the room.
    fn sheets(&self, output: &str, there: &[[f32; 4]], scale: f32, room: u32) -> Vec<Sheet> {
        let had = self.desks.get(output).map_or(&[][..], |d| &d.windows);
        let same = |a: &[f32; 4], b: &[f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1.5);
        let mut all: Vec<(usize, Sheet)> = there
            .iter()
            .map(|r| {
                let i = had.iter().position(|w| same(&w.at, r));
                let lamp = i.filter(|i| had[*i].open).and_then(|i| self.lamp(had[i].address)).unwrap_or(Lamp::plain(room));
                let [x, y, w, h] = r.map(|v| v * scale);
                // One that came is over the others.
                (i.unwrap_or(had.len()), Sheet { at: [x, y, x + w, y + h], lamp })
            })
            .collect();
        all.sort_by_key(|(i, _)| *i);
        all.into_iter().map(|(_, s)| s).collect()
    }
}
/// Only for a moment: the UI's thread asks for it.
fn known() -> MutexGuard<'static, Known> {
    static KNOWN: Mutex<Known> = Mutex::new(Known { desks: BTreeMap::new(), lamps: BTreeMap::new() });
    lock(&KNOWN)
}

/// `ext-background-effect-v1` is there and blurs (`ui/wayland/blur.rs`).
static BLURS: AtomicBool = AtomicBool::new(false);
pub fn compositor_blurs(on: bool) {
    BLURS.store(on, Relaxed);
}

/// What is known of what is behind a pane here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    /// Where the windows are and how they look.
    Pictures,
    /// Nothing, but the compositor blurs what it is asked to.
    Blurred,
    /// Nothing at all.
    Unknown,
}

impl Way {
    fn of(hyprland: bool, takes: bool, blurs: bool) -> Self {
        match () {
            _ if hyprland && takes => Self::Pictures,
            _ if blurs => Self::Blurred,
            _ => Self::Unknown,
        }
    }
    /// The one there is. `NOSBAR_BEHIND=asked|unknown` tries another where there
    /// are pictures: the compositor's blur, or nothing.
    fn now() -> Self {
        static TRIED: OnceLock<Option<Way>> = OnceLock::new();
        let tried = TRIED.get_or_init(|| match std::env::var("NOSBAR_BEHIND").ok()?.as_str() {
            "asked" => Some(Self::Blurred),
            "unknown" => Some(Self::Unknown),
            _ => None,
        });
        if let Some(way) = tried {
            return *way;
        }
        let hyprland = super::hypr::running() || own::apart();
        #[cfg(test)]
        let hyprland = hyprland || PRETEND.load(Relaxed);
        Self::of(hyprland, TAKES.load(Relaxed), BLURS.load(Relaxed))
    }
}

/// What Hyprland has to do for the glass there is (`hypr/aspecto.rs`).
pub fn asks() -> Glass {
    match Way::now() {
        _ if worn().is_none() => Glass::None,
        Way::Blurred => Glass::Blurred,
        Way::Pictures | Way::Unknown => Glass::Own,
    }
}

/// What the theme in use asks of the glass. None: it is ink.
fn worn() -> Option<Recipe> {
    #[cfg(test)]
    if PRETEND.load(Relaxed) {
        return Some(Recipe::default());
    }
    Recipe::now()
}
/// In a test, the theme is of glass, also for the thread.
#[cfg(test)]
static PRETEND: AtomicBool = AtomicBool::new(false);

/// The compositor gives pictures of a window. Until one says it doesn't, it does.
static TAKES: AtomicBool = AtomicBool::new(true);

/// At start, on the UI thread.
pub fn init() {
    vistas::listen(WHO, wake);
    glass::on_want(want);
    if super::hypr::running() || own::apart() {
        let _ = std::thread::Builder::new().name("behind asks".into()).spawn(|| {
            if Client::connect().is_ok_and(|c| !c.takes(&Source::Window(0))) {
                TAKES.store(false, Relaxed);
                // It has to blur what is behind them.
                if super::hypr::running() {
                    super::hypr::aspecto::again();
                }
            }
        });
    }
}

/// To the pane that shows it.
fn give(key: &Key, b: Option<Arc<Behind>>) {
    #[cfg(test)]
    lock(&GIVEN).push((Instant::now(), b.clone()));
    glass::put(&key.0, Some(&key.1), b);
}
#[cfg(test)]
static GIVEN: Mutex<Vec<(Instant, Option<Arc<Behind>>)>> = Mutex::new(Vec::new());

/// A pane opens (its first frame comes after this), takes another place, or
/// goes. On the UI thread: it says so and goes on.
fn want(w: &glass::Want, open: bool) {
    let key = (w.output.clone(), w.window.clone());
    if !open {
        close(&key);
        return;
    }
    let Some(recipe) = worn() else { return };
    let mut place = Place { output: w.output.clone(), x: w.area.x0, y: w.area.y0, w: w.area.x1 - w.area.x0, h: w.area.y1 - w.area.y0 }.with(MARGIN * w.scale);
    match Way::now() {
        Way::Pictures => {
            let had = asked().panes.get(&key).cloned();
            // It has it already, if it only grew.
            if had.as_ref().is_some_and(|a| a.scale == w.scale && a.place.holds(&place)) {
                return;
            }
            if GROWS.contains(&w.window.as_str()) {
                place = place.wider(w.scale);
            }
            // Its picture is of whole cells.
            let whole = place.on_cells();
            let read = READ.contains(&w.window.as_str());
            let board = super::hypr::dock::board();
            let mut first = None;
            // Where nothing covers the wallpaper it has that.
            if read || covered(&board, &whole, w.scale) {
                let had = glass::own(&w.output, &w.window);
                // One that opens waits for its picture, and hardly ever needs this (`late`): it
                // is most of the time that there is for a frame.
                let sheets = if read && had.is_none() { None } else { stand_in(&whole, w.scale, &recipe, &board, had.as_deref()) };
                let b = match sheets {
                    // What is read has twice the frost, and opens with it if it comes soon.
                    Some(b) => Arc::new(Behind { soon: read, ..b }),
                    None => Arc::new(Behind { soon: true, ..room(&w.output, &recipe) }),
                };
                first = (!b.soon).then(|| b.clone());
                give(&key, Some(b));
            }
            ask(key, Ask { place, scale: w.scale }, first);
        }
        Way::Blurred => give(&key, Some(Arc::new(Behind::blurred(&recipe)))),
        Way::Unknown => give(&key, Some(Arc::new(room(&w.output, &recipe)))),
    }
}

/// A window that gets to an edge of its output (`size`) goes on past it: `past_the_edges`.
fn on_past([x0, y0, x1, y1]: [f32; 4], [w, h]: [f32; 2]) -> [f32; 4] {
    const FAR: f32 = 4096.0;
    let first = |v: f32| if v <= 0.5 { v - FAR } else { v };
    let last = |v: f32, end: f32| if end > 0.0 && v >= end - 0.5 { v + FAR } else { v };
    [first(x0), first(y0), last(x1, w), last(y1, h)]
}

/// What a pane has in its first frames, there: the wallpaper where it is seen, and the
/// windows as sheets of the color they had. All of it one light was a brown block over a
/// blue sky. `had`: what it was given for another place. None: there is no wallpaper.
fn stand_in(place: &Place, scale: f32, recipe: &Recipe, board: &super::hypr::dock::Board, had: Option<&Behind>) -> Option<Behind> {
    let wall = wall(&place.output)?;
    let light = ambient(&wall);
    let on = board.monitors.iter().find(|m| m.name == place.output);
    // A window of its own has no board: they are where they were read last.
    let read: Vec<[f32; 4]> = if own::apart() { known().desks.get(&place.output).map(|d| d.windows.iter().map(|w| w.at).collect()).unwrap_or_default() } else { Vec::new() };
    let there = on.map_or(&read[..], |m| &m.windows);
    // What is known of its bars may be from before one of them took all of it.
    let bare = on.is_some_and(|m| there.iter().any(|[x, y, w, h]| *x <= 0.0 && *y <= 0.0 && x + w >= m.size.0 && y + h >= m.size.1));
    let mut known = known();
    known.forget(Instant::now());
    let mut sheets = known.sheets(&place.output, there, scale, lit(light, recipe.light));
    let desk = known.desks.get(&place.output);
    if let Some(size) = on.map(|m| [m.size.0, m.size.1]).or(desk.map(|d| d.bars.1)) {
        sheets.iter_mut().for_each(|s| s.at = on_past(s.at, size.map(|v| v * scale)));
    }
    let shore = desk.and_then(|d| d.shore_beside(&mut there.iter().copied())).filter(|_| !bare);
    drop(known);
    Behind::meanwhile(&wall, (place.x, place.y), (place.w as usize, place.h as usize), scale, recipe, light, &sheets, shore.as_ref(), had)
}

/// What something that is read has at first (`Pane::knows`). `there`: the windows there are now.
fn opens_with(place: &Place, scale: f32, recipe: &Recipe, wall: &Behind, known: &Known, there: Option<&[[f32; 4]]>) -> Option<Behind> {
    let desk = known.desks.get(&place.output)?;
    let seen = |i: &usize| known.lamp(desk.windows[*i].address).is_some();
    if there.is_some_and(|there| !desk.is_there(there)) || !looked(place, desk, BUDGET).iter().all(seen) {
        return None;
    }
    let light = ambient(wall);
    let there: Vec<_> = desk.windows.iter().map(|w| w.at).collect();
    let mut sheets = known.sheets(&place.output, &there, scale, lit(light, recipe.light));
    sheets.iter_mut().for_each(|s| s.at = on_past(s.at, desk.px()));
    let b = Behind::meanwhile(wall, (place.x, place.y), (place.w as usize, place.h as usize), scale, recipe, light, &sheets, None, None)?;
    Some(Behind { soon: true, ..b })
}

/// The picture of what is read is not there in time: until it comes it has what a pane has in
/// its first frames. True: it has it now. On the UI thread.
pub fn late(output: &str, window: &str) -> bool {
    let key = (output.to_owned(), window.to_owned());
    let bare = glass::own(output, window).is_some_and(|b| b.soon && b.veil.is_some());
    let (Some(recipe), Way::Pictures, true) = (worn(), Way::now(), bare) else { return false };
    let Some(ask) = asked().panes.get(&key).cloned() else { return false };
    let b = stand_in(&ask.place.on_cells(), ask.scale, &recipe, &super::hypr::dock::board(), None);
    // (It may have come meanwhile.)
    let still = glass::own(output, window).is_some_and(|b| b.soon && b.veil.is_some());
    let Some(b) = b.filter(|_| still) else { return false };
    give(&key, Some(Arc::new(Behind { soon: true, ..b })));
    true
}

/// To the thread, whatever it was left with.
struct Wakes;
impl Drop for Wakes {
    fn drop(&mut self) {
        if asked().running {
            wake();
        }
    }
}

/// The ones that have no picture of that glass, and are over something.
fn bare(recipe: &Recipe, board: &super::hypr::dock::Board) -> Vec<(Key, Ask)> {
    let panes: Vec<(Key, Ask)> = asked().panes.iter().map(|(k, a)| (k.clone(), a.clone())).collect();
    let has = |k: &Key| glass::own(&k.0, &k.1).is_some_and(|b| b.is_of(recipe));
    panes.into_iter().filter(|(k, a)| !has(k) && (READ.contains(&k.1.as_str()) || covered(board, &a.place.on_cells(), a.scale))).collect()
}

/// What `stand` is about to need, of that glass.
struct Standing(Recipe, Vec<(Key, Ask, Arc<Behind>)>);
static STANDING: Mutex<Option<Arc<Standing>>> = Mutex::new(None);
/// If nobody has needed it by then nobody is going to.
const STOOD: Duration = Duration::from_millis(500);

/// The wallpaper of the new theme is there, and the pictures of the windows may not come in time:
/// what a pane has without them is made meanwhile. By the UI's thread, once it was known that they
/// had not, it was a frame of everything else.
pub fn stands_by() {
    let (Some(recipe), Way::Pictures) = (worn(), Way::now()) else { return };
    if bare(&recipe, &super::hypr::dock::board()).is_empty() {
        return;
    }
    let work = move || {
        let board = super::hypr::dock::board();
        let one = |(key, ask): (Key, Ask)| Some((stand_in(&ask.place.on_cells(), ask.scale, &recipe, &board, None)?, key, ask));
        let made = bare(&recipe, &board).into_iter().filter_map(one).map(|(b, key, ask)| (key, ask, Arc::new(b))).collect();
        let made = Arc::new(Standing(recipe, made));
        *lock(&STANDING) = Some(made.clone());
        std::thread::sleep(STOOD);
        let left = lock(&STANDING).take_if(|s| Arc::ptr_eq(s, &made));
        drop((left, made));
    };
    let _ = std::thread::Builder::new().name("behind stands".into()).spawn(work);
}

/// The theme does not wait for the pictures any more: the panes that have none of it have
/// something that is. On the UI thread.
pub fn stand() {
    let _wake = Wakes;
    let made = lock(&STANDING).take();
    let (Some(recipe), Way::Pictures) = (worn(), Way::now()) else { return };
    let made = made.filter(|m| m.0 == recipe);
    let board = super::hypr::dock::board();
    for (key, ask) in bare(&recipe, &board) {
        let ready = made.iter().flat_map(|m| &m.1).find(|m| (&m.0, &m.1) == (&key, &ask)).map(|m| m.2.clone());
        let b = ready.unwrap_or_else(|| Arc::new(stand_in(&ask.place.on_cells(), ask.scale, &recipe, &board, None).unwrap_or_else(|| room(&key.0, &recipe))));
        give(&key, Some(b.clone()));
        // Its picture comes in over that.
        let mut a = asked();
        if !b.soon && !READ.contains(&key.1.as_str()) {
            a.firsts.insert(key, b);
            a.news = true;
        }
    }
}

/// All of it the light of the room, that is the one of the wallpaper.
fn room(output: &str, recipe: &Recipe) -> Behind {
    let light = wall(output).map(|w| ambient(&w));
    Behind::plain(lit(light.unwrap_or(WHITE), recipe.light), recipe, light)
}

/// The wallpaper of an output as `glass` has it. No window of the shell has no
/// name: nobody has a picture of its own for that.
fn wall(output: &str) -> Option<Arc<Behind>> {
    glass::behind(output, "", Px::default()).filter(|b| b.veil.is_none())
}

/// The light of the room, that is worked out once for each wallpaper.
fn ambient(wall: &Behind) -> [f32; 3] {
    static LAST: Mutex<Option<(u64, [f32; 3])>> = Mutex::new(None);
    let mut last = lock(&LAST);
    match *last {
        Some((id, light)) if id == wall.id => light,
        _ => last.insert((wall.id, glass::ambient(&wall.clear))).1,
    }
}

/// `ambient` (linear, as bright as white) as a color that is neither a lamp nor
/// a hole.
fn lit(ambient: [f32; 3], light: bool) -> u32 {
    let byte = |v: f32| {
        let v = (v * LIT[usize::from(light)]).clamp(0.0, 1.0);
        let s = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        (s * 255.0 + 0.5) as u32
    };
    byte(ambient[0]) | byte(ambient[1]) << 8 | byte(ambient[2]) << 16 | 0xff00_0000
}

/// A window is on the screen there.
fn covered(board: &super::hypr::dock::Board, place: &Place, scale: f32) -> bool {
    let (x0, y0) = (place.x as f32 / scale, place.y as f32 / scale);
    let (x1, y1) = (x0 + place.w as f32 / scale, y0 + place.h as f32 / scale);
    let there = board.monitors.iter().filter(|m| m.name == place.output).flat_map(|m| &m.windows);
    there.into_iter().any(|[x, y, w, h]| *x < x1 && *y < y1 && x + w > x0 && y + h > y0)
}

fn ask(key: Key, new: Ask, first: Option<Arc<Behind>>) {
    let mut a = asked();
    if a.panes.get(&key) == Some(&new) {
        return;
    }
    match first {
        Some(b) => drop(a.firsts.insert(key.clone(), b)),
        None => drop(a.firsts.remove(&key)),
    }
    a.panes.insert(key, new);
    a.news = true;
    if a.running {
        drop(a);
        return wake();
    }
    a.running = true;
    drop(a);
    if let Err(e) = std::thread::Builder::new().name(WHO.into()).spawn(work) {
        eprintln!("nosbar: behind: {e}");
        asked().running = false;
    }
}

/// The theme or the wallpaper may be others: the panes that are open see to it.
pub fn look() {
    if worn().is_none() {
        // In ink nobody asks: nothing is known of any window.
        *known() = Known::default();
    }
    if asked().running {
        wake();
    }
}

fn close(key: &Key) {
    let mut a = asked();
    a.news |= a.panes.remove(key).is_some();
    a.firsts.remove(key);
    give(key, None);
    drop(a);
    wake();
}

fn wake_fd() -> RawFd {
    static FD: OnceLock<RawFd> = OnceLock::new();
    // SAFETY: a new descriptor, or -1, which `poll` takes as none.
    *FD.get_or_init(|| unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) })
}
fn wake() {
    let one = 1u64.to_ne_bytes();
    // SAFETY: eight bytes of ours to a descriptor of ours.
    unsafe { libc::write(wake_fd(), one.as_ptr().cast(), one.len()) };
}

// -------------------------------------------------------------- the thread

/// Hyprland's events: something changed where the windows are.
#[derive(Default)]
struct Events {
    socket: Option<UnixStream>,
    line: Vec<u8>,
}

impl Events {
    fn connect() -> Self {
        let path = || {
            let dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
            Some(dir.join("hypr").join(std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?).join(".socket2.sock"))
        };
        let socket = path().and_then(|p| UnixStream::connect(p).ok()).filter(|s| s.set_nonblocking(true).is_ok());
        Self { socket, line: Vec::new() }
    }
    fn fd(&self) -> RawFd {
        self.socket.as_ref().map_or(-1, AsRawFd::as_raw_fd)
    }
    /// What came says that a window did something.
    fn heard(&mut self) -> bool {
        let mut any = false;
        let mut buf = [0u8; 4096];
        while let Some(s) = &mut self.socket {
            match s.read(&mut buf) {
                Ok(0) => self.socket = None,
                Ok(n) => {
                    for b in &buf[..n] {
                        if *b == b'\n' {
                            any |= matters(&self.line);
                            self.line.clear();
                        } else {
                            self.line.push(*b);
                        }
                    }
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => {
                    if e.kind() != ErrorKind::WouldBlock {
                        self.socket = None;
                    }
                    break;
                }
            }
        }
        any
    }
}

/// Of a line of the events, `name>>data`.
fn matters(line: &[u8]) -> bool {
    const CARE: &[&str] = &[
        "openwindow", "closewindow", "movewindowv2", "activewindowv2", "workspacev2", "fullscreen", "changefloatingmode", "monitoraddedv2", "monitorremovedv2",
        "activespecialv2", "configreloaded", "pin", "togglegroup", "moveintogroup", "moveoutofgroup",
    ];
    let name = line.split(|b| *b == b'>').next().unwrap_or_default();
    CARE.iter().any(|c| c.as_bytes() == name)
}

/// What a picture of a pane is made of: another one of these, another picture.
#[derive(Clone, Debug, PartialEq)]
struct Made {
    place: Place,
    windows: Vec<(Win, Option<u64>)>,
    /// The wallpaper, and the theme.
    under: (u64, Recipe),
}

/// What there is to see behind the panes of an output.
struct Sight<'a> {
    desk: &'a Desk,
    /// The last picture of each of its windows.
    thumbs: Vec<Option<Arc<Thumb>>>,
    /// And what is known of each without it.
    lamps: Vec<Option<Lamp>>,
    wall: Option<&'a Behind>,
    recipe: Recipe,
}

struct Pane {
    ask: Ask,
    /// From its cells.
    place: Place,
    made: Option<Made>,
    cells: Small,
    /// `cells` as another theme has them, made while its wallpaper was.
    ahead: Option<(Recipe, Behind)>,
    mix: Option<Mix<Arc<Behind>>>,
    /// What the UI has.
    shown: Option<Arc<Behind>>,
    /// When it was first seen to.
    born: Option<Instant>,
    /// When the last one was made, and when the next step is.
    at: Option<Instant>,
    /// Since when it waits for the picture of a window that came.
    waits: Option<Instant>,
    /// What it shows is what it had meanwhile (`stand_in`).
    stood: bool,
    /// One of `READ`.
    read: bool,
    step: Option<Instant>,
}

fn work() {
    // SAFETY: of this thread and the ones it starts: what is on screen goes first.
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 5) };
    let start = Instant::now();
    let mut events = Events::connect();
    let mut desks: BTreeMap<String, Desk> = BTreeMap::new();
    let mut panes: BTreeMap<Key, Pane> = BTreeMap::new();
    let mut read: Option<Instant> = None;
    loop {
        let mut news = {
            let mut a = asked();
            if a.panes.is_empty() {
                // Its pictures go with it, and those of the windows.
                vistas::look(WHO, Vec::new());
                (a.running, a.news) = (false, false);
                return;
            }
            let news = std::mem::take(&mut a.news);
            if news {
                panes.retain(|key, _| a.panes.contains_key(key));
                for (key, ask) in &a.panes {
                    match panes.get_mut(key) {
                        Some(p) => (p.ask, p.place) = (ask.clone(), ask.place.on_cells()),
                        None => drop(panes.insert(key.clone(), Pane::new(ask.clone()))),
                    }
                }
                for (key, first) in std::mem::take(&mut a.firsts) {
                    panes.entry(key).and_modify(|p| p.starts(first));
                }
            }
            news
        };
        // What is read opens over what is known, before anything else is asked or made.
        for (key, p) in panes.iter_mut().filter(|(k, p)| READ.contains(&k.1.as_str()) && p.made.is_none() && p.shown.is_none()) {
            if let (Some(recipe), Some(wall)) = (worn(), wall(&p.place.output)) {
                p.knows(recipe.read(), &wall, |b| give_open(key, b));
            }
        }
        news |= events.heard();
        if news || read.is_none_or(|t| t.elapsed() >= AGAIN) {
            read = Some(Instant::now());
            let outputs: BTreeMap<&String, f32> = panes.values().map(|p| (&p.place.output, p.ask.scale)).collect();
            let began = Instant::now();
            for (output, scale) in outputs {
                match Desk::read(output) {
                    Some(d) => drop(desks.insert(output.clone(), d)),
                    // Not for a moment: as it was.
                    None if desks.contains_key(output) => {}
                    None => drop(desks.insert(output.clone(), Desk { scale, ..Desk::default() })),
                }
            }
            crate::ui::frames::step("behind reads", "-", began);
            vistas::look(WHO, wants(&panes, &desks));
            let mut known = known();
            known.forget(Instant::now());
            known.desks.extend(desks.iter().map(|(o, d)| (o.clone(), d.clone())));
        }
        let mut wait = AGAIN;
        // Ink: the panes that are open have nothing behind them.
        let recipe = worn();
        for (key, p) in &mut panes {
            let Some(mut recipe) = recipe else { continue };
            p.read = READ.contains(&key.1.as_str());
            if p.read {
                recipe = recipe.read();
            }
            let wall = wall(&p.place.output);
            // The one of the theme before is as good as none: it says when there is another.
            let old = wall.as_ref().is_some_and(|w| !w.is_of(&recipe)) && super::glass_wall::pending();
            if wall.is_none() && start.elapsed() < NEVER {
                wait = wait.min(SOON);
                continue;
            }
            let desk = &desks[&p.place.output];
            let thumbs: Vec<_> = desk.windows.iter().map(|w| if w.open { vistas::thumb(&Source::Window(w.address)) } else { None }).collect();
            let lamps = learn(desk, &thumbs);
            let sight = Sight { desk, thumbs, lamps, wall: wall.as_deref(), recipe };
            if old {
                p.gets_ahead(&sight);
                wait = wait.min(SOON);
                continue;
            }
            wait = wait.min(p.turn(Instant::now(), &sight, |b| give_open(key, b)));
            if p.made.is_some() && p.shown.is_none() && p.step.is_none() && glass::provisional(&key.0, &key.1) {
                // There was no window after all: the wallpaper as it is.
                give(key, None);
            }
        }
        sleep(events.fd(), wait);
    }
}

/// Not to one that just closed: it would stay for good.
fn give_open(key: &Key, b: Arc<Behind>) {
    let a = asked();
    if a.panes.contains_key(key) {
        give(key, Some(b));
    }
}

/// The color of each of the windows there, if it was seen.
fn learn(desk: &Desk, thumbs: &[Option<Arc<Thumb>>]) -> Vec<Option<Lamp>> {
    let of = |(w, t): (&Win, &Option<Arc<Thumb>>)| {
        if !w.open {
            // It is not to be looked at from now on: nothing is known of it.
            known().lamps.remove(&w.address);
            return None;
        }
        if let Some(t) = t.as_ref().filter(|t| !known().had(w.address, t.gen, Instant::now())) {
            let lamp = lamp(&t.pixmap);
            known().keep(w.address, t.gen, lamp, Instant::now());
        }
        known().lamp(w.address)
    };
    desk.windows.iter().zip(thumbs).map(of).collect()
}
fn lamp(pm: &Pixmap) -> Lamp {
    let cells: Vec<u32> = pm.data().as_chunks::<4>().0.iter().map(|p| u32::from_le_bytes(*p) | 0xff00_0000).collect();
    Lamp::of(&cells, pm.width() as usize)
}

/// What all of them need of `vistas`.
fn wants(panes: &BTreeMap<Key, Pane>, desks: &BTreeMap<String, Desk>) -> Vec<Want> {
    let mut all: Vec<Want> = Vec::new();
    let mut left = BUDGET;
    for p in panes.values() {
        let desk = &desks[&p.place.output];
        for i in looked(&p.place, desk, left) {
            let w = &desk.windows[i];
            if let Some(had) = all.iter_mut().find(|a| a.what == Source::Window(w.address)) {
                had.every = had.every.min(pace(&p.place));
                continue;
            }
            left = left.saturating_sub(w.takes(desk.scale));
            let cells = |v: f32| ((v * desk.scale / CELL as f32).round() as u32).max(1);
            all.push(Want::new(Source::Window(w.address), (cells(w.at[2]), cells(w.at[3]))).every(pace(&p.place)));
        }
    }
    all
}

/// Until something is said, or that long.
fn sleep(events: RawFd, wait: Duration) {
    let input = |fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
    let mut fds = [input(wake_fd()), input(events)];
    let ms = i32::try_from(wait.as_micros().div_ceil(1000)).unwrap_or(i32::MAX);
    // SAFETY: two descriptors of ours, for as long as the call lasts.
    unsafe { libc::poll(fds.as_mut_ptr(), 2, ms) };
    // SAFETY: eight bytes of ours; without a wake there is nothing to read.
    unsafe { libc::read(wake_fd(), [0u8; 8].as_mut_ptr().cast(), 8) };
}

impl Pane {
    fn new(ask: Ask) -> Self {
        let place = ask.place.on_cells();
        Self { ask, place, made: None, cells: Small::default(), ahead: None, mix: None, shown: None, born: None, at: None, waits: None, stood: false, read: false, step: None }
    }

    /// It is given that to begin with, there: the first picture comes in over it.
    fn starts(&mut self, first: Arc<Behind>) {
        (self.shown, self.stood) = (Some(first), true);
        (self.made, self.mix, self.step, self.at, self.waits, self.born) = (None, None, None, None, None, None);
    }

    /// See to it: a new picture if what is behind changed, and the next step
    /// of the mix. How long until it has something to do again.
    fn turn(&mut self, now: Instant, s: &Sight, mut put: impl FnMut(Arc<Behind>)) -> Duration {
        let mut wait = AGAIN;
        let looked = looked(&self.place, s.desk, BUDGET);
        let misses = |more: &dyn Fn(&Win) -> bool| looked.iter().any(|i| s.thumbs[*i].is_none() && more(&s.desk.windows[*i]));
        let left = FIRST.saturating_sub(now.saturating_duration_since(*self.born.get_or_insert(now)));
        if self.made.is_none() && !left.is_zero() && misses(&|_| true) {
            return left;
        }
        let windows = s.desk.windows.iter().cloned().zip(s.thumbs.iter().map(|t| t.as_ref().map(|t| t.gen))).collect();
        let made = Made { place: self.place.clone(), windows, under: (s.wall.map_or(0, |w| w.id), s.recipe) };
        if self.made.as_ref() != Some(&made) {
            // One that goes elsewhere, or in another theme, is not mixed.
            let same = self.made.as_ref().is_some_and(|m| (&m.place, m.under) == (&made.place, made.under));
            // The first picture of a window doesn't wait for its turn.
            let had = |w: &Win| self.made.as_ref().is_some_and(|m| m.windows.iter().any(|(o, gen)| o.address == w.address && gen.is_some()));
            let first = made.windows.iter().any(|(w, gen)| gen.is_some() && !had(w));
            let rest = self.at.map_or(Duration::ZERO, |t| if first { TOGETHER } else { pace(&self.place) }.saturating_sub(now.saturating_duration_since(t)));
            let comes = |w: &Win| !self.made.as_ref().is_some_and(|m| m.windows.iter().any(|(o, _)| o.address == w.address));
            let patience = if same && misses(&comes) {
                PATIENCE.saturating_sub(now.saturating_duration_since(*self.waits.get_or_insert(now)))
            } else {
                Duration::ZERO
            };
            let rest = rest.max(patience);
            if same && !rest.is_zero() {
                wait = wait.min(rest);
            } else {
                self.waits = None;
                self.made = Some(made);
                self.at = Some(now);
                self.compose(now, s, same);
            }
        }
        if let (Some(mix), Some(at)) = (&mut self.mix, self.step) {
            if now >= at {
                let k = mix.part(now);
                let half = mix.from.as_ref().filter(|_| k < 1.0).and_then(|from| Behind::mixed(from, &mix.to, k));
                self.step = half.is_some().then(|| now + step(&self.place));
                if half.is_none() {
                    mix.from = None;
                }
                let next = half.map_or_else(|| mix.to.clone(), Arc::new);
                self.shown = Some(next.clone());
                put(next);
            }
        }
        wait.min(self.step.map_or(AGAIN, |s| s.saturating_duration_since(now)))
    }

    /// What is read for minutes opens at once: with the windows where they were read the last time,
    /// if they are all still there and no other one is, each of the color that is known of it. To
    /// make its good picture is most of what it takes to open, and that comes in on its way
    /// (`Engine::truths`). With one that nobody saw it waits: a gray block is no window.
    fn knows(&mut self, recipe: Recipe, wall: &Behind, put: impl FnOnce(Arc<Behind>)) {
        let began = Instant::now();
        // (A window of its own has no board: they are where they were read last.)
        let board = (!own::apart()).then(super::hypr::dock::board);
        let there = board.as_ref().map(|b| b.monitors.iter().find(|m| m.name == self.place.output).map(|m| &m.windows[..]).unwrap_or_default());
        let known = {
            let mut known = known();
            known.forget(began);
            known.clone()
        };
        let Some(b) = opens_with(&self.place, self.ask.scale, &recipe, wall, &known, there) else { return };
        let b = Arc::new(b);
        self.shown = Some(b.clone());
        put(b);
        crate::ui::frames::step("behind stands", "-", began);
    }

    /// What is behind a window does not change with the theme, but for a bit beside the bar:
    /// the wallpaper of the new one is not waited for to begin.
    fn gets_ahead(&mut self, s: &Sight) {
        if self.cells.px.is_empty() || self.ahead.as_ref().is_some_and(|(r, _)| *r == s.recipe) {
            return;
        }
        let light = s.wall.map_or(WHITE, ambient);
        self.ahead = Some((s.recipe, as_glass(&self.place, self.ask.scale, s, light, &self.cells, &s.desk.windows)));
    }

    fn compose(&mut self, now: Instant, s: &Sight, same: bool) {
        let began = Instant::now();
        let light = s.wall.map_or(WHITE, ambient);
        let room = lit(light, s.recipe.light);
        let base = shrunk(s.wall, &self.place, room);
        let shore = s.desk.shore();
        let ahead = std::cell::Cell::new(self.ahead.take().filter(|(r, b)| *r == s.recipe && b.at == (self.place.x, self.place.y)));
        let of = |cells: &Small, windows: &[Win]| {
            let made = ahead.take().filter(|_| *cells == self.cells).map(|(_, b)| b);
            let mut b = made.unwrap_or_else(|| as_glass(&self.place, self.ask.scale, s, light, cells, windows));
            // With more frost it is another glass, that hangs from nothing.
            if let (Some(wall), Some(shore), false) = (s.wall, &shore, self.read) {
                b.ashore(wall, shore);
            }
            Arc::new(b)
        };
        if !self.read && self.shown.is_none() && s.wall.is_some() && !s.desk.windows.iter().any(|w| self.place.meets(w, s.desk.scale)) {
            // Only the wallpaper, and its own picture is a better one.
            self.cells = base;
            return;
        }
        let seen = s.thumbs.iter().zip(&s.lamps).map(|(t, l)| match (t, l) {
            (Some(t), _) => Seen::Picture(&t.pixmap),
            (None, Some(l)) => Seen::Known(l.color),
            (None, None) => Seen::Flat,
        });
        let windows: Vec<(&Win, Seen)> = s.desk.windows.iter().zip(seen).collect();
        let mut cells = compose(&base, &self.place, s.desk.scale, &windows, room);
        past_the_edges(&mut cells.px, &self.place, s.desk.px());
        if same && alike(&self.cells, &cells) {
            return;
        }
        let new = of(&cells, &s.desk.windows);
        // A window over what was the bare wallpaper comes in like any other.
        let from = match (std::mem::take(&mut self.stood), self.read) {
            (_, true) => None,
            (true, _) => self.shown.clone(),
            _ if same => Some(self.shown.clone().unwrap_or_else(|| of(&self.cells, &[]))),
            _ => None,
        };
        crate::ui::frames::step("behind", "-", began);
        self.cells = cells;
        self.step = Some(if from.is_some() { now + step(&self.place) } else { now });
        self.mix = Some(Mix { from, to: new, since: now });
    }
}

/// The cells of a place as glass.
fn as_glass(place: &Place, scale: f32, s: &Sight, light: [f32; 3], cells: &Small, windows: &[Win]) -> Behind {
    let each: Vec<(&Win, (f32, f32))> = windows.iter().zip(&s.lamps).map(|(w, l)| (w, l.map_or((0.0, 1.0), |l| l.levels))).collect();
    let own = s.wall.map(|wall| {
        let mut own = levels(place, s.desk.scale, wall.levels, &each);
        past_the_edges(&mut own, place, s.desk.px());
        own
    });
    Behind::of_cells(&cells.px, (cells.w, cells.h), (place.x, place.y), scale, &s.recipe, Some(light), own)
}

/// Between two steps of a mix: a big one is painted for longer than a frame may
/// take, so it has fewer.
fn step(place: &Place) -> Duration {
    if place.w * place.h > 600_000 { STEP * 3 } else { STEP }
}

/// Between two pictures of a pane that size.
fn pace(place: &Place) -> Duration {
    EVERY.max(Duration::from_micros((place.w * place.h) as u64 * 1_000_000 / SECOND))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With a ceiling: what comes and goes behind it is a few steps of gray, that are counted.
    fn frosted() -> Recipe {
        Recipe { frost: 12.0, depth: 0.6, ..Recipe::default() }
    }
    use serde_json::json;

    const WALL: u32 = 0xff20_4080;
    const RED: u32 = 0xff00_00ff;
    const BLUE: u32 = 0xffff_0000;
    const ROOM: u32 = 0xff30_9030;

    fn place(x: i32, y: i32, w: i32, h: i32) -> Place {
        Place { output: "eDP-1".into(), x, y, w, h }
    }
    fn win(address: u64, at: [f32; 4]) -> Win {
        Win { address, at, radius: 0.0, open: true }
    }
    /// Its left half is one color and its right half another.
    fn halves(w: u32, h: u32, left: u32, right: u32) -> Pixmap {
        let mut pm = Pixmap::new(w, h).unwrap();
        for (i, px) in pm.data_mut().chunks_exact_mut(4).enumerate() {
            px.copy_from_slice(&if (i as u32 % w) < w / 2 { left } else { right }.to_le_bytes());
        }
        pm
    }
    fn at(s: &Small, x: usize, y: usize) -> u32 {
        s.px[y * s.w + x]
    }

    /// The closed notch asks for the room of a notice, and it is not asked for again.
    #[test]
    fn one_that_grows_asks_once() {
        for scale in [1.0, 1.25, 1.6] {
            // As the engine says it: 300 logical px in the middle of the edge, and 440 and its joints.
            let grid = |half: f32| {
                let (x0, x1) = (((1280.0 - half * scale) / 256.0).floor() as i32 * 256, ((1280.0 + half * scale) / 256.0).ceil() as i32 * 256);
                place(x0, 0, x1 - x0, 256).with(MARGIN * scale)
            };
            let first = grid(150.0 + 40.0).wider(scale);
            assert!(first.holds(&grid(220.0 + 40.0)), "{scale}: {first:?}");
            assert!(!grid(150.0).holds(&first));
        }
    }

    #[test]
    fn windows_are_where_they_are() {
        // At 1.25 a window at 160, 80 of 320x160 is at 200, 100 px, 400x200.
        let p = place(120, 60, 640, 320);
        let pm = halves(100, 50, RED, BLUE);
        let w = win(1, [160.0, 80.0, 320.0, 160.0]);
        let out = compose(&Small { w: 160, h: 80, px: vec![WALL; 160 * 80] }, &p, 1.25, &[(&w, Seen::Picture(&pm))], ROOM);
        // From the cell 20, 10 on, a hundred wide and fifty tall.
        assert_eq!([at(&out, 19, 30), at(&out, 20, 30), at(&out, 69, 30), at(&out, 70, 30), at(&out, 119, 30), at(&out, 120, 30)], [WALL, RED, RED, BLUE, BLUE, WALL]);
        assert_eq!([at(&out, 40, 9), at(&out, 40, 10), at(&out, 40, 59), at(&out, 40, 60)], [WALL, RED, RED, WALL]);
        // Half out of the piece that is looked at, it is the same one, cut.
        let near = compose(&Small { w: 100, h: 80, px: vec![WALL; 8000] }, &place(400, 60, 400, 320), 1.25, &[(&w, Seen::Picture(&pm))], ROOM);
        for (x, y) in [(0, 30), (49, 30), (50, 30), (20, 9), (20, 10)] {
            assert_eq!(at(&near, x, y), at(&out, x + 70, y), "{x} {y}");
        }
    }

    #[test]
    fn its_corners_and_what_it_lets_through() {
        let p = place(0, 0, 400, 400);
        let base = Small { w: 100, h: 100, px: vec![WALL; 10_000] };
        let round = Win { radius: 40.0, ..win(1, [0.0, 0.0, 400.0, 400.0]) };
        let red = halves(10, 10, RED, RED);
        let out = compose(&base, &p, 1.0, &[(&round, Seen::Picture(&red))], ROOM);
        assert_eq!([at(&out, 0, 0), at(&out, 99, 99), at(&out, 50, 0), at(&out, 10, 10)], [WALL, WALL, RED, RED]);
        // Half of a red one, premultiplied, over the wallpaper.
        let thin = halves(10, 10, 0x8000_0080, 0x8000_0080);
        let out = compose(&base, &p, 1.0, &[(&win(1, [0.0, 0.0, 400.0, 400.0]), Seen::Picture(&thin))], ROOM);
        let [r, g, b, a] = at(&out, 50, 50).to_le_bytes();
        assert!((r, a) == (0x80 + 0x40, 255) && g.abs_diff(0x20) < 2 && b.abs_diff(0x10) < 2, "{r:x} {g:x} {b:x}");
    }

    /// Whatever isn't known of a window, it is never a hole to the wallpaper.
    #[test]
    fn what_cant_be_seen_is_the_light_of_the_room() {
        let p = place(0, 0, 800, 800);
        let (white, w) = (0xffff_ffff, win(1, [200.0, 200.0, 400.0, 400.0]));
        let out = compose(&Small { w: 200, h: 200, px: vec![white; 40_000] }, &p, 1.0, &[(&w, Seen::Flat)], 0xff00_0000);
        let light = |x: usize, y: usize| (at(&out, x, y) & 255) as i32;
        assert!(light(100, 100) < 8, "{}", light(100, 100));
        // Even in its corners there is less than half of what is outside.
        assert!((50..150).all(|x| (50..150).all(|y| light(x, y) < 200)), "{}", light(50, 50));
        // It ends softly, as thicker glass does, and all of it inside.
        assert!((52..70).all(|x| light(x, 100) >= light(x + 1, 100)) && light(52, 100) > 60);
        assert_eq!(light(48, 100), 255);
        // Another window over it is as sharp as ever.
        let red = halves(4, 4, RED, RED);
        let out = compose(&Small { w: 200, h: 200, px: vec![white; 40_000] }, &p, 1.0, &[(&w, Seen::Flat), (&w, Seen::Picture(&red))], 0xff00_0000);
        assert_eq!([at(&out, 51, 51), at(&out, 100, 100)], [RED, RED]);
    }

    fn client(address: &str, workspace: &str, at: [i32; 2], size: [i32; 2]) -> Value {
        json!({"address": address, "mapped": true, "hidden": false, "visible": true, "at": at, "size": size, "workspace": {"name": workspace},
            "floating": false, "monitor": 1, "pinned": false, "fullscreen": 0, "allowedOverFullscreen": true})
    }
    fn with(mut c: Value, more: Value) -> Value {
        more.as_object().unwrap().iter().for_each(|(k, v)| c[k] = v.clone());
        c
    }
    fn desk(special: &str, clients: &[Value]) -> Vec<(u64, [f32; 4])> {
        let monitors = [
            json!({"id": 1, "name": "eDP-1", "x": 1920, "y": 0, "scale": 1.25, "activeWorkspace": {"name": "1"}, "specialWorkspace": {"name": special}}),
            json!({"id": 2, "name": "HDMI-A-1", "x": 0, "y": 0, "scale": 1.0, "activeWorkspace": {"name": "2"}, "specialWorkspace": {"name": ""}}),
        ];
        let d = Desk::of("eDP-1", &monitors, clients, 11.0, &mut |_| true).unwrap();
        assert_eq!(d.scale, 1.25);
        d.windows.iter().map(|w| (w.address, w.at)).collect()
    }

    #[test]
    fn only_what_is_on_the_screen_and_in_its_order() {
        let tiled = client("0xa", "1", [1938, 18], [996, 1244]);
        let floats = with(client("0xb", "1", [2000, 100], [400, 300]), json!({"floating": true}));
        let other = client("0xc", "3", [1938, 18], [2012, 1244]);
        let there = with(client("0xd", "2", [18, 18], [900, 900]), json!({"monitor": 2}));
        let away = client("0xe", "special:nosbar-min", [1938, 18], [500, 500]);
        // The one that floats is over the tiled ones, however they come.
        let all = [floats.clone(), tiled.clone(), other, there, away.clone()];
        assert_eq!(desk("", &all), [(0xa, [18.0, 18.0, 996.0, 1244.0]), (0xb, [80.0, 100.0, 400.0, 300.0])]);
        // The special workspace came out: over them all.
        assert_eq!(desk("special:nosbar-min", &all).last(), Some(&(0xe, [18.0, 18.0, 500.0, 500.0])));
        // One in full screen hides the rest, but what may be over it.
        let full = with(client("0xf", "1", [1920, 0], [2048, 1280]), json!({"fullscreen": 2}));
        let under = with(floats.clone(), json!({"allowedOverFullscreen": false}));
        let hidden = with(tiled.clone(), json!({"visible": false}));
        assert_eq!(desk("", &[full.clone(), hidden, under.clone()]), [(0xf, [0.0, 0.0, 2048.0, 1280.0])]);
        // Also where nobody says `visible`.
        let mut old = with(tiled, json!({"allowedOverFullscreen": false}));
        old.as_object_mut().unwrap().remove("visible");
        assert_eq!(desk("", &[old, full.clone(), floats]), [(0xf, [0.0, 0.0, 2048.0, 1280.0]), (0xb, [80.0, 100.0, 400.0, 300.0])]);
        // Another one's screen is not this one's.
        assert!(desk("", &[with(full, json!({"monitor": 2}))]).is_empty());
        assert!(Desk::of("DP-9", &[], &[], 0.0, &mut |_| true).is_none());
    }

    #[test]
    fn behind_a_window_there_is_what_is_under_it() {
        let win = |a| win(a, [0.0, 0.0, 10.0, 10.0]);
        let mut desk = Desk { scale: 1.0, windows: vec![win(1), win(2), win(3)], ..Desk::default() };
        assert_eq!(desk.under(2), Some(()));
        assert_eq!(desk.windows, [win(1)]);
        // On another workspace it is over nothing: as it was.
        assert_eq!(desk.under(9), None);
        assert_eq!(desk.windows, [win(1)]);
    }

    /// A pane goes on from the picture of the bar, that has no windows in it: not where a
    /// window in full screen covers the bar.
    #[test]
    fn there_is_no_bar_under_a_window_in_full_screen() {
        let monitors = [json!({"id": 1, "name": "eDP-1", "x": 1920, "y": 0, "width": 2560, "height": 1600, "scale": 1.25, "reserved": [0, 50, 0, 0],
            "activeWorkspace": {"name": "1"}, "specialWorkspace": {"name": ""}})];
        let shore = |c: Value| Desk::of("eDP-1", &monitors, &[c], 11.0, &mut |_| true).unwrap().shore().is_some();
        let whole = client("0xf", "1", [1920, 0], [2048, 1280]);
        // One that takes all but the room of the bar.
        let tiled = client("0xf", "1", [1920, 50], [2048, 1230]);
        assert!(shore(with(tiled.clone(), json!({"fullscreen": 0}))) && shore(with(tiled, json!({"fullscreen": 1}))));
        assert!(!shore(with(whole.clone(), json!({"fullscreen": 2}))));
        // Of a workspace that is not on the screen.
        assert!(shore(with(whole, json!({"fullscreen": 2, "workspace": {"name": "3"}}))));
    }

    /// One that floats and was left over the room of the dock is behind the dock: neither it nor
    /// what comes out of it goes on from the wallpaper there. A tiled one ends where the room
    /// starts, and one at the other end of the screen is none of its business.
    #[test]
    fn a_window_over_the_room_of_a_bar_is_behind_it() {
        let monitors = [json!({"id": 1, "name": "eDP-1", "x": 1920, "y": 0, "width": 2560, "height": 1600, "scale": 1.25, "reserved": [0, 50, 0, 70],
            "activeWorkspace": {"name": "1"}, "specialWorkspace": {"name": ""}})];
        let shore = |at: [i32; 2], size: [i32; 2]| Desk::of("eDP-1", &monitors, &[client("0xf", "1", at, size)], 11.0, &mut |_| true).unwrap().shore().map(|s| s.at.map(|a| a.is_some()));
        assert_eq!(shore([1926, 56], [2036, 1148]), Some([false, true, false, true]));
        assert_eq!(shore([1920, 50], [2048, 1160]), Some([false, true, false, true]));
        assert_eq!(shore([2300, 700], [800, 560]), Some([false, true, false, false]));
        assert_eq!(shore([2300, 20], [800, 560]), Some([false, false, false, true]));
        // It goes from the screen on to the next one.
        assert_eq!(shore([1400, 1220], [500, 560]), Some([false, true, false, true]));
        let on = |edge: usize, at: [f32; 4]| in_a_room(&at, edge, 60.0, (2048.0, 1280.0));
        assert!(on(0, [40.0, 300.0, 500.0, 300.0]) && !on(0, [60.0, 300.0, 500.0, 300.0]));
        assert!(on(2, [1600.0, 300.0, 400.0, 300.0]) && !on(2, [1500.0, 300.0, 488.0, 300.0]));
        assert!(!in_a_room(&[0.0, 0.0, 9.0, 9.0], 1, 0.0, (2048.0, 1280.0)), "there is no bar there");
    }

    /// A window that gets to the edge of the screen: what hangs from there looks past it, and
    /// sees the window there too, in its first frames and after.
    #[test]
    fn past_the_edge_of_the_screen_there_is_what_is_at_it() {
        let red = halves(40, 24, RED, RED);
        // 40 px of nothing over and beside an output of 400 by 240.
        let on = place(-40, -40, 200, 120);
        let mut cells = compose(&Small { w: 50, h: 30, px: vec![WALL; 50 * 30] }, &on, 1.0, &[(&win(1, [0.0, 0.0, 400.0, 240.0]), Seen::Picture(&red))], ROOM);
        assert_eq!((at(&cells, 20, 0), at(&cells, 0, 20), at(&cells, 20, 12)), (WALL, WALL, RED));
        past_the_edges(&mut cells.px, &on, [400.0, 240.0]);
        assert!(cells.px.iter().all(|p| *p == RED));
        // At its far end, and of a window that does not get there it is the wallpaper.
        let far = place(320, 180, 120, 100);
        let mut cells = compose(&Small { w: 30, h: 25, px: vec![WALL; 30 * 25] }, &far, 1.0, &[(&win(1, [0.0, 0.0, 400.0, 200.0]), Seen::Picture(&red))], ROOM);
        past_the_edges(&mut cells.px, &far, [400.0, 240.0]);
        assert_eq!((at(&cells, 29, 2), at(&cells, 29, 24), at(&cells, 5, 24)), (RED, WALL, WALL));
        // Nobody said how big it is.
        let had = cells.clone();
        past_the_edges(&mut cells.px, &far, [0.0; 2]);
        assert!(cells == had);
        let [x0, y0, x1, y1] = on_past([0.0, 0.0, 400.0, 200.0], [400.0, 240.0]);
        assert!(x0 < -1000.0 && y0 < -1000.0 && x1 > 1400.0 && y1 == 200.0);
    }

    #[test]
    fn a_window_that_is_not_shared_is_never_looked_at() {
        assert!(may_look(&Ok(json!({"no_screen_share": false}))));
        // If it is marked, if it isn't known, if nobody answers.
        assert!(!may_look(&Ok(json!({"no_screen_share": true}))));
        assert!(!may_look(&Ok(json!({}))) && !may_look(&Ok(json!("prop not found"))) && !may_look(&Err("no socket".into())));
        let p = place(0, 0, 1000, 1000);
        let secret = Win { open: false, ..win(7, [0.0, 0.0, 800.0, 800.0]) };
        let d = Desk { scale: 1.0, windows: vec![win(1, [0.0, 0.0, 800.0, 800.0]), secret], ..Desk::default() };
        assert_eq!(looked(&p, &d, BUDGET), [0], "only the other one");
        let panes = BTreeMap::from([(("eDP-1".to_owned(), "notch_pop".to_owned()), Pane::new(Ask { place: p, scale: 1.0 }))]);
        let asked: Vec<Source> = wants(&panes, &BTreeMap::from([("eDP-1".to_owned(), d)])).into_iter().map(|w| w.what).collect();
        assert_eq!(asked, [Source::Window(1)]);
    }

    #[test]
    fn what_shows_the_most_goes_first_and_all_of_it_fits() {
        let p = place(0, 0, 1000, 1000);
        // 1 is under 2 and 3, and shows in the middle; 4 is elsewhere.
        let windows = vec![win(1, [0.0, 0.0, 1000.0, 1000.0]), win(2, [0.0, 0.0, 300.0, 1000.0]), win(3, [900.0, 0.0, 600.0, 1000.0]), win(4, [3000.0, 0.0, 300.0, 300.0])];
        let d = Desk { scale: 1.0, windows, ..Desk::default() };
        assert_eq!(looked(&p, &d, BUDGET), [0, 1, 2]);
        // 8, 2.4 and 4.8 MB: the first two fit in 11.
        assert_eq!(looked(&p, &d, 11_000_000), [0, 1]);
        assert_eq!(looked(&p, &d, 5_000_000), [1], "the big one doesn't fit: what does, does");
        assert!(looked(&p, &d, 0).is_empty());
        // One that nobody sees is not looked at.
        let d = Desk { scale: 1.0, windows: vec![win(1, [100.0, 100.0, 200.0, 200.0]), win(2, [0.0, 0.0, 900.0, 900.0]), win(3, [0.0, 0.0, 1000.0, 1000.0])], ..Desk::default() };
        assert_eq!(looked(&p, &d, BUDGET), [2, 1]);
        // A quarter of its size, and as often as a pane that big is made.
        let panes = BTreeMap::from([(("eDP-1".to_owned(), "a".to_owned()), Pane::new(Ask { place: p, scale: 1.0 }))]);
        let all = wants(&panes, &BTreeMap::from([("eDP-1".to_owned(), d)]));
        assert_eq!((all[0].fit, all[0].every), ((250, 250), pace(&panes.values().next().unwrap().place)));
    }

    /// The pictures that a pane is given as time goes by.
    struct Run {
        pane: Pane,
        desk: Desk,
        thumbs: Vec<Option<Arc<Thumb>>>,
        wall: Behind,
        start: Instant,
        /// The next millisecond.
        next: u64,
        got: Vec<(u128, Arc<Behind>)>,
    }
    impl Run {
        fn new(windows: Vec<Win>) -> Self {
            let wall = Behind::of(&vec![WALL; 800 * 800], (800, 800), (0, 0), 1.0, &frosted(), None);
            let thumbs = vec![None; windows.len()];
            let pane = Pane::new(Ask { place: place(200, 0, 400, 400), scale: 1.0 });
            Self { pane, desk: Desk { scale: 1.0, windows, ..Desk::default() }, thumbs, wall, start: Instant::now(), next: 0, got: Vec::new() }
        }
        /// Until `ms` from the start, each millisecond.
        fn until(&mut self, ms: u64) {
            for ms in std::mem::replace(&mut self.next, ms + 1)..=ms {
                let lamps = vec![None; self.thumbs.len()];
                let sight = Sight { desk: &self.desk, thumbs: self.thumbs.clone(), lamps, wall: Some(&self.wall), recipe: frosted() };
                self.pane.turn(self.start + Duration::from_millis(ms), &sight, |b| self.got.push((ms.into(), b)));
            }
        }
        fn sees(&mut self, i: usize, gen: u64, color: u32) {
            self.thumbs[i] = Some(Arc::new(Thumb { gen, pixmap: halves(100, 100, color, color) }));
        }
        /// The light in the middle of the last one.
        fn light(&self, i: usize) -> i32 {
            let b = &self.got[i].1;
            let p = b.deep[b.h / 2 * b.w + b.w / 2];
            (0..3).map(|i| (p >> (8 * i) & 255) as i32).sum()
        }
    }

    fn parts(p: u32) -> [i32; 3] {
        [0, 8, 16].map(|s| (p >> s & 255) as i32)
    }
    fn apart(a: u32, b: u32) -> i32 {
        parts(a).iter().zip(parts(b)).map(|(a, b)| (a - b).abs()).max().unwrap()
    }

    /// From its first frame it has the wallpaper as it is where it is seen, and the windows
    /// where they are, of the color that they had: their pictures come in from that.
    #[test]
    fn it_begins_with_the_windows_as_they_were() {
        let wall = Behind::of(&vec![WALL; 800 * 800], (800, 800), (0, 0), 1.0, &frosted(), None);
        let (white, black) = (win(1, [400.0, 0.0, 400.0, 400.0]), win(2, [400.0, 400.0, 400.0, 400.0]));
        let mut known = Known::default();
        let now = Instant::now();
        known.keep(1, 1, lamp(&halves(100, 100, 0xffff_ffff, 0xfff0_f0f0)), now);
        known.keep(2, 2, lamp(&halves(100, 100, 0xff10_1010, 0xff18_1410)), now);
        known.desks.insert("eDP-1".into(), Desk { scale: 1.0, windows: vec![white.clone(), black.clone()], ..Desk::default() });
        let sheets = known.sheets("eDP-1", &[black.at, white.at, [0.0, 700.0, 100.0, 100.0]], 1.0, ROOM);
        assert_eq!(sheets.iter().map(|s| s.at[1]).collect::<Vec<_>>(), [0.0, 400.0, 700.0], "the lowest first, and the one that came over them");
        assert_eq!(sheets[2].lamp, Lamp::plain(ROOM), "nobody saw it");
        let p = place(200, 200, 400, 400).on_cells();
        let light = glass::ambient(&wall.clear);
        let first = Behind::meanwhile(&wall, (p.x, p.y), (400, 400), 1.0, &frosted(), light, &sheets[..2], None, None).unwrap();
        let of = |b: &Behind, x: i32, y: i32| b.deep[((y - b.at.1) * b.w as i32 + x - b.at.0) as usize];
        for (x, y) in [(210, 210), (300, 500), (330, 380)] {
            assert_eq!(of(&first, x, y), of(&wall, x, y), "the wallpaper is the same one, {x} {y}");
        }
        let (over_white, over_black) = (of(&first, 560, 260), of(&first, 560, 560));
        assert!((0..3).all(|i| parts(over_white)[i] > parts(over_black)[i]) && apart(over_white, over_black) > 15, "one is white and the other black: {over_white:x} {over_black:x}");
        // The real ones are no jump from it.
        let desk = Desk { scale: 1.0, windows: vec![white, black], ..Desk::default() };
        let thumbs = vec![Some(Arc::new(Thumb { gen: 1, pixmap: halves(100, 100, 0xffff_ffff, 0xfff0_f0f0) })), Some(Arc::new(Thumb { gen: 2, pixmap: halves(100, 100, 0xff10_1010, 0xff18_1410) }))];
        let mut pane = Pane::new(Ask { place: place(200, 200, 400, 400), scale: 1.0 });
        pane.starts(Arc::new(first.clone()));
        let (mut got, lamps) = (Vec::new(), vec![known.lamp(1), known.lamp(2)]);
        for ms in 0..300 {
            let sight = Sight { desk: &desk, thumbs: thumbs.clone(), lamps: lamps.clone(), wall: Some(&wall), recipe: frosted() };
            pane.turn(now + Duration::from_millis(ms), &sight, |b| got.push(b));
        }
        assert!(got.len() > 4, "it comes in by steps");
        let mut last = first;
        for b in &got {
            for (x, y) in [(210, 210), (380, 300), (420, 300), (560, 260), (560, 400), (560, 560)] {
                assert!(apart(of(&last, x, y), of(b, x, y)) <= 14, "{x} {y}: {:x} {:x}", of(&last, x, y), of(b, x, y));
            }
            last = Behind::clone(b);
        }
    }

    /// What is read has its glass at once, with each window where it is and of the color that is
    /// known of it: near what comes after, and neither the wallpaper nor one color for all. With a
    /// window that nobody saw, or that came or went, it waits.
    #[test]
    fn what_is_read_opens_over_what_is_known() {
        for light in [false, true] {
            let recipe = Recipe { light, ..frosted() };
            let wall = Behind::of(&vec![WALL; 1000 * 1000], (1000, 1000), (0, 0), 1.0, &recipe, None);
            let (white, black) = (win(1, [200.0, 140.0, 600.0, 360.0]), win(2, [200.0, 500.0, 600.0, 360.0]));
            let desk = Desk { scale: 1.0, windows: vec![white, black], bars: ([0.0; 4], [1000.0; 2]) };
            let looks = [halves(75, 40, 0xffff_ffff, 0xffe8_e8e8), halves(75, 40, 0xff10_1010, 0xff20_1c18)];
            let (mut known, now) = (Known::default(), Instant::now());
            known.desks.insert("eDP-1".into(), desk.clone());
            let p = place(100, 100, 800, 800).on_cells();
            let there: Vec<_> = desk.windows.iter().map(|w| w.at).collect();
            let of = |known: &Known, there: &[[f32; 4]]| opens_with(&p, 1.0, &recipe.read(), &wall, known, Some(there));
            known.keep(1, 1, lamp(&looks[0]), now);
            assert!(of(&known, &there).is_none(), "nobody saw the black one");
            known.keep(2, 2, lamp(&looks[1]), now);
            assert!(of(&known, &there[..1]).is_none() && of(&known, &[there[0], there[1], [0.0, 0.0, 100.0, 100.0]]).is_none(), "one that went, one that came");
            assert!(of(&known, &[there[1], [200.5, 140.0, 600.0, 360.0]]).is_some());
            let first = of(&known, &there).unwrap();
            assert!(first.soon && first.veil.is_none() && first.covers([100, 100, 900, 900]));
            let mut pane = Pane::new(Ask { place: place(100, 100, 800, 800), scale: 1.0 });
            pane.read = true;
            let thumbs = looks.iter().zip(1..).map(|(p, gen)| Some(Arc::new(Thumb { gen, pixmap: p.clone() }))).collect();
            let sight = Sight { desk: &desk, thumbs, lamps: vec![known.lamp(1), known.lamp(2)], wall: Some(&wall), recipe: recipe.read() };
            let mut got = Vec::new();
            pane.turn(now, &sight, |b| got.push(b));
            let good = &got[0];
            assert!(!good.soon && (first.at, first.w, first.h) == (good.at, good.w, good.h));
            let px = |b: &Behind, x: usize, y: usize| b.deep[(y - 100) * b.w + x - 100];
            // Of a window one color is known, that is the one all of it has: what is in it comes later.
            // (Away from where the two of them and the wallpaper melt.)
            let all = |b: &Behind, top: usize| -> [i32; 3] {
                let of: Vec<_> = (top..top + 60).flat_map(|y| (400..600).map(move |x| (x, y))).map(|(x, y)| parts(px(b, x, y))).collect();
                std::array::from_fn(|i| of.iter().map(|p| p[i]).sum::<i32>() / of.len() as i32)
            };
            for top in [290, 650] {
                let (first, good) = (all(&first, top), all(good, top));
                assert!(first.iter().zip(good).all(|(a, b)| (a - b).abs() <= 14), "{light} {top}: {first:?} {good:?}");
            }
            for (x, y) in [(105, 105), (895, 895)] {
                assert!(apart(px(&first, x, y), px(good, x, y)) <= 14, "{light} {x} {y}: {:x} {:x}", px(&first, x, y), px(good, x, y));
            }
            assert!(apart(px(&first, 500, 320), px(&first, 500, 680)) > 15, "the white one and the black one");
        }
    }

    /// No picture stays: of each window one color, for ten minutes since it was last seen, and
    /// nothing of one that can't be looked at.
    #[test]
    fn of_a_window_only_a_color_stays_and_not_for_long() {
        let (mut known, now) = (Known::default(), Instant::now());
        let thumb = Arc::new(Thumb { gen: 1, pixmap: halves(100, 100, RED, BLUE) });
        let picture = Arc::downgrade(&thumb);
        known.keep(1, 1, lamp(&thumb.pixmap), now);
        drop(thumb);
        assert!(picture.upgrade().is_none());
        let of = |known: &Known| known.lamp(1).map(|l| l.color);
        let one = of(&known).unwrap();
        assert!(one != RED && one != BLUE, "all of it is one color: {one:x}");
        known.forget(now + KEEP - Duration::from_secs(1));
        assert_eq!(of(&known), Some(one));
        known.forget(now + KEEP);
        assert!(known.lamps.is_empty());
        assert_eq!(KEEP, Duration::from_secs(600));
        // One that is not shared from now on has none, also if it was seen before.
        known.keep(1, 1, lamp(&halves(100, 100, RED, BLUE)), now);
        known.desks.insert("eDP-1".into(), Desk { scale: 1.0, windows: vec![Win { open: false, ..win(1, [0.0, 0.0, 400.0, 400.0]) }], ..Desk::default() });
        assert_eq!(known.sheets("eDP-1", &[[0.0, 0.0, 400.0, 400.0]], 1.0, ROOM)[0].lamp, Lamp::plain(ROOM));
    }

    /// Two panes that meet over a window have the same there, and what hangs from a bar
    /// has the wallpaper of the bar.
    #[test]
    fn there_is_no_seam_where_two_of_them_meet() {
        for light in [false, true] {
            let recipe = Recipe { light, ..frosted() };
            let px: Vec<u32> = (0..800 * 800).map(|i| if (i / 800 / 40 + i % 800 / 40) % 2 == 0 { WALL } else { 0xff60_a0c0 }).collect();
            let wall = Behind::of(&px, (800, 800), (0, 0), 1.0, &recipe, None);
            let bars = ([0.0, 40.0, 0.0, 0.0], [800.0, 800.0]);
            let desk = Desk { scale: 1.0, windows: vec![win(1, [10.0, 48.0, 780.0, 740.0])], bars };
            let thumb = Arc::new(Thumb { gen: 1, pixmap: halves(195, 185, 0xffff_ffff, 0xffc0_c0c0) });
            let mut known = Known::default();
            known.keep(1, 1, lamp(&thumb.pixmap), Instant::now());
            let of = |p: Place| {
                let mut pane = Pane::new(Ask { place: p, scale: 1.0 });
                let mut got = None;
                let sight = Sight { desk: &desk, thumbs: vec![Some(thumb.clone())], lamps: vec![known.lamp(1)], wall: Some(&wall), recipe };
                pane.turn(Instant::now(), &sight, |b| got = Some(b));
                got.unwrap()
            };
            let at = |b: &Behind, x: i32, y: i32| b.deep[((y - b.at.1) * b.w as i32 + x - b.at.0) as usize];
            // Along the bar.
            let hung = of(place(200, 0, 400, 400));
            for x in (210..590).step_by(7) {
                assert!((36..40).all(|y| at(&hung, x, y) == at(&wall, x, y)), "{light} {x}");
                assert!(apart(at(&hung, x, 41), at(&wall, x, 39)) <= 5, "{light} {x}");
                assert!((41..399).all(|y| apart(at(&hung, x, y), at(&hung, x, y - 1)) <= 6), "{light} {x}: no line on the way");
            }
            // Side by side, one over more of the wallpaper than the other.
            let (a, b) = (of(place(0, 300, 420, 300)), of(place(380, 240, 300, 200)));
            for y in (330..420).step_by(5) {
                assert!(apart(at(&a, 400, y), at(&b, 400, y)) <= 6, "{light} {y}: {:x} {:x}", at(&a, 400, y), at(&b, 400, y));
            }
        }
    }

    #[test]
    fn a_new_picture_comes_in_little_by_little() {
        let mut r = Run::new(vec![win(1, [0.0, 0.0, 800.0, 800.0])]);
        r.until(70);
        assert_eq!(r.got.len(), 1, "it doesn't come: that there is a window");
        assert_eq!((r.got[0].1.at, r.got[0].1.w, r.got[0].1.h), ((200, 0), 400, 400));
        r.sees(0, 1, 0xffff_ffff);
        r.until(300);
        // Its picture, a moment later, in steps of 20 ms, and then nothing.
        let times: Vec<u128> = r.got.iter().map(|g| g.0).collect();
        assert_eq!(times, [60, 104, 124, 144, 164, 184, 204], "{times:?}");
        let light: Vec<i32> = (0..r.got.len()).map(|i| r.light(i)).collect();
        assert!(light.windows(2).all(|w| w[0] < w[1]), "{light:?}");
        assert!(light.windows(2).all(|w| (w[1] - w[0]) * 3 <= light[6] - light[0]), "no jump: {light:?}");
        // A picture each 10 ms (a video) is one each 100, from what is shown.
        let from = r.got.len();
        for i in 0..30 {
            r.sees(0, 2 + i, if i / 10 % 2 == 0 { 0xff00_0000 } else { 0xffff_ffff });
            r.until(310 + 10 * i);
        }
        let made = r.got.len() - from;
        assert!((12..=17).contains(&made), "{made} in 300 ms");
        let light: Vec<i32> = (from - 1..r.got.len()).map(|i| r.light(i)).collect();
        assert!(light.windows(2).all(|w| (w[1] - w[0]).abs() < 60), "{light:?}");
    }

    #[test]
    fn the_first_one_is_the_good_one_if_it_is_in_time() {
        let mut r = Run::new(vec![win(1, [0.0, 0.0, 800.0, 800.0]), win(2, [0.0, 0.0, 300.0, 800.0]), win(3, [700.0, 0.0, 100.0, 800.0])]);
        r.until(15);
        r.sees(0, 1, 0xffff_ffff);
        r.until(30);
        assert!(r.got.is_empty(), "one of the two is missing");
        r.sees(1, 2, 0xff00_0000);
        r.until(500);
        // At once, and that is all: the third one doesn't show there.
        assert_eq!(r.got.iter().map(|g| g.0).collect::<Vec<_>>(), [31]);
        assert_eq!([at(&r.pane.cells, 10, 50), at(&r.pane.cells, 60, 50)], [0xff00_0000, 0xffff_ffff]);
    }

    #[test]
    fn over_the_bare_wallpaper_there_is_nothing_to_do() {
        let mut r = Run::new(vec![win(1, [700.0, 0.0, 100.0, 800.0])]);
        r.until(300);
        assert!(r.got.is_empty(), "its picture is the good one");
        // A window opens under it: it comes in like any other picture.
        r.desk.windows.push(win(2, [0.0, 0.0, 800.0, 800.0]));
        r.thumbs.push(None);
        r.until(320);
        r.sees(1, 1, 0xffff_ffff);
        r.until(700);
        let light: Vec<i32> = (0..r.got.len()).map(|i| r.light(i)).collect();
        assert!(light.len() == 6 && light.windows(2).all(|w| w[0] < w[1]) && light[0] < light[5] - 20, "{light:?}");
    }

    #[test]
    fn a_window_that_goes_while_it_comes_in() {
        let mut r = Run::new(vec![win(1, [0.0, 0.0, 800.0, 800.0])]);
        r.sees(0, 1, 0xff00_0000);
        r.until(10);
        r.sees(0, 2, 0xffff_ffff);
        r.until(160);
        // It closes in the middle of the mix.
        (r.desk.windows, r.thumbs) = (Vec::new(), Vec::new());
        let light = |r: &Run| r.light(r.got.len() - 1);
        let before = light(&r);
        r.until(500);
        let all: Vec<i32> = (0..r.got.len()).map(|i| r.light(i)).collect();
        // It ends in the wallpaper as it is, and there is no jump on the way.
        let wall = shrunk(Some(&r.wall), &r.pane.place, 0);
        assert_eq!(r.pane.cells, wall);
        assert!(all.windows(2).all(|w| (w[1] - w[0]).abs() <= 70), "{before} {all:?}");
        let last = r.got.last().unwrap().0;
        assert!(last < 400, "{last}");
        r.until(900);
        assert_eq!(r.got.last().unwrap().0, last, "and nothing else is painted");
    }

    /// Another workspace: what was there goes into what comes, not first into
    /// windows without a picture.
    #[test]
    fn a_window_that_comes_waits_for_its_picture() {
        let mut r = Run::new(vec![win(1, [0.0, 0.0, 800.0, 800.0])]);
        r.sees(0, 1, 0xffff_ffff);
        r.until(300);
        let n = r.got.len();
        (r.desk.windows, r.thumbs) = (vec![win(2, [0.0, 0.0, 800.0, 800.0])], vec![None]);
        r.until(350);
        assert_eq!(r.got.len(), n);
        r.sees(0, 2, 0xff00_0000);
        r.until(700);
        let light: Vec<i32> = (n - 1..r.got.len()).map(|i| r.light(i)).collect();
        assert!(light.len() > 5 && light.windows(2).all(|w| w[0] > w[1]), "{light:?}");
        // One that has none in time, or never will, is shown as it is.
        let n = r.got.len();
        (r.desk.windows, r.thumbs) = (vec![win(3, [0.0, 0.0, 800.0, 800.0])], vec![None]);
        r.until(1200);
        assert!(r.got.len() > n && r.got[n].0 >= 820 && r.got[n].0 <= 845, "{:?}", r.got[n].0);
    }

    #[test]
    fn what_can_not_be_told_is_not_painted() {
        let mut r = Run::new(vec![win(1, [0.0, 0.0, 800.0, 800.0])]);
        r.sees(0, 1, 0xff80_8080);
        r.until(200);
        let n = r.got.len();
        // Another picture that is the same but for one pixel in ten thousand.
        let mut pm = halves(100, 100, 0xff80_8080, 0xff80_8080);
        pm.data_mut()[4 * 5050] = 0x90;
        r.thumbs[0] = Some(Arc::new(Thumb { gen: 2, pixmap: pm }));
        r.until(500);
        assert_eq!(r.got.len(), n);
        // Another wallpaper, or another place, is at once: `glass` mixes those.
        r.pane.ask.place.x = 240;
        r.pane.place = r.pane.ask.place.on_cells();
        r.until(501);
        assert_eq!((r.got.len(), r.got[n].1.at.0), (n + 1, 240));
    }

    /// Nothing that was seen outlives the pane.
    #[test]
    fn it_all_goes_with_the_pane() {
        let mut r = Run::new(vec![win(1, [0.0, 0.0, 800.0, 800.0])]);
        r.sees(0, 1, 0xffff_ffff);
        r.until(130);
        let left: Vec<_> = r.got.iter().map(|(_, b)| Arc::downgrade(b)).collect();
        let picture = Arc::downgrade(r.thumbs[0].as_ref().unwrap());
        drop(r);
        assert!(left.iter().all(|b| b.upgrade().is_none()) && picture.upgrade().is_none());
        // And no way out of the process: this file and the one that takes the
        // pictures write nothing.
        for source in [include_str!("behind.rs"), include_str!("hypr/vistas.rs")] {
            let own = source.split("#[cfg(test)]").next().unwrap();
            for word in ["fs::", "File", "save_png", "encode", "TcpStream"] {
                assert!(!own.contains(word), "{word}");
            }
        }
    }

    #[test]
    fn a_big_pane_is_made_less_often() {
        let ms = |w, h| (pace(&place(0, 0, w, h)).as_millis(), step(&place(0, 0, w, h)).as_millis());
        assert_eq!(ms(511, 511), (100, 20), "a menu");
        assert_eq!(ms(1600, 720), (192, 60), "a dashboard");
    }

    #[test]
    fn the_way_it_is_known() {
        assert_eq!(Way::of(true, true, true), Way::Pictures);
        assert_eq!(Way::of(true, false, true), Way::Blurred);
        assert_eq!(Way::of(true, false, false), Way::Unknown, "a rule can't: the box of a pane is a subsurface");
        assert_eq!(Way::of(false, true, true), Way::Blurred);
        assert_eq!(Way::of(false, false, false), Way::Unknown);
    }

    /// Where the compositor blurs what is behind nobody knows how light it is: the
    /// ink over it keeps the same promise as the pictures.
    #[test]
    fn over_the_compositors_blur_it_reads_the_same() {
        let blurred = |light: bool, sharp: bool| Behind::blurred(&Recipe { light, sharp, ..Recipe::default() }).veil.unwrap();
        let worst = |light: bool, sharp: bool| {
            let (v, behind) = (blurred(light, sharp), if light { 0.0 } else { 255.0 });
            let c = v.ink.map(|c| (f32::from(c) * v.body + behind * (1.0 - v.body)).round() as u32);
            glass::luminance(c[0] | c[1] << 8 | c[2] << 16 | 0xff00_0000)
        };
        assert!(worst(false, false) <= glass::LIMIT[0] * 1.02 && worst(true, false) >= glass::LIMIT[1] * 0.98);
        // What is said second, on the pane itself: `text2` of the dark one and of the light one.
        for (light, ink) in [(false, 0xffe5_d9d3), (true, 0xff4d_3b33)] {
            let c = glass::contrast(glass::luminance(ink), worst(light, false));
            assert!(c >= 4.5, "{light}: {c}");
        }
        // It is still glass, and with more contrast it hardly is.
        assert!((0.75..0.85).contains(&blurred(false, false).body) && (0.75..0.85).contains(&blurred(true, false).body));
        assert!(blurred(false, true).body > 0.93 && blurred(true, true).body > 0.93);
    }

    /// What a pane has in its first frames, painted: it is opaque where it has to
    /// be, on its sides too, and it says nothing of what is behind.
    #[test]
    fn the_first_moment_is_painted() {
        let b = Behind::plain(lit([1.0; 3], false), &Recipe { depth: 0.6, ..Recipe::default() }, None);
        let mut px = vec![0u32; 200 * 200];
        let slabs = [glass::Slab::new(40.0, 40.0, 120.0, 120.0, 20.0)];
        let shape = glass::Shape { slabs: &slabs, wall: None, joint: 0.0, hills: false };
        glass::paint(&b, &shape, &glass::Optics::of(11.0, 1.0, (0.0, 1.0)), &mut glass::Canvas { px: &mut px, stride: 200, at: (0, 0), clip: [0, 0, 200, 200] });
        for (x, y) in [(100, 100), (42, 100), (157, 100), (100, 42), (100, 157)] {
            assert_eq!(px[y * 200 + x] >> 24, 255, "{x} {y}");
        }
        assert!(glass::luminance(px[100 * 200 + 100]) <= glass::LIMIT[0] * 1.02);
        assert_eq!(px[0], 0);
    }

    #[test]
    fn the_events_that_matter() {
        assert!(matters(b"openwindow>>55d1,1,kitty,sh") && matters(b"fullscreen>>1") && matters(b"workspacev2>>2,2"));
        assert!(!matters(b"windowtitlev2>>55d1,a title") && !matters(b"activelayout>>x") && !matters(b""));
    }

    /// Against the Hyprland around it, by hand (`hypr/cliente.rs` says how), with
    /// windows on its screen: when each picture of what is behind a pane comes.
    #[test]
    #[ignore]
    fn behind_a_real_hyprland() {
        super::super::hypr::dock::init();
        PRETEND.store(true, Relaxed);
        init();
        std::thread::sleep(Duration::from_millis(300));
        let monitors: Vec<Value> = hyprland::query("monitors").unwrap();
        let (m, size) = (&monitors[0], |k: &str| monitors[0][k].as_u64().unwrap() as usize);
        let (output, scale, w, h) = (m["name"].as_str().unwrap().to_owned(), m["scale"].as_f64().unwrap() as f32, size("width"), size("height"));
        glass::put(&output, None, Some(Arc::new(Behind::of(&vec![WALL; w * h], (w, h), (0, 0), scale, &Recipe::default(), None))));
        let area: Vec<i32> = std::env::var("AREA").unwrap_or("500 0 2060 700".into()).split(' ').map(|v| v.parse().unwrap()).collect();
        let pane = glass::Want { output, window: "prueba".into(), area: Px { x0: area[0], y0: area[1], x1: area[2], y1: area[3] }, scale };
        let start = Instant::now();
        want(&pane, true);
        let asked = start.elapsed();
        std::thread::sleep(Duration::from_millis(std::env::var("MS").map_or(1500, |v| v.parse().unwrap())));
        let closing = Instant::now();
        want(&pane, false);
        eprintln!("it opened in {asked:?}, it closed in {:?}", closing.elapsed());
        std::thread::sleep(Duration::from_millis(300));
        let given = std::mem::take(&mut *lock(&GIVEN));
        let times: Vec<f32> = given.iter().map(|(t, _)| (t.duration_since(start).as_secs_f32() * 1e4).round() / 10.0).collect();
        eprintln!("{} pictures, at {times:?} ms", given.len());
        assert!(!asked_now() && given.last().unwrap().1.is_none(), "it left something");
        if let (Ok(dir), Some(b)) = (std::env::var("FOTOS"), given.iter().rev().find_map(|g| g.1.clone())) {
            for (name, px) in [("deep", &b.deep), ("clear", &b.clear)] {
                let bytes = px.iter().flat_map(|p| p.to_le_bytes()).collect();
                Pixmap::from_vec(bytes, tiny_skia::IntSize::from_wh(b.w as u32, b.h as u32).unwrap()).unwrap().save_png(format!("{dir}/detras-{name}.png")).unwrap();
            }
        }
    }
    fn asked_now() -> bool {
        let a = asked();
        a.running || !a.panes.is_empty()
    }

    /// What the worker spends on a dashboard, by hand: it is not a frame's.
    #[test]
    #[ignore]
    fn what_it_costs() {
        let p = place(500, 0, 1600, 700).on_cells();
        let wall = Behind::of(&vec![WALL; 2560 * 1600], (2560, 1600), (0, 0), 1.25, &Recipe::default(), None);
        let page = halves(500, 311, 0xffff_ffff, 0xff20_2020);
        let (a, b) = (win(1, [18.0, 18.0, 996.0, 1244.0]), win(2, [1034.0, 18.0, 996.0, 1244.0]));
        let time = |name: &str, f: &mut dyn FnMut()| {
            let mut all: Vec<f64> = (0..21).map(|_| { let t = Instant::now(); f(); t.elapsed().as_secs_f64() * 1e3 }).collect();
            all.sort_by(f64::total_cmp);
            eprintln!("{name}: {:.2} ms (worst {:.2})", all[10], all[20]);
        };
        let r = Recipe::default();
        let base = shrunk(Some(&wall), &p, 0);
        time("the wallpaper's cells", &mut || drop(shrunk(Some(&wall), &p, 0)));
        time("the windows over it", &mut || drop(compose(&base, &p, 1.25, &[(&a, Seen::Picture(&page)), (&b, Seen::Picture(&page))], ROOM)));
        time("one that can't be seen", &mut || drop(compose(&base, &p, 1.25, &[(&a, Seen::Picture(&page)), (&b, Seen::Flat)], ROOM)));
        let cells = compose(&base, &p, 1.25, &[(&a, Seen::Picture(&page)), (&b, Seen::Picture(&page))], ROOM);
        time("alike", &mut || assert!(!alike(&base, &cells)));
        let of = |c: &Small| Behind::of_cells(&c.px, (c.w, c.h), (p.x, p.y), 1.25, &r, None, None);
        time("its glass", &mut || drop(of(&cells)));
        let (x, y) = (of(&base), of(&cells));
        time("a step of the mix", &mut || drop(Behind::mixed(&x, &y, 0.4)));
        time("the light of the room, on the UI's thread", &mut || drop(room(&p.output, &r)));
    }
}
