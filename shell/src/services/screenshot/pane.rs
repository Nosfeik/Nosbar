//! The selection windows: one per monitor over the frozen screen. Only the
//! veil, the outline, the handles and the labels are drawn here, in the
//! monitor's real pixels, and only where they changed.
//!
//! On GNOME (`open`) they are transparent toplevels, and the helper extension
//! keeps the frozen screen under them, on the GPU
//! (gnome/…/modulos/captura.js). On layer-shell (`over`) each is a layer with
//! the frozen screen as its content and all of that in a subsurface over it.
//!
//! Its own Wayland connection, on the screenshot thread: the pointer moving
//! here never wakes the UI.

use std::collections::VecDeque;
use std::os::fd::{AsFd, AsRawFd, OwnedFd, RawFd};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tiny_skia::{Mask, Pixmap};
use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_region, wl_registry, wl_seat, wl_shm,
    wl_shm_pool, wl_subcompositor, wl_subsurface, wl_surface,
};
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::cursor_shape::v1::client::{wp_cursor_shape_device_v1, wp_cursor_shape_manager_v1};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};

pub use wp_cursor_shape_device_v1::Shape as Cursor;

use super::geom::{edge_distance, selection_damage, Rect};
use super::lasso;

/// The extension knows the windows by it, and their monitor by the title.
const APP_ID: &str = "dev.nosfeik.Nosbar.Captura";
/// The namespaces of the layers: the frozen screen, and the frame around
/// what is being recorded.
pub const LAYER: &str = "nosbar-frozen";
pub const RING: &str = "nosbar-ring";
/// Premultiplied BGRA of the veil: black at 45%, the X11 overlay's.
pub const VEIL: [u8; 4] = [0, 0, 0, 115];
/// White of the outline's outer and inner pixel.
const OUTER: [u8; 4] = [230; 4];
const INNER: [u8; 4] = [115; 4];
const OUTLINE_W: i32 = 2;
const STROKE_ALPHA: u32 = 240;
const STROKE_W: f32 = 2.5;

fn e<E: std::fmt::Display>(err: E) -> String {
    err.to_string()
}

/// A monitor: its connector, its logical size and the pixels it covers in
/// the space the selection works in (monitors side by side).
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub out: String,
    pub logical: (i32, i32),
    pub at: Rect,
}

impl Place {
    pub fn scale(&self) -> f32 {
        self.at.w as f32 / self.logical.0.max(1) as f32
    }

    /// A point of its window (logical) as a pixel, kept inside the monitor:
    /// a drag that leaves it stays at its edge.
    pub fn pixel(&self, x: f64, y: f64) -> (i32, i32) {
        let px = |v: f64, logical: i32, pixels: i32| {
            ((v * pixels as f64 / logical.max(1) as f64).floor() as i32).clamp(0, (pixels - 1).max(0))
        };
        (self.at.x + px(x, self.logical.0, self.at.w), self.at.y + px(y, self.logical.1, self.at.h))
    }
}

/// Pixels already drawn, placed on the overlay.
#[derive(Clone)]
pub struct Sprite {
    pub at: (i32, i32),
    pub pixels: Rc<Pixmap>,
}

impl Sprite {
    fn rect(&self) -> Rect {
        Rect::new(self.at.0, self.at.1, self.pixels.width() as i32, self.pixels.height() as i32)
    }

    fn same(&self, o: &Sprite) -> bool {
        self.at == o.at && Rc::ptr_eq(&self.pixels, &o.pixels)
    }
}

/// What the overlay shows, besides the trace of the lasso.
#[derive(Clone, Default)]
pub struct Scene {
    /// Darken what is not selected.
    pub veil: bool,
    pub hole: Option<Rect>,
    pub sprites: Vec<Sprite>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum In {
    Motion(i32, i32),
    /// evdev button.
    Button(u32, bool),
    /// evdev key, pressed or repeated, and what was held with it.
    Key(u32, Mods),
    Closed,
}

struct Buf {
    buffer: wl_buffer::WlBuffer,
    pool: wl_shm_pool::WlShmPool,
    ptr: *mut u8,
    len: usize,
    busy: Arc<AtomicBool>,
    /// Pixels that changed since it was drawn.
    stale: Vec<Rect>,
    _fd: OwnedFd,
}

// SAFETY: the mapping belongs to this value alone and is freed with it.
unsafe impl Send for Buf {}

impl Buf {
    fn new(shm: Option<&wl_shm::WlShm>, qh: &QueueHandle<St>, w: i32, h: i32) -> Result<Self, String> {
        let shm = shm.ok_or("no wl_shm")?;
        let len = w as usize * h as usize * 4;
        // SAFETY: plain memfd/ftruncate/mmap calls; the mapping is owned by the result.
        let (fd, ptr) = unsafe {
            let raw = libc::memfd_create(c"nosbar-captura".as_ptr(), libc::MFD_CLOEXEC);
            if raw < 0 {
                return Err(e(std::io::Error::last_os_error()));
            }
            let fd = <OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(raw);
            if libc::ftruncate(raw, len as libc::off_t) != 0 {
                return Err(e(std::io::Error::last_os_error()));
            }
            let ptr = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, raw, 0);
            if ptr == libc::MAP_FAILED {
                return Err(e(std::io::Error::last_os_error()));
            }
            (fd, ptr as *mut u8)
        };
        let pool = shm.create_pool(fd.as_fd(), len as i32, qh, ());
        let busy = Arc::new(AtomicBool::new(false));
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, qh, busy.clone());
        Ok(Self { buffer, pool, ptr, len, busy, stale: vec![Rect::new(0, 0, w, h)], _fd: fd })
    }

    fn bytes(&mut self) -> &mut [u8] {
        // SAFETY: ptr/len come from a live mmap owned by this buffer.
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
}

