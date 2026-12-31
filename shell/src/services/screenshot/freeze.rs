//! The capture on a full desktop. The screen freezes the moment the key is
//! pressed, under our selection windows (`pane`), and its pixels arrive while
//! the user picks. Same modes and bar as on X11 (`snip`), plus what only
//! makes sense with the screen frozen: adjusting the selection, the color
//! under the pointer, and reading text.
//!
//! Who freezes it and gives the pixels is the `Desk`: the helper extension
//! on GNOME (`gnome`), this process on Hyprland (`hypr::captura`).

use std::collections::HashMap;
use std::os::fd::RawFd;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use image::RgbaImage;
use serde_json::Value;
use tiny_skia::Pixmap;

use super::adjust::{Adjust, Part};
use super::controls::{self, Button, Controls, Lit};
use super::edit::{self, Rgb};
use super::geom::{label_position, Rect};
use super::lasso::{self, Rgba};
use super::pane::{Cursor, In, Mods, Panes, Place, Scene, Sprite};
use super::snip::{self, Config, Input, Kind, Mode, Picker, Selection, Step};
use super::{gnome, marks, reader, record};
use crate::services::hypr;
use crate::services::recorder::take;

/// evdev codes: the same keys whatever the layout says.
const ESC: u32 = 1;
const TAB: u32 = 15;
const SPACE: u32 = 57;
const ENTER: [u32; 2] = [28, 96];
const LEFT_BUTTON: u32 = 0x110;
const RIGHT_BUTTON: u32 = 0x111;

/// What the selection is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    /// The capture bar, photo or video.
    Bar,
    /// Print: drag and it is taken.
    Region,
    Color,
    Text,
}

// ------------------------------------------------------------ the desktop

/// What the capture needs from the desktop. Never on the UI thread.
pub trait Desk: Sync {
    /// Before the first `open`.
    fn ready(&self) {}
    /// Freeze every monitor. `clean`: without our own popups in the picture
    /// (it was asked from one of them). `clear`: shown without the veil.
    fn open(&self, clean: bool, clear: bool) -> Result<Frozen, String>;
    /// The selection windows, over the frozen screen.
    fn panes(&self, frozen: &Frozen, scene: Scene) -> Result<Panes, String>;
    /// They are on the screen: `frames` gets the pixels from here on.
    fn shown(&self) -> Result<(), String>;
    /// Our capture bar steps aside while something is dragged.
    fn bar(&self, show: bool);
    /// The mouse pointer that was there when it froze.
    fn arrow(&self, panes: &mut Panes, show: bool);
    /// Everything leaves the screen, and what is left to give is given.
    fn close(&self, panes: Panes, end: End) -> Result<Taken, String>;
    /// The same when it went wrong, without waiting.
    fn let_go(&self);
    /// The key was pressed again: besides `snip::cancel`, what the desktop
    /// froze for this press.
    fn pressed_again(&self) {}
    /// A window as it is now (None: the active one) and its monitor's scale.
    fn window(&self, id: Option<u64>) -> Result<(Window, f32), String>;
    /// A monitor as it is now, by its connector (None: the pointer's).
    fn screen(&self, out: Option<&str>, arrow: bool) -> Result<Screen, String>;
    fn copy_file(&self, path: &Path) -> Result<(), String>;
    fn copy_text(&self, text: &str) -> Result<(), String>;
}

/// The desktop's, if it has one: without it a capture is what grim or X11
/// give.
pub fn desk() -> Option<&'static dyn Desk> {
    use crate::services::gnome as bridge;
    if bridge::connected() {
        Some(&gnome::Extension)
    } else if bridge::serves(hypr::captura::OPEN) {
        Some(&hypr::captura::Hyprland)
    } else {
        None
    }
}

fn the_desk() -> Result<&'static dyn Desk, String> {
    desk().ok_or_else(|| "screenshot: not in this session".into())
}

/// How a capture ends.
#[derive(Clone, Copy, Debug, Default)]
pub struct End {
    /// The window that was picked, to have it by itself.
    pub window: Option<u64>,
    pub arrow: bool,
    /// Answer once nothing of it is on the screen (to start recording).
    pub wait: bool,
}

/// What a capture gives when it ends.
#[derive(Default)]
pub struct Taken {
    pub window: Option<Window>,
    pub arrow: Option<Pointer>,
}

pub enum Pixels {
    /// A temporary PNG: whoever reads it deletes it.
    File(PathBuf),
    Rgba(RgbaImage),
}

impl Pixels {
    fn read(self) -> Result<RgbaImage, String> {
        match self {
            Pixels::File(path) => Ok(take_png(&path)?.into_rgba8()),
            Pixels::Rgba(img) => Ok(img),
        }
    }
}

/// A window by itself, covered or not, with its own transparency.
pub struct Window {
    pub pixels: Pixels,
    /// Logical; None: what its pixels are.
    pub size: (Option<f64>, Option<f64>),
    /// Its shadow is seen through its round corners.
    pub shadowed: bool,
}

/// The mouse pointer, in the desktop (logical).
pub struct Pointer {
    pub pixels: Pixels,
    pub at: (f64, f64),
    pub size: (f64, f64),
}

/// A monitor without its pointer, which comes apart if it was asked for.
pub struct Screen {
    pub pixels: Rgb,
    pub arrow: Option<Pointer>,
    /// Its top left in the desktop (logical).
    pub at: (f64, f64),
    pub scale: f32,
}

/// The frozen screen.
#[derive(Debug, PartialEq)]
pub struct Frozen {
    pub number: u64,
    pub places: Vec<Place>,
    /// Top left of each monitor in the desktop (logical).
    pub origins: Vec<(i32, i32)>,
    /// Top to bottom, in the selection's space.
    windows: Vec<(u64, Rect)>,
    pointer: (i32, i32),
}

impl Frozen {
    /// `{numero, monitores: [{out, x, y, w, h, ancho, alto}], ventanas: [{id,
    /// x, y, w, h}], puntero: {x, y}}`: logical but for a monitor's real
    /// pixels, `ancho` x `alto`; the windows from top to bottom.
    pub fn parse(v: &Value) -> Option<Self> {
        let int = |v: &Value| v.as_f64().map(|n| n.round() as i32);
        let (mut places, mut origins, mut x) = (Vec::new(), Vec::new(), 0);
        for m in v["monitores"].as_array()? {
            let (w, h) = (int(&m["ancho"])?, int(&m["alto"])?);
            places.push(Place {
                out: m["out"].as_str()?.into(),
                logical: (int(&m["w"])?, int(&m["h"])?),
                at: Rect::new(x, 0, w, h),
            });
            origins.push((int(&m["x"])?, int(&m["y"])?));
            x += w;
        }
        if places.is_empty() {
            return None;
        }
        // A window over two monitors is one piece on each.
        let mut windows = Vec::new();
        for w in v["ventanas"].as_array().into_iter().flatten() {
            let (Some(id), Some(x), Some(y), Some(ww), Some(hh)) =
                (w["id"].as_u64(), w["x"].as_f64(), w["y"].as_f64(), w["w"].as_f64(), w["h"].as_f64())
            else {
                continue;
            };
            for (p, o) in places.iter().zip(&origins) {
                let s = p.scale() as f64;
                let px = |v: f64, o: i32| ((v - o as f64) * s).round() as i32;
                let (x0, y0) = (px(x, o.0), px(y, o.1));
                let r = Rect::new(p.at.x + x0, p.at.y + y0, px(x + ww, o.0) - x0, px(y + hh, o.1) - y0).intersect(p.at);
                if !r.is_empty() {
                    windows.push((id, r));
                }
            }
        }
        let (px, py) = (v["puntero"]["x"].as_f64()?, v["puntero"]["y"].as_f64()?);
        let on = places
            .iter()
            .zip(&origins)
            .find(|(p, o)| {
                let (x, y) = (px - o.0 as f64, py - o.1 as f64);
                x >= 0.0 && y >= 0.0 && x < p.logical.0 as f64 && y < p.logical.1 as f64
            })
            .unwrap_or((&places[0], &origins[0]));
        let pointer = on.0.pixel(px - on.1 .0 as f64, py - on.1 .1 as f64);
        Some(Self { number: v["numero"].as_u64()?, places, origins, windows, pointer })
    }

