//! The capture's `Desk` on Hyprland: what `modulos/captura.js`
//! does, in this process. The pictures come from `cliente`; the frozen screen
//! is drawn by the selection windows themselves (`screenshot::pane`), on
//! layers over everything.
//!
//! Methods: `captura.{abrir,directa,copiar,texto,grabando}`. The session
//! (`screenshot::freeze`) doesn't go through them but through `Hyprland`: the
//! pixels don't leave the process.

use std::io::Write;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use image::RgbaImage;
use serde_json::{json, Value};

use super::super::hyprland::{self, monitor_contains, query};
use super::cliente::{Client, Picture, Source};
use crate::services::screenshot::edit::{self, Rgb};
use crate::services::screenshot::freeze::{frames, Arrow, Desk, End, Frozen, Pixels, Pointer, Screen, Taken, Window};
use crate::services::screenshot::geom::Rect;
use crate::services::screenshot::pane::{self, Panes, Place, Ring, Scene};
use crate::services::{gnome, screenshot, util};

/// Answered when there is a `Desk` here: who offers a capture asks for it.
pub const OPEN: &str = "captura.abrir";

pub fn init() {
    super::serve(OPEN, |_| Err("the capture bar opens with `nosbar screenshot bar`".into()));
    super::serve("captura.directa", direct);
    super::serve("captura.copiar", |a| Hyprland.copy_file(Path::new(a["ruta"].as_str().ok_or("ruta")?)).map(|()| Value::Null));
    super::serve("captura.texto", |a| Hyprland.copy_text(a["texto"].as_str().ok_or("texto")?).map(|()| Value::Null));
    super::serve("captura.grabando", |a| recording(a).map(|()| Value::Null));
    // A selection doesn't outlive the desktop it was over.
    gnome::subscribe("bloqueada", |on| {
        if *on == true {
            screenshot::snip::cancel();
        }
    });
}

pub struct Hyprland;

// ------------------------------------------------------------ frozen

/// The mouse pointer when the screen froze.
#[derive(Clone)]
struct Hand {
    img: RgbaImage,
    /// Top left and size, logical, in the desktop.
    at: (f64, f64),
    size: (f64, f64),
}

impl Hand {
    fn pointer(&self) -> Pointer {
        Pointer { pixels: Pixels::Rgba(self.img.clone()), at: self.at, size: self.size }
    }
}

/// What is kept from the moment it froze until it is closed.
#[derive(Default)]
struct Held {
    number: u64,
    /// `[b, g, r, x]` of each place.
    pixels: Vec<Arc<Vec<u8>>>,
    places: Vec<Place>,
    origins: Vec<(i32, i32)>,
    hand: Option<Hand>,
    /// The active window looks different as soon as it loses the keyboard.
    focus: Option<(u64, RgbaImage)>,
}

fn held() -> MutexGuard<'static, Option<Held>> {
    static HELD: Mutex<Option<Held>> = Mutex::new(None);
    HELD.lock().unwrap_or_else(|e| e.into_inner())
}

/// How long the monitors have to give their pictures.
const PATIENCE: Duration = Duration::from_secs(2);
/// With Hyprland's permissions on, it may be asking the user.
const ASKING: Duration = Duration::from_secs(30);

fn patience() -> Duration {
    let asks = query::<Value>("getoption ecosystem:enforce_permissions").is_ok_and(|v| v["bool"] == true || v["int"] == 1);
    if asks { ASKING } else { PATIENCE }
}

/// Above the lock nothing is shown, and under it nothing is taken.
fn unlocked() -> Result<(), String> {
    match query::<Value>("locked") {
        Ok(v) if v["locked"] == true => Err("the session is locked".into()),
        _ => Ok(()),
    }
}

/// The monitors that show something of their own.
fn monitors() -> Result<Vec<Value>, String> {
    let mut all: Vec<Value> = query("monitors")?;
    all.retain(|m| m["disabled"] != true && m["mirrorOf"].as_str().is_none_or(|m| m == "none"));
    Ok(all)
}