impl Drop for Buf {
    fn drop(&mut self) {
        self.buffer.destroy();
        self.pool.destroy();
        // SAFETY: unmapped once; nothing keeps a slice of it.
        unsafe { libc::munmap(self.ptr as *mut libc::c_void, self.len) };
    }
}

/// What puts a pane on the screen.
enum Role {
    /// GNOME: its extension places it.
    Window(xdg_surface::XdgSurface, xdg_toplevel::XdgToplevel),
    Layer(Box<Back>),
}

/// The frozen screen under a pane: the layer itself.
struct Back {
    layer: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    surface: wl_surface::WlSurface,
    viewport: wp_viewport::WpViewport,
    sub: wl_subsurface::WlSubsurface,
    buf: Buf,
    up: bool,
    /// What the mouse pointer covers, to take it away again (local).
    under: Option<(Rect, Vec<u8>)>,
}

impl Back {
    fn commit(&mut self, changed: Rect) {
        self.surface.attach(Some(&self.buf.buffer), 0, 0);
        self.surface.damage_buffer(changed.x, changed.y, changed.w, changed.h);
        self.surface.commit();
        self.up = true;
    }

    /// The rows of `r` in a `w` pixels wide screen.
    fn rows(w: i32, r: Rect) -> impl Iterator<Item = std::ops::Range<usize>> {
        (r.y..r.bottom()).map(move |y| {
            let from = (y as usize * w as usize + r.x as usize) * 4;
            from..from + r.w as usize * 4
        })
    }
}

struct Pane {
    place: Place,
    surface: wl_surface::WlSurface,
    role: Role,
    viewport: wp_viewport::WpViewport,
    bufs: Vec<Buf>,
    dirty: bool,
    trace: Option<Mask>,
    trace_area: Rect,
}

/// What the compositor said, per window (index of `Panes::panes`).
#[derive(Default, Clone, Copy)]
struct Said {
    configured: bool,
    /// Its layer was told something it has to answer with a commit.
    asked: bool,
    /// A frame callback is pending.
    waiting: bool,
    /// Its first frame reached the screen.
    shown: bool,
}

#[derive(Default)]
struct St {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    base: Option<xdg_wm_base::XdgWmBase>,
    layers: Option<zwlr_layer_shell_v1::ZwlrLayerShellV1>,
    subs: Option<wl_subcompositor::WlSubcompositor>,
    outputs: Vec<(wl_output::WlOutput, String)>,
    viewporter: Option<wp_viewporter::WpViewporter>,
    shapes: Option<wp_cursor_shape_manager_v1::WpCursorShapeManagerV1>,
    seat: Option<wl_seat::WlSeat>,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    device: Option<wp_cursor_shape_device_v1::WpCursorShapeDeviceV1>,
    places: Vec<Place>,
    said: Vec<Said>,
    over: Option<usize>,
    serial: u32,
    cursor: Option<Cursor>,
    mods: Mods,
    held: Option<(u32, Instant)>,
    /// Delay before a held key repeats and time between two.
    repeat: Option<(Duration, Duration)>,
    events: VecDeque<In>,
}

pub struct Panes {
    conn: Connection,
    queue: EventQueue<St>,
    st: St,
    panes: Vec<Pane>,
    scene: Scene,
}

impl Panes {
    /// GNOME: toplevels its extension knows by their app and title.
    pub fn open(places: Vec<Place>, scene: Scene) -> Result<Self, String> {
        let (conn, queue, st) = connect(places)?;
        let qh = queue.handle();
        let compositor = st.compositor.clone().ok_or("no wl_compositor")?;
        let base = st.base.clone().ok_or("no xdg_wm_base")?;
        let viewporter = st.viewporter.clone().ok_or("no wp_viewporter")?;
        let panes = st
            .places
            .iter()
            .enumerate()
            .map(|(i, place)| {
                let surface = compositor.create_surface(&qh, Slot(i));
                let xdg = base.get_xdg_surface(&surface, &qh, i);
                let top = xdg.get_toplevel(&qh, ());
                let (w, h) = place.logical;
                top.set_app_id(APP_ID.into());
                top.set_title(place.out.clone());
                top.set_min_size(w, h);
                top.set_max_size(w, h);
                let viewport = viewporter.get_viewport(&surface, &qh, ());
                viewport.set_destination(w, h);
                surface.commit();
                Pane::new(place, surface, Role::Window(xdg, top), viewport)
            })
            .collect();
        conn.flush().map_err(e)?;
        Ok(Self { conn, queue, st, panes, scene })
    }

