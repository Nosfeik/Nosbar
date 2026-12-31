//! Seeing oneself: the picture of the camera, for the shell to show
//! (`views/notch/cam.rs`), and the camera on before there is a recording.
//!
//! Only one can have the camera, so it is always the same `Camera`: the
//! capture bar turns it on, the countdown keeps it and the recording takes
//! it. What is shown is the last picture its reader left; its file is made
//! of the same ones and doesn't know whether anybody looks.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::json;
use tiny_skia::{IntSize, Pixmap};

use super::camera::{Camera, Feed};
use super::modes::Mode;

/// `{on, w, h, n}`: the camera has a picture, how big, and which one it is
/// (only while somebody looks). `{on, modes}`: a camera said what it offers.
pub const TOPIC: &str = "recorder_camera";
/// It is shown at 30 a second at the most, whatever the camera gives.
const EVERY: Duration = Duration::from_millis(30);
/// From the capture bar that closes to the recording that takes the camera.
const LINGER: Duration = Duration::from_millis(1500);

// ------------------------------------------------------------ the picture

#[derive(Default)]
struct Seen {
    feed: Option<Feed>,
    n: u64,
    told: Option<Instant>,
}

static SEEN: Mutex<Seen> = Mutex::new(Seen { feed: None, n: 0, told: None });
/// Somebody looks: each new picture is told.
static WATCHED: AtomicBool = AtomicBool::new(false);
static HIDDEN: AtomicBool = AtomicBool::new(false);

fn seen_now() -> MutexGuard<'static, Seen> {
    SEEN.lock().unwrap_or_else(|e| e.into_inner())
}

fn closed(f: &Feed) -> bool {
    f.0.lock().unwrap_or_else(|e| e.into_inner()).is_closed()
}

/// The camera of `feed` left a picture. On its reader's thread.
pub(super) fn seen(feed: &Feed, (w, h): (usize, usize)) {
    let mut s = seen_now();
    let new = !s.feed.as_ref().is_some_and(|f| Arc::ptr_eq(f, feed));
    if new {
        hide(false);
        s.feed = Some(feed.clone());
    } else if HIDDEN.load(Ordering::Relaxed) || !WATCHED.load(Ordering::Relaxed) || s.told.is_some_and(|t| t.elapsed() < EVERY) {
        return;
    }
    s.n += 1;
    s.told = Some(Instant::now());
    let n = s.n;
    drop(s);
    crate::bus::publish(TOPIC, &json!({"on": true, "w": w, "h": h, "n": n}));
}

/// It was turned off. What it saw last stays until `forget`.
pub(super) fn gone(feed: &Feed) {
    if seen_now().feed.as_ref().is_some_and(|f| Arc::ptr_eq(f, feed)) {
        crate::bus::publish(TOPIC, &json!({"on": false}));
    }
}

/// A camera said what it offers: its rows of Ajustes are there now.
pub(super) fn learned() {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    // The one that is on says so again with its next picture.
    let on = seen_now().feed.as_ref().is_some_and(|f| !closed(f)) && !HIDDEN.load(Ordering::Relaxed);
    crate::bus::publish(TOPIC, &json!({"on": on, "modes": N.fetch_add(1, Ordering::Relaxed) + 1}));
}

/// The pictures are shown now, or they aren't.
pub fn watch(on: bool) {
    WATCHED.store(on, Ordering::Relaxed);
}

/// This recording would have the window in it: it is not shown, until the
/// next camera.
pub(super) fn hide(on: bool) {
    HIDDEN.store(on, Ordering::Relaxed);
    if on {
        crate::bus::publish(TOPIC, &json!({"on": false}));
    }
}

/// What is recorded of the output with the window, which has to be out of it
/// (`apart`). None: it can be anywhere.
static KEPT_OUT: Mutex<Option<super::log::Box4>> = Mutex::new(None);

pub(super) fn keep_out(of: Option<super::log::Box4>) {
    if of.is_none() {
        go_aside(None);
    }
    *KEPT_OUT.lock().unwrap_or_else(|e| e.into_inner()) = of;
}

pub fn kept_out() -> Option<[f64; 4]> {
    *KEPT_OUT.lock().unwrap_or_else(|e| e.into_inner())
}

/// The output, by its name, where the camera's window and the controls are
/// while another one is recorded.
static ASIDE: Mutex<Option<String>> = Mutex::new(None);

