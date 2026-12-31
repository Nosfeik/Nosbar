//! How a new wallpaper comes in (`wallpaper.transition`), to choose it: each
//! one drawn small on two of the user's own pictures. Still, it is halfway;
//! under the pointer, or just chosen, it plays.
//!
//! GNOME's extension does the real one with a shader, in
//! `gnome/nosbar@nosfeik/modulos/fondo.js`, and `services/hypr/fondo` with the
//! same one where the bar draws the background. The formulas here are the
//! same: what changes in one changes in the others.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tiny_skia::{Pixmap, PremultipliedColorU8};

use super::notch::{kit as k, wallpapers as wall};
use super::settings_look as look;
use super::{Msg, State};
use crate::settings::{self as cfg, tr, Settings, Val};
use crate::ui::transition::{self, Motion};
use crate::ui::{self, tween, Align, Edges, Element, KeyPress, Nav, Radius};

pub const KIND: &str = "wallpaper.transition";
pub const TIME: &str = "wallpaper.transition_ms";
pub const SIDE: &str = "wallpaper.transition_side";
pub const FROM: &str = "wallpaper.transition_from";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Fade,
    Wipe,
    Wave,
    Circle,
    Slide,
    Blinds,
    Pixels,
    Dissolve,
    Zoom,
    Random,
    None,
}

/// Every one, as in `settings::WALL_TRANSITIONS`, with its name.
const KINDS: [(Kind, &str, &str, &str); 11] = [
    (Kind::Fade, "fade", "Fundido", "Fade"),
    (Kind::Wipe, "wipe", "Cortina", "Wipe"),
    (Kind::Wave, "wave", "Ola", "Wave"),
    (Kind::Circle, "circle", "Círculo", "Circle"),
    (Kind::Slide, "slide", "Deslizar", "Slide"),
    (Kind::Blinds, "blinds", "Persianas", "Blinds"),
    (Kind::Pixels, "pixels", "Pixeles", "Pixels"),
    (Kind::Dissolve, "dissolve", "Disolver", "Dissolve"),
    (Kind::Zoom, "zoom", "Zoom", "Zoom"),
    (Kind::Random, "random", "Al azar", "Random"),
    (Kind::None, "none", "Ninguna", "None"),
];
/// The ones `Random` goes through.
const PLAIN: usize = 9;

fn chosen(s: &Settings) -> usize {
    let now = s.s(KIND);
    KINDS.iter().position(|c| c.1 == now).unwrap_or(0)
}

/// It goes to one side (`SIDE`).
pub fn has_side(s: &Settings) -> bool {
    matches!(KINDS[chosen(s)].0, Kind::Wipe | Kind::Wave | Kind::Slide | Kind::Blinds)
}

/// It comes from a point (`FROM`).
pub fn has_from(s: &Settings) -> bool {
    KINDS[chosen(s)].0 == Kind::Circle
}

pub fn has_time(s: &Settings) -> bool {
    KINDS[chosen(s)].0 != Kind::None
}

// ---------------------------------------------------------------- the formulas

type Rgb = [f32; 3];
type Point = (f32, f32);

/// The monitor each one is drawn for, as wide as this: what is measured in
/// pixels has to be seen this small.
const MONITOR: f32 = 960.0;
/// What the one by chance has over its picture.
const DISC: f32 = 44.0;

struct Picture {
    w: usize,
    h: usize,
    px: Vec<Rgb>,
}

impl Picture {
    /// The color at `uv` (0 to 1), its edges going on outside.
    fn at(&self, (u, v): Point) -> Rgb {
        let place = |t: f32, n: usize| {
            let t = (t * n as f32 - 0.5).clamp(0.0, (n - 1) as f32);
            let i = t as usize;
            (i, (i + 1).min(n - 1), t - i as f32)
        };
        let ((x0, x1, fx), (y0, y1, fy)) = (place(u, self.w), place(v, self.h));
        let row = |y: usize| lerp(self.px[y * self.w + x0], self.px[y * self.w + x1], fx);
        lerp(row(y0), row(y1), fy)
    }
}

/// One moment of a change.
struct Scene<'a> {
    old: &'a Picture,
    new: &'a Picture,
    /// How far it is, with its curve.
    p: f32,
    seed: f32,
    /// The monitor, in its pixels, and how many of them one here is.
    size: Point,
    grain: f32,
    dir: Point,
    centre: Point,
}

