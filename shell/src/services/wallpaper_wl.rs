//! The wallpaper on Wayland, where there is no root window for feh: one
//! layer surface per output in the `background` layer, showing the current
//! wallpaper scaled to cover the output and cropped in the middle (feh's
//! `--bg-fill`), at the output's own scale. Its own connection and thread;
//! the `wallpaper` service hands it the image (`show`), with the same
//! folder, rotation and accent as on X11.
//!
//! When swaybg, hyprpaper or another wallpaper daemon runs, it is left
//! alone: no surfaces are made (checked at every change).
//!
//! The decoded image is only kept while there is an output to paint; a new
//! output or scale decodes it again.
//!
//! At start there is nothing behind it, so what it showed last is up before
//! the image is read: half as big, from the cache (`First`).
//!
//! A new wallpaper comes in with the transition of Ajustes, which another
//! process draws over these surfaces (`hypr::fondo`): the new picture waits
//! in `next` until that is over, and changes under it. If it can't, this fades
//! by itself (`Veil`): the compositor does the work and nothing is painted.

use super::hypr::fondo::{self, Desk, Order, Painter, Place, Said};
use super::wl;
use std::collections::HashMap;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_output, wl_region, wl_registry, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{delegate_noop, Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::alpha_modifier::v1::client::{wp_alpha_modifier_surface_v1, wp_alpha_modifier_v1};
use wayland_protocols::wp::fractional_scale::v1::client::{wp_fractional_scale_manager_v1, wp_fractional_scale_v1};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::xdg_output::zv1::client::{zxdg_output_manager_v1, zxdg_output_v1};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};

static WAKE: wl::Wake = wl::Wake::new();
/// What is over the wallpaper is ready to go with the one that comes.
static GO: AtomicBool = AtomicBool::new(false);
pub fn go() {
    GO.store(true, Ordering::Release);
    WAKE.signal();
}
/// What to show (None: nothing yet) and a counter of changes.
static WANT: Mutex<(Option<PathBuf>, u64)> = Mutex::new((None, 0));
/// The thread runs (it ends on an error and `show` starts it again).
static RUNNING: AtomicBool = AtomicBool::new(false);

/// Wallpaper daemons that already draw the background.
const OTHERS: &[&str] = &["swaybg", "hyprpaper", "swww-daemon", "awww-daemon", "wpaperd", "mpvpaper", "wbg"];

/// What is up, or on its way.
pub fn shown() -> Option<PathBuf> {
    WANT.lock().unwrap_or_else(|e| e.into_inner()).0.clone()
}

/// Show `path` on every output from now on (starts the thread if it
/// isn't running).
pub fn show(path: PathBuf) {
    {
        let mut w = WANT.lock().unwrap_or_else(|e| e.into_inner());
        w.0 = Some(path);
        w.1 += 1;
    }
    if RUNNING.swap(true, Ordering::AcqRel) {
        WAKE.signal();
        return;
    }
    if let Err(e) = WAKE.init() {
        RUNNING.store(false, Ordering::Release);
        return eprintln!("nosbar: wallpaper: {e}");
    }
    let spawned = thread::Builder::new().name("wl-wallpaper".into()).spawn(|| {
        // A connection that fails once it drew (not a compositor without
        // layer shell) gets a couple more tries before the next `show`.
        for _ in 0..3 {
            let mut drew = false;
            match run(&mut drew) {
                Ok(()) => break,
                Err(e) => eprintln!("nosbar: wallpaper: {e}"),
            }
            if !drew {
                break;
            }
            thread::sleep(std::time::Duration::from_secs(1));
        }
        RUNNING.store(false, Ordering::Release);
    });
    if let Err(e) = spawned {
        RUNNING.store(false, Ordering::Release);
        eprintln!("nosbar: wallpaper: {e}");
    }
}

// ---------------------------------------------------------------- ahead

/// A picture that may be chosen in a moment (the pointer is on it), already
/// cut for the outputs: reading one of 4K takes longer than the click.
#[derive(Default)]
struct Ahead {
    /// The one that is being read, and what the last one asked for is.
    reading: Option<PathBuf>,
    asked: u64,
    ready: Option<(PathBuf, Vec<Cover>)>,
}
/// A size and its pixels.
type Cover = ((u32, u32), Vec<u8>);
static AHEAD: Mutex<Ahead> = Mutex::new(Ahead { reading: None, asked: 0, ready: None });
static READ: std::sync::Condvar = std::sync::Condvar::new();
/// Of the outputs, as they were painted last.
static SIZES: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());
/// The pointer only went by.
const RESTS: std::time::Duration = std::time::Duration::from_millis(80);

fn ahead() -> std::sync::MutexGuard<'static, Ahead> {
    AHEAD.lock().unwrap_or_else(|e| e.into_inner())
}

/// Have `path` at hand; None: nobody is choosing any more.
pub fn expect(path: Option<&Path>) {
    let mut a = ahead();
    a.asked += 1;
    let sizes = SIZES.lock().unwrap_or_else(|e| e.into_inner()).clone();
    // `show` gets it like this.
    let Some(path) = path.and_then(|p| std::fs::canonicalize(p).ok()).filter(|_| !sizes.is_empty()) else {
        a.ready = None;
        return;
    };
    if a.ready.as_ref().is_some_and(|(p, _)| *p == path) {
        return;
    }
    let mine = a.asked;
    drop(a);
    let _ = thread::Builder::new().name("wall-ahead".into()).spawn(move || {
        thread::sleep(RESTS);
        {
            let mut a = ahead();
            if a.asked != mine || a.reading.is_some() {
                return;
            }
            a.reading = Some(path.clone());
        }
        let covers = super::wallpaper::open(&path).map(|img| covers(&img, &sizes));
        let mut a = ahead();
        a.reading = None;
        a.ready = covers.ok().map(|bytes| (path, sizes.into_iter().zip(bytes).collect()));
        READ.notify_all();
    });
}