/// The pointer is drawn into the picture of the monitor `m` even when it
/// isn't asked for: there is no plane of its own for it. Hyprland says it
/// uses one on a headless output, which has none.
fn paints_pointer(m: &Value) -> bool {
    m["hardwareCursorsInUse"] == false || m["hardwareDetails"]["backend"].as_str().is_some_and(|b| b == "headless")
}

/// What gives the picture of the monitor `m` without its pointer.
fn screen_of(m: &Value) -> Option<Source> {
    let name = |v: &Value| v["name"].as_str().filter(|n| !n.is_empty()).map(str::to_owned);
    // Its workspace with everything over and under it is drawn apart, and has
    // no pointer. A special one that is open is not in it.
    match name(&m["activeWorkspace"]).filter(|_| paints_pointer(m) && name(&m["specialWorkspace"]).is_none()) {
        Some(space) => Some(Source::Desktop(space)),
        None => name(m).map(Source::Output),
    }
}

/// Straight alpha, as pictures are saved.
fn straight(mut p: Picture) -> Option<RgbaImage> {
    for [r, g, b, a] in p.rgba.as_chunks_mut::<4>().0 {
        if *a > 0 && *a < 255 {
            let up = |c: u8| ((c as u32 * 255 + *a as u32 / 2) / *a as u32).min(255) as u8;
            (*r, *g, *b) = (up(*r), up(*g), up(*b));
        }
    }
    RgbaImage::from_raw(p.w, p.h, p.rgba)
}

fn cursor_at() -> Result<(f64, f64), String> {
    let c: Value = query("cursorpos")?;
    Ok((c["x"].as_f64().ok_or("cursorpos: no x")?, c["y"].as_f64().ok_or("cursorpos: no y")?))
}

/// The monitor under a point of the desktop.
fn under(all: &[Value], (x, y): (f64, f64)) -> Option<&Value> {
    all.iter().find(|m| monitor_contains(m, x, y))
}

/// A monitor's pixels, `[b, g, r, x]`.
struct Shot {
    w: i32,
    h: i32,
    px: Vec<u8>,
}

impl Shot {
    fn picture(self) -> Picture {
        let mut rgba = self.px;
        rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
        Picture { w: self.w as u32, h: self.h as u32, rgba }
    }
}

/// What is on the screen at one moment.
struct Seen {
    shots: Vec<Shot>,
    hand: Option<Hand>,
    window: Option<Shot>,
}

/// One picture of each monitor without the pointer, and the pointer, which
/// is what another one with it has of different. (Its own picture comes
/// empty from Hyprland 0.57 while it is one of the theme's.)
///
/// With them, so nothing moves in between, the window `focus`.
fn pictures(c: &mut Client, all: &[&Value], pointer: Option<(f64, f64)>, focus: Option<&Value>) -> Result<Seen, String> {
    let mut what: Vec<(Source, bool)> = all.iter().filter_map(|m| screen_of(m)).map(|s| (s, false)).collect();
    let over = pointer.and_then(|(x, y)| all.iter().position(|m| monitor_contains(m, x, y)));
    let again = over.and_then(|i| what.get(i)).map(|(s, _)| (s.clone(), true));
    let monitors = what.len();
    what.extend(again);
    let id = focus.and_then(address);
    what.extend(id.map(|id| (Source::Window(id), false)));
    let mut got = c.at_once(&what, monitors, patience(), |f| Shot { w: f.w as i32, h: f.h as i32, px: f.bgra() });
    let window = if id.is_some() { got.pop().and_then(Result::ok) } else { None };
    let with = if over.is_some() { got.pop().and_then(Result::ok) } else { None };
    debug_assert_eq!(got.len(), monitors);
    let shots = got.into_iter().collect::<Result<Vec<_>, _>>()?;
    let hand = match (over, with, pointer) {
        (Some(i), Some(with), Some(at)) => shots.get(i).and_then(|without| hand(without, &with, all[i], at)),
        _ => None,
    };
    Ok(Seen { shots, hand, window })
}