fn lerp(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn fract(v: f32) -> f32 {
    v - v.floor()
}

fn curve(kind: Kind, t: f32) -> f32 {
    match kind {
        Kind::Fade | Kind::Dissolve => (1.0 - (std::f32::consts::PI * t).cos()) / 2.0,
        Kind::Pixels => t,
        _ if t < 0.5 => 4.0 * t.powi(3),
        _ => 1.0 - (2.0 - 2.0 * t).powi(3) / 2.0,
    }
}

impl Scene<'_> {
    /// How far along the direction a point is: 0 where it comes in.
    fn along(&self, (u, v): Point) -> f32 {
        (u - 0.5) * self.dir.0 + (v - 0.5) * self.dir.1 + 0.5
    }

    fn past(&self, t: f32, edge: f32) -> f32 {
        smooth((self.p * (1.0 + edge) - t) / edge)
    }

    fn chance(&self, (x, y): Point) -> f32 {
        let q = [x, y, x].map(|c| fract(c * 0.1031 + self.seed));
        let d = q[0] * (q[1] + 33.33) + q[1] * (q[2] + 33.33) + q[2] * (q[0] + 33.33);
        let q = q.map(|c| c + d);
        fract((q[0] + q[1]) * q[2])
    }

    fn noise(&self, (x, y): Point) -> f32 {
        let (i, j, fx, fy) = (x.floor(), y.floor(), smooth(fract(x)), smooth(fract(y)));
        let row = |j: f32| {
            let (a, b) = (self.chance((i, j)), self.chance((i + 1.0, j)));
            a + (b - a) * fx
        };
        let (a, b) = (row(j), row(j + 1.0));
        a + (b - a) * fy
    }

    fn mix(&self, uv: Point, t: f32) -> Rgb {
        match t {
            t if t <= 0.0 => self.old.at(uv),
            t if t >= 1.0 => self.new.at(uv),
            t => lerp(self.old.at(uv), self.new.at(uv), t),
        }
    }

    fn color(&self, kind: Kind, uv: Point) -> Rgb {
        let (p, (w, h)) = (self.p, self.size);
        let at = (uv.0 * w, uv.1 * h);
        match kind {
            Kind::Fade => self.mix(uv, p),
            Kind::Wipe => self.mix(uv, self.past(self.along(uv), 0.16)),
            Kind::Wave => {
                let b = (uv.1 - 0.5) * self.dir.0 - (uv.0 - 0.5) * self.dir.1;
                let a = self.along(uv) + 0.05 * (b * 8.0 + p * 6.0).sin() + 0.012 * (b * 19.0 - p * 9.0).sin();
                self.mix(uv, self.past(0.062 + a * (0.938 - 0.062), 0.05))
            }
            Kind::Circle => {
                let c = self.centre;
                let far = c.0.abs().max((c.0 - w).abs()).hypot(c.1.abs().max((c.1 - h).abs()));
                self.mix(uv, self.past((at.0 - c.0).hypot(at.1 - c.1) / far, 0.09))
            }
            Kind::Slide => {
                let (a, long) = (self.along(uv), (w * self.dir.0 + h * self.dir.1).abs());
                let moved = |by: f32| (uv.0 + self.dir.0 * by, uv.1 + self.dir.1 * by);
                let edge = (p * (long / self.grain + 1.0) - a * long / self.grain).clamp(0.0, 1.0);
                let behind = || {
                    let shade = 0.45 * (-(a - p).max(0.0) * long / 90.0).exp() * ((1.0 - p) * 8.0).min(1.0) * (p * 8.0).min(1.0);
                    self.old.at(moved(-p * 0.3)).map(|c| c * (1.0 - shade))
                };
                let new = || self.new.at(moved(1.0 - p));
                match edge {
                    0.0 => behind(),
                    1.0 => new(),
                    e => lerp(behind(), new(), e),
                }
            }
            Kind::Blinds => {
                let a = self.along(uv).clamp(0.0, 0.9999) * 12.0;
                let q = (p * 1.7 - 0.7 * a.floor() / 11.0).clamp(0.0, 1.0);
                self.mix(uv, smooth((q * 1.3 - fract(a)) / 0.3))
            }
            Kind::Pixels => {
                let span = |a: f32, b: f32| smooth((p - a) / (b - a));
                let level = 6.0 * span(0.0, 0.42) * (1.0 - span(0.58, 1.0));
                let cell = |side: f32| ((at.0 - self.centre.0) / side).floor() * side + self.centre.0;
                let cell = |side: f32| (cell(side), ((at.1 - self.centre.1) / side).floor() * side + self.centre.1);
                let turn = (((at.0 - self.centre.0) / 64.0).floor(), ((at.1 - self.centre.1) / 64.0).floor());
                let from = if p > 0.34 + 0.32 * self.chance(turn) { self.new } else { self.old };
                let block = |side: f32| {
                    if side < 1.5 {
                        return from.at(uv);
                    }
                    let (x, y) = cell(side);
                    let sum = [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)]
                        .map(|(i, j)| from.at(((x + side * i) / w, (y + side * j) / h)));
                    std::array::from_fn(|c| sum.iter().map(|s| s[c]).sum::<f32>() * 0.25)
                };
                let side = level.floor().exp2();
                lerp(block(side), block(side * 2.0), fract(level))
            }
            Kind::Dissolve => {
                let x = (uv.0 * w / h * 2.6, uv.1 * 2.6);
                let n = |by: f32, off: f32| self.noise((x.0 * by + off, x.1 * by + off));
                let n = 0.55 * n(1.0, 0.0) + 0.27 * n(2.1, 7.0) + 0.18 * n(4.3, 19.0);
                self.mix(uv, self.past(((n - 0.2) / 0.6).clamp(0.0, 1.0), 0.3))
            }
            Kind::Zoom => {
                let far = |scale: f32| {
                    let fold = |t: f32| 1.0 - (1.0 - (0.5 + (t - 0.5) / scale).abs()).abs();
                    (fold(uv.0), fold(uv.1))
                };
                let (m, sweep) = (smooth((p - 0.2) / 0.55), 0.14 * p * (1.0 - p));
                let jitter = self.chance((at.0 / self.grain, at.1 / self.grain)) - 0.5;
                let sum = |from: &Picture, scale: f32| {
                    let mut s = [0.0; 3];
                    for i in 0..6 {
                        let c = from.at(far(scale * (1.0 + sweep * ((i as f32 + jitter) / 2.5 - 1.0))));
                        s = std::array::from_fn(|j| s[j] + c[j] / 6.0);
                    }
                    s
                };
                match m {
                    0.0 => sum(self.old, 1.0 + 0.5 * p),
                    1.0 => sum(self.new, 0.75 + 0.25 * p),
                    m => lerp(sum(self.old, 1.0 + 0.5 * p), sum(self.new, 0.75 + 0.25 * p), m),
                }
            }
            Kind::Random | Kind::None => self.mix(uv, p.round()),
        }
    }
}