/// The pixels of `path` in those sizes, if they were read ahead, or as soon as
/// they are.
fn expected(path: &Path, sizes: &[(u32, u32)]) -> Option<Vec<Vec<u8>>> {
    let mut a = ahead();
    // Nothing that was about to be read is any more: this one is.
    a.asked += 1;
    while a.reading.as_deref() == Some(path) {
        a = READ.wait(a).unwrap_or_else(|e| e.into_inner());
    }
    let (_, covers) = a.ready.take().filter(|(p, _)| p == path)?;
    let mut covers: Vec<Option<Cover>> = covers.into_iter().map(Some).collect();
    sizes
        .iter()
        .map(|size| {
            // Two outputs of the same size: the second one is copied.
            let i = covers.iter().position(|c| c.as_ref().is_some_and(|c| c.0 == *size))?;
            let more = sizes.iter().filter(|s| *s == size).count() > 1;
            if more { covers[i].clone().map(|c| c.1) } else { covers[i].take().map(|c| c.1) }
        })
        .collect()
}

fn covers(img: &image::DynamicImage, sizes: &[(u32, u32)]) -> Vec<Vec<u8>> {
    thread::scope(|scope| {
        let all: Vec<_> = sizes.iter().map(|(w, h)| scope.spawn(|| cover(img, *w, *h))).collect();
        all.into_iter().map(|t| t.join().unwrap_or_default()).collect()
    })
}

/// A running wallpaper daemon, by process name.
pub fn other_daemon() -> Option<String> {
    let me = std::process::id().to_string();
    let uid = unsafe { libc::getuid() };
    std::fs::read_dir("/proc").ok()?.flatten().find_map(|e| {
        let name = e.file_name();
        let pid = name.to_str()?;
        if !pid.bytes().all(|b| b.is_ascii_digit()) || pid == me {
            return None;
        }
        use std::os::unix::fs::MetadataExt;
        if e.metadata().ok()?.uid() != uid {
            return None;
        }
        let comm = std::fs::read_to_string(e.path().join("comm")).ok()?;
        let comm = comm.trim();
        OTHERS.contains(&comm).then(|| comm.to_owned())
    })
}

/// The part of the image that covers `w`x`h` (scaled up or down, cropped in
/// the middle), as XRGB8888 bytes.
fn cover(img: &image::DynamicImage, w: u32, h: u32) -> Vec<u8> {
    let fit = img.resize_to_fill(w, h, image::imageops::FilterType::Triangle).to_rgb8();
    let mut out = Vec::with_capacity(w as usize * h as usize * 4);
    for p in fit.pixels() {
        out.extend_from_slice(&[p[2], p[1], p[0], 0xff]);
    }
    out
}

/// What an output showed last, half as big, to have something at once when the
/// bar starts: `cover` for an image as it is now and a size.
struct First(PathBuf);

impl First {
    fn dir() -> PathBuf {
        super::util::cache_dir().join("wallpaper-first")
    }

    fn of(image: &Path, (w, h): (u32, u32)) -> Self {
        let name = super::wallpaper::thumb_path_in(Path::new(""), image);
        Self(Self::dir().join(format!("{}-{w}x{h}.jpg", name.file_stem().unwrap_or_default().to_string_lossy())))
    }

    /// As `cover` gives it, and its size.
    fn read(&self) -> Option<(Vec<u8>, (u32, u32))> {
        let img = self.0.exists().then(|| super::wallpaper::open(&self.0).ok()).flatten()?.into_rgb8();
        let xrgb = img.pixels().flat_map(|p| [p[2], p[1], p[0], 0xff]).collect();
        Some((xrgb, img.dimensions()))
    }