    fn bounds(&self) -> Rect {
        self.places.iter().fold(Rect::default(), |a, p| a.union(p.at))
    }

    fn monitor(&self, p: (i32, i32)) -> usize {
        self.places.iter().position(|m| m.at.contains(p.0, p.1)).unwrap_or(0)
    }

    /// `r` in the desktop's logical coordinates, never bigger than asked.
    fn logical(&self, monitor: usize, r: Rect) -> Rect {
        let (p, o) = (&self.places[monitor], self.origins[monitor]);
        let s = p.scale();
        let (x, y) = ((r.x - p.at.x) as f32 / s, (r.y - p.at.y) as f32 / s);
        let (w, h) = (r.w as f32 / s, r.h as f32 / s);
        Rect::new(o.0 + x.ceil() as i32, o.1 + y.ceil() as i32, w.floor() as i32, h.floor() as i32)
    }
}

// ------------------------------------------------------------ pixels

pub type Frame = Result<Arc<Rgb>, String>;

/// The monitors' pixels, which come while the user picks.
pub struct Frames {
    ready: Mutex<HashMap<(u64, String), Frame>>,
    bell: Condvar,
}

pub fn frames() -> &'static Frames {
    static F: OnceLock<Frames> = OnceLock::new();
    F.get_or_init(|| Frames { ready: Mutex::default(), bell: Condvar::new() })
}

static LATEST: Mutex<u64> = Mutex::new(0);

impl Frames {
    fn start(&self, number: u64) {
        *LATEST.lock().unwrap_or_else(|e| e.into_inner()) = number;
        self.ready.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// The pixels of a monitor of the capture `number`, or why there are none.
    pub fn put(&self, number: u64, out: String, frame: Frame) {
        let mut ready = self.ready.lock().unwrap_or_else(|e| e.into_inner());
        // Late pixels of a capture that is over are of no use.
        if number >= *LATEST.lock().unwrap_or_else(|e| e.into_inner()) {
            ready.insert((number, out), frame);
        }
        self.bell.notify_all();
    }

    fn now(&self, number: u64, out: &str) -> Option<Arc<Rgb>> {
        let ready = self.ready.lock().unwrap_or_else(|e| e.into_inner());
        ready.get(&(number, out.to_owned())).and_then(|f| f.clone().ok())
    }

    fn wait(&self, number: u64, out: &str) -> Frame {
        let key = (number, out.to_owned());
        let until = Instant::now() + Duration::from_secs(5);
        let mut ready = self.ready.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(f) = ready.get(&key) {
                return f.clone();
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err("the frozen screen did not arrive".into());
            }
            ready = self.bell.wait_timeout(ready, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

/// Read a temporary PNG and delete it.
pub fn take_png(path: &Path) -> Result<image::DynamicImage, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()));
    let _ = std::fs::remove_file(path);
    image::load_from_memory_with_format(&bytes?, image::ImageFormat::Png).map_err(|e| e.to_string())
}

/// The pixels of `r` (inside `img`).
fn crop(img: &Rgb, r: Rect) -> Rgb {
    let r = r.intersect(Rect::new(0, 0, img.w as i32, img.h as i32));
    let (stride, len) = (img.w as usize * 3, r.w as usize * 3);
    let mut data = Vec::with_capacity(len * r.h as usize);
    for y in r.y as usize..r.bottom() as usize {
        let i = y * stride + r.x as usize * 3;
        data.extend_from_slice(&img.data[i..i + len]);
    }
    Rgb { w: r.w as u32, h: r.h as u32, data }
}

/// The mouse pointer of the capture, scaled to the monitor's pixels.
pub struct Arrow {
    pub img: RgbaImage,
    /// Top left, in the desktop (logical).
    at: (f64, f64),
}

impl Arrow {
    pub fn read(p: Pointer, scale: f32) -> Option<Self> {
        let img = p.pixels.read().ok()?;
        let px = |n: f64| (n * scale as f64).round().max(1.0) as u32;
        let (w, h) = (px(p.size.0), px(p.size.1));
        let img = if img.dimensions() == (w, h) {
            img
        } else {
            image::imageops::resize(&img, w, h, image::imageops::FilterType::Triangle)
        };
        Some(Self { img, at: p.at })
    }

    /// Draw it on a shot whose first pixel is `from` (logical).
    fn stamp(&self, data: &mut [u8], (w, h): (u32, u32), channels: usize, from: (f64, f64), scale: f32) {
        let px = |a: f64, b: f64| ((a - b) * scale as f64).round() as i32;
        let (ox, oy) = (px(self.at.0, from.0), px(self.at.1, from.1));
        for (x, y, p) in self.img.enumerate_pixels() {
            let (x, y) = (x as i32 + ox, y as i32 + oy);
            if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 || p[3] == 0 {
                continue;
            }
            let i = (y as usize * w as usize + x as usize) * channels;
            let a = p[3] as u32;
            for c in 0..3 {
                data[i + c] = ((p[c] as u32 * a + data[i + c] as u32 * (255 - a) + 127) / 255) as u8;
            }
            if channels == 4 {
                data[i + 3] = data[i + 3].max(p[3]);
            }
        }
    }
}

/// The corners a window draws round come with its shadow around them: leave
/// only the window. `reach` is the size of the corner to look at.
fn clean_corners(img: &mut Rgba, reach: u32) {
    let (w, h) = (img.w, img.h);
    let (rw, rh) = (reach.min(w / 2), reach.min(h / 2));
    for (left, top) in [(true, true), (false, true), (true, false), (false, false)] {
        let at = |x: u32, y: u32| {
            let x = if left { x } else { w - 1 - x };
            let y = if top { y } else { h - 1 - y };
            (y as usize * w as usize + x as usize) * 4
        };
        let shadow = img.data[at(0, 0) + 3] as f32;
        if shadow == 0.0 || shadow >= 250.0 {
            continue;
        }
        for y in 0..rh {
            for x in 0..rw {
                let i = at(x, y);
                let a = img.data[i + 3] as f32;
                if a == 255.0 {
                    continue;
                }
                // The shadow is black: what is left of the color is the window's.
                let own = ((a - shadow) / (255.0 - shadow)).clamp(0.0, 1.0);
                for c in 0..3 {
                    let v = if own > 0.0 { img.data[i + c] as f32 * a / 255.0 / own } else { 0.0 };
                    img.data[i + c] = v.min(255.0) as u8;
                }
                img.data[i + 3] = (own * 255.0).round() as u8;
            }
        }
    }
}

pub enum Shot {
    Rgb(Rgb),
    Rgba(Rgba),
}

impl Shot {
    pub fn size(&self) -> (u32, u32) {
        match self {
            Shot::Rgb(s) => (s.w, s.h),
            Shot::Rgba(s) => (s.w, s.h),
        }
    }