// ---------------------------------------------------------------- the pictures

/// The wallpaper in use and another one, from their thumbnails.
#[derive(Default)]
struct Pictures {
    of: Option<[PathBuf; 2]>,
    /// As they were read, and at each size asked for.
    whole: Option<Arc<[image::RgbImage; 2]>>,
    sized: Vec<((u32, u32), Arc<[Picture; 2]>)>,
    /// What each cell shows while it is still, the last ones asked for; None:
    /// a thread is drawing them.
    stills: Vec<(Look, Option<Arc<Vec<Pixmap>>>)>,
    /// Goes up with every pair, and with every set of `stills` drawn.
    turn: u64,
    drawn: u64,
}

/// The cells of a window: how big they are and round, and what changes them.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    size: (u32, u32),
    corner: f32,
    side: Point,
    pointer: bool,
}

static PICTURES: Mutex<Pictures> = Mutex::new(Pictures { of: None, whole: None, sized: Vec::new(), stills: Vec::new(), turn: 0, drawn: 0 });
static SEQ: AtomicU64 = AtomicU64::new(0);

fn pictures() -> MutexGuard<'static, Pictures> {
    PICTURES.lock().unwrap_or_else(|e| e.into_inner())
}

/// The thumbnails to use: another one of another color, if there is.
fn pair(st: &State) -> Option<[PathBuf; 2]> {
    let rows = st.topic("wallpapers")["rows"].as_array()?;
    let all: Vec<_> = rows.iter().filter_map(|r| r.as_array()).flatten().filter(|i| i["thumb"].as_str().is_some_and(|t| !t.is_empty())).collect();
    let at = all.iter().position(|i| i["active"] == true).unwrap_or(0);
    let after = || all.iter().cycle().skip(at + 1).take(all.len().saturating_sub(1));
    let next = after().find(|i| i["color"] != all[at]["color"]).or_else(|| after().next())?;
    Some([all[at], next].map(|i| i["thumb"].as_str().unwrap_or("").into()))
}

/// Read the thumbnails of `want` if they are not the ones there are. The old
/// ones stay until then.
fn ask(want: Option<[PathBuf; 2]>) {
    let mut now = pictures();
    if now.of == want && (now.whole.is_some() || want.is_some()) {
        return;
    }
    now.of = want.clone();
    let Some(want) = want else {
        // An empty folder, or not read yet.
        now.put([SKY, DUSK].map(gradient));
        return;
    };
    drop(now);
    let read = move || {
        let open = |p: &Path| crate::services::wallpaper::open(p).map(|i| i.to_rgb8());
        let read = open(&want[0]).and_then(|a| Ok([a, open(&want[1])?]));
        let mut now = pictures();
        // Another pair since.
        if now.of.as_ref() == Some(&want) {
            now.put(read.unwrap_or_else(|_| [SKY, DUSK].map(gradient)));
            drop(now);
            crate::bus::publish("wall_tiles", &serde_json::json!({"seq": SEQ.fetch_add(1, Ordering::Relaxed)}));
        }
    };
    let _ = std::thread::Builder::new().name("tiles".into()).spawn(read);
}

const SKY: [[f32; 3]; 2] = [[38.0, 66.0, 116.0], [150.0, 190.0, 224.0]];
const DUSK: [[f32; 3]; 2] = [[92.0, 48.0, 104.0], [246.0, 170.0, 104.0]];

fn gradient([top, bottom]: [Rgb; 2]) -> image::RgbImage {
    image::RgbImage::from_fn(64, 36, |_, y| image::Rgb(lerp(top, bottom, y as f32 / 35.0).map(|c| c as u8)))
}

impl Pictures {
    fn put(&mut self, whole: [image::RgbImage; 2]) {
        self.whole = Some(Arc::new(whole));
        self.sized.clear();
        self.stills.clear();
        self.turn += 1;
    }

    /// At that size, if they were before.
    fn at(&self, w: u32, h: u32) -> Option<Arc<[Picture; 2]>> {
        self.sized.iter().find(|s| s.0 == (w, h)).map(|s| s.1.clone())
    }
}

/// The two pictures at that size. (Nobody waits for them to be made.)
fn sized(w: u32, h: u32) -> Option<Arc<[Picture; 2]>> {
    let now = pictures();
    if let Some(pics) = now.at(w, h) {
        return Some(pics);
    }
    let (whole, turn) = (now.whole.clone()?, now.turn);
    drop(now);
    let size = |i: &image::RgbImage| {
        let i = image::DynamicImage::ImageRgb8(i.clone()).resize_to_fill(w, h, image::imageops::FilterType::Triangle);
        let px = i.to_rgb8().pixels().map(|p| p.0.map(f32::from)).collect();
        Picture { w: w as usize, h: h as usize, px }
    };
    let pics = Arc::new([size(&whole[0]), size(&whole[1])]);
    let mut now = pictures();
    if now.turn == turn && now.at(w, h).is_none() {
        // Two windows at most, and a size of before.
        if now.sized.len() > 2 {
            now.sized.remove(0);
        }
        now.sized.push(((w, h), pics.clone()));
    }
    Some(pics)
}