    /// From what `cover` gave.
    fn keep(&self, xrgb: &[u8], (w, h): (u32, u32)) -> Result<(), String> {
        let half = image::RgbImage::from_fn(w / 2, h / 2, |x, y| {
            let at = |x: u32, y: u32| (y as usize * w as usize + x as usize) * 4;
            let four = [at(2 * x, 2 * y), at(2 * x + 1, 2 * y), at(2 * x, 2 * y + 1), at(2 * x + 1, 2 * y + 1)];
            image::Rgb([2, 1, 0].map(|c| (four.iter().map(|i| u32::from(xrgb[i + c])).sum::<u32>() / 4) as u8))
        });
        let mut jpg = Vec::new();
        half.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 88)).map_err(|e| e.to_string())?;
        crate::settings::write_atomic(&self.0, jpg)
    }

    /// Only `these` are left.
    fn only(these: &[Self]) {
        for e in std::fs::read_dir(Self::dir()).into_iter().flatten().flatten() {
            if !these.iter().any(|f| f.0 == e.path()) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

/// The wallpaper as an output of that size had it when it began, half as big, for a process
/// that is not the shell. None: it never had it, and it is in the file.
pub fn first(image: &Path, size: (u32, u32)) -> Option<super::glass_wall::Pixels> {
    let (bytes, size) = First::of(image, size).read()?;
    let fd: OwnedFd = wl::memfd(&bytes).ok()?.into();
    Some(super::glass_wall::Pixels { fd: Arc::new(fd), size })
}

/// The colour that `cover` has all together.
fn average(xrgb: &[u8]) -> [u8; 3] {
    let (mut sum, mut n) = ([0u64; 3], 0);
    // One of each so many: not a divisor of any width.
    for p in xrgb.chunks_exact(4).step_by(211) {
        (sum[0], sum[1], sum[2], n) = (sum[0] + u64::from(p[2]), sum[1] + u64::from(p[1]), sum[2] + u64::from(p[0]), n + 1);
    }
    sum.map(|c| (c / u64::max(n, 1)) as u8)
}

struct Buffer {
    buffer: wl_buffer::WlBuffer,
    pool: wl_shm_pool::WlShmPool,
    /// Also of who looks at what it shows (`glass_wall`).
    fd: Arc<OwnedFd>,
}

impl Buffer {
    fn new(shm: &wl_shm::WlShm, qh: &QueueHandle<State>, w: u32, h: u32, bytes: &[u8]) -> Result<Self, String> {
        let file = wl::memfd(bytes).map_err(|e| e.to_string())?;
        let fd: Arc<OwnedFd> = Arc::new(file.into());
        let pool = shm.create_pool(fd.as_fd(), bytes.len() as i32, qh, ());
        let buffer = pool.create_buffer(0, w as i32, h as i32, (w * 4) as i32, wl_shm::Format::Xrgb8888, qh, ());
        Ok(Self { buffer, pool, fd })
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        self.buffer.destroy();
        self.pool.destroy();
    }
}

struct Surface {
    wl: wl_surface::WlSurface,
    layer: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    viewport: Option<wp_viewport::WpViewport>,
    frac: Option<wp_fractional_scale_v1::WpFractionalScaleV1>,
    /// Logical size from the last configure.
    conf: Option<(u32, u32)>,
    /// What the compositor prefers for this surface.
    pref: Option<f32>,
    /// What it shows: (change counter, physical size).
    shown: Option<(u64, u32, u32)>,
    /// The viewport's logical size now.
    dest: Option<(u32, u32)>,
    /// The buffer on screen.
    buf: Option<Buffer>,
    /// The one that comes in, of which change and its size.
    next: Option<(u64, (u32, u32), Buffer)>,
    /// The fades over it, the oldest first.
    veils: Vec<Veil>,
}

/// The last resort: the new picture over the old one, that the compositor
/// makes less and less transparent. A change in the middle of it puts another
/// one on top and this stays as it is.
struct Veil {
    wl: wl_surface::WlSurface,
    layer: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    viewport: wp_viewport::WpViewport,
    alpha: wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1,
    lasts: Duration,
    /// Since its first frame was seen.
    since: Option<Instant>,
}

impl Veil {
    fn destroy(self) {
        self.alpha.destroy();
        self.viewport.destroy();
        self.layer.destroy();
        self.wl.destroy();
    }
}

impl Surface {
    fn destroy(self) {
        for v in self.veils {
            v.destroy();
        }
        if let Some(v) = &self.viewport {
            v.destroy();
        }
        if let Some(f) = &self.frac {
            f.destroy();
        }
        self.layer.destroy();
        self.wl.destroy();
    }

    /// Put up `one`, or the one that was coming in, and nothing over it.
    fn settle(&mut self, one: Option<(u64, (u32, u32), Buffer)>) {
        let coming = self.next.take();
        if let Some((generation, size, buf)) = one.or(coming) {
            self.put(generation, size, buf);
        }
        for v in self.veils.drain(..) {
            v.destroy();
        }
    }

    /// Put up a picture of the output's own size.
    fn put(&mut self, generation: u64, (pw, ph): (u32, u32), buf: Buffer) {
        let Some((lw, lh)) = self.conf else { return };
        self.wl.attach(Some(&buf.buffer), 0, 0);
        self.wl.damage_buffer(0, 0, pw as i32, ph as i32);
        match &self.viewport {
            Some(v) => {
                v.set_destination(lw as i32, lh as i32);
                self.dest = Some((lw, lh));
            }
            None => self.wl.set_buffer_scale((pw as f32 / lw as f32).round().max(1.0) as i32),
        }
        self.wl.commit();
        // The compositor has the pixels of the one before: they were copied
        // when it was put up.
        self.buf = Some(buf);
        self.shown = Some((generation, pw, ph));
        if std::env::var_os("NOSBAR_WALL_TRACE").is_some() {
            let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
            eprintln!("wl wallpaper {pw}x{ph} logical {lw}x{lh} at {at}");
        }
    }
}

#[derive(Default)]
struct Output {
    wl: Option<wl_output::WlOutput>,
    name: String,
    xdg: Option<zxdg_output_v1::ZxdgOutputV1>,
    mode: (i32, i32),
    logical: Option<(i32, i32)>,
    int_scale: i32,
    ready: bool,
    /// Where the next circle opens (`Place::centre`).
    centre: Option<(f32, f32)>,
    surface: Option<Surface>,
}

impl Output {
    /// The output's pixels, turned like its logical size (a rotated
    /// output reports its mode unrotated). None before the first mode.
    fn physical(&self) -> Option<(u32, u32)> {
        let (w, h) = self.mode;
        if w <= 0 || h <= 0 {
            return None;
        }
        let turned = matches!(self.logical, Some((lw, lh)) if (lw > lh) != (w > h) && lw != lh && w != h);
        Some(if turned { (h as u32, w as u32) } else { (w as u32, h as u32) })
    }

    fn scale(&self) -> f32 {
        let (w, h) = self.mode;
        let w = match self.logical {
            Some((lw, lh)) if (lw > lh) != (w > h) && lw != lh && w != h => h,
            _ => w,
        };
        match self.logical {
            Some((lw, _)) if lw > 0 && w > 0 => w as f32 / lw as f32,
            _ => self.int_scale.max(1) as f32,
        }
    }
}

#[derive(Default)]
struct State {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    layer_shell: Option<zwlr_layer_shell_v1::ZwlrLayerShellV1>,
    xdg_output: Option<zxdg_output_manager_v1::ZxdgOutputManagerV1>,
    viewporter: Option<wp_viewporter::WpViewporter>,
    fractional: Option<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1>,
    alpha: Option<wp_alpha_modifier_v1::WpAlphaModifierV1>,
    outputs: HashMap<u32, Output>,
    /// The painter of the transition that is on.
    change: Option<Change>,
    /// Painters whose work is under them already: they go once the compositor
    /// has it.
    over: Vec<Painter>,
    /// How many painters and how many orders there have been.
    painters: u64,
    orders: u64,
    /// How many of them couldn't, in a row.
    failed: u32,
    last: Option<&'static str>,
    /// For which change it was seen whether somebody else draws it.
    looked: Option<(u64, bool)>,
    /// The change whose image doesn't open.
    bad: Option<u64>,
    /// Of what was just painted, to say it once it is on its way.
    color: Option<[u8; 3]>,
    /// There is more to paint.
    more: bool,
}

struct Change {
    painter: Painter,
    id: u64,
    order: u64,
    /// It should be over by then.
    until: Instant,
}

/// An output with something new to show.
struct Job {
    global: u32,
    size: (u32, u32),
    /// Over a picture of the same size: it comes in.
    comes_in: bool,
}

/// How this change goes.
#[derive(Clone, Copy)]
struct Plan {
    kind: &'static str,
    dir: (f32, f32),
    ms: u32,
    dice: u32,
}

/// What the painters say, and which one.
type Words = (u64, Said);

/// To start the painter and make its first frame, or to stop when nobody
/// asks for more of them.
const SETTING_UP: Duration = Duration::from_secs(3);
/// Painters that can fail in a row before it stops trying.
const TRIES: u32 = 2;

impl State {
    fn out_of(&mut self, surface: &wayland_client::backend::ObjectId) -> Option<&mut Output> {
        self.outputs
            .values_mut()
            .find(|o| o.surface.as_ref().is_some_and(|s| s.wl.id() == *surface))
    }

    /// A surface that covers all of `out`, behind everything.
    fn layer(&self, qh: &QueueHandle<State>, out: &wl_output::WlOutput, namespace: &str) -> Option<(wl_surface::WlSurface, zwlr_layer_surface_v1::ZwlrLayerSurfaceV1)> {
        let wl = self.compositor.as_ref()?.create_surface(qh, ());
        let layer = self.layer_shell.as_ref()?.get_layer_surface(
            &wl,
            Some(out),
            zwlr_layer_shell_v1::Layer::Background,
            namespace.into(),
            qh,
            wl.id(),
        );
        use zwlr_layer_surface_v1::Anchor;
        layer.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
        layer.set_exclusive_zone(-1);
        layer.set_size(0, 0);
        layer.set_keyboard_interactivity(zwlr_layer_surface_v1::KeyboardInteractivity::None);
        // Clicks on the desktop go to the compositor, not to us.
        let region = self.compositor.as_ref()?.create_region(qh, ());
        wl.set_input_region(Some(&region));
        region.destroy();
        Some((wl, layer))
    }

    fn surface(&self, qh: &QueueHandle<State>, out: &wl_output::WlOutput) -> Option<Surface> {
        let (wl, layer) = self.layer(qh, out, "nosbar-wallpaper")?;
        let viewport = self.viewporter.as_ref().map(|v| v.get_viewport(&wl, qh, ()));
        let frac = self.fractional.as_ref().map(|f| f.get_fractional_scale(&wl, qh, wl.id()));
        wl.commit();
        Some(Surface { wl, layer, viewport, frac, conf: None, pref: None, shown: None, dest: None, buf: None, next: None, veils: Vec::new() })
    }

    /// The outputs that don't show change `generation` yet, nor wait for it.
    /// True with them if some doesn't know its size.
    fn due(&mut self, generation: u64) -> (Vec<Job>, bool) {
        let (mut jobs, mut pending) = (Vec::new(), false);
        for (global, o) in &mut self.outputs {
            let (scale, physical) = (o.scale(), o.physical());
            let Some(s) = o.surface.as_mut() else { continue };
            let Some((lw, lh)) = s.conf.filter(|(w, h)| *w > 0 && *h > 0) else {
                pending = true;
                continue;
            };
            // With a viewport the buffer is the output's own pixels: a scale
            // change only moves the logical size, so the picture stays and
            // only its destination changes (no repaint, no rounding gap).
            let scaled = |by: f32| ((lw as f32 * by).round() as u32, (lh as f32 * by).round() as u32);
            let size = match (&s.viewport, physical) {
                (Some(_), Some(size)) => size,
                (Some(_), None) => scaled(s.pref.unwrap_or(scale)),
                (None, _) => scaled(scale.ceil()),
            };
            if let (Some(v), true) = (&s.viewport, s.shown.is_some() && s.dest != Some((lw, lh))) {
                v.set_destination(lw as i32, lh as i32);
                s.wl.commit();
                s.dest = Some((lw, lh));
                if std::env::var_os("NOSBAR_WALL_TRACE").is_some() {
                    eprintln!("wl wallpaper same picture now logical {lw}x{lh}");
                }
            }
            let up = s.shown.is_some_and(|(g, w, h)| g == generation && (w, h) == size);
            let waits = s.next.as_ref().is_some_and(|n| (n.0, n.1) == (generation, size));
            if !up && !waits {
                let comes_in = s.viewport.is_some() && s.shown.is_some_and(|(_, w, h)| (w, h) == size);
                jobs.push(Job { global: *global, size, comes_in });
            }
        }
        (jobs, pending)
    }

    /// Make, paint or drop the surfaces for what is wanted now.
    fn sync(&mut self, qh: &QueueHandle<State>, image: &mut Option<(PathBuf, image::DynamicImage)>, words: &Sender<Words>) {
        let (path, generation) = WANT.lock().unwrap_or_else(|e| e.into_inner()).clone();
        // It looks at every process: once for each change, not in every turn.
        if self.looked.is_none_or(|(g, _)| g != generation) {
            let other = other_daemon();
            if let Some(name) = &other {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| eprintln!("nosbar: wallpaper: {name} draws the background, not drawing it here"));
            }
            self.looked = Some((generation, other.is_some()));
        }
        let Some(path) = path.filter(|_| self.looked.is_none_or(|(_, other)| !other)) else {
            for o in self.outputs.values_mut() {
                if let Some(s) = o.surface.take() {
                    s.destroy();
                }
            }
            (*image, self.change) = (None, None);
            super::glass_wall::shows(None, Vec::new(), Duration::ZERO);
            return;
        };
        let missing: Vec<u32> =
            self.outputs.iter().filter(|(_, o)| o.ready && o.surface.is_none()).map(|(g, _)| *g).collect();
        for g in missing {
            let Some(out) = self.outputs[&g].wl.clone() else { continue };
            let s = self.surface(qh, &out);
            if let Some(o) = self.outputs.get_mut(&g) {
                o.surface = s;
            }
        }
        let Some(shm) = self.shm.clone() else { return };
        let (mut jobs, pending) = self.due(generation);
        if jobs.is_empty() || self.bad == Some(generation) {
            return;
        }
        // An output with nothing on it: what is in the cache, and the image
        // in the next turn.
        let mut firsts = Vec::new();
        for job in &jobs {
            let Some(o) = self.outputs.get_mut(&job.global) else { continue };
            let (output, size, scale) = (o.name.clone(), o.physical(), o.scale());
            let Some(s) = o.surface.as_mut() else { continue };
            if s.buf.is_some() || s.viewport.is_none() {
                continue;
            }
            let Some((bytes, (w, h))) = First::of(&path, job.size).read() else { continue };
            if let Ok(buf) = Buffer::new(&shm, qh, w, h, &bytes) {
                let px = Some(super::glass_wall::Pixels { fd: buf.fd.clone(), size: (w, h) });
                firsts.extend(size.map(|size| super::glass_wall::Shown { output, size, scale, px }));
                s.put(generation, (w, h), buf);
                (s.shown, self.more) = (None, true);
            }
        }
        if self.more {
            // The glass too, or it is a flat color until the whole picture is read.
            super::glass_wall::shows(Some(&path), firsts, Duration::ZERO);
            return;
        }
        let plan = self.plan(&mut jobs);
        if let Some(plan) = plan {
            // It gets ready while the picture is read.
            self.painter(plan, words);
        }
        let sizes: Vec<(u32, u32)> = jobs.iter().map(|j| j.size).collect();
        let ahead = expected(&path, &sizes);
        if ahead.is_none() && image.as_ref().is_none_or(|(p, _)| *p != path) {
            match super::wallpaper::open(&path) {
                Ok(img) => *image = Some((path.clone(), img)),
                Err(e) => {
                    eprintln!("nosbar: wallpaper: {e}");
                    self.bad = Some(generation);
                    // Unless it still goes to the one before.
                    self.change.take_if(|c| c.order == 0);
                    return;
                }
            }
        }
        let bytes = match (ahead, image.as_ref()) {
            (Some(bytes), _) => bytes,
            (None, Some((_, img))) => covers(img, &sizes),
            (None, None) => return,
        };
        {
            let mut all = SIZES.lock().unwrap_or_else(|e| e.into_inner());
            *all = self.outputs.values().filter_map(|o| o.surface.as_ref()?.shown).map(|(_, w, h)| (w, h)).chain(sizes.iter().copied()).collect();
            all.sort_unstable();
            all.dedup();
        }
        let color = bytes.first().map(|b| average(b));
        for (job, bytes) in jobs.iter().zip(&bytes) {
            let (w, h) = job.size;
            let made = Buffer::new(&shm, qh, w, h, bytes);
            let Some(s) = self.outputs.get_mut(&job.global).and_then(|o| o.surface.as_mut()) else { continue };
            match made {
                Ok(buf) if job.comes_in => s.next = Some((generation, job.size, buf)),
                Ok(buf) => s.settle(Some((generation, job.size, buf))),
                Err(e) => eprintln!("nosbar: wallpaper: {e}"),
            }
        }
        let shown = self.outputs.values().filter_map(|o| {
            let size = o.physical()?;
            // The one that comes in, or the one that is up.
            let of = o.surface.as_ref().and_then(|s| {
                let up = || s.buf.as_ref().filter(|_| s.shown == Some((generation, size.0, size.1)));
                s.next.as_ref().filter(|n| (n.0, n.1) == (generation, size)).map(|n| &n.2).or_else(up)
            });
            let px = of.map(|b| super::glass_wall::Pixels { fd: b.fd.clone(), size });
            Some(super::glass_wall::Shown { output: o.name.clone(), size, scale: o.scale(), px })
        });
        self.waves(plan.filter(|_| self.change.is_some()), &jobs);
        let comes = plan.as_ref().filter(|_| jobs.iter().any(|j| j.comes_in)).map_or(0, |p| p.ms);
        super::glass_wall::shows(Some(&path), shown.collect(), Duration::from_millis(comes.into()));
        if let (Some(plan), true) = (plan, jobs.iter().any(|j| j.comes_in)) {
            self.play(qh, plan);
        } else if !self.outputs.values().any(|o| o.surface.as_ref().is_some_and(|s| s.next.is_some())) {
            // Nothing comes in any more.
            self.over.extend(self.change.take().map(|c| c.painter));
        }
        self.color = color;
        self.remember(&path, jobs.iter().map(|j| j.size).zip(bytes).collect());
        // Nothing left to paint: the decoded image goes.
        if !pending {
            *image = None;
            super::wallpaper::trim();
        }
    }

    /// For the next start, when there is time.
    fn remember(&self, path: &Path, covers: Vec<((u32, u32), Vec<u8>)>) {
        let sizes = self.outputs.values().filter_map(|o| o.physical());
        let all: Vec<First> = sizes.chain(covers.iter().map(|c| c.0)).map(|size| First::of(path, size)).collect();
        let path = path.to_owned();
        let work = move || {
            // SAFETY: of this thread only.
            unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) };
            First::only(&all);
            for (size, bytes) in covers {
                let first = First::of(&path, size);
                if !first.0.exists() {
                    if let Err(e) = first.keep(&bytes, size) {
                        eprintln!("nosbar: wallpaper: {e}");
                    }
                }
            }
            super::wallpaper::trim();
        };
        if let Err(e) = thread::Builder::new().name("wall-first".into()).spawn(work) {
            eprintln!("nosbar: wallpaper: {e}");
        }
    }

    /// The transition for `jobs`, if there is one. Whoever isn't seen changes
    /// at once.
    fn plan(&mut self, jobs: &mut [Job]) -> Option<Plan> {
        if !jobs.iter().any(|j| j.comes_in) {
            return None;
        }
        let entrance = fondo::entrance();
        let dice = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_micros());
        let desk = Desk::look();
        let how = fondo::choose(&entrance, self.last, dice).filter(|_| !desk.still());
        for j in jobs.iter_mut() {
            j.comes_in &= how.is_some() && self.outputs.get(&j.global).is_some_and(|o| !desk.covered(&o.name));
            if let Some(o) = self.outputs.get_mut(&j.global) {
                o.centre = (entrance.from == "pointer").then(|| desk.pointer_from(&o.name)).flatten();
            }
        }
        let (kind, dir) = how.filter(|_| jobs.iter().any(|j| j.comes_in))?;
        self.last = Some(kind);
        Some(Plan { kind, dir, ms: entrance.ms.clamp(1, 60_000) as u32, dice })
    }

    /// Have a painter, if it can be.
    fn painter(&mut self, plan: Plan, words: &Sender<Words>) {
        if self.change.is_some() || self.failed >= TRIES {
            return;
        }
        self.painters += 1;
        let (id, words) = (self.painters, words.clone());
        let said = move |w| {
            let _ = words.send((id, w));
            WAKE.signal();
        };
        match Painter::start(plan.kind, said) {
            Ok(painter) => self.change = Some(Change { painter, id, order: 0, until: Instant::now() + SETTING_UP }),
            Err(e) => {
                eprintln!("nosbar: wallpaper: {e}");
                self.failed += 1;
            }
        }
    }

    /// What is of glass goes with it where it comes in (`ui::wave`).
    fn waves(&self, plan: Option<Plan>, jobs: &[Job]) {
        let wave = |j: &Job| {
            let (o, plan) = (self.outputs.get(&j.global)?, plan?);
            let size = (j.size.0 as f32, j.size.1 as f32);
            let wave = crate::ui::wave::Wave {
                kind: plan.kind,
                dir: plan.dir,
                centre: o.centre,
                size,
                scale: o.scale(),
                curve: fondo::curve(plan.kind),
                lasts: Duration::from_millis(plan.ms.into()),
            };
            Some((o.name.clone(), wave))
        };
        crate::ui::wave::comes(jobs.iter().filter(|j| j.comes_in).filter_map(wave).collect());
    }

    /// Bring in every `next`.
    fn play(&mut self, qh: &QueueHandle<State>, plan: Plan) {
        self.orders += 1;
        let coming = self.outputs.values().filter_map(|o| Some((o, o.surface.as_ref()?)));
        let coming = coming.filter_map(|(o, s)| Some((o, s.buf.as_ref()?, s.next.as_ref()?)));
        let (places, pictures): (Vec<_>, Vec<_>) = coming
            .map(|(o, old, (_, size, new))| {
                (Place { output: o.name.clone(), size: *size, centre: o.centre }, [old.fd.as_raw_fd(), new.fd.as_raw_fd()])
            })
            .unzip();
        let order = Order {
            seq: self.orders,
            kind: plan.kind.into(),
            ms: plan.ms,
            dir: plan.dir,
            seed: (plan.dice % 1000) as f32 / 1000.0,
            holds: crate::ui::glass::Recipe::now().is_some(),
            places,
        };
        let sent = self.change.as_mut().is_some_and(|c| match c.painter.play(&order, &pictures.concat()) {
            Ok(()) => {
                c.order = order.seq;
                // A slow monitor takes longer: it doesn't skip.
                c.until = Instant::now() + SETTING_UP + 3 * Duration::from_millis(plan.ms.into());
                true
            }
            Err(e) => {
                eprintln!("nosbar: wallpaper: {e}");
                false
            }
        });
        if !sent {
            crate::ui::wave::comes(Vec::new());
            self.change = None;
            self.fade(qh, plan.ms);
        }
    }

    /// Without a painter: the compositor fades, or it changes at once.
    fn fade(&mut self, qh: &QueueHandle<State>, ms: u32) {
        fondo::no_animation();
        let waiting: Vec<u32> = self.outputs.iter().filter(|(_, o)| o.surface.as_ref().is_some_and(|s| s.next.is_some())).map(|(g, _)| *g).collect();
        for g in waiting {
            let veil = self.outputs[&g].wl.clone().and_then(|out| {
                let (alpha, viewporter) = (self.alpha.as_ref()?, self.viewporter.as_ref()?);
                let (wl, layer) = self.layer(qh, &out, fondo::NAMESPACE)?;
                let (alpha, viewport) = (alpha.get_surface(&wl, qh, ()), viewporter.get_viewport(&wl, qh, ()));
                alpha.set_multiplier(0);
                wl.commit();
                Some(Veil { wl, layer, viewport, alpha, lasts: Duration::from_millis(ms.into()), since: None })
            });
            let Some(s) = self.outputs.get_mut(&g).and_then(|o| o.surface.as_mut()) else { continue };
            match veil {
                Some(v) => s.veils.push(v),
                None => s.settle(None),
            }
        }
    }

    /// What a painter said.
    fn heard(&mut self, qh: &QueueHandle<State>, (id, words): Words) {
        let Some(c) = self.change.take_if(|c| c.id == id) else { return };
        match words {
            Said::There(order) if order == c.order => {
                self.failed = 0;
                self.settle();
                self.over.push(c.painter);
            }
            // Another order is on its way.
            Said::There(_) => self.change = Some(c),
            Said::Begins(order) => {
                if order == c.order {
                    crate::ui::wave::begins();
                }
                self.change = Some(c);
            }
            Said::Gone(ok) => {
                self.failed += u32::from(!ok);
                crate::ui::wave::comes(Vec::new());
                self.fade(qh, fondo::entrance().ms.clamp(1, 60_000) as u32);
            }
        }
    }

    /// Every one that comes in is the one there is.
    fn settle(&mut self) {
        for s in self.outputs.values_mut().filter_map(|o| o.surface.as_mut()) {
            s.settle(None);
        }
    }

    /// How long until something has to be looked at, in ms.
    fn wait(&mut self) -> i32 {
        if std::mem::take(&mut self.more) {
            return 0;
        }
        let Some(c) = &self.change else { return -1 };
        let left = c.until.saturating_duration_since(Instant::now());
        if !left.is_zero() {
            return left.as_millis() as i32 + 1;
        }
        eprintln!("nosbar: wallpaper: the transition doesn't end");
        c.painter.kill();
        (self.change, self.failed) = (None, self.failed + 1);
        self.settle();
        // To send it.
        0
    }

    /// The veil of that surface and the surface it is over.
    fn veil(&mut self, wl: &SurfaceId) -> Option<(&mut Surface, usize)> {
        self.outputs.values_mut().filter_map(|o| o.surface.as_mut()).find_map(|s| {
            let i = s.veils.iter().position(|v| v.wl.id() == *wl)?;
            Some((s, i))
        })
    }
}