    pub fn png(&self) -> Result<Vec<u8>, String> {
        match self {
            Shot::Rgb(s) => edit::encode_png(s),
            Shot::Rgba(s) => edit::encode(s.w, s.h, png::ColorType::Rgba, &s.data),
        }
    }

    fn stamp(&mut self, arrow: &Arrow, from: (f64, f64), scale: f32) {
        let size = self.size();
        match self {
            Shot::Rgb(s) => arrow.stamp(&mut s.data, size, 3, from, scale),
            Shot::Rgba(s) => arrow.stamp(&mut s.data, size, 4, from, scale),
        }
    }
}

// ------------------------------------------------------------ picking

/// What the user chose, on which monitor.
#[derive(Clone, Debug, PartialEq)]
enum Picked {
    Area(Rect),
    Lasso(Vec<(i32, i32)>),
    Window(u64, Rect),
    Point((i32, i32)),
}

impl Picked {
    fn rect(&self, bounds: Rect) -> Rect {
        match self {
            Picked::Area(r) | Picked::Window(_, r) => *r,
            Picked::Lasso(p) => lasso::bounds(p, bounds),
            Picked::Point((x, y)) => Rect::new(*x, *y, 1, 1),
        }
    }
}

/// The selection being made: the pointer, the overlay and the bar.
struct Session<'a> {
    desk: &'static dyn Desk,
    want: Want,
    frozen: &'a Frozen,
    panes: &'a mut Panes,
    picker: Picker<'a>,
    adjust: Option<Adjust>,
    /// A monitor, or a window that moves: chosen, with nothing to adjust.
    whole: Option<Picked>,
    config: Config,
    /// The camera's window, on the monitor of the bar (logical).
    camera: Option<Rect>,
    /// The button is down: the pointer stays on the monitor it started on.
    down: Option<usize>,
    /// The last click, for a double one.
    click: Option<(Instant, (i32, i32))>,
    size: Option<(String, Rc<Pixmap>)>,
    knob: Option<Rc<Pixmap>>,
    /// What begins the recording, and what of it is lit.
    controls: Option<Controls>,
    lit: Lit,
}

impl<'a> Session<'a> {
    fn mode(&self) -> Mode {
        match self.want {
            Want::Bar => self.config.mode,
            _ => Mode::Rectangle,
        }
    }

    fn scale(&self, p: (i32, i32)) -> f32 {
        self.frozen.places[self.frozen.monitor(p)].scale()
    }

    /// Finished, or it waits: a video always, until it is told to begin, and a
    /// photo on request, to adjust it.
    fn finish(&mut self, sel: Selection) -> Option<Picked> {
        let bounds = self.frozen.bounds();
        let window = |r: Rect| self.frozen.windows.iter().find(|(_, w)| *w == r).map(|(id, _)| *id);
        let picked = match sel {
            Selection::Rect(r) if self.mode() == Mode::Window => {
                window(r).map_or(Picked::Area(r), |id| Picked::Window(id, r))
            }
            Selection::Rect(r) => Picked::Area(r),
            Selection::Lasso(points) => Picked::Lasso(points),
        };
        let waits = self.want == Want::Bar
            && match self.config.kind {
                Kind::Video => true,
                Kind::Photo => self.config.adjust && self.mode() == Mode::Rectangle,
            };
        if !waits {
            return Some(picked);
        }
        let r = picked.rect(bounds);
        // One for the editor takes the window itself, which moves.
        let whole = self.mode() == Mode::Full || (self.config.project && matches!(picked, Picked::Window(..)));
        self.whole = whole.then_some(picked);
        self.panes.clear_stroke();
        self.adjust = Some(Adjust::new(r, self.frozen.places[self.frozen.monitor((r.x, r.y))].at));
        snip::ready(true);
        None
    }

    fn input(&mut self, i: Input) -> Result<(), Option<Picked>> {
        match self.picker.input(i) {
            Step::Continue => Ok(()),
            Step::Segment(a, b) => {
                self.panes.stroke(a, b);
                Ok(())
            }
            Step::ClearTrace => {
                self.panes.clear_stroke();
                Ok(())
            }
            Step::Done(None) => Err(None),
            Step::Done(Some(sel)) => match self.finish(sel) {
                Some(p) => Err(Some(p)),
                None => Ok(()),
            },
        }
    }

    fn drop_adjust(&mut self) {
        (self.whole, self.lit) = (None, Lit::default());
        if self.adjust.take().is_some() {
            snip::ready(false);
        }
    }

    /// Take what is waiting: Enter, a double click, the bar's button and the
    /// one by the selection.
    fn begin(&self) -> Result<(), Option<Picked>> {
        match &self.adjust {
            Some(a) => Err(Some(self.whole.clone().unwrap_or(Picked::Area(a.rect)))),
            None => Ok(()),
        }
    }

    /// One of the buttons by the selection.
    fn press(&self, b: Button) -> Result<(), Option<Picked>> {
        match b {
            Button::Record => self.begin(),
            Button::Close => Err(None),
        }
    }

    /// Where they are: with something to record, but not while it is dragged.
    fn controls(&mut self) -> Option<(&mut Controls, Rect)> {
        let sel = self.adjust.as_ref()?.rect;
        if self.want != Want::Bar || self.config.kind != Kind::Video || (self.down.is_some() && self.whole.is_none()) {
            return None;
        }
        let m = self.frozen.monitor((sel.x, sel.y));
        let place = &self.frozen.places[m];
        let scale = place.scale();
        // The bar is on the monitor where the pointer was, and so is the camera.
        let px = |v: i32| (v as f32 * scale).round() as i32;
        let here = m == self.frozen.monitor(self.frozen.pointer);
        let top = if here { px(self.config.covers.into()) } else { 0 };
        let camera = self.camera.filter(|_| here).map(|c| Rect::new(place.at.x + px(c.x), place.at.y + px(c.y), px(c.w), px(c.h)));
        if self.controls.as_ref().is_none_or(|c| c.scale() != scale) {
            self.controls = Some(Controls::new(scale));
        }
        let c = self.controls.as_mut()?;
        let at = c.place(sel, place.at, top, camera);
        Some((c, at))
    }

    fn control(&mut self, p: (i32, i32)) -> Option<Button> {
        self.controls().and_then(|(c, at)| c.hit(at, p))
    }

    /// The only monitor there is, is already chosen.
    fn only(&mut self) -> Result<(), Option<Picked>> {
        let one = self.want == Want::Bar && self.config.kind == Kind::Video && self.mode() == Mode::Full && self.frozen.places.len() == 1;
        if one && self.adjust.is_none() { self.input(Input::Fire) } else { Ok(()) }
    }