    /// Layer-shell: over everything, each with its frozen screen, `Argb8888`
    /// of the size of its place.
    pub fn over(places: Vec<Place>, frozen: &[Arc<Vec<u8>>], scene: Scene) -> Result<Self, String> {
        use zwlr_layer_surface_v1::{Anchor, KeyboardInteractivity};
        let (conn, queue, st) = connect(places)?;
        let qh = queue.handle();
        let compositor = st.compositor.clone().ok_or("no wl_compositor")?;
        let layers = st.layers.clone().ok_or("no zwlr_layer_shell_v1")?;
        let subs = st.subs.clone().ok_or("no wl_subcompositor")?;
        let viewporter = st.viewporter.clone().ok_or("no wp_viewporter")?;
        let mut panes = Vec::new();
        for (i, (place, pixels)) in st.places.iter().zip(frozen).enumerate() {
            let (out, _) = st.outputs.iter().find(|(_, n)| *n == place.out).ok_or_else(|| format!("{}: not there", place.out))?;
            let mut buf = Buf::new(st.shm.as_ref(), &qh, place.at.w, place.at.h)?;
            if pixels.len() != buf.len {
                return Err(format!("{}: its picture has another size", place.out));
            }
            buf.bytes().copy_from_slice(pixels);
            let (w, h) = place.logical;
            let back = compositor.create_surface(&qh, Slot(i));
            let layer = layers.get_layer_surface(&back, Some(out), zwlr_layer_shell_v1::Layer::Overlay, LAYER.into(), &qh, i);
            layer.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
            // Over the bars too, not in the room they leave.
            layer.set_exclusive_zone(-1);
            layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
            let whole = compositor.create_region(&qh, ());
            whole.add(0, 0, w, h);
            back.set_opaque_region(Some(&whole));
            whole.destroy();
            let under = viewporter.get_viewport(&back, &qh, ());
            under.set_destination(w, h);
            let surface = compositor.create_surface(&qh, Slot(i));
            let sub = subs.get_subsurface(&surface, &back, &qh, ());
            sub.set_desync();
            let viewport = viewporter.get_viewport(&surface, &qh, ());
            viewport.set_destination(w, h);
            back.commit();
            let back = Back { layer, surface: back, viewport: under, sub, buf, up: false, under: None };
            panes.push(Pane::new(place, surface, Role::Layer(Box::new(back)), viewport));
        }
        conn.flush().map_err(e)?;
        Ok(Self { conn, queue, st, panes, scene })
    }