pub(super) fn go_aside(output: Option<String>) {
    *ASIDE.lock().unwrap_or_else(|e| e.into_inner()) = output;
    crate::bus::wake_ui();
}

pub fn aside() -> Option<String> {
    ASIDE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Nobody shows the last one any more.
pub fn forget() {
    let mut s = seen_now();
    if s.feed.as_ref().is_some_and(closed) {
        s.feed = None;
    }
}

/// What the camera sees now in `w`x`h` pixels with round corners, as in a
/// mirror.
pub fn picture(w: u32, h: u32, round: f32) -> Option<Pixmap> {
    let feed = seen_now().feed.clone()?;
    let (size, picture) = {
        let l = feed.0.lock().unwrap_or_else(|e| e.into_inner());
        (l.size?, l.picture.clone())
    };
    mirror(&picture, size, (w, h), round)
}

/// The columns (or rows) of `from` to look at for each of `to`: a few of the
/// ones it covers, which is enough at this size (this runs 30 times a second).
fn steps(from: usize, to: usize) -> (Vec<usize>, usize) {
    let n = from.div_ceil(to).clamp(1, 2);
    let at = |i: usize| (((i as f32 + 0.5) / (to * n) as f32 * from as f32) as usize).min(from - 1);
    ((0..to * n).map(at).collect(), n)
}

fn mirror(yuv: &[u8], (sw, sh): (usize, usize), (w, h): (u32, u32), round: f32) -> Option<Pixmap> {
    let (cw, ch) = (sw.div_ceil(2), sh.div_ceil(2));
    let (dw, dh) = (w as usize, h as usize);
    if dw == 0 || dh == 0 || yuv.len() < sw * sh + 2 * cw * ch {
        return None;
    }
    let (luma, chroma) = yuv.split_at(sw * sh);
    let (cb, cr) = chroma.split_at(cw * ch);
    let ((xs, nx), (ys, ny)) = (steps(sw, dw), steps(sh, dh));
    let mut out = vec![255u8; dw * dh * 4];
    let share = (nx * ny) as i32;
    let mut sums = vec![0i32; dw];
    for (y, line) in out.chunks_exact_mut(dw * 4).enumerate() {
        sums.fill(0);
        let rows = &ys[y * ny..(y + 1) * ny];
        for r in rows {
            let row = &luma[r * sw..(r + 1) * sw];
            for (sum, x) in sums.iter_mut().zip(xs.chunks_exact(nx)) {
                *sum += x.iter().map(|x| i32::from(row[*x])).sum::<i32>();
            }
        }
        let at = rows[ny / 2] / 2 * cw;
        let (cb, cr) = (&cb[at..at + cw], &cr[at..at + cw]);
        // From the other end: what is at my left is at my left.
        for ((px, sum), x) in line.as_chunks_mut::<4>().0.iter_mut().rev().zip(&sums).zip(xs.chunks_exact(nx)) {
            let c = x[nx / 2] / 2;
            let (u, v) = (i32::from(cb[c]) - 128, i32::from(cr[c]) - 128);
            let l = 298 * (sum / share - 16) + 128;
            // BT.601, 16 to 235: what ffmpeg makes of a webcam.
            let to = |v: i32| (v >> 8).clamp(0, 255) as u8;
            (px[0], px[1], px[2]) = (to(l + 409 * v), to(l - 100 * u - 208 * v), to(l + 516 * u));
        }
    }
    corners(&mut out, (dw, dh), round);
    Pixmap::from_vec(out, IntSize::from_wh(w, h)?)
}

/// Round them, each pixel as much as it is inside.
fn corners(px: &mut [u8], (w, h): (usize, usize), round: f32) {
    let r = round.min(w as f32 / 2.0).min(h as f32 / 2.0);
    let n = r.ceil() as usize;
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (r - x as f32 - 0.5, r - y as f32 - 0.5);
            let inside = if dx > 0.0 && dy > 0.0 { (r - dx.hypot(dy) + 0.5).clamp(0.0, 1.0) } else { 1.0 };
            for (x, y) in [(x, y), (w - 1 - x, y), (x, h - 1 - y), (w - 1 - x, h - 1 - y)] {
                let i = (y * w + x) * 4;
                px[i..i + 4].iter_mut().for_each(|v| *v = (f32::from(*v) * inside).round() as u8);
            }
        }
    }
}

// ------------------------------------------------------------ the camera

/// Which camera, and what it is asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Want {
    pub device: String,
    pub mode: Mode,
}