    /// Err = finished, with the choice or None when cancelled.
    fn key(&mut self, key: u32, mods: Mods) -> Result<(), Option<Picked>> {
        let step = if mods.ctrl { 10 } else { 1 };
        let by = match key {
            105 => (-step, 0),
            106 => (step, 0),
            103 => (0, -step),
            108 => (0, step),
            ESC => return Err(None),
            k if ENTER.contains(&k) || (k == SPACE && self.lit.key.is_some()) => {
                return match &self.adjust {
                    Some(_) => self.press(self.lit.key.unwrap_or(Button::Record)),
                    None if self.want == Want::Color => Err(Some(Picked::Point(self.picker.pointer))),
                    None if matches!(self.mode(), Mode::Window | Mode::Full) => {
                        let (x, y) = self.picker.pointer;
                        self.input(Input::Press(x, y))?;
                        self.input(Input::Release(x, y))?;
                        // Nothing to adjust: the key is enough for both.
                        if self.whole.is_some() { self.begin() } else { Ok(()) }
                    }
                    None => Ok(()),
                };
            }
            // 1–4: the modes; Tab: photo or video, and with something to record
            // from one of its buttons to the other.
            k @ 2..=5 if self.want == Want::Bar => {
                snip::ui_act(&["mode", Mode::ALL[k as usize - 2].key()]);
                return Ok(());
            }
            TAB if self.controls().is_some() => {
                self.lit.key = Some(Button::next(self.lit.key));
                return Ok(());
            }
            TAB if self.want == Want::Bar => {
                snip::ui_act(&["kind"]);
                return Ok(());
            }
            _ => return Ok(()),
        };
        if let Some(a) = &mut self.adjust {
            if self.whole.is_none() {
                a.nudge(by, mods.shift);
            }
        } else if self.want == Want::Color {
            // Pixel by pixel, where the hand is not steady enough.
            let (x, y) = self.picker.pointer;
            let at = self.frozen.places[self.frozen.monitor((x, y))].at;
            let to = ((x + by.0).clamp(at.x, at.right() - 1), (y + by.1).clamp(at.y, at.bottom() - 1));
            self.input(Input::Motion(to.0, to.1))?;
        }
        Ok(())
    }

    fn button(&mut self, button: u32, pressed: bool) -> Result<(), Option<Picked>> {
        let p = self.picker.pointer;
        match (button, pressed) {
            (RIGHT_BUTTON, true) => return Err(None),
            (LEFT_BUTTON, _) => {}
            _ => return Ok(()),
        }
        if self.want == Want::Color {
            return if pressed { Err(Some(Picked::Point(p))) } else { Ok(()) };
        }
        if let Some(b) = self.control(p).filter(|_| pressed) {
            return self.press(b);
        }
        self.down = pressed.then(|| self.frozen.monitor(p));
        if self.want == Want::Bar && self.mode() != Mode::Window && self.mode() != Mode::Full {
            self.desk.bar(!pressed);
        }
        let reach = (10.0 * self.scale(p)) as i32;
        // Another click on the same window or monitor; elsewhere, a new one.
        let same = self.whole.is_some() && self.picker.highlight() == self.adjust.as_ref().map(|a| a.rect);
        if let Some(a) = &mut self.adjust {
            if !pressed {
                a.release();
                return Ok(());
            }
            let twice = self.click.is_some_and(|(at, q)| {
                at.elapsed() < Duration::from_millis(400) && (q.0 - p.0).abs().max((q.1 - p.1).abs()) < reach
            });
            self.click = Some((Instant::now(), p));
            if same || (self.whole.is_none() && a.press(p, reach)) {
                return if twice && (same || a.part(p, reach) == Some(Part::WHOLE)) { self.begin() } else { Ok(()) };
            }
            // Outside: a new selection.
            self.drop_adjust();
        }
        let i = if pressed { Input::Press(p.0, p.1) } else { Input::Release(p.0, p.1) };
        let r = self.input(i);
        if r.is_ok() && !pressed && self.want == Want::Region {
            // Print: a click without dragging gives up, like Super+S on X11.
            return Err(None);
        }
        r
    }

    fn motion(&mut self, x: i32, y: i32) -> Result<(), Option<Picked>> {
        // The compositor keeps sending the drag to the window it began on.
        let p = match self.down {
            Some(m) => {
                let at = self.frozen.places[m].at;
                (x.clamp(at.x, at.right() - 1), y.clamp(at.y, at.bottom() - 1))
            }
            None => (x, y),
        };
        if let Some(a) = self.adjust.as_mut().filter(|a| a.holding()) {
            a.motion(p);
            self.picker.pointer = p;
            return Ok(());
        }
        self.input(Input::Motion(p.0, p.1))
    }

    /// The bar changed something, or asked to take it or to close.
    fn bar(&mut self) -> Result<(), Option<Picked>> {
        let c = snip::commands();
        if c.cancel {
            return Err(None);
        }
        self.camera = c.camera;
        if self.want != Want::Bar {
            return Ok(());
        }
        let old = std::mem::replace(&mut self.config, c.config);
        if self.config.kind != old.kind {
            self.lit = Lit::default();
        }
        if self.config.cursor != old.cursor {
            let show = self.shows_arrow();
            self.desk.arrow(self.panes, show);
        }
        if self.config.mode != old.mode {
            self.drop_adjust();
            self.panes.clear_stroke();
            self.input(Input::Mode(self.config.mode))?;
        } else if self.whole.is_some() && self.config.kind != old.kind {
            // A photo of it is taken with a click.
            self.drop_adjust();
        } else if self.mode() == Mode::Window && !self.config.project {
            // Not for the editor: the place where the window is.
            self.whole = None;
        }
        if c.accept {
            self.begin()?;
        }
        // Full screen in the menu: with several monitors, a click says which.
        if c.fire && self.frozen.places.len() == 1 {
            self.input(Input::Fire)?;
        }
        self.only()
    }

    fn shows_arrow(&self) -> bool {
        self.config.cursor && self.config.kind == Kind::Photo
    }