fn run(drew: &mut bool) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let mut queue = conn.new_event_queue::<State>();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());
    let mut st = State::default();
    for _ in 0..2 {
        queue.roundtrip(&mut st).map_err(|e| e.to_string())?;
    }
    if st.layer_shell.is_none() || st.compositor.is_none() || st.shm.is_none() {
        return Err("no layer shell: the background stays as the compositor draws it".into());
    }
    let mut image = None;
    let (words, ears): (_, Receiver<Words>) = channel();
    loop {
        for w in ears.try_iter() {
            st.heard(&qh, w);
        }
        if GO.swap(false, Ordering::AcqRel) {
            if let Some(c) = st.change.as_ref().filter(|c| c.order > 0) {
                let _ = c.painter.go(c.order);
            }
        }
        st.sync(&qh, &mut image, &words);
        *drew = true;
        if !st.over.is_empty() {
            // What they cover is on screen first.
            queue.roundtrip(&mut st).map_err(|e| e.to_string())?;
            st.over.clear();
        }
        if let Some(color) = st.color.take() {
            queue.flush().map_err(|e| e.to_string())?;
            fondo::behind(color);
        }
        let wait = st.wait();
        // `wait` flushes, and waits for POLLOUT when the socket is full.
        WAKE.wait(&queue, wait)?;
        queue.dispatch_pending(&mut st).map_err(|e| e.to_string())?;
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(st: &mut Self, reg: &wl_registry::WlRegistry, ev: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        match ev {
            wl_registry::Event::Global { name, interface, version } => match interface.as_str() {
                // v4 for damage_buffer.
                "wl_compositor" if version >= 4 => st.compositor = Some(reg.bind(name, 4, qh, ())),
                "wl_shm" => st.shm = Some(reg.bind(name, 1, qh, ())),
                "zwlr_layer_shell_v1" => st.layer_shell = Some(reg.bind(name, version.min(4), qh, ())),
                "wp_viewporter" => st.viewporter = Some(reg.bind(name, 1, qh, ())),
                "wp_alpha_modifier_v1" => st.alpha = Some(reg.bind(name, 1, qh, ())),
                "wp_fractional_scale_manager_v1" => st.fractional = Some(reg.bind(name, 1, qh, ())),
                "zxdg_output_manager_v1" => {
                    let m: zxdg_output_manager_v1::ZxdgOutputManagerV1 = reg.bind(name, version.min(3), qh, ());
                    for (g, o) in st.outputs.iter_mut() {
                        if let (None, Some(wl)) = (&o.xdg, &o.wl) {
                            o.xdg = Some(m.get_xdg_output(wl, qh, *g));
                        }
                    }
                    st.xdg_output = Some(m);
                }
                "wl_output" => {
                    let wl: wl_output::WlOutput = reg.bind(name, version.min(4), qh, name);
                    let xdg = st.xdg_output.as_ref().map(|m| m.get_xdg_output(&wl, qh, name));
                    st.outputs.insert(name, Output { wl: Some(wl), xdg, int_scale: 1, ..Default::default() });
                }
                _ => {}
            },
            wl_registry::Event::GlobalRemove { name } => {
                if let Some(o) = st.outputs.remove(&name) {
                    if let Some(s) = o.surface {
                        s.destroy();
                    }
                    if let Some(x) = o.xdg {
                        x.destroy();
                    }
                    if let Some(w) = o.wl.filter(|w| w.version() >= 3) {
                        w.release();
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, u32> for State {
    fn event(st: &mut Self, _: &wl_output::WlOutput, ev: wl_output::Event, g: &u32, _: &Connection, _: &QueueHandle<Self>) {
        let Some(o) = st.outputs.get_mut(g) else { return };
        match ev {
            wl_output::Event::Mode { flags: WEnum::Value(f), width, height, .. } if f.contains(wl_output::Mode::Current) => {
                o.mode = (width, height);
            }
            wl_output::Event::Scale { factor } => o.int_scale = factor,
            wl_output::Event::Name { name } => o.name = name,
            wl_output::Event::Done => o.ready = true,
            _ => {}
        }
    }
}

impl Dispatch<zxdg_output_v1::ZxdgOutputV1, u32> for State {
    fn event(st: &mut Self, _: &zxdg_output_v1::ZxdgOutputV1, ev: zxdg_output_v1::Event, g: &u32, _: &Connection, _: &QueueHandle<Self>) {
        if let (Some(o), zxdg_output_v1::Event::LogicalSize { width, height }) = (st.outputs.get_mut(g), ev) {
            o.logical = Some((width, height));
        }
    }
}

type SurfaceId = wayland_client::backend::ObjectId;

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, SurfaceId> for State {
    fn event(
        st: &mut Self,
        layer: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        ev: zwlr_layer_surface_v1::Event,
        surface: &SurfaceId,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match ev {
            zwlr_layer_surface_v1::Event::Configure { serial, width, height } => {
                layer.ack_configure(serial);
                if let Some((s, i)) = st.veil(surface) {
                    let veil = &s.veils[i];
                    veil.viewport.set_destination(width.max(1) as i32, height.max(1) as i32);
                    if let (None, Some((_, (w, h), buf))) = (veil.since, &s.next) {
                        veil.wl.attach(Some(&buf.buffer), 0, 0);
                        veil.wl.damage_buffer(0, 0, *w as i32, *h as i32);
                        veil.wl.frame(qh, surface.clone());
                    }
                    veil.wl.commit();
                }
                if let Some(s) = st.out_of(surface).and_then(|o| o.surface.as_mut()) {
                    s.conf = Some((width, height));
                }
            }
            // Its output went away: made again if it comes back.
            zwlr_layer_surface_v1::Event::Closed => {
                if let Some(s) = st.out_of(surface).and_then(|o| o.surface.take()) {
                    s.destroy();
                }
                if let Some((s, _)) = st.veil(surface) {
                    s.settle(None);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wp_fractional_scale_v1::WpFractionalScaleV1, SurfaceId> for State {
    fn event(
        st: &mut Self,
        _: &wp_fractional_scale_v1::WpFractionalScaleV1,
        ev: wp_fractional_scale_v1::Event,
        surface: &SurfaceId,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = ev {
            if let Some(s) = st.out_of(surface).and_then(|o| o.surface.as_mut()) {
                s.pref = Some(scale as f32 / 120.0);
            }
        }
    }
}

/// The next frame of a veil.
impl Dispatch<wl_callback::WlCallback, SurfaceId> for State {
    fn event(st: &mut Self, _: &wl_callback::WlCallback, _: wl_callback::Event, surface: &SurfaceId, _: &Connection, qh: &QueueHandle<Self>) {
        let Some((s, i)) = st.veil(surface) else { return };
        // One that has another over it stays as it is.
        if i + 1 < s.veils.len() {
            return;
        }
        let veil = &mut s.veils[i];
        let gone = veil.since.get_or_insert_with(Instant::now).elapsed();
        if gone > veil.lasts {
            return s.settle(None);
        }
        veil.alpha.set_multiplier(fondo::faded(gone.as_secs_f64() / veil.lasts.as_secs_f64()));
        veil.wl.frame(qh, surface.clone());
        veil.wl.commit();
    }
}

delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_region::WlRegion);
delegate_noop!(State: ignore zwlr_layer_shell_v1::ZwlrLayerShellV1);
delegate_noop!(State: ignore zxdg_output_manager_v1::ZxdgOutputManagerV1);
delegate_noop!(State: ignore wp_viewporter::WpViewporter);
delegate_noop!(State: ignore wp_viewport::WpViewport);
delegate_noop!(State: ignore wp_alpha_modifier_v1::WpAlphaModifierV1);
delegate_noop!(State: ignore wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1);
delegate_noop!(State: ignore wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_fills_and_crops_in_the_middle() {
        // 4x2: left half red, right half blue. Covering 2x2 keeps the middle.
        let mut img = image::RgbImage::new(4, 2);
        for (x, _, p) in img.enumerate_pixels_mut() {
            *p = if x < 2 { image::Rgb([255, 0, 0]) } else { image::Rgb([0, 0, 255]) };
        }
        let out = cover(&image::DynamicImage::ImageRgb8(img), 2, 2);
        assert_eq!(out.len(), 2 * 2 * 4);
        // XRGB little endian: B, G, R, X. Left column red-ish, right blue-ish.
        assert!(out[2] > out[0], "left pixel is red");
        assert!(out[4] > out[6], "right pixel is blue");
        assert!(out.chunks(4).all(|p| p[3] == 0xff));
    }

    #[test]
    fn what_was_shown_last_is_kept_half_as_big() {
        let dir = std::env::temp_dir().join(format!("nosbar-first-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = First(dir.join("a.jpg"));
        assert!(first.read().is_none());
        // Odd sizes lose the last row and column.
        first.keep(&[30, 120, 200, 255].repeat(65 * 33), (65, 33)).unwrap();
        let (xrgb, size) = first.read().unwrap();
        assert_eq!((size, xrgb.len()), ((32, 16), 32 * 16 * 4));
        assert!(xrgb.chunks(4).all(|p| p[0].abs_diff(30) < 5 && p[1].abs_diff(120) < 5 && p[2].abs_diff(200) < 5 && p[3] == 255));
        std::fs::remove_dir_all(&dir).unwrap();
        // Another size or another image is another one.
        let of = |p: &str, w| First::of(Path::new(p), (w, 9)).0;
        assert!(of("/a.png", 16) == of("/a.png", 16) && of("/a.png", 16) != of("/a.png", 17) && of("/a.png", 16) != of("/b.png", 16));
    }

    #[test]
    fn the_average_is_of_the_picture() {
        let half: Vec<u8> = [[0, 0, 200, 255]; 5000].concat().into_iter().chain([[100, 0, 0, 255]; 5000].concat()).collect();
        let [r, g, b] = average(&half);
        assert!(r.abs_diff(100) < 5 && g == 0 && b.abs_diff(50) < 5, "{r} {g} {b}");
        assert_eq!(average(&[]), [0; 3]);
    }

    #[test]
    fn cover_scales_up_small_images() {
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(2, 2, image::Rgb([10, 20, 30])));
        let out = cover(&img, 8, 6);
        assert_eq!(out.len(), 8 * 6 * 4);
        assert_eq!(&out[..4], &[30, 20, 10, 0xff]);
    }
}