/// The still picture of the cell `i`. The first time all of them are drawn, by
/// a thread: they are a dozen, pixel by pixel. Until then, what it showed when
/// it went another way, if it did.
fn still(i: usize, look: Look) -> Option<Pixmap> {
    let mut now = pictures();
    let was = |now: &Pictures| {
        let same = |s: &&(Look, Option<Arc<Vec<Pixmap>>>)| s.1.is_some() && (s.0.size, s.0.corner) == (look.size, look.corner);
        now.stills.iter().rev().find(same).and_then(|s| s.1.as_ref()?.get(i).cloned())
    };
    if let Some((_, all)) = now.stills.iter().find(|s| s.0 == look) {
        return all.as_ref().map_or_else(|| was(&now), |all| all.get(i).cloned());
    }
    let before = was(&now);
    // Two windows at most, and one that is being chosen.
    if now.stills.len() > 2 {
        now.stills.remove(0);
    }
    now.stills.push((look, None));
    let turn = now.turn;
    drop(now);
    let make = move || {
        let ((w, h), Look { corner, side, pointer, .. }) = (look.size, look);
        let pics = sized(w, h);
        let one = |kind| rounded(&frame(pics.as_ref()?, kind, STILL, side, pointer), w, h, corner);
        let all: Option<Vec<Pixmap>> = KINDS.iter().map(|k| one(k.0)).collect();
        let mut now = pictures();
        // Of another pair since: it was asked for again.
        if now.turn == turn {
            if let (Some(s), Some(all)) = (now.stills.iter_mut().find(|s| s.0 == look), all) {
                s.1 = Some(Arc::new(all));
                now.drawn += 1;
            }
        }
    };
    if cfg!(test) {
        make();
        return still(i, look);
    }
    let draw = move || {
        make();
        crate::bus::publish("wall_tiles", &serde_json::json!({"seq": SEQ.fetch_add(1, Ordering::Relaxed)}));
    };
    let _ = std::thread::Builder::new().name("tiles".into()).spawn(draw);
    before
}

// ---------------------------------------------------------------- playing

/// Between one change and the next.
const HOLD: Duration = Duration::from_millis(500);
/// Back to still.
const BACK: Duration = Duration::from_millis(200);
/// The pictures change this often at most.
const STEP: Duration = Duration::from_millis(8);

#[derive(Clone, Copy)]
struct Play {
    since: Instant,
    /// It started at the beginning, not where it was still.
    whole: bool,
    /// When it stops, if nothing keeps it going.
    until: Option<Instant>,
}

/// What a cell shows: how far each change is, `times` after the first one.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Moment {
    times: u32,
    t: f32,
}
const STILL: Moment = Moment { times: 0, t: 0.5 };

impl Play {
    fn at(&self, kind: Kind, time: Duration, now: Instant) -> Moment {
        let time = if kind == Kind::None { Duration::ZERO } else { time };
        let head = if self.whole { Duration::ZERO } else { time / 2 };
        let gone = now.saturating_duration_since(self.since) + head;
        let gone = Duration::from_millis((gone.as_millis() / STEP.as_millis() * STEP.as_millis()) as u64);
        let round = time + HOLD;
        let times = (gone.as_nanos() / round.as_nanos()) as u32;
        let t = if time.is_zero() { 1.0 } else { (gone - round * times).as_secs_f32() / time.as_secs_f32() };
        Moment { times, t: t.min(1.0) }
    }

    /// It has been still this long, 0 to 1 while it goes back.
    fn back(&self, now: Instant) -> f32 {
        self.until.map_or(0.0, |u| (now.saturating_duration_since(u).as_secs_f32() / BACK.as_secs_f32()).min(1.0))
    }
}

/// The choice as a window showed it last.
type Choice = (usize, i64, String, String);