    fn draw(&mut self) {
        let pointer = self.picker.pointer;
        self.lit.over = self.control(pointer);
        if self.want == Want::Color {
            let place = &self.frozen.places[self.frozen.monitor(pointer)];
            let sprites = frames()
                .now(self.frozen.number, &place.out)
                .and_then(|img| marks::lens(&img, (pointer.0 - place.at.x, pointer.1 - place.at.y), place.scale()))
                .map(|pm| {
                    let size = (pm.width() as i32, pm.height() as i32);
                    let at = label_position(pointer, size, (20.0 * place.scale()) as i32, place.at);
                    Sprite { at, pixels: Rc::new(pm) }
                });
            self.panes.set_cursor(Cursor::Crosshair);
            self.panes.show(Scene { veil: false, hole: None, sprites: sprites.into_iter().collect() });
            return;
        }
        let mut sprites = Vec::new();
        let hole = match &self.adjust {
            Some(a) => Some(a.rect),
            None => self.picker.highlight(),
        };
        if let Some(r) = hole {
            let place = &self.frozen.places[self.frozen.monitor((r.x, r.y))];
            let scale = place.scale();
            if self.adjust.is_some() && self.whole.is_none() {
                let knob = self.knob.get_or_insert_with(|| Rc::new(marks::knob(scale))).clone();
                let half = knob.width() as i32 / 2;
                sprites.extend(Part::HANDLES.map(|h| {
                    let (x, y) = h.center(r);
                    Sprite { at: (x - half, y - half), pixels: knob.clone() }
                }));
            }
            if self.whole.is_none() && (self.adjust.is_some() || self.picker.mode == Mode::Rectangle) {
                let text = format!("{} × {}", r.w, r.h);
                if self.size.as_ref().is_none_or(|(t, _)| *t != text) {
                    self.size = marks::label(&text, scale).map(|pm| (text, Rc::new(pm)));
                }
                if let Some((_, pm)) = &self.size {
                    let size = (pm.width() as i32, pm.height() as i32);
                    let gap = (12.0 * scale) as i32;
                    let at = match self.adjust {
                        Some(_) => marks::above(r, size, gap, place.at),
                        None => label_position(pointer, size, gap, place.at),
                    };
                    let pixels = pm.clone();
                    let at = match self.controls() {
                        Some((_, there)) => controls::aside(at, size, r, there, scale, place.at),
                        None => at,
                    };
                    sprites.push(Sprite { at, pixels });
                }
            }
        }
        let lit = self.lit;
        // Until they come it has nothing behind it, and is solid.
        let seen = hole.and_then(|sel| {
            let place = &self.frozen.places[self.frozen.monitor((sel.x, sel.y))];
            Some(controls::Seen { frame: frames().now(self.frozen.number, &place.out)?, at: place.at, sel })
        });
        sprites.extend(self.controls().and_then(|(c, at)| c.sprite(at, lit, seen)));
        let reach = (10.0 * self.scale(pointer)) as i32;
        let cursor = match &self.adjust {
            _ if self.whole.is_some() || self.lit.over.is_some() => Cursor::Pointer,
            Some(a) => match a.part(pointer, reach) {
                Some(Part { x: 0, y: 0 }) => Cursor::Move,
                Some(Part { x: 0, .. }) => Cursor::NsResize,
                Some(Part { y: 0, .. }) => Cursor::EwResize,
                Some(Part { x, y }) if x == y => Cursor::NwseResize,
                Some(_) => Cursor::NeswResize,
                None => Cursor::Crosshair,
            },
            None if matches!(self.picker.mode, Mode::Window | Mode::Full) => Cursor::Pointer,
            None => Cursor::Crosshair,
        };
        self.panes.set_cursor(cursor);
        self.panes.show(Scene { veil: true, hole, sprites });
    }

    fn run(&mut self, wake: RawFd) -> Result<Option<Picked>, String> {
        if self.shows_arrow() {
            self.desk.arrow(self.panes, true);
        }
        if let Err(done) = self.only() {
            return Ok(done);
        }
        loop {
            self.draw();
            // The lens waits for the pixels; everything else for the user.
            let limit = (self.want == Want::Color && self.panes.scene().sprites.is_empty()).then(|| Duration::from_millis(30));
            let events = self.panes.wait(wake, limit)?;
            if let Err(done) = self.bar() {
                return Ok(done);
            }
            for ev in events {
                let r = match ev {
                    In::Motion(x, y) => self.motion(x, y),
                    In::Button(b, pressed) => self.button(b, pressed),
                    In::Key(k, mods) => self.key(k, mods),
                    In::Closed => Err(None),
                };
                if let Err(done) = r {
                    return Ok(done);
                }
            }
        }
    }
}

// ------------------------------------------------------------ session

/// Freeze, let the user pick and do what it was for. `clean`: without our
/// own popups in the picture (it was asked from one of them).
pub fn session(want: Want, clean: bool) -> Result<(), String> {
    with_choice(want, clean, |c, wake| {
        if matches!(want, Want::Bar | Want::Region) && c.config.kind == Kind::Photo {
            // A window or a freeform cut has no straight edge to frame.
            let framed = matches!(c.config.mode, Mode::Rectangle | Mode::Full);
            return match shoot(c, wake)? {
                Some(Shot::Rgb(shot)) if framed => super::finish(shot, &super::default_name(&crate::services::prefs::get().watermark)),
                Some(shot) => snip::keep(&shot),
                None => Ok(()),
            };
        }
        deliver(want, c, wake)
    })
    .map(|_| ())
}

/// Print: the region dragged, None when cancelled.
pub fn region() -> Result<Option<Shot>, String> {
    with_choice(Want::Region, false, shoot).map(Option::flatten)
}

fn with_choice<T>(want: Want, clean: bool, f: impl FnOnce(Choice, RawFd) -> Result<T, String>) -> Result<Option<T>, String> {
    let desk = the_desk()?;
    let live = snip::begin()?;
    desk.ready();
    let r = pick(desk, want, clean, live.wake()).and_then(|c| c.map(|c| f(c, live.wake())).transpose());
    if r.is_err() {
        desk.let_go();
    }
    r
}

/// What was picked and where, with what the desktop gave at the end (the
/// window's pixels, the mouse pointer).
struct Choice {
    desk: &'static dyn Desk,
    frozen: Frozen,
    picked: Picked,
    config: Config,
    taken: Taken,
}

impl Choice {
    /// Its pixels, their monitor and where they are on it.
    fn place(&self) -> (Rect, usize, &Place, Rect) {
        let area = self.picked.rect(self.frozen.bounds());
        let m = self.frozen.monitor((area.x, area.y));
        let place = &self.frozen.places[m];
        (area, m, place, Rect::new(area.x - place.at.x, area.y - place.at.y, area.w, area.h))
    }

    fn frame(&self, place: &Place) -> Frame {
        frames().wait(self.frozen.number, &place.out)
    }
}

fn pick(desk: &'static dyn Desk, want: Want, clean: bool, wake: RawFd) -> Result<Option<Choice>, String> {
    let frozen = desk.open(clean, want == Want::Color)?;
    frames().start(frozen.number);
    let mut panes = desk.panes(&frozen, Scene { veil: want != Want::Color, ..Scene::default() })?;
    panes.wait_shown(Duration::from_secs(2))?;
    desk.shown()?;
    if want == Want::Bar {
        let at = &frozen.places[frozen.monitor(frozen.pointer)];
        snip::ui_at("snip-open", Some(&at.out));
    }
    let rects: Vec<Rect> = frozen.windows.iter().map(|(_, r)| *r).collect();
    let monitors: Vec<Rect> = frozen.places.iter().map(|p| p.at).collect();
    let config = match want {
        Want::Bar => snip::config(),
        _ => Config { cursor: crate::services::prefs::get().shot_cursor, ..Config::default() },
    };
    let mode = if want == Want::Bar { config.mode } else { Mode::Rectangle };
    let mut s = Session {
        desk,
        want,
        frozen: &frozen,
        panes: &mut panes,
        picker: Picker::new(mode, frozen.bounds(), &rects, &monitors, frozen.pointer),
        adjust: None,
        whole: None,
        config,
        camera: None,
        down: None,
        click: None,
        size: None,
        knob: None,
        controls: None,
        lit: Lit::default(),
    };
    let picked = s.run(wake);
    let config = s.config;
    snip::ready(false);
    if want == Want::Bar {
        snip::ui("snip-close");
    }
    // Everything leaves the screen first; what is left to ask comes after.
    let photo = matches!(&picked, Ok(Some(_))) && matches!(want, Want::Bar | Want::Region) && config.kind == Kind::Photo;
    let now = photo && config.delay == 0;
    let window = match &picked {
        Ok(Some(Picked::Window(id, _))) if now => Some(*id),
        _ => None,
    };
    let taken = desk.close(panes, End { window, arrow: now && config.cursor, wait: want == Want::Bar && config.kind == Kind::Video });
    match picked? {
        Some(picked) => Ok(Some(Choice { desk, frozen, picked, config, taken: taken? })),
        None => {
            take::look::let_go();
            Ok(None)
        }
    }
}