/// The pointer at `(x, y)` of the desktop, on the monitor `m`: where the two
/// pictures differ around it. On what was under it, it is exactly as it was.
fn hand(without: &Shot, with: &Shot, m: &Value, (x, y): (f64, f64)) -> Option<Hand> {
    /// How far from its point a pointer may reach, logical.
    const REACH: f64 = 80.0;
    let num = |k: &str| m[k].as_f64();
    let (mx, my, s) = (num("x")?, num("y")?, num("scale").filter(|s| *s > 0.0)?);
    if (without.w, without.h) != (with.w, with.h) {
        return None;
    }
    let px = |v: f64| (v * s).round() as i32;
    let near = Rect::new(px(x - mx - REACH), px(y - my - REACH), px(2.0 * REACH), px(2.0 * REACH)).intersect(Rect::new(0, 0, with.w, with.h));
    let at = |shot: &Shot, x: i32, y: i32| -> [u8; 3] {
        let i = (y as usize * shot.w as usize + x as usize) * 4;
        [shot.px[i + 2], shot.px[i + 1], shot.px[i]]
    };
    let mut seen = Rect::default();
    for y in near.y..near.bottom() {
        for x in (near.x..near.right()).filter(|x| at(without, *x, y) != at(with, *x, y)) {
            seen = seen.union(Rect::new(x, y, 1, 1));
        }
    }
    if seen.is_empty() {
        return None;
    }
    let img = RgbaImage::from_fn(seen.w as u32, seen.h as u32, |i, j| {
        let (x, y) = (seen.x + i as i32, seen.y + j as i32);
        let [r, g, b] = at(with, x, y);
        image::Rgba([r, g, b, if at(without, x, y) == [r, g, b] { 0 } else { 255 }])
    });
    let logical = |v: i32| v as f64 / s;
    Some(Hand { img, at: (mx + logical(seen.x), my + logical(seen.y)), size: (logical(seen.w), logical(seen.h)) })
}

/// The windows on the screen from top to bottom, as Hyprland draws them:
/// tiled, floating, pinned, the one that covers its workspace and what is
/// allowed over it, and all of that again for a special workspace.
fn stacked(clients: &[Value], monitors: &[Value]) -> Vec<Value> {
    let on = |c: &Value| c["workspace"]["address"].as_str().unwrap_or_default().to_owned();
    let full = |c: &Value| c["fullscreen"].as_i64().unwrap_or(0) > 0;
    let covered: Vec<String> = clients.iter().filter(|c| full(c)).map(on).collect();
    let mut all: Vec<(i64, usize, &Value)> = Vec::new();
    for (i, c) in clients.iter().enumerate() {
        let Some(special) = shown(c, monitors) else { continue };
        let level = match c["floating"] == true {
            _ if full(c) => 3,
            _ if c["pinned"] == true => 4,
            false => 0,
            true if covered.contains(&on(c)) && c["allowedOverFullscreen"] == true => 4,
            true => 1,
        };
        all.push((level + if special { 10 } else { 0 }, i, c));
    }
    all.sort_by_key(|(level, i, _)| std::cmp::Reverse((*level, *i)));
    all.into_iter()
        .filter_map(|(_, _, c)| {
            let (at, size) = (&c["at"], &c["size"]);
            Some(json!({"id": address(c)?, "x": at[0], "y": at[1], "w": size[0], "h": size[1]}))
        })
        .collect()
}

fn address(c: &Value) -> Option<u64> {
    u64::from_str_radix(c["address"].as_str()?.trim_start_matches("0x"), 16).ok()
}

/// The window `c` is on one of the workspaces on the screen: whether on a
/// special one.
fn shown(c: &Value, monitors: &[Value]) -> Option<bool> {
    let at = c["workspace"]["address"].as_str().filter(|a| !a.is_empty())?;
    let on = |key: &str| monitors.iter().any(|m| m[key]["address"] == at);
    if c["mapped"] == false || c["hidden"] == true {
        return None;
    }
    let special = on("specialWorkspace");
    (special || c["pinned"] == true || on("activeWorkspace")).then_some(special)
}

/// The active one of those on the screen, or the one that was until a menu
/// of ours took over.
fn focused<'a>(clients: &'a [Value], monitors: &[Value]) -> Option<&'a Value> {
    let there = clients.iter().filter(|c| shown(c, monitors).is_some());
    there.filter(|c| c["focusHistoryID"].as_i64().is_some_and(|n| n >= 0)).min_by_key(|c| c["focusHistoryID"].as_i64())
}

// ------------------------------------------------------------ a window