#[derive(Default)]
struct Plays {
    plays: HashMap<(&'static str, usize), Play>,
    last: HashMap<&'static str, Choice>,
}

thread_local! {
    static PLAYS: RefCell<Plays> = RefCell::default();
}

/// Some cell of `window` moves.
pub fn playing(window: &str) -> bool {
    let now = transition::now();
    PLAYS.with_borrow_mut(|p| {
        p.plays.retain(|_, play| play.back(now) < 1.0);
        p.plays.keys().any(|k| k.0 == window)
    })
}

/// The cell under the pointer plays, and the one just chosen does once.
fn follow(window: &'static str, over: Option<usize>, now: Choice) {
    let clock = transition::now();
    let time = Duration::from_millis(now.1.max(0) as u64);
    PLAYS.with_borrow_mut(|p| {
        let last = p.last.insert(window, now.clone());
        if transition::motion() != Motion::Full {
            p.plays.clear();
            return;
        }
        for ((w, i), play) in &mut p.plays {
            if *w == window && over != Some(*i) && play.until.is_none() {
                play.until = Some(clock);
            }
        }
        if let Some(i) = over {
            let play = p.plays.entry((window, i)).or_insert(Play { since: clock, whole: false, until: None });
            // Only going back: from the start again.
            if play.until.is_some_and(|u| u <= clock) {
                *play = Play { since: clock, whole: false, until: None };
            }
            play.until = None;
        }
        let Some(last) = last.filter(|l| *l != now) else { return };
        let key = (window, now.0);
        // Its time alone, dragged: the one playing takes it.
        let only_time = (last.0, &last.2, &last.3) == (now.0, &now.2, &now.3);
        if only_time && p.plays.contains_key(&key) {
            return;
        }
        let until = (over != Some(now.0)).then(|| clock + time + HOLD);
        p.plays.insert(key, Play { since: clock, whole: true, until });
    });
}

// ---------------------------------------------------------------- view

/// In a line, where there is the usual width.
pub const COLUMNS: usize = 4;
const RATIO: f32 = 10.0 / 16.0;

fn choice(s: &Settings) -> Choice {
    (chosen(s), s.get(TIME).as_int().unwrap_or(0), s.s(SIDE), s.s(FROM))
}

/// The arrows choose, as the cells are laid out.
pub fn key(s: &Settings, key: &KeyPress, columns: usize) -> Option<Msg> {
    let on = chosen(s);
    let to = match key {
        KeyPress::Left | KeyPress::BackTab => on.checked_sub(1),
        KeyPress::Right | KeyPress::Tab => Some(on + 1),
        KeyPress::Up => on.checked_sub(columns),
        KeyPress::Down => Some(on + columns),
        _ => return None,
    };
    let to = to.filter(|i| *i < KINDS.len()).unwrap_or(on);
    Some(Msg::Setting(KIND, Val::Str(KINDS[to].1.into())))
}

/// Every one of them, in lines of `columns`, `room` wide. `over`: the `State::ui`
/// key with the one under the pointer (from 1).
pub fn picker(st: &State, s: &Settings, window: &'static str, over: &'static str, room: f32, columns: usize) -> Element<Msg> {
    let width = ((room - (columns - 1) as f32 * k::GAP) / columns as f32).floor();
    lines(st, s, window, over, (columns, k::GAP), |i, now, hovered| cell(window, over, i, now, hovered, width))
}

fn lines(
    st: &State,
    s: &Settings,
    window: &'static str,
    over: &'static str,
    (columns, gap): (usize, f32),
    cell: impl Fn(usize, &Choice, bool) -> Element<Msg>,
) -> Element<Msg> {
    ask(pair(st));
    let now = choice(s);
    let on = now.0;
    let hovered = usize::try_from(st.ui(over) - 1).ok();
    follow(window, hovered, now.clone());
    let cells: Vec<_> = (0..KINDS.len()).map(|i| cell(i, &now, hovered == Some(i))).collect();
    let mut cells = cells.into_iter().peekable();
    let mut rows = Vec::new();
    while cells.peek().is_some() {
        rows.push(ui::row(cells.by_ref().take(columns).collect()).spacing(gap));
    }
    ui::column(rows).spacing(gap).nav(Nav::Grid(cell_key(window, on).into()))
}

/// How many there are.
pub const COUNT: usize = KINDS.len();

/// How `tiles` lays them out.
#[derive(Clone, Copy)]
pub struct Tiles {
    pub columns: usize,
    pub gap: f32,
    /// Of each one.
    pub size: (f32, f32),
    pub corner: f32,
}

/// `picker` as the dashboard's wallpapers are: a ghost on the one in use, and
/// the name of the one under the pointer. `named`: of the one in use too,
/// which the keyboard is choosing.
pub fn tiles(st: &State, s: &Settings, window: &'static str, over: &'static str, named: bool, look: Tiles) -> Element<Msg> {
    let Tiles { columns, gap, size: (width, tall), corner } = look;
    lines(st, s, window, over, (columns, gap), |i, now, hovered| {
        let (kind, value, es, en) = KINDS[i];
        let on = now.0 == i;
        let lit = |what: &str, on: bool| k::lit(&format!("{window}/entrance/{what}/{value}"), on);
        let mut layers = vec![preview(window, i, now, width, corner).halign(Align::Fill).valign(Align::Fill), wall::edge(corner)];
        if kind == Kind::Random {
            layers.push(k::glyph(k::ic::WALLPAPER_RANDOM, 22.0).with(|s| {
                (s.width, s.height) = (Some(DISC), Some(DISC));
                s.radius = Radius::all(DISC / 2.0);
                s.background = Some(k::bg().alpha(0.85));
            }));
        }
        layers.extend(wall::ghost(30.0, lit("on", on)));
        layers.extend(wall::name_tag(tr(es, en), width, lit("over", hovered || named && on)));
        ui::overlay(layers)
            .with(|s| {
                (s.width, s.height) = (Some(width), Some(tall));
                s.radius = Radius::all(corner);
                s.background = Some(k::common());
            })
            .on_hover(move |on| Msg::SetUi(over, if on { i as i64 + 1 } else { 0 }))
            .on_click(Msg::Setting(KIND, Val::Str(value.into())))
            .key(cell_key(window, i))
            .nav(Nav::Picture)
    })
}

fn cell_key(window: &str, i: usize) -> String {
    format!("{window}/entrance/{}", KINDS[i].1)
}

fn cell(window: &'static str, over: &'static str, i: usize, now: &Choice, hovered: bool, width: f32) -> Element<Msg> {
    let (kind, value, es, en) = KINDS[i];
    let on = now.0 == i;
    let lit = k::lit(&format!("{window}/entrance/on/{value}"), on);
    // Inside the ring of the one in use.
    let width = width - 2.0 * (RING + ROOM);
    let mut layers = vec![preview(window, i, now, width, CORNER).halign(Align::Fill).valign(Align::Fill)];
    let tag = |e: Element<Msg>| {
        e.with(|s| {
            s.radius = Radius::all(8.0);
            s.background = Some(k::accent().mix(k::bg().alpha(0.85), lit));
            k::inked(s, k::text(), lit);
        })
    };
    if kind == Kind::Random {
        layers.push(tag(ui::row(vec![k::glyph(k::ic::WALLPAPER_RANDOM, 18.0).expand(true)])).halign(Align::Center).valign(Align::Center).with(|s| {
            s.width = Some(32.0);
            s.height = Some(32.0);
            s.radius = Radius::all(16.0);
        }));
    }
    layers.push(tag(ui::row(vec![k::label(tr(es, en), k::SMALL, ui::FontWeight::Bold)])).halign(Align::Start).valign(Align::End).with(|s| {
        s.margin = Edges::all(6.0);
        s.padding = Edges::vh(3.0, 8.0);
    }));
    let picture = ui::overlay(layers).with(|s| {
        s.width = Some(width);
        s.height = Some((width * RATIO).round());
        s.radius = Radius::all(CORNER);
        s.background = Some(k::common());
    });
    ui::row(vec![picture])
        .with(|s| {
            s.padding = Edges::all(ROOM);
            s.radius = Radius::all(CORNER + ROOM);
            s.border_width = RING;
            s.border_color = Some(match (lit > 0.0, hovered) {
                (true, _) => k::accent().alpha(lit),
                (_, true) => k::text().alpha(0.4),
                _ => ui::Color::TRANSPARENT,
            });
        })
        .on_hover(move |on| Msg::SetUi(over, if on { i as i64 + 1 } else { 0 }))
        .on_click(Msg::Setting(KIND, Val::Str(value.into())))
        .key(cell_key(window, i))
        .nav(Nav::Picture)
}

const CORNER: f32 = 10.0;
/// Around the one in use, and its distance to the picture.
const RING: f32 = 2.0;
const ROOM: f32 = 3.0;

/// The picture of a cell `width` wide, at this moment.
fn preview(window: &'static str, i: usize, now: &Choice, width: f32, corner: f32) -> Element<Msg> {
    let (kind, time) = (KINDS[i].0, Duration::from_millis(now.1.max(1) as u64));
    let clock = transition::now();
    let play = PLAYS.with_borrow(|p| p.plays.get(&(window, i)).copied());
    let (side, from) = (side_of(&now.2), now.3 == "pointer");
    // It goes back from the last thing it showed.
    let back = play.map_or(1.0, |p| (p.back(clock) * 25.0).ceil() / 25.0);
    let moving = play.map(|p| p.at(kind, time, p.until.map_or(clock, |u| u.min(clock))));
    let turn = {
        let p = pictures();
        (p.turn, p.whole.is_some(), p.drawn)
    };
    let shown = tween::value(&format!("{window}/entrance/ready"), f32::from(u8::from(turn.1)), k::MS);

    let mut h = std::hash::DefaultHasher::new();
    let moment = moving.map(|m| (m.times, m.t.to_bits()));
    (turn, kind, moment, back.to_bits(), &now.2, from).hash(&mut h);
    let draw = move |w: u32, h: u32| {
        let corner = corner * w as f32 / width;
        let Some(m) = moving else {
            return still(i, Look { size: (w, h), corner, side, pointer: from });
        };
        let pics = sized(w, h)?;
        let mut px = frame(&pics, kind, m, side, from);
        if back > 0.0 {
            px.iter_mut().zip(frame(&pics, kind, STILL, side, from)).for_each(|(a, b)| *a = lerp(*a, b, back));
        }
        rounded(&px, w, h, corner)
    };
    ui::canvas(h.finish(), draw).with(|s| s.opacity = shown.max(0.01))
}

fn side_of(name: &str) -> Point {
    match name {
        "left" => (-1.0, 0.0),
        "down" => (0.0, 1.0),
        "up" => (0.0, -1.0),
        _ => (1.0, 0.0),
    }
}

/// A moment of `kind`, every pixel of it.
fn frame(pics: &[Picture; 2], kind: Kind, m: Moment, side: Point, pointer: bool) -> Vec<Rgb> {
    let (mut kind, mut side) = (kind, side);
    if kind == Kind::Random && m != STILL {
        kind = KINDS[(m.times as usize * 4 + 3) % PLAIN].0;
        side = [(1.0, 0.0), (0.0, -1.0), (-1.0, 0.0), (0.0, 1.0)][m.times as usize % 4];
    }
    let [old, new] = if m.times % 2 == 0 { [&pics[0], &pics[1]] } else { [&pics[1], &pics[0]] };
    let (w, h) = (old.w, old.h);
    let p = match kind {
        // Still, they are the wallpaper.
        Kind::Random | Kind::None if m == STILL => 0.0,
        _ => curve(kind, m.t),
    };
    let size = (MONITOR, MONITOR * h as f32 / w as f32);
    let centre = if pointer && kind == Kind::Circle { (0.3 * size.0, 0.62 * size.1) } else { (size.0 / 2.0, size.1 / 2.0) };
    let scene = Scene { old, new, p, seed: 0.37 + 0.11 * m.times as f32, size, grain: MONITOR / w as f32, dir: side, centre };
    let at = |x: usize, y: usize| ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
    (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).map(|(x, y)| scene.color(kind, at(x, y))).collect()
}

fn rounded(px: &[Rgb], w: u32, h: u32, r: f32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w, h)?;
    let (fw, fh) = (w as f32, h as f32);
    for (i, (to, c)) in pm.pixels_mut().iter_mut().zip(px).enumerate() {
        let (x, y) = ((i as u32 % w) as f32 + 0.5, (i as u32 / w) as f32 + 0.5);
        // How far into the corner's square the pixel is.
        let (dx, dy) = ((r - x.min(fw - x)).max(0.0), (r - y.min(fh - y)).max(0.0));
        let a = (r - dx.hypot(dy) + 0.5).clamp(0.0, 1.0);
        let c = c.map(|c| (c * a + 0.5) as u8);
        let a = (a * 255.0 + 0.5) as u8;
        *to = PremultipliedColorU8::from_rgba(c[0].min(a), c[1].min(a), c[2].min(a), a)?;
    }
    Some(pm)
}