#[derive(Default)]
struct Keep {
    /// By the capture bar, to see oneself in it.
    bar: Option<Want>,
    /// By a recording that is about to start.
    take: Option<Want>,
    on: Option<(Want, Camera)>,
    /// This one couldn't, and why: not again until something else is asked.
    failed: Option<(Want, String)>,
    until: Option<Instant>,
    /// The thread that turns them on and off is there.
    works: bool,
}

struct Shared(Mutex<Keep>, Condvar);
static KEEP: Shared =
    Shared(Mutex::new(Keep { bar: None, take: None, on: None, failed: None, until: None, works: false }), Condvar::new());

impl Keep {
    fn wanted(&self, now: Instant) -> Option<&Want> {
        let lingers = self.until.is_some_and(|t| now < t);
        self.take.as_ref().or(self.bar.as_ref()).or(self.on.as_ref().filter(|_| lingers).map(|(w, _)| w))
    }

    fn couldnt(&self, w: &Want) -> bool {
        self.failed.as_ref().is_some_and(|(f, _)| f == w)
    }
}

/// What to do next.
#[derive(Debug, PartialEq)]
enum Next {
    Open(Want),
    Close,
    /// For something else to be wanted, or until then.
    Wait(Option<Instant>),
    /// None is on and nobody wants one.
    End,
}

impl Keep {
    fn next(&self, now: Instant) -> Next {
        match (self.wanted(now), &self.on) {
            (Some(w), Some((on, _))) if w == on => Next::Wait(self.until.filter(|_| self.take.is_none() && self.bar.is_none())),
            (_, Some(_)) => Next::Close,
            (Some(w), None) if !self.couldnt(w) => Next::Open(w.clone()),
            (Some(_), None) => Next::Wait(None),
            (None, None) => Next::End,
        }
    }
}

fn keep() -> MutexGuard<'static, Keep> {
    KEEP.0.lock().unwrap_or_else(|e| e.into_inner())
}

/// Turning one on takes its time: never on the thread that asks.
fn work() {
    let mut k = keep();
    loop {
        match k.next(Instant::now()) {
            Next::Open(w) => {
                drop(k);
                let r = Camera::open(&w.device, w.mode);
                k = keep();
                match r {
                    Ok(c) => k.on = Some((w, c)),
                    Err(e) => k.failed = Some((w, e)),
                }
                KEEP.1.notify_all();
            }
            Next::Close => {
                let old = k.on.take();
                drop(k);
                drop(old);
                k = keep();
            }
            Next::Wait(until) => {
                let left = until.map_or(Duration::from_secs(3600), |t| t.saturating_duration_since(Instant::now()));
                k = KEEP.1.wait_timeout(k, left).unwrap_or_else(|e| e.into_inner()).0;
            }
            Next::End => {
                (k.works, k.until, k.failed) = (false, None, None);
                return;
            }
        }
    }
}

fn change(f: impl FnOnce(&mut Keep)) {
    let mut k = keep();
    f(&mut k);
    if !k.works && k.next(Instant::now()) != Next::End {
        k.works = std::thread::Builder::new().name("camera keeper".into()).spawn(work).is_ok();
    }
    drop(k);
    KEEP.1.notify_all();
}

/// The capture bar shows this camera, or none. `closes`: with the bar, which
/// may be for a recording that wants the same one in a moment.
pub fn want(camera: Option<Want>, closes: bool) {
    change(|k| {
        if k.bar.is_some() && camera.is_none() {
            k.until = closes.then(|| Instant::now() + LINGER);
        }
        if k.bar != camera {
            k.failed = None;
        }
        k.bar = camera;
    });
}

/// Nothing is recorded after all.
pub fn let_go() {
    change(|k| (k.bar, k.take, k.until) = (None, None, None));
}

/// A recording will want it: on from its countdown.
pub fn hold(camera: Option<Want>) {
    change(|k| (k.take, k.failed) = (camera, None));
}