fn deliver(want: Want, c: Choice, wake: RawFd) -> Result<(), String> {
    let (area, m, place, local) = c.place();
    match want {
        Want::Color => {
            let px = crop(&*c.frame(place)?, local).data;
            reader::color([px[0], px[1], px[2]])
        }
        Want::Text => reader::text(&crop(&*c.frame(place)?, local)),
        Want::Bar | Want::Region if c.config.project => {
            let pick = match c.picked {
                Picked::Window(id, _) => take::Pick::Window(id),
                _ if local == Rect::new(0, 0, place.at.w, place.at.h) => take::Pick::Display(Some(place.out.clone())),
                _ => take::Pick::Area(c.frozen.logical(m, area)),
            };
            let mut o = take::options(pick, c.config.audio.system, c.config.audio.mic);
            (o.countdown, o.hide) = (c.config.delay, c.config.hide);
            if !c.config.camera {
                o.camera = None;
            }
            // The bar takes a moment to leave.
            std::thread::sleep(Duration::from_millis(200));
            take::start(o)
        }
        Want::Bar | Want::Region => {
            if !record::countdown(c.config.delay, wake) {
                return Ok(());
            }
            let target = if local == Rect::new(0, 0, place.at.w, place.at.h) {
                record::Target::Monitor(place.out.clone())
            } else {
                record::Target::Region(record::even(c.frozen.logical(m, area)))
            };
            // The bar takes a moment to leave.
            std::thread::sleep(Duration::from_millis(200));
            record::start_gnome(target, c.config.audio, c.config.cursor)
        }
    }
}

/// The photo: from the frozen screen, or with a delay from the one there is
/// once it passes. None: cancelled meanwhile.
fn shoot(mut c: Choice, wake: RawFd) -> Result<Option<Shot>, String> {
    let taken = std::mem::take(&mut c.taken);
    let (_, m, place, local) = c.place();
    let s = place.scale();
    let origin = c.frozen.origins[m];
    let from = (origin.0 as f64 + local.x as f64 / s as f64, origin.1 as f64 + local.y as f64 / s as f64);
    let delayed = c.config.delay > 0;
    if !record::countdown(c.config.delay, wake) {
        return Ok(None);
    }
    let (mut shot, arrow) = match (&c.picked, delayed) {
        (Picked::Window(id, _), _) => {
            let (window, seen) = match taken.window {
                Some(w) if !delayed => (w, c.frame(place).ok().map(|f| crop(&f, local))),
                _ => (c.desk.window(Some(*id))?.0, None),
            };
            (window_shot(window, s, seen)?, taken.arrow.and_then(|a| Arrow::read(a, s)))
        }
        (_, true) => {
            let now = c.desk.screen(Some(&place.out), c.config.cursor)?;
            let arrow = now.arrow.and_then(|a| Arrow::read(a, now.scale));
            (cut(&now.pixels, local, &c.picked, place.at), arrow)
        }
        (_, false) => (cut(&*c.frame(place)?, local, &c.picked, place.at), taken.arrow.and_then(|a| Arrow::read(a, s))),
    };
    if let Some(a) = arrow {
        shot.stamp(&a, from, s);
    }
    Ok(Some(shot))
}

/// A window by itself. With a fractional scale GNOME hands it over at the
/// next whole one: `seen`, the same place of the frozen screen, has the real
/// pixels when nothing covered it.
fn window_shot(window: Window, scale: f32, seen: Option<Rgb>) -> Result<Shot, String> {
    let img = window.pixels.read()?;
    let mut img = Rgba { w: img.width(), h: img.height(), data: img.into_raw() };
    let px = |size: Option<f64>, have: u32| size.map_or(have, |n| (n * scale as f64).round() as u32).max(1);
    let real = (px(window.size.0, img.w), px(window.size.1, img.h));
    let grown = img.w as f32 / real.0 as f32;
    if window.shadowed {
        clean_corners(&mut img, (24.0 * scale * grown) as u32);
    }
    if (img.w, img.h) != real {
        img = shrink(img, real)?;
        if let Some(seen) = seen.filter(|s| (s.w, s.h) == real && same_picture(&img, s)) {
            for (p, q) in img.data.as_chunks_mut::<4>().0.iter_mut().zip(seen.data.as_chunks::<3>().0) {
                if p[3] == 255 {
                    p[..3].copy_from_slice(q);
                }
            }
        }
    }
    // Square and opaque: a smaller file without the alpha.
    Ok(if img.data.as_chunks::<4>().0.iter().all(|p| p[3] == 255) {
        let data = img.data.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
        Shot::Rgb(Rgb { w: img.w, h: img.h, data })
    } else {
        Shot::Rgba(img)
    })
}

/// Resize without the dark edge that averaging transparent pixels leaves.
fn shrink(mut img: Rgba, (w, h): (u32, u32)) -> Result<Rgba, String> {
    for p in img.data.as_chunks_mut::<4>().0 {
        let a = p[3] as u32;
        p[..3].iter_mut().for_each(|c| *c = ((*c as u32 * a + 127) / 255) as u8);
    }
    let img = RgbaImage::from_raw(img.w, img.h, img.data).ok_or("empty window")?;
    let mut data = image::imageops::resize(&img, w, h, image::imageops::FilterType::Triangle).into_raw();
    for p in data.as_chunks_mut::<4>().0 {
        let a = p[3] as u32;
        if a > 0 {
            p[..3].iter_mut().for_each(|c| *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8);
        }
    }
    Ok(Rgba { w, h, data })
}

/// The frozen screen shows this window there and nothing over it. Resizing
/// only moves the edges of what is drawn, a few pixels in a hundred.
fn same_picture(img: &Rgba, seen: &Rgb) -> bool {
    let pairs = img.data.as_chunks::<4>().0.iter().zip(seen.data.as_chunks::<3>().0);
    let off = pairs.filter(|(p, q)| p[..3].iter().zip(*q).any(|(a, b)| a.abs_diff(*b) > 48)).count();
    off * 12 < seen.data.len() / 3
}

fn cut(full: &Rgb, local: Rect, picked: &Picked, monitor: Rect) -> Shot {
    let shot = crop(full, local);
    if let Picked::Lasso(points) = picked {
        let points: Vec<(i32, i32)> = points.iter().map(|(x, y)| (x - monitor.x, y - monitor.y)).collect();
        if let Some(alpha) = lasso::mask(&points, local) {
            return Shot::Rgba(lasso::cut(&shot, &alpha));
        }
    }
    Shot::Rgb(shot)
}