    /// The mouse pointer on the frozen screen, or not: `[b, g, r, a]` without
    /// premultiplying, at a pixel of the selection's space.
    pub fn pointer(&mut self, img: Option<(&image::RgbaImage, (i32, i32))>) {
        for p in &mut self.panes {
            let at = p.place.at;
            let Role::Layer(back) = &mut p.role else { continue };
            let mut changed = Rect::default();
            if let Some((r, was)) = back.under.take() {
                for (row, old) in Back::rows(at.w, r).zip(was.chunks_exact(r.w as usize * 4)) {
                    back.buf.bytes()[row].copy_from_slice(old);
                }
                changed = r;
            }
            if let Some((img, (x, y))) = img {
                let r = Rect::new(x, y, img.width() as i32, img.height() as i32).intersect(at);
                if !r.is_empty() {
                    let (dx, dy) = (r.x - x, r.y - y);
                    let r = Rect::new(r.x - at.x, r.y - at.y, r.w, r.h);
                    let mut was = Vec::with_capacity((r.w * r.h) as usize * 4);
                    for (n, row) in Back::rows(at.w, r).enumerate() {
                        let row = &mut back.buf.bytes()[row];
                        was.extend_from_slice(row);
                        for (m, dst) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                            let [b, g, r, a] = img.get_pixel(dx as u32 + m as u32, dy as u32 + n as u32).0;
                            let on = |c: u8| ((c as u32 * a as u32 + 127) / 255) as u8;
                            over(dst, [on(b), on(g), on(r), a]);
                        }
                    }
                    back.under = Some((r, was));
                    changed = changed.union(r);
                }
            }
            if back.up && !changed.is_empty() {
                back.commit(changed);
            }
        }
        let _ = self.conn.flush();
    }

    /// Draw and wait until every window is on the screen.
    pub fn wait_shown(&mut self, limit: Duration) -> Result<(), String> {
        let until = Instant::now() + limit;
        while self.st.said.iter().any(|s| !s.shown) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err("the selection windows did not show".into());
            }
            self.turn(None, Some(left))?;
        }
        Ok(())
    }

    pub fn set_cursor(&mut self, shape: Cursor) {
        if self.st.cursor != Some(shape) {
            self.st.cursor = Some(shape);
            self.st.apply_cursor();
        }
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    /// Show `new`: only what differs is drawn again.
    pub fn show(&mut self, new: Scene) {
        let mut damage = selection_damage(self.scene.hole, new.hole, OUTLINE_W);
        if self.scene.veil != new.veil {
            damage.extend(self.panes.iter().map(|p| p.place.at));
        }
        let gone = |a: &[Sprite], b: &[Sprite]| -> Vec<Rect> {
            a.iter().filter(|s| !b.iter().any(|o| o.same(s))).map(Sprite::rect).collect()
        };
        damage.extend(gone(&self.scene.sprites, &new.sprites));
        damage.extend(gone(&new.sprites, &self.scene.sprites));
        self.scene = new;
        self.damage(&damage);
    }

    /// Add a piece to the lasso's trace.
    pub fn stroke(&mut self, a: (i32, i32), b: (i32, i32)) {
        let mut touched = Rect::default();
        if let Some(p) = self.panes.iter_mut().find(|p| p.place.at.contains(a.0, a.1)) {
            let at = p.place.at;
            if p.trace.is_none() {
                p.trace = Mask::new(at.w as u32, at.h as u32);
            }
            if let Some(m) = &mut p.trace {
                let local = |(x, y): (i32, i32)| (x - at.x, y - at.y);
                let r = lasso::stroke(m, local(a), local(b), STROKE_W * p.place.scale());
                p.trace_area = p.trace_area.union(r);
                touched = Rect::new(r.x + at.x, r.y + at.y, r.w, r.h);
            }
        }
        self.damage(&[touched]);
    }

    pub fn clear_stroke(&mut self) {
        let mut damage = Vec::new();
        for p in &mut self.panes {
            if p.trace.take().is_some() {
                let r = std::mem::take(&mut p.trace_area);
                damage.push(Rect::new(r.x + p.place.at.x, r.y + p.place.at.y, r.w, r.h));
            }
        }
        self.damage(&damage);
    }

    fn damage(&mut self, rects: &[Rect]) {
        for p in &mut self.panes {
            let at = p.place.at;
            let mut hit = false;
            for r in rects.iter().map(|r| r.intersect(at)).filter(|r| !r.is_empty()) {
                hit = true;
                let r = Rect::new(r.x - at.x, r.y - at.y, r.w, r.h);
                for b in &mut p.bufs {
                    b.stale.push(r);
                }
            }
            for b in &mut p.bufs {
                if b.stale.len() > 24 {
                    b.stale = vec![b.stale.iter().fold(Rect::default(), |a, r| a.union(*r))];
                }
            }
            p.dirty |= hit;
        }
    }

    /// Draw the windows that changed and are not waiting for their frame.
    fn draw(&mut self) -> Result<(), String> {
        let qh = self.queue.handle();
        for (i, p) in self.panes.iter_mut().enumerate() {
            let said = &mut self.st.said[i];
            if !p.dirty || !said.configured || said.waiting {
                continue;
            }
            let at = p.place.at;
            let free = match p.bufs.iter().position(|b| !b.busy.load(Ordering::Acquire)) {
                Some(n) => n,
                // Both are still being read: its release wakes the loop.
                None if p.bufs.len() >= 2 => continue,
                None => {
                    p.bufs.push(Buf::new(self.st.shm.as_ref(), &qh, at.w, at.h)?);
                    p.bufs.len() - 1
                }
            };
            let buf = &mut p.bufs[free];
            let stale = std::mem::take(&mut buf.stale);
            for r in &stale {
                paint(buf.bytes(), at, *r, &self.scene, p.trace.as_ref());
            }
            p.surface.attach(Some(&buf.buffer), 0, 0);
            for r in &stale {
                p.surface.damage_buffer(r.x, r.y, r.w, r.h);
            }
            p.surface.frame(&qh, i);
            p.surface.commit();
            buf.busy.store(true, Ordering::Release);
            said.waiting = true;
            p.dirty = false;
        }
        for (p, said) in self.panes.iter_mut().zip(&mut self.st.said) {
            let Role::Layer(back) = &mut p.role else { continue };
            // Not before what goes over it: both at once.
            if said.asked && !p.bufs.is_empty() {
                said.asked = false;
                back.commit(if back.up { Rect::default() } else { Rect::new(0, 0, p.place.at.w, p.place.at.h) });
            }
        }
        self.conn.flush().or_else(would_block)
    }

    /// Draw what is pending, then wait for input, `wake` or `limit`.
    pub fn wait(&mut self, wake: RawFd, limit: Option<Duration>) -> Result<Vec<In>, String> {
        self.turn(Some(wake), limit)?;
        Ok(self.st.events.drain(..).collect())
    }

    fn turn(&mut self, wake: Option<RawFd>, limit: Option<Duration>) -> Result<(), String> {
        self.queue.dispatch_pending(&mut self.st).map_err(e)?;
        self.draw()?;
        if !self.st.events.is_empty() {
            return Ok(());
        }
        let Some(guard) = self.queue.prepare_read() else {
            return self.queue.dispatch_pending(&mut self.st).map(|_| ()).map_err(e);
        };
        let next = self.st.held.map(|(_, at)| at.saturating_duration_since(Instant::now()));
        let limit = match (limit, next) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let mut fds = vec![libc::pollfd { fd: guard.connection_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 }];
        fds.extend(wake.map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 }));
        let ms = limit.map_or(-1, |d| d.as_millis().min(60_000) as i32 + 1);
        // SAFETY: valid pollfds for the whole call.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, ms) };
        if n < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() != std::io::ErrorKind::Interrupted {
                return Err(e(err));
            }
        }
        if n > 0 && fds[0].revents != 0 {
            match guard.read() {
                Ok(_) => {}
                Err(wayland_client::backend::WaylandError::Io(err)) if err.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(err) => return Err(e(err)),
            }
        }
        if let Some(w) = fds.get(1).filter(|f| f.revents != 0) {
            let mut buf = [0u8; 64];
            // SAFETY: draining our own non-blocking pipe into a local buffer.
            while unsafe { libc::read(w.fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) } > 0 {}
        }
        self.queue.dispatch_pending(&mut self.st).map_err(e)?;
        if let (Some((key, at)), Some((_, every))) = (self.st.held, self.st.repeat) {
            if Instant::now() >= at {
                self.st.held = Some((key, at + every));
                self.st.events.push_back(In::Key(key, self.st.mods));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
impl Panes {
    /// With nobody at the other end, which has to be kept: for what is decided
    /// over them.
    pub fn nowhere(places: Vec<Place>) -> (Self, std::os::unix::net::UnixStream) {
        let (ours, other) = std::os::unix::net::UnixStream::pair().unwrap();
        let conn = Connection::from_socket(ours).unwrap();
        let queue = conn.new_event_queue::<St>();
        let st = St { said: vec![Said::default(); places.len()], places, ..St::default() };
        (Self { conn, queue, st, panes: Vec::new(), scene: Scene::default() }, other)
    }
}

impl Drop for Panes {
    fn drop(&mut self) {
        for p in self.panes.drain(..) {
            p.viewport.destroy();
            match p.role {
                Role::Window(xdg, top) => {
                    top.destroy();
                    xdg.destroy();
                    p.surface.destroy();
                }
                Role::Layer(back) => {
                    // The layer first: everything goes away in one frame.
                    back.layer.destroy();
                    back.sub.destroy();
                    p.surface.destroy();
                    back.viewport.destroy();
                    back.surface.destroy();
                }
            }
        }
        let _ = self.conn.flush();
    }
}

/// A frame around a region while it is recorded, on a layer: outside of it,
/// so it is not in the video, and the pointer goes through.
pub struct Ring {
    conn: Connection,
    layer: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    surface: wl_surface::WlSurface,
    viewport: wp_viewport::WpViewport,
    _buf: Buf,
}

impl Ring {
    /// How wide it is, and how far from the region: at a fractional scale the
    /// edge of one falls on half a pixel of the other. Logical.
    const WIDE: i32 = 2;
    const OFF: i32 = 1;

    /// Around `region`, logical and from the corner of the monitor `out`;
    /// `color` as `0xRRGGBB`.
    pub fn open(out: &str, region: Rect, scale: f32, color: u32) -> Result<Self, String> {
        use zwlr_layer_surface_v1::{Anchor, KeyboardInteractivity};
        let (conn, mut queue, mut st) = connect(vec![Place { out: out.into(), logical: (region.w, region.h), at: region }])?;
        let qh = queue.handle();
        let grow = Self::WIDE + Self::OFF;
        let (w, h) = (region.w + 2 * grow, region.h + 2 * grow);
        let px = |n: i32| (n as f32 * scale).round() as i32;
        let mut buf = Buf::new(st.shm.as_ref(), &qh, px(w), px(h))?;
        ring(buf.bytes(), (px(w), px(h)), px(Self::WIDE), color);
        let compositor = st.compositor.clone().ok_or("no wl_compositor")?;
        let on = st.outputs.iter().find(|(_, n)| n == out).map(|(o, _)| o.clone()).ok_or_else(|| format!("{out}: not there"))?;
        let surface = compositor.create_surface(&qh, Slot(0));
        let layers = st.layers.clone().ok_or("no zwlr_layer_shell_v1")?;
        let layer = layers.get_layer_surface(&surface, Some(&on), zwlr_layer_shell_v1::Layer::Overlay, RING.into(), &qh, 0);
        layer.set_anchor(Anchor::Top | Anchor::Left);
        layer.set_margin(region.y - grow, 0, 0, region.x - grow);
        layer.set_size(w as u32, h as u32);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        let none = compositor.create_region(&qh, ());
        surface.set_input_region(Some(&none));
        none.destroy();
        let viewport = st.viewporter.clone().ok_or("no wp_viewporter")?.get_viewport(&surface, &qh, ());
        viewport.set_destination(w, h);
        surface.commit();
        for _ in 0..3 {
            queue.roundtrip(&mut st).map_err(e)?;
            if st.said[0].configured {
                surface.attach(Some(&buf.buffer), 0, 0);
                surface.damage_buffer(0, 0, px(w), px(h));
                surface.commit();
                conn.flush().map_err(e)?;
                return Ok(Self { conn, layer, surface, viewport, _buf: buf });
            }
        }
        Err("the frame did not show".into())
    }
}

impl Drop for Ring {
    fn drop(&mut self) {
        self.layer.destroy();
        self.viewport.destroy();
        self.surface.destroy();
        let _ = self.conn.flush();
    }
}

/// The edge of a `w` by `h` picture, `t` pixels wide.
fn ring(dst: &mut [u8], (w, h): (i32, i32), t: i32, color: u32) {
    let [b, g, r, _] = color.to_le_bytes();
    for (i, p) in dst.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = (i as i32 % w, i as i32 / w);
        if x < t || y < t || x >= w - t || y >= h - t {
            *p = [b, g, r, 255];
        }
    }
}

fn connect(places: Vec<Place>) -> Result<(Connection, EventQueue<St>, St), String> {
    let conn = Connection::connect_to_env().map_err(e)?;
    let mut queue = conn.new_event_queue::<St>();
    conn.display().get_registry(&queue.handle(), ());
    let mut st = St { said: vec![Said::default(); places.len()], places, ..St::default() };
    for _ in 0..2 {
        queue.roundtrip(&mut st).map_err(e)?;
    }
    Ok((conn, queue, st))
}

impl Pane {
    fn new(place: &Place, surface: wl_surface::WlSurface, role: Role, viewport: wp_viewport::WpViewport) -> Self {
        Self { place: place.clone(), surface, role, viewport, bufs: Vec::new(), dirty: true, trace: None, trace_area: Rect::default() }
    }
}

fn would_block(err: wayland_client::backend::WaylandError) -> Result<(), String> {
    match err {
        wayland_client::backend::WaylandError::Io(e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(()),
        other => Err(e(other)),
    }
}

/// Paint the pixels `r` (local) of a monitor that shows `at` of the scene.
fn paint(dst: &mut [u8], at: Rect, r: Rect, scene: &Scene, trace: Option<&Mask>) {
    let stride = at.w as usize * 4;
    let base = if scene.veil { VEIL } else { [0; 4] };
    let hole = scene.hole.map(|h| Rect::new(h.x - at.x, h.y - at.y, h.w, h.h));
    for y in r.y..r.bottom() {
        let start = y as usize * stride + r.x as usize * 4;
        let row = &mut dst[start..start + r.w as usize * 4];
        row.as_chunks_mut::<4>().0.fill(base);
        let Some(h) = hole.filter(|h| y >= h.y && y < h.bottom()) else { continue };
        for x in r.x.max(h.x)..r.right().min(h.right()) {
            let px = match edge_distance(&h, x, y) {
                0 => OUTER,
                1 => INNER,
                _ => [0; 4],
            };
            let i = (x - r.x) as usize * 4;
            row[i..i + 4].copy_from_slice(&px);
        }
    }
    if let Some(m) = trace {
        let (w, data) = (m.width() as usize, m.data());
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                let a = data[y as usize * w + x as usize] as u32 * STROKE_ALPHA / 255;
                if a > 0 {
                    let i = y as usize * stride + x as usize * 4;
                    over(&mut dst[i..i + 4], [a as u8; 4]);
                }
            }
        }
    }
    for s in &scene.sprites {
        let sr = s.rect();
        let sr = Rect::new(sr.x - at.x, sr.y - at.y, sr.w, sr.h);
        let area = sr.intersect(r);
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                let Some(p) = s.pixels.pixel((x - sr.x) as u32, (y - sr.y) as u32) else { continue };
                if p.alpha() > 0 {
                    let i = y as usize * stride + x as usize * 4;
                    over(&mut dst[i..i + 4], [p.blue(), p.green(), p.red(), p.alpha()]);
                }
            }
        }
    }
}