/// The one `hold` asked for, once it is on. It is the caller's from here.
pub fn take(camera: &Want) -> Result<Camera, String> {
    let mut k = keep();
    if k.take.as_ref() != Some(camera) {
        drop(k);
        hold(Some(camera.clone()));
        k = keep();
    }
    loop {
        if k.on.as_ref().is_some_and(|(_, c)| !c.alive()) {
            // Unplugged meanwhile: it is looked for again.
            k.on = None;
            KEEP.1.notify_all();
        }
        let ours = k.on.as_ref().is_some_and(|(w, _)| w == camera);
        let failed = k.failed.as_ref().filter(|(w, _)| w == camera).map(|(_, e)| e.clone());
        if ours || failed.is_some() {
            (k.bar, k.take, k.until, k.failed) = (None, None, None, None);
            let got = if ours { k.on.take().map(|(_, c)| c) } else { None };
            KEEP.1.notify_all();
            return got.ok_or_else(|| failed.unwrap_or_default());
        }
        if !k.works {
            return Err("camera: no thread".into());
        }
        k = KEEP.1.wait(k).unwrap_or_else(|e| e.into_inner());
    }
}

#[cfg(test)]
mod tests {
    use super::super::modes::USUAL;
    use super::*;

    /// `w`x`h` of one luma per half: left dark, right bright, red chroma on the left.
    fn halves(w: usize, h: usize) -> Vec<u8> {
        let mut p: Vec<u8> = (0..w * h).map(|i| if i % w < w / 2 { 60 } else { 200 }).collect();
        p.extend((0..w / 2 * (h / 2)).map(|_| 128u8));
        p.extend((0..w / 2 * (h / 2)).map(|i| if i % (w / 2) < w / 4 { 220u8 } else { 128 }));
        p
    }

    #[test]
    fn a_mirror() {
        let pm = mirror(&halves(64, 32), (64, 32), (16, 8), 0.0).unwrap();
        let at = |x: u32| pm.pixel(x, 4).unwrap();
        // What the camera has at its left is at the right.
        assert!(at(2).green() > 200 && at(2).red().abs_diff(at(2).green()) < 3, "{:?}", at(2));
        assert!(at(13).red() > 150 && at(13).green() < 60, "{:?}", at(13));
        assert!(pm.pixels().iter().all(|p| p.alpha() == 255));
        // Bigger than it is, and with odd sides.
        assert_eq!(mirror(&halves(64, 32), (64, 32), (200, 101), 0.0).unwrap().width(), 200);
        assert!(mirror(&halves(64, 32)[..64 * 32], (64, 32), (16, 8), 0.0).is_none(), "half a picture");
        assert!(mirror(&halves(64, 32), (64, 32), (0, 8), 0.0).is_none());
    }

    #[test]
    fn white_is_white_and_black_is_black() {
        let flat = |l: u8| mirror(&[vec![l; 16], vec![128; 8]].concat(), (4, 4), (4, 4), 0.0).unwrap().pixel(1, 1).unwrap();
        assert_eq!((flat(16).red(), flat(16).blue()), (0, 0));
        assert_eq!((flat(235).red(), flat(235).green(), flat(235).blue()), (255, 255, 255));
    }

    #[test]
    fn round_corners() {
        let pm = mirror(&halves(64, 32), (64, 32), (64, 32), 8.0).unwrap();
        for (x, y) in [(0, 0), (63, 0), (0, 31), (63, 31)] {
            assert_eq!(pm.pixel(x, y).unwrap().alpha(), 0, "{x} {y}");
        }
        assert_eq!((pm.pixel(8, 0).unwrap().alpha(), pm.pixel(32, 16).unwrap().alpha()), (255, 255));
    }

    fn cam(name: &str) -> Want {
        Want { device: name.into(), mode: USUAL }
    }

    /// Without one that is on: a test has none.
    #[test]
    fn who_wants_it() {
        let now = Instant::now();
        let mut k = Keep::default();
        assert_eq!(k.next(now), Next::End);
        k.bar = Some(cam("a"));
        assert_eq!(k.next(now), Next::Open(cam("a")));
        // A recording goes first.
        k.take = Some(cam("b"));
        assert_eq!(k.next(now), Next::Open(cam("b")));
        k.failed = Some((cam("b"), "busy".into()));
        assert_eq!(k.next(now), Next::Wait(None), "not again");
        k.take = None;
        assert_eq!(k.next(now), Next::Open(cam("a")));
        k.bar = None;
        k.until = Some(now + LINGER);
        assert_eq!(k.next(now), Next::End, "nothing is on to linger");
    }

    #[test]
    fn one_that_is_not_there_says_why() {
        // In a test every camera fails to open.
        let e = take(&cam("/none/look")).err().unwrap();
        assert!(e.contains("test mode") || e.contains("/none/look"), "{e}");
        let k = keep();
        assert!(k.take.is_none() && k.on.is_none());
    }
}