/// Shift+Print: the monitor under the pointer, without asking.
pub fn full() -> Result<Rgb, String> {
    let cursor = crate::services::prefs::get().shot_cursor;
    let now = the_desk()?.screen(None, cursor)?;
    let mut shot = Shot::Rgb(now.pixels);
    if let Some(a) = now.arrow.and_then(|a| Arrow::read(a, now.scale)) {
        shot.stamp(&a, now.at, now.scale);
    }
    match shot {
        Shot::Rgb(s) => Ok(s),
        Shot::Rgba(_) => unreachable!("full() makes an Rgb"),
    }
}

/// Alt+Print: the active window.
pub fn window() -> Result<(), String> {
    let (window, scale) = the_desk()?.window(None)?;
    snip::keep(&window_shot(window, scale, None)?)
}

pub fn copy_file(path: &Path) -> Result<(), String> {
    the_desk()?.copy_file(path)
}

pub fn copy_text(text: &str) -> Result<(), String> {
    the_desk()?.copy_text(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn two() -> Frozen {
        Frozen::parse(&json!({
            "numero": 3,
            "monitores": [
                {"out": "eDP-1", "x": 0, "y": 0, "w": 2048, "h": 1280, "escala": 1.25, "ancho": 2560, "alto": 1600},
                {"out": "HDMI-1", "x": 2048, "y": 100, "w": 1920, "h": 1080, "escala": 1, "ancho": 1920, "alto": 1080},
            ],
            "ventanas": [
                {"id": 7, "x": 1948, "y": 200, "w": 200, "h": 100},
                {"id": 8, "x": 100, "y": 100, "w": 400, "h": 300},
            ],
            "puntero": {"x": 2058.0, "y": 110.0},
        }))
        .unwrap()
    }

    /// Nothing here gets to the desktop.
    struct Nowhere;

    impl Desk for Nowhere {
        fn open(&self, _: bool, _: bool) -> Result<Frozen, String> {
            unreachable!()
        }
        fn panes(&self, _: &Frozen, _: Scene) -> Result<Panes, String> {
            unreachable!()
        }
        fn shown(&self) -> Result<(), String> {
            unreachable!()
        }
        fn bar(&self, _: bool) {}
        fn arrow(&self, _: &mut Panes, _: bool) {}
        fn close(&self, _: Panes, _: End) -> Result<Taken, String> {
            unreachable!()
        }
        fn let_go(&self) {}
        fn window(&self, _: Option<u64>) -> Result<(Window, f32), String> {
            unreachable!()
        }
        fn screen(&self, _: Option<&str>, _: bool) -> Result<Screen, String> {
            unreachable!()
        }
        fn copy_file(&self, _: &Path) -> Result<(), String> {
            unreachable!()
        }
        fn copy_text(&self, _: &str) -> Result<(), String> {
            unreachable!()
        }
    }

    /// What the user does with the capture bar on `config`, on both monitors.
    fn using(config: Config, f: impl FnOnce(&mut Session)) {
        let frozen = two();
        let (mut panes, _other) = Panes::nowhere(frozen.places.clone());
        let rects: Vec<Rect> = frozen.windows.iter().map(|(_, r)| *r).collect();
        let monitors: Vec<Rect> = frozen.places.iter().map(|p| p.at).collect();
        f(&mut Session {
            desk: &Nowhere,
            want: Want::Bar,
            frozen: &frozen,
            panes: &mut panes,
            picker: Picker::new(config.mode, frozen.bounds(), &rects, &monitors, frozen.pointer),
            adjust: None,
            whole: None,
            config,
            camera: None,
            down: None,
            click: None,
            size: None,
            knob: None,
            controls: None,
            lit: Lit::default(),
        });
    }

    fn video(mode: Mode, project: bool) -> Config {
        Config { mode, project, kind: Kind::Video, covers: 80, ..Config::default() }
    }

    type Done = Result<(), Option<Picked>>;

    fn drag(s: &mut Session, from: (i32, i32), to: (i32, i32)) -> Done {
        s.motion(from.0, from.1)?;
        s.button(LEFT_BUTTON, true)?;
        s.motion(to.0, to.1)?;
        s.draw();
        s.button(LEFT_BUTTON, false)?;
        s.draw();
        Ok(())
    }

    /// Choose something in this mode, which does not begin yet.
    fn choose(s: &mut Session, mode: Mode) {
        let to = if mode == Mode::Rectangle { (900, 700) } else { (300, 300) };
        assert_eq!(drag(s, (300, 300), to), Ok(()));
        assert!(s.controls().is_some(), "{mode:?}");
    }

    fn middle(s: &mut Session, b: Button) -> (i32, i32) {
        let (c, at) = s.controls().unwrap();
        let on = |p: &(i32, i32)| c.hit(at, *p) == Some(b);
        let all: Vec<_> = (at.x..at.right()).map(|x| (x, at.y + at.h / 2)).filter(on).collect();
        all[all.len() / 2]
    }

    fn click(s: &mut Session, b: Button) -> Done {
        let p = middle(s, b);
        s.motion(p.0, p.1)?;
        s.draw();
        assert_eq!(s.lit.over, Some(b));
        s.button(LEFT_BUTTON, true)
    }

    const NONE: Mods = Mods { shift: false, ctrl: false };

    #[test]
    fn a_click_on_record_is_enter_whatever_is_recorded() {
        for (mode, project, want) in [
            (Mode::Rectangle, true, Picked::Area(Rect::new(300, 300, 601, 401))),
            (Mode::Rectangle, false, Picked::Area(Rect::new(300, 300, 601, 401))),
            (Mode::Window, true, Picked::Window(8, Rect::new(125, 125, 500, 375))),
            (Mode::Window, false, Picked::Area(Rect::new(125, 125, 500, 375))),
            (Mode::Full, true, Picked::Area(Rect::new(0, 0, 2560, 1600))),
            (Mode::Full, false, Picked::Area(Rect::new(0, 0, 2560, 1600))),
        ] {
            using(video(mode, project), |s| {
                choose(s, mode);
                let begins = Err(Some(want));
                assert_eq!(click(s, Button::Record), begins, "{mode:?}");
                assert_eq!(s.key(ENTER[0], NONE), begins, "{mode:?}");
                // The keyboard gets to it, and Enter and the space bar press it.
                s.key(TAB, NONE).unwrap();
                assert_eq!(s.lit.key, Some(Button::Record));
                assert_eq!((s.key(ENTER[0], NONE), s.key(SPACE, NONE)), (begins.clone(), begins));
                // And to the way out, which is Escape.
                s.key(TAB, NONE).unwrap();
                assert_eq!((s.lit.key, s.key(ENTER[0], NONE)), (Some(Button::Close), Err(None)));
                assert_eq!((click(s, Button::Close), s.key(ESC, NONE)), (Err(None), Err(None)));
            });
        }
    }

    #[test]
    fn what_was_chosen_can_be_chosen_again() {
        // Another region, out of the first one and of its buttons.
        using(video(Mode::Rectangle, true), |s| {
            choose(s, Mode::Rectangle);
            s.key(TAB, NONE).unwrap();
            assert_eq!(drag(s, (1200, 300), (1400, 500)), Ok(()));
            assert_eq!(s.lit.key, None);
            assert_eq!(s.key(ENTER[0], NONE), Err(Some(Picked::Area(Rect::new(1200, 300, 201, 201)))));
        });
        // The other monitor, with the buttons on it and at its scale.
        using(video(Mode::Full, true), |s| {
            choose(s, Mode::Full);
            assert_eq!(drag(s, (3000, 300), (3000, 300)), Ok(()));
            let (c, at) = s.controls().unwrap();
            assert_eq!((c.scale(), s.frozen.places[1].at.contains(at.x, at.y)), (1.0, true));
            assert_eq!(click(s, Button::Record), Err(Some(Picked::Area(Rect::new(2560, 0, 1920, 1080)))));
        });
        // Twice on the same one begins too.
        using(video(Mode::Full, true), |s| {
            choose(s, Mode::Full);
            s.click = None;
            assert_eq!(s.button(LEFT_BUTTON, true), Ok(()));
            assert_eq!(s.button(LEFT_BUTTON, false), Ok(()));
            assert!(s.controls().is_some());
            assert_eq!(s.button(LEFT_BUTTON, true), Err(Some(Picked::Area(Rect::new(0, 0, 2560, 1600)))));
        });
    }

    #[test]
    fn enter_alone_is_enough_for_a_monitor_and_a_window() {
        for (mode, want) in [(Mode::Full, Rect::new(2560, 0, 1920, 1080)), (Mode::Window, Rect::new(2560, 100, 100, 100))] {
            using(video(mode, true), |s| {
                s.motion(2570, 110).unwrap();
                let Err(Some(p)) = s.key(ENTER[0], NONE) else { panic!("{mode:?}") };
                assert_eq!(p.rect(s.frozen.bounds()), want);
            });
        }
    }

    #[test]
    fn there_are_buttons_only_with_something_to_record() {
        using(video(Mode::Rectangle, true), |s| {
            s.draw();
            assert!(s.controls().is_none());
            // Not while it is dragged, which they would follow.
            s.motion(300, 300).unwrap();
            s.button(LEFT_BUTTON, true).unwrap();
            s.motion(900, 700).unwrap();
            assert!(s.controls().is_none());
            s.button(LEFT_BUTTON, false).unwrap();
            assert!(s.controls().is_some());
            s.motion(600, 500).unwrap();
            s.button(LEFT_BUTTON, true).unwrap();
            assert!(s.controls().is_none());
        });
        // A photo has none, and is taken as always.
        for mode in [Mode::Rectangle, Mode::Window, Mode::Full] {
            using(Config { kind: Kind::Photo, ..video(mode, true) }, |s| {
                assert!(matches!(drag(s, (300, 300), (400, 400)), Err(Some(_))), "{mode:?}");
            });
        }
        using(Config { kind: Kind::Photo, adjust: true, ..video(Mode::Rectangle, true) }, |s| {
            drag(s, (300, 300), (900, 700)).unwrap();
            assert!(s.adjust.is_some() && s.controls().is_none());
        });
    }

    #[test]
    fn a_session_without_a_desk_has_no_frozen_screen() {
        assert!(desk().is_none());
        assert!(full().is_err() && window().is_err() && copy_text("x").is_err());
        // Without the extension, the one of whoever answers here.
        hypr::pretend(&[hypr::captura::OPEN]);
        assert!(desk().is_some());
        hypr::pretend(&[]);
    }

    #[test]
    fn monitors_go_side_by_side_in_real_pixels() {
        let f = two();
        assert_eq!(f.places[1].at, Rect::new(2560, 0, 1920, 1080));
        assert_eq!(f.pointer, (2570, 10));
        assert_eq!(f.bounds(), Rect::new(0, 0, 4480, 1600));
        // The window between both monitors is a piece on each, in its scale.
        assert_eq!(f.windows[0], (7, Rect::new(2435, 250, 125, 125)));
        assert_eq!(f.windows[1], (7, Rect::new(2560, 100, 100, 100)));
        assert_eq!(f.windows[2], (8, Rect::new(125, 125, 500, 375)));
    }

    #[test]
    fn a_region_goes_back_to_the_desktop() {
        let f = two();
        assert_eq!(f.logical(0, Rect::new(125, 250, 500, 250)), Rect::new(100, 200, 400, 200));
        assert_eq!(f.logical(1, Rect::new(2570, 20, 300, 200)), Rect::new(2058, 120, 300, 200));
        // Between two logical pixels: inside what was asked, not over it.
        let r = f.logical(0, Rect::new(101, 101, 100, 100));
        assert_eq!(r, Rect::new(81, 81, 80, 80));
    }

    #[test]
    fn crops_rows() {
        let img = Rgb { w: 3, h: 2, data: (0..18).collect() };
        let c = crop(&img, Rect::new(1, 0, 2, 2));
        assert_eq!((c.w, c.h), (2, 2));
        assert_eq!(c.data, [3, 4, 5, 6, 7, 8, 12, 13, 14, 15, 16, 17]);
    }

    #[test]
    fn corners_lose_the_shadow_and_keep_the_window() {
        // 4x4: the corner is shadow, then half covered by white, then white.
        let mut img = Rgba { w: 4, h: 4, data: vec![255; 64] };
        img.data[..4].copy_from_slice(&[0, 0, 0, 51]);
        img.data[4..8].copy_from_slice(&[212, 212, 212, 153]);
        clean_corners(&mut img, 2);
        assert_eq!(img.data[3], 0);
        assert_eq!(img.data[7], 128);
        assert!(img.data[4] >= 250, "{:?}", &img.data[4..8]);
        assert_eq!(img.data[8..12], [255; 4]);
        // Square corners are left alone.
        assert_eq!(img.data[60..], [255; 4]);
    }

    #[test]
    fn shrinking_keeps_the_color_of_the_edges() {
        // White next to transparent: gray would mean the black leaked in.
        let mut data = vec![255u8; 4 * 2 * 4];
        for p in data.as_chunks_mut::<4>().0.iter_mut().step_by(4) {
            *p = [0; 4];
        }
        let s = shrink(Rgba { w: 4, h: 2, data }, (2, 1)).unwrap();
        assert!(s.data[0] > 250 && s.data[3] < 255, "{:?}", s.data);
        assert_eq!(s.data[4..], [255; 4]);
    }

    #[test]
    fn a_covered_window_is_not_taken_from_the_screen() {
        let img = Rgba { w: 10, h: 10, data: vec![200; 400] };
        let mut seen = Rgb { w: 10, h: 10, data: vec![200; 300] };
        assert!(same_picture(&img, &seen));
        seen.data[..60].fill(20);
        assert!(!same_picture(&img, &seen));
    }

    #[test]
    fn the_pointer_is_drawn_where_it_was() {
        let mut img = RgbaImage::new(1, 1);
        img.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        let a = Arrow { img, at: (11.0, 10.0) };
        let mut shot = Shot::Rgb(Rgb { w: 3, h: 1, data: vec![0; 9] });
        shot.stamp(&a, (10.0, 10.0), 2.0);
        let Shot::Rgb(s) = shot else { unreachable!() };
        assert_eq!(s.data, [0, 0, 0, 0, 0, 0, 255, 0, 0]);
    }
}