/// `src` over `dst`, both premultiplied.
fn over(dst: &mut [u8], src: [u8; 4]) {
    let inv = 255 - src[3] as u32;
    for (d, s) in dst.iter_mut().zip(src) {
        *d = (s as u32 + (*d as u32 * inv + 127) / 255).min(255) as u8;
    }
}

// ---------------------------------------------------------------- dispatch

impl St {
    fn apply_cursor(&self) {
        if let (Some(d), Some(c), Some(_)) = (&self.device, self.cursor, self.over) {
            d.set_shape(self.serial, c);
        }
    }

    fn moved(&mut self, x: f64, y: f64) {
        if let Some(place) = self.over.and_then(|i| self.places.get(i)) {
            let (x, y) = place.pixel(x, y);
            // Only the last position of a burst matters.
            if let Some(In::Motion(lx, ly)) = self.events.back_mut() {
                (*lx, *ly) = (x, y);
            } else {
                self.events.push_back(In::Motion(x, y));
            }
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for St {
    fn event(st: &mut Self, reg: &wl_registry::WlRegistry, ev: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        let wl_registry::Event::Global { name, interface, version } = ev else { return };
        // Another monitor: the frozen desktop is not that one any more (on
        // GNOME the extension says so).
        if interface == "wl_output" && st.said.iter().any(|s| s.configured) && st.layers.is_some() {
            return st.events.push_back(In::Closed);
        }
        match interface.as_str() {
            "wl_compositor" => st.compositor = Some(reg.bind(name, version.min(6), qh, ())),
            "wl_shm" => st.shm = Some(reg.bind(name, 1, qh, ())),
            "xdg_wm_base" => st.base = Some(reg.bind(name, version.min(3), qh, ())),
            "zwlr_layer_shell_v1" => st.layers = Some(reg.bind(name, version.min(3), qh, ())),
            "wl_subcompositor" => st.subs = Some(reg.bind(name, 1, qh, ())),
            // v4 says its name.
            "wl_output" if version >= 4 => st.outputs.push((reg.bind(name, 4, qh, ()), String::new())),
            "wp_viewporter" => st.viewporter = Some(reg.bind(name, 1, qh, ())),
            "wp_cursor_shape_manager_v1" => st.shapes = Some(reg.bind(name, 1, qh, ())),
            "wl_seat" if st.seat.is_none() => st.seat = Some(reg.bind(name, version.min(5), qh, ())),
            _ => {}
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for St {
    fn event(st: &mut Self, seat: &wl_seat::WlSeat, ev: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        let wl_seat::Event::Capabilities { capabilities: WEnum::Value(caps) } = ev else { return };
        if caps.contains(wl_seat::Capability::Pointer) && st.pointer.is_none() {
            let p = seat.get_pointer(qh, ());
            st.device = st.shapes.as_ref().map(|m| m.get_pointer(&p, qh, ()));
            st.pointer = Some(p);
        }
        if caps.contains(wl_seat::Capability::Keyboard) && st.keyboard.is_none() {
            st.keyboard = Some(seat.get_keyboard(qh, ()));
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for St {
    fn event(st: &mut Self, _: &wl_pointer::WlPointer, ev: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match ev {
            wl_pointer::Event::Enter { serial, surface, surface_x, surface_y } => {
                st.serial = serial;
                st.over = surface.data::<Slot>().map(|s| s.0);
                st.apply_cursor();
                st.moved(surface_x, surface_y);
            }
            wl_pointer::Event::Leave { .. } => st.over = None,
            wl_pointer::Event::Motion { surface_x, surface_y, .. } => st.moved(surface_x, surface_y),
            wl_pointer::Event::Button { button, state, .. } => {
                st.events.push_back(In::Button(button, state == WEnum::Value(wl_pointer::ButtonState::Pressed)));
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for St {
    fn event(st: &mut Self, _: &wl_keyboard::WlKeyboard, ev: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match ev {
            wl_keyboard::Event::Key { key, state, .. } => {
                if state == WEnum::Value(wl_keyboard::KeyState::Pressed) {
                    st.events.push_back(In::Key(key, st.mods));
                    st.held = st.repeat.map(|(delay, _)| (key, Instant::now() + delay));
                } else if st.held.is_some_and(|(k, _)| k == key) {
                    st.held = None;
                }
            }
            wl_keyboard::Event::Leave { .. } => st.held = None,
            wl_keyboard::Event::Modifiers { mods_depressed, .. } => {
                st.mods = Mods { shift: mods_depressed & 1 != 0, ctrl: mods_depressed & 4 != 0 };
            }
            wl_keyboard::Event::RepeatInfo { rate, delay } => {
                st.repeat = (rate > 0).then(|| {
                    (Duration::from_millis(delay.max(0) as u64), Duration::from_millis(1000 / rate as u64))
                });
            }
            _ => {}
        }
    }
}

/// Which pane a surface belongs to.
struct Slot(usize);

impl Dispatch<xdg_surface::XdgSurface, usize> for St {
    fn event(st: &mut Self, xs: &xdg_surface::XdgSurface, ev: xdg_surface::Event, i: &usize, _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_surface::Event::Configure { serial } = ev {
            xs.ack_configure(serial);
            st.said[*i].configured = true;
        }
    }
}

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, usize> for St {
    fn event(st: &mut Self, ls: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, ev: zwlr_layer_surface_v1::Event, i: &usize, _: &Connection, _: &QueueHandle<Self>) {
        match ev {
            zwlr_layer_surface_v1::Event::Configure { serial, .. } => {
                ls.ack_configure(serial);
                st.said[*i].configured = true;
                st.said[*i].asked = true;
            }
            // Its monitor is gone.
            zwlr_layer_surface_v1::Event::Closed => st.events.push_back(In::Closed),
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, ()> for St {
    fn event(st: &mut Self, out: &wl_output::WlOutput, ev: wl_output::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let (wl_output::Event::Name { name }, Some((_, n))) = (ev, st.outputs.iter_mut().find(|(o, _)| o == out)) {
            *n = name;
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for St {
    fn event(st: &mut Self, _: &xdg_toplevel::XdgToplevel, ev: xdg_toplevel::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_toplevel::Event::Close = ev {
            st.events.push_back(In::Closed);
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for St {
    fn event(_: &mut Self, base: &xdg_wm_base::XdgWmBase, ev: xdg_wm_base::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_wm_base::Event::Ping { serial } = ev {
            base.pong(serial);
        }
    }
}

impl Dispatch<wl_callback::WlCallback, usize> for St {
    fn event(st: &mut Self, _: &wl_callback::WlCallback, _: wl_callback::Event, i: &usize, _: &Connection, _: &QueueHandle<Self>) {
        st.said[*i].waiting = false;
        st.said[*i].shown = true;
    }
}

impl Dispatch<wl_buffer::WlBuffer, Arc<AtomicBool>> for St {
    fn event(_: &mut Self, _: &wl_buffer::WlBuffer, ev: wl_buffer::Event, busy: &Arc<AtomicBool>, _: &Connection, _: &QueueHandle<Self>) {
        if let wl_buffer::Event::Release = ev {
            busy.store(false, Ordering::Release);
        }
    }
}

impl Dispatch<wl_surface::WlSurface, Slot> for St {
    fn event(_: &mut Self, _: &wl_surface::WlSurface, _: wl_surface::Event, _: &Slot, _: &Connection, _: &QueueHandle<Self>) {}
}

delegate_noop!(St: ignore wl_compositor::WlCompositor);
delegate_noop!(St: ignore wl_region::WlRegion);
delegate_noop!(St: ignore wl_subcompositor::WlSubcompositor);
delegate_noop!(St: ignore wl_subsurface::WlSubsurface);
delegate_noop!(St: ignore zwlr_layer_shell_v1::ZwlrLayerShellV1);
delegate_noop!(St: ignore wl_shm::WlShm);
delegate_noop!(St: ignore wl_shm_pool::WlShmPool);
delegate_noop!(St: ignore wp_viewporter::WpViewporter);
delegate_noop!(St: ignore wp_viewport::WpViewport);
delegate_noop!(St: ignore wp_cursor_shape_manager_v1::WpCursorShapeManagerV1);
delegate_noop!(St: ignore wp_cursor_shape_device_v1::WpCursorShapeDeviceV1);

#[cfg(test)]
mod tests {
    use super::*;

    fn place(out: &str, logical: (i32, i32), at: Rect) -> Place {
        Place { out: out.into(), logical, at }
    }

    #[test]
    fn points_become_real_pixels_and_stay_on_their_monitor() {
        let m = place("eDP-1", (2048, 1280), Rect::new(1920, 0, 2560, 1600));
        assert_eq!(m.pixel(0.0, 0.0), (1920, 0));
        // 1.25: a logical pixel holds more than one real one.
        assert_eq!(m.pixel(100.0, 100.4), (1920 + 125, 125));
        assert_eq!(m.pixel(100.8, 100.0), (1920 + 126, 125));
        assert_eq!(m.pixel(-50.0, 9999.0), (1920, 1599));
        assert_eq!(m.pixel(2048.0, 0.0), (1920 + 2559, 0));
    }

    #[test]
    fn paints_veil_hole_and_outline_only_inside_the_damage() {
        let at = Rect::new(100, 0, 20, 10);
        let mut px = vec![7u8; 20 * 10 * 4];
        let scene = Scene { veil: true, hole: Some(Rect::new(105, 2, 10, 6)), sprites: Vec::new() };
        paint(&mut px, at, Rect::new(0, 0, 12, 10), &scene, None);
        let get = |x: usize, y: usize| -> [u8; 4] { px[(y * 20 + x) * 4..][..4].try_into().unwrap() };
        assert_eq!(get(0, 0), VEIL);
        assert_eq!(get(5, 2), OUTER);
        assert_eq!(get(6, 3), INNER);
        assert_eq!(get(8, 5), [0; 4]);
        // Outside the damage nothing is touched.
        assert_eq!(get(12, 5), [7; 4]);
    }

    #[test]
    fn a_ring_is_only_its_edge() {
        let mut px = vec![0; 5 * 4 * 4];
        ring(&mut px, (5, 4), 1, 0xff5470);
        let at = |x: usize, y: usize| px[(y * 5 + x) * 4..][..4].to_vec();
        assert_eq!(at(0, 0), [0x70, 0x54, 0xff, 255]);
        assert_eq!((at(4, 2), at(2, 3)), (at(0, 0), at(0, 0)));
        assert_eq!((at(1, 1), at(3, 2)), (vec![0; 4], vec![0; 4]));
    }

    #[test]
    fn sprites_blend_premultiplied() {
        let mut pm = Pixmap::new(1, 1).unwrap();
        pm.fill(tiny_skia::Color::from_rgba8(255, 0, 0, 255));
        let scene = Scene { veil: true, hole: None, sprites: vec![Sprite { at: (1, 0), pixels: Rc::new(pm) }] };
        let mut px = vec![0u8; 2 * 4];
        paint(&mut px, Rect::new(0, 0, 2, 1), Rect::new(0, 0, 2, 1), &scene, None);
        assert_eq!(px, [0, 0, 0, 115, 0, 0, 255, 255]);
    }
}