// ---------------------------------------------------------------- how it goes

/// A value, its icon and its name.
pub type Way = (&'static str, &'static str, &'static str, &'static str);

pub const SIDES: (&str, &[Way]) = (SIDE, &[
    ("right", "\u{e06c}", "Derecha", "Right"),
    ("left", "\u{e058}", "Izquierda", "Left"),
    ("down", "\u{e03e}", "Abajo", "Down"),
    ("up", "\u{e08e}", "Arriba", "Up"),
]);
pub const FROMS: (&str, &[Way]) = (FROM, &[("pointer", "\u{e1dc}", "Puntero", "Pointer"), ("center", "\u{e1d8}", "Centro", "Center")]);

fn icons((key, all): (&'static str, &[Way]), now: &str) -> Element<Msg> {
    let choices = all.iter().map(|&(value, icon, es, en)| look::Choice {
        icon: Some(icon),
        ..look::Choice::new(tr(es, en), value == now, Msg::Setting(key, Val::Str(value.into())), format!("settings_seg_{key}_{value}"))
    });
    look::segments(key, choices.collect(), f32::MAX)
}

/// Where it goes to.
pub fn side(_st: &State, s: &Settings) -> Element<Msg> {
    icons(SIDES, &s.s(SIDE))
}

/// Where the circle opens.
pub fn from(_st: &State, s: &Settings) -> Element<Msg> {
    icons(FROMS, &s.s(FROM))
}

/// How long it takes.
pub fn time(_st: &State, s: &Settings) -> Element<Msg> {
    let (frac, shown) = span(s);
    look::slider(format!("settings_slider_{TIME}"), frac, shown, None, |v| Msg::Setting(TIME, Val::Int(ms_at(v))))
}

/// How long it takes: its place in `TIMES`, 0 to 1, and in words.
pub fn span(s: &Settings) -> (f32, String) {
    let ((lo, hi), ms) = (TIMES, s.get(TIME).as_int().unwrap_or(TIMES.0));
    ((ms - lo) as f32 / (hi - lo) as f32, format!("{:.1} s", ms as f32 / 1000.0))
}

/// The time at that place of `TIMES`, by tenths of a second.
fn ms_at(v: f32) -> i64 {
    let (lo, hi) = TIMES;
    lo + (v.clamp(0.0, 1.0) * (hi - lo) as f32 / 100.0).round() as i64 * 100
}

/// The time that goes there, if it is another one.
pub fn take(v: f32) -> Option<Msg> {
    let ms = ms_at(v);
    (cfg::with(|s| s.get(TIME)) != Val::Int(ms)).then_some(Msg::Setting(TIME, Val::Int(ms)))
}

/// A tenth of a second less, or more.
pub fn sooner(less: bool) -> Option<Msg> {
    let now = cfg::with(|s| s.get(TIME).as_int().unwrap_or(TIMES.0));
    let ms = (now + if less { -100 } else { 100 }).clamp(TIMES.0, TIMES.1);
    (ms != now).then_some(Msg::Setting(TIME, Val::Int(ms)))
}

pub const TIMES: (i64, i64) = (200, 3000);

#[cfg(test)]
mod tests {
    use super::super::ShellApp;
    use super::*;
    use crate::settings::WALL_TRANSITIONS;
    use serde_json::json;

    fn pictures() -> [Picture; 2] {
        let make = |k: usize| Picture { w: 48, h: 30, px: (0..48 * 30).map(|i| [(i * k % 251) as f32, (i / 48 * 8) as f32, (k * 40) as f32]).collect() };
        [make(3), make(5)]
    }

    fn far(a: &[Rgb], b: &[Rgb]) -> f32 {
        a.iter().zip(b).flat_map(|(a, b)| (0..3).map(move |i| (a[i] - b[i]).abs())).fold(0.0, f32::max)
    }

    #[test]
    fn the_extension_has_every_one() {
        let js = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../gnome/nosbar@nosfeik/modulos/fondo.js")).unwrap();
        assert_eq!(KINDS.map(|k| k.1).as_slice(), WALL_TRANSITIONS);
        for (_, name, ..) in &KINDS[..PLAIN] {
            assert!(js.contains(&format!("\n    {name}: {{curva:")), "{name}");
        }
        assert_eq!(js.matches(": {curva:").count(), PLAIN);
        assert!(matches!(crate::settings::def(TIME).unwrap().kind, crate::settings::Kind::Int(lo, hi) if (lo, hi) == TIMES));
    }

    /// They are kept as they were drawn, for each way they go.
    #[test]
    fn the_still_cells_are_kept() {
        let look = |side| Look { size: (41, 23), corner: 6.0, side, pointer: true };
        super::pictures().put([SKY, DUSK].map(gradient));
        // (Another test may bring its own pair meanwhile.)
        for _ in 0..20 {
            let turn = super::pictures().turn;
            let mut same = true;
            for side in [(1.0, 0.0), (0.0, 1.0)] {
                for (i, (kind, ..)) in KINDS.iter().enumerate() {
                    let pics = sized(41, 23).unwrap();
                    let whole = rounded(&frame(&pics, *kind, STILL, side, true), 41, 23, 6.0).unwrap();
                    same &= still(i, look(side)).is_some_and(|p| p.data() == whole.data());
                }
            }
            let kept = super::pictures().stills.iter().filter(|s| s.0.size == (41, 23)).count();
            if super::pictures().turn == turn {
                assert!(same && kept == 2, "{same} {kept}");
                return;
            }
        }
        panic!("the pictures never rested");
    }

    /// Nothing jumps when it starts or ends: the first moment is the old
    /// picture and the last one the new, whichever way it goes.
    #[test]
    fn each_goes_from_one_picture_to_the_other() {
        let pics = pictures();
        for (kind, name, ..) in KINDS {
            for side in ["right", "left", "down", "up"].map(side_of) {
                for pointer in [true, false] {
                    let at = |times, t| frame(&pics, kind, Moment { times, t }, side, pointer);
                    assert!(far(&at(0, 0.0), &pics[0].px) < 0.1, "{name} starts with something else");
                    assert!(far(&at(0, 1.0), &pics[1].px) < 0.1, "{name} doesn't get there");
                    // And back.
                    assert!(far(&at(1, 0.0), &pics[1].px) < 0.1 && far(&at(1, 1.0), &pics[0].px) < 0.1, "{name}");
                    if kind != Kind::None && kind != Kind::Random {
                        let half = at(0, 0.5);
                        assert!(far(&half, &pics[0].px) > 9.0 && far(&half, &pics[1].px) > 9.0, "{name} halfway");
                    }
                }
            }
        }
    }

    #[test]
    fn the_sides_are_where_they_say() {
        let pics = pictures();
        let new_at = |side: &str, x: usize, y: usize| {
            let px = frame(&pics, Kind::Wipe, Moment { times: 0, t: 0.5 }, side_of(side), false)[y * 48 + x];
            px[2] > 160.0
        };
        assert!(new_at("right", 1, 15) && !new_at("right", 46, 15));
        assert!(new_at("left", 46, 15) && !new_at("left", 1, 15));
        assert!(new_at("down", 24, 1) && !new_at("down", 24, 28));
        assert!(new_at("up", 24, 28) && !new_at("up", 24, 1));
    }

    fn step(ms: u64) {
        transition::set_now(Some(transition::now() + Duration::from_millis(ms)));
    }

    fn moment(window: &'static str, i: usize) -> Option<(Moment, f32)> {
        let play = PLAYS.with_borrow(|p| p.plays.get(&(window, i)).copied())?;
        let now = transition::now();
        Some((play.at(KINDS[i].0, Duration::from_millis(800), play.until.map_or(now, |u| u.min(now))), play.back(now)))
    }

    #[test]
    fn it_plays_under_the_pointer_and_once_when_chosen() {
        let now = |i| (i, 800, "right".to_owned(), "pointer".to_owned());
        transition::set_now(Some(Instant::now()));
        follow("notch", None, now(0));
        assert!(!playing("notch"));
        // From where it was still, there and back.
        follow("notch", Some(3), now(0));
        assert!(playing("notch") && !playing("settings"));
        assert_eq!(moment("notch", 3).unwrap().0, STILL);
        step(400);
        assert_eq!(moment("notch", 3).unwrap().0, Moment { times: 0, t: 1.0 });
        step(500 + 200);
        let back = moment("notch", 3).unwrap().0;
        assert!(back.times == 1 && (back.t - 0.25).abs() < 0.011, "{back:?}");
        // Another one: the first stops there and goes back.
        follow("notch", Some(4), now(0));
        step(100);
        follow("notch", Some(4), now(0));
        assert_eq!(moment("notch", 3).unwrap(), (back, 0.5));
        step(100);
        assert!(playing("notch") && moment("notch", 3).is_none());
        follow("notch", None, now(0));
        step(200);
        assert!(!playing("notch"));
        // Chosen with the keyboard: whole, and once.
        follow("notch", None, now(5));
        assert_eq!(moment("notch", 5).unwrap().0, Moment { times: 0, t: 0.0 });
        step(1200);
        follow("notch", None, now(5));
        assert_eq!(moment("notch", 5).unwrap(), (Moment { times: 0, t: 1.0 }, 0.0));
        step(300);
        assert!(!playing("notch"));
        transition::set_now(None);
    }

    #[test]
    fn a_picture_of_another_color_goes_with_the_one_in_use() {
        let mut st = ShellApp::new().st;
        assert_eq!(pair(&st), None);
        let item = |n: &str, color: &str, active: bool| json!({"thumb": n, "color": color, "active": active});
        let mut list = |items: Vec<serde_json::Value>| {
            st.topics.insert("wallpapers", json!({"rows": [items]}));
            pair(&st).map(|p| p.map(|p| p.to_string_lossy().into_owned()).join(" "))
        };
        assert_eq!(list(vec![item("a", "red", false), item("b", "blue", true), item("c", "blue", false), item("", "red", false)]).unwrap(), "b a");
        assert_eq!(list(vec![item("a", "red", false), item("b", "red", true)]).unwrap(), "b a");
        assert_eq!(list(vec![item("a", "red", true)]), None);
    }

    #[test]
    fn the_arrows_choose() {
        let mut s = Settings::builtin();
        let mut go = |k: KeyPress| {
            let Some(Msg::Setting(KIND, Val::Str(v))) = key(&s, &k, COLUMNS) else { panic!("{k:?}") };
            s.set_cli(KIND, &v).unwrap();
            v
        };
        let keys = [KeyPress::Right, KeyPress::Down, KeyPress::Down, KeyPress::Down, KeyPress::Up, KeyPress::Left, KeyPress::Up, KeyPress::Up];
        assert_eq!(keys.map(&mut go), ["wipe", "blinds", "random", "random", "blinds", "slide", "fade", "fade"]);
        assert!(key(&s, &KeyPress::Enter, COLUMNS).is_none());
    }
}