/// How much of the pixel `(x, y)` of a window of `(w, h)` its round corners
/// leave, as Hyprland's own shader (`rounding.glsl`).
fn cover((x, y): (u32, u32), (w, h): (u32, u32), radius: f32, power: f32) -> f32 {
    const SOFT: f32 = std::f32::consts::PI / 5.346_658;
    let from = |n: u32, len: u32| {
        let half = len as f32 / 2.0;
        (n as f32 + 0.5 - half).abs() - half + radius + 1.0 / len as f32
    };
    let (x, y) = (from(x, w), from(y, h));
    if x <= 0.0 || y <= 0.0 || x + y <= radius {
        return 1.0;
    }
    let d = (x.powf(power) + y.powf(power)).powf(1.0 / power);
    let t = ((d - radius + SOFT) / (SOFT * 2.0)).clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// The corners Hyprland cuts on the screen; the picture of a window comes
/// without them.
fn round(img: &mut RgbaImage, radius: f32, power: f32) {
    let size = img.dimensions();
    let reach = (radius.ceil() as u32 + 1).min(size.0 / 2).min(size.1 / 2);
    if radius < 0.5 {
        return;
    }
    for y in (0..reach).chain(size.1 - reach..size.1) {
        for x in (0..reach).chain(size.0 - reach..size.0) {
            let p = img.get_pixel_mut(x, y);
            p[3] = (p[3] as f32 * cover((x, y), size, radius, power)).round() as u8;
        }
    }
}

/// How round the window `c` is, logical, and the shape of its corners.
fn rounding(c: &Value) -> (f32, f32) {
    // Over its whole monitor it is square.
    if c["fullscreen"].as_i64().unwrap_or(0) >= 2 {
        return (0.0, 2.0);
    }
    let of = |prop: &str| {
        let v: Value = query(&format!("getprop address:{} {prop}", c["address"].as_str()?)).ok()?;
        v[prop].as_f64().map(|n| n as f32)
    };
    let power = of("rounding_power").unwrap_or(2.0).clamp(1.0, 10.0);
    (of("rounding").unwrap_or(0.0) * power / 2.0, power)
}

/// The window `c` by itself, in its monitor's pixels, as `shot` has it.
fn window(shot: Picture, c: &Value, scale: f32) -> Result<RgbaImage, String> {
    let mut img = straight(shot).ok_or("an empty window")?;
    let (radius, power) = rounding(c);
    round(&mut img, radius * scale, power);
    Ok(img)
}

fn scale_of(c: &Value, all: &[Value]) -> f32 {
    all.iter().find(|m| m["id"] == c["monitor"]).and_then(|m| m["scale"].as_f64()).unwrap_or(1.0) as f32
}

fn by_itself(img: RgbaImage) -> Window {
    Window { pixels: Pixels::Rgba(img), size: (None, None), shadowed: false }
}

// ------------------------------------------------------------ our own

/// The names of the layers on the screen, whoever they are from.
fn layers() -> Vec<String> {
    let v: Value = query("layers").unwrap_or_default();
    let levels = v.as_object().into_iter().flat_map(|m| m.values()).filter_map(|m| m["levels"].as_object());
    let names = levels.flat_map(|l| l.values()).filter_map(Value::as_array).flatten().filter_map(|l| l["namespace"].as_str());
    names.map(str::to_owned).collect()
}

/// The layers of ours that a clean picture waits for (`namespace` in
/// `ui/wayland/wl.rs`): the menus, and what says something.
const MENUS: [&str; 3] = ["nosbar-notch", "nosbar-popup", "nosbar-dialog"];
const NOTICES: [&str; 1] = ["nosbar-notification"];

/// Wait until none of `mine` is on the screen.
fn gone(mine: &[&str]) {
    let until = Instant::now() + Duration::from_millis(500);
    while Instant::now() < until && layers().iter().any(|n| mine.contains(&n.as_str())) {
        std::thread::sleep(Duration::from_millis(8));
    }
}

impl Desk for Hyprland {
    fn open(&self, clean: bool, _clear: bool) -> Result<Frozen, String> {
        static NUMBER: AtomicU64 = AtomicU64::new(1);
        unlocked()?;
        // The notice of the last capture is not part of this one.
        if screenshot::hush() {
            gone(&NOTICES);
        }
        if clean {
            // One that stays open (Ajustes) too.
            hyprland::close_popups();
            gone(&MENUS);
        }
        let mut c = Client::connect()?;
        let all = monitors()?;
        let clients: Vec<Value> = query("clients")?;
        let pointer = cursor_at()?;
        let active = focused(&clients, &all);
        let Seen { shots, hand, window: looks } = pictures(&mut c, &all.iter().collect::<Vec<_>>(), Some(pointer), active)?;
        let focus = active.zip(looks).and_then(|(w, shot)| Some((address(w)?, window(shot.picture(), w, scale_of(w, &all)).ok()?)));
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let places: Vec<Value> = all
            .iter()
            .zip(&shots)
            .map(|(m, shot)| {
                let scale = m["scale"].as_f64().filter(|s| *s > 0.0).unwrap_or(1.0);
                let logical = |px: i32| (px as f64 / scale).round();
                json!({"out": m["name"], "x": m["x"], "y": m["y"], "w": logical(shot.w), "h": logical(shot.h), "ancho": shot.w, "alto": shot.h})
            })
            .collect();
        let v = json!({
            "numero": number, "monitores": places, "ventanas": stacked(&clients, &all),
            "puntero": {"x": pointer.0, "y": pointer.1},
        });
        let frozen = Frozen::parse(&v).ok_or("Hyprland: no monitors")?;
        *held() = Some(Held {
            number,
            pixels: shots.into_iter().map(|s| Arc::new(s.px)).collect(),
            places: frozen.places.clone(),
            origins: frozen.origins.clone(),
            hand,
            focus,
        });
        Ok(frozen)
    }

    fn panes(&self, frozen: &Frozen, scene: Scene) -> Result<Panes, String> {
        // An open menu, which is in the picture, lends the keyboard.
        screenshot::keyboard("hold-keyboard");
        let pixels = held().as_ref().map(|h| h.pixels.clone()).ok_or("the capture was closed")?;
        Panes::over(frozen.places.clone(), &pixels, scene)
    }

    /// Their pixels in the order pictures have, while the user picks.
    fn shown(&self) -> Result<(), String> {
        let held = held();
        let h = held.as_ref().ok_or("the capture was closed")?;
        for (place, px) in h.places.iter().zip(&h.pixels) {
            let (number, out, px) = (h.number, place.out.clone(), px.clone());
            let (w, hh) = (place.at.w as u32, place.at.h as u32);
            std::thread::spawn(move || frames().put(number, out, Ok(Arc::new(rgb(&px, w, hh)))));
        }
        Ok(())
    }

    fn bar(&self, show: bool) {
        screenshot::snip::ui_act(&["aside", if show { "off" } else { "on" }]);
    }

    fn arrow(&self, panes: &mut Panes, show: bool) {
        let hand = held().as_ref().filter(|_| show).and_then(|h| h.on_pane());
        panes.pointer(hand.as_ref().map(|(img, at)| (img, *at)));
    }

    fn close(&self, panes: Panes, end: End) -> Result<Taken, String> {
        let h = held().take();
        // Before the others are back: the one under the pointer gets the keyboard.
        let window = end.window.map(|id| match h.as_ref().and_then(|h| h.focus.as_ref()).filter(|(f, _)| *f == id) {
            Some((_, img)) => Ok(by_itself(img.clone())),
            None => self.window(Some(id)).map(|(w, _)| w),
        });
        drop(panes);
        screenshot::keyboard("regrab-keyboard");
        if end.wait {
            gone(&[pane::LAYER]);
            // And off the last frame that had them.
            std::thread::sleep(Duration::from_millis(40));
        }
        let arrow = h.and_then(|h| h.hand).filter(|_| end.arrow).map(|h| h.pointer());
        Ok(Taken { window: window.transpose()?, arrow })
    }

    fn let_go(&self) {
        if held().take().is_some() {
            screenshot::keyboard("regrab-keyboard");
        }
    }

    fn window(&self, id: Option<u64>) -> Result<(Window, f32), String> {
        unlocked()?;
        let (all, clients) = (monitors()?, query::<Vec<Value>>("clients")?);
        let w = match id {
            Some(id) => clients.iter().find(|c| address(c) == Some(id)).ok_or("the window is gone")?,
            None => focused(&clients, &all).ok_or("no active window")?,
        };
        let scale = scale_of(w, &all);
        let id = address(w).ok_or("a window without an address")?;
        let shot = Client::connect()?.picture(&Source::Window(id), false)?;
        Ok((by_itself(window(shot, w, scale)?), scale))
    }

    fn screen(&self, out: Option<&str>, arrow: bool) -> Result<Screen, String> {
        unlocked()?;
        if screenshot::hush() {
            gone(&NOTICES);
        }
        let (all, pointer) = (monitors()?, cursor_at()?);
        let m = match out {
            Some(out) => all.iter().find(|m| m["name"] == out),
            None => under(&all, pointer).or_else(|| all.iter().find(|m| m["focused"] == true)),
        };
        let m = m.ok_or("Hyprland: no monitor")?;
        let mut c = Client::connect()?;
        let Seen { mut shots, hand, .. } = pictures(&mut c, &[m], arrow.then_some(pointer), None)?;
        let shot = shots.pop().ok_or("no picture")?;
        Ok(Screen {
            pixels: rgb(&shot.px, shot.w as u32, shot.h as u32),
            arrow: hand.map(|h| h.pointer()),
            at: (m["x"].as_f64().unwrap_or(0.0), m["y"].as_f64().unwrap_or(0.0)),
            scale: m["scale"].as_f64().unwrap_or(1.0) as f32,
        })
    }

    fn copy_file(&self, path: &Path) -> Result<(), String> {
        screenshot::copy_wayland(path)
    }

    fn copy_text(&self, text: &str) -> Result<(), String> {
        let mut child = util::command("wl-copy")
            .args(["--type", "text/plain;charset=utf-8"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("wl-copy: {e}"))?;
        let sent = child.stdin.take().map_or(Ok(()), |mut i| i.write_all(text.as_bytes()));
        let status = child.wait().map_err(|e| format!("wl-copy: {e}"))?;
        sent.map_err(|e| format!("wl-copy: {e}"))?;
        if status.success() { Ok(()) } else { Err(format!("wl-copy: {status}")) }
    }
}

impl Held {
    /// The pointer as the pane of its monitor shows it, `[b, g, r, a]`, and
    /// where, in the selection's space.
    fn on_pane(&self) -> Option<(RgbaImage, (i32, i32))> {
        let hand = self.hand.as_ref()?;
        let on = |(p, o): &(&Place, &(i32, i32))| {
            // Its point, not its corner, which may be on the next one.
            let (x, y) = (hand.at.0 + hand.size.0 / 2.0 - o.0 as f64, hand.at.1 + hand.size.1 / 2.0 - o.1 as f64);
            x >= 0.0 && y >= 0.0 && x < p.logical.0 as f64 && y < p.logical.1 as f64
        };
        let (place, origin) = self.places.iter().zip(&self.origins).find(on)?;
        let s = place.scale();
        let arrow = Arrow::read(hand.pointer(), s)?;
        let px = |v: f64, o: i32| ((v - o as f64) * s as f64).round() as i32;
        let at = (place.at.x + px(hand.at.0, origin.0), place.at.y + px(hand.at.1, origin.1));
        let mut img = arrow.img;
        img.pixels_mut().for_each(|p| p.0.swap(0, 2));
        Some((img, at))
    }
}

/// `[b, g, r, x]` as pictures are saved.
fn rgb(px: &[u8], w: u32, h: u32) -> Rgb {
    let mut data = vec![0; px.len() / 4 * 3];
    for (d, s) in data.as_chunks_mut::<3>().0.iter_mut().zip(px.as_chunks::<4>().0) {
        *d = [s[2], s[1], s[0]];
    }
    Rgb { w, h, data }
}

// ------------------------------------------------------------ from the bridge

/// `captura.directa {que: "ventana" | "pantalla", id, out, ruta}`: a picture
/// in the file `ruta`, as on GNOME but for the pointer.
fn direct(a: &Value) -> super::Reply {
    let path = Path::new(a["ruta"].as_str().ok_or("ruta")?);
    if a["que"] == "ventana" {
        let (w, scale) = Hyprland.window(a["id"].as_u64())?;
        let Pixels::Rgba(img) = w.pixels else { return Err("no picture".into()) };
        let (w, h) = img.dimensions();
        edit::write_atomic(path, &edit::encode(w, h, png::ColorType::Rgba, &img)?)?;
        return Ok(json!({"w": w as f32 / scale, "h": h as f32 / scale, "escala": scale}));
    }
    let s = Hyprland.screen(a["out"].as_str(), false)?;
    edit::write_atomic(path, &edit::encode_png(&s.pixels)?)?;
    Ok(json!({"x": s.at.0, "y": s.at.1, "escala": s.scale, "ancho": s.pixels.w, "alto": s.pixels.h}))
}

/// `captura.grabando {si, zona: {x, y, w, h}, color}`: a frame around what is
/// being recorded, outside of it.
fn recording(a: &Value) -> Result<(), String> {
    static RING: Mutex<Option<Ring>> = Mutex::new(None);
    let mut ring = RING.lock().unwrap_or_else(|e| e.into_inner());
    *ring = None;
    // Its pause key, only meanwhile. A project has its own (`grabadora`).
    super::atajos::recording((a["si"] == true).then(super::atajos::Recording::default));
    let z = &a["zona"];
    let int = |k: &str| z[k].as_f64().map(|n| n.round() as i32);
    let (true, Some(x), Some(y), Some(w), Some(h)) = (a["si"] == true, int("x"), int("y"), int("w"), int("h")) else { return Ok(()) };
    let all = monitors()?;
    let m = under(&all, (x as f64 + w as f64 / 2.0, y as f64 + h as f64 / 2.0)).ok_or("the region is on no monitor")?;
    let at = |k: &str| m[k].as_f64().unwrap_or(0.0).round() as i32;
    let color = a["color"].as_str().and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok()).unwrap_or(0xff5470);
    let scale = m["scale"].as_f64().unwrap_or(1.0) as f32;
    *ring = Some(Ring::open(m["name"].as_str().unwrap_or_default(), Rect::new(x - at("x"), y - at("y"), w, h), scale, color)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(id: u32, ws: &str, extra: Value) -> Value {
        let mut c = json!({
            "address": format!("0x{id:x}"), "mapped": true, "hidden": false, "workspace": {"address": ws}, "floating": false,
            "pinned": false, "fullscreen": 0, "allowedOverFullscreen": false, "at": [id, 0], "size": [100, 50], "focusHistoryID": id,
        });
        c.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        c
    }

    #[test]
    fn windows_go_from_top_to_bottom_as_they_are_drawn() {
        let monitors = [json!({"activeWorkspace": {"address": "1"}, "specialWorkspace": {"address": ""}}), json!({"activeWorkspace": {"address": "6"}, "specialWorkspace": {"address": "9"}})];
        let ids = |clients: &[Value]| -> Vec<u64> { stacked(clients, &monitors).iter().map(|w| w["id"].as_u64().unwrap()).collect() };
        let floating = json!({"floating": true});
        let all = [
            client(1, "1", floating.clone()),
            client(2, "1", json!({})),
            client(3, "1", floating.clone()),
            client(4, "2", json!({})),
            client(5, "2", json!({"floating": true, "pinned": true})),
            client(6, "6", json!({"hidden": true})),
            client(7, "9", json!({})),
        ];
        assert_eq!(ids(&all), [7, 5, 3, 1, 2]);
        // One that covers its workspace, and what may go over it.
        let all = [client(1, "1", json!({"fullscreen": 2})), client(2, "1", floating), client(3, "1", json!({"floating": true, "allowedOverFullscreen": true}))];
        assert_eq!(ids(&all), [3, 1, 2]);
        assert_eq!(stacked(&all, &monitors)[1], json!({"id": 1, "x": 1, "y": 0, "w": 100, "h": 50}));
    }

    #[test]
    fn a_monitor_that_paints_its_pointer_gives_its_workspace() {
        let m = |hardware: bool, backend: &str, special: &str| {
            json!({
                "name": "DP-1", "hardwareCursorsInUse": hardware, "hardwareDetails": {"backend": backend},
                "activeWorkspace": {"name": "3"}, "specialWorkspace": {"name": special},
            })
        };
        assert_eq!(screen_of(&m(true, "drm", "")), Some(Source::Output("DP-1".into())));
        assert_eq!(screen_of(&m(false, "drm", "")), Some(Source::Desktop("3".into())));
        assert_eq!(screen_of(&m(true, "headless", "")), Some(Source::Desktop("3".into())));
        assert_eq!(screen_of(&m(false, "drm", "special:magic")), Some(Source::Output("DP-1".into())));
    }

    #[test]
    fn the_active_window_is_the_last_that_had_the_keyboard() {
        let monitors = [json!({"activeWorkspace": {"address": "1"}, "specialWorkspace": {"address": ""}})];
        let all = [client(3, "1", json!({})), client(2, "1", json!({})), client(9, "1", json!({"focusHistoryID": -1}))];
        assert_eq!(focused(&all, &monitors).and_then(address), Some(2));
        // The last one is on a workspace that isn't on the screen.
        assert!(focused(&[client(1, "7", json!({}))], &monitors).is_none());
    }

    #[test]
    fn the_pointer_is_what_changes_around_it() {
        let without = Shot { w: 300, h: 200, px: vec![10; 300 * 200 * 4] };
        let mut with = Shot { w: 300, h: 200, px: without.px.clone() };
        let mut set = |x: usize, y: usize, c: [u8; 4]| with.px[(y * 300 + x) * 4..][..4].copy_from_slice(&c);
        set(100, 50, [1, 2, 3, 255]);
        set(102, 51, [4, 5, 6, 255]);
        // Far from it: something else that moved.
        set(299, 199, [0; 4]);
        let m = json!({"x": 1000, "y": 0, "scale": 2.0});
        let h = hand(&without, &with, &m, (1050.0, 25.0)).unwrap();
        assert_eq!((h.at, h.size), ((1050.0, 25.0), (1.5, 1.0)));
        assert_eq!((h.img.get_pixel(0, 0).0, h.img.get_pixel(2, 1).0, h.img.get_pixel(1, 0)[3]), ([3, 2, 1, 255], [6, 5, 4, 255], 0));
        assert!(hand(&without, &without, &m, (1050.0, 25.0)).is_none());
    }

    #[test]
    fn corners_are_cut_as_hyprland_does() {
        let mut img = RgbaImage::from_pixel(60, 40, image::Rgba([200, 100, 50, 255]));
        round(&mut img, 14.0, 2.0);
        assert_eq!(img.get_pixel(0, 0)[3], 0);
        assert_eq!(img.get_pixel(59, 39)[3], 0);
        assert_eq!(img.get_pixel(14, 0)[3], 255);
        assert_eq!(img.get_pixel(30, 20)[3], 255);
        // Where the arc crosses, half and the color as it was.
        let edge = (0..14).map(|n| img.get_pixel(n, n)).find(|p| p[3] > 0 && p[3] < 255).unwrap();
        assert_eq!(edge.0[..3], [200, 100, 50]);
        // The four of them alike (the shader is a hair off centre).
        for (x, y) in [(2, 5), (5, 2), (1, 9)] {
            let a = img.get_pixel(x, y)[3];
            assert!(img.get_pixel(59 - x, y)[3].abs_diff(a) < 12 && img.get_pixel(x, 39 - y)[3].abs_diff(a) < 12);
        }
        let mut square = RgbaImage::from_pixel(6, 4, image::Rgba([1, 2, 3, 255]));
        round(&mut square, 0.0, 2.0);
        assert!(square.pixels().all(|p| p[3] == 255));
    }

    #[test]
    fn colors_lose_their_alpha_before_saving() {
        let p = Picture { w: 2, h: 1, rgba: vec![100, 50, 0, 128, 9, 9, 9, 255] };
        assert_eq!(straight(p).unwrap().into_raw(), [199, 100, 0, 128, 9, 9, 9, 255]);
        assert_eq!(rgb(&[1, 2, 3, 0, 4, 5, 6, 0], 2, 1).data, [3, 2, 1, 6, 5, 4]);
    }
}
