//! A Wayland client of our own, apart from the UI's: outputs, windows and
//! workspaces by the names Hyprland's IPC gives them, and pictures of them
//! (`ext-image-copy-capture-v1`) in shared memory. The one the switcher, the
//! dock's previews, the capture bar and the recorder share: what a part
//! needs of another protocol is added here, not in a client of its own.
//!
//! One picture:
//!
//! ```ignore
//! let mut c = Client::connect()?;
//! let shot = c.picture(&Source::Window(address), false)?;   // or Output("eDP-1".into()), Workspace("3".into())
//! ```
//!
//! Live ones, all from the same thread: `open` a `Stream` of each, then in a
//! loop `turn` (waits for the compositor) and `take` from each what came. A
//! stream asks for its next picture when the last one was taken, `at_most`
//! that often. A window gives one only when it changed; a workspace gives
//! them all the time, moved or not: pace it.
//!
//! The pointer, with its shape and without being in a picture: `pointer`.
//!
//! What nosbar looks at also raises Hyprland's `screencast` event, as a call
//! that shares the screen does: `ours` tells them apart.
//!
//! A `Client` belongs to one thread. Keep it only while something is shown.

use std::collections::HashMap;
use std::os::fd::{AsFd, AsRawFd, RawFd};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use wayland_client::backend::ObjectId;
use wayland_client::protocol::{wl_buffer, wl_output, wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool};
use wayland_client::{delegate_noop, event_created_child, Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{ext_foreign_toplevel_handle_v1 as toplevel, ext_foreign_toplevel_list_v1 as toplevels};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_foreign_toplevel_image_capture_source_manager_v1 as of_window, ext_image_capture_source_v1 as source, ext_output_image_capture_source_manager_v1 as of_output,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_cursor_session_v1 as cursor, ext_image_copy_capture_frame_v1 as frame, ext_image_copy_capture_manager_v1 as copy, ext_image_copy_capture_session_v1 as session,
};
use wayland_protocols::ext::workspace::v1::client::{ext_workspace_group_handle_v1 as group, ext_workspace_handle_v1 as workspace, ext_workspace_manager_v1 as workspaces};

use wayland_protocols_wlr::screencopy::v1::client::{zwlr_screencopy_frame_v1 as piece, zwlr_screencopy_manager_v1 as pieces};

use super::super::wl;
use protocols::mapping::{hyprland_toplevel_mapping_manager_v1 as mapping, hyprland_toplevel_window_mapping_handle_v1 as mapped};
use protocols::workspace_source::hyprland_workspace_image_capture_source_manager_v1 as of_workspace;

/// Hyprland's own, from its hyprland-protocols (`shell/protocols`).
pub mod protocols {
    macro_rules! client {
        ($name:ident, $path:literal, [$($import:path),*]) => {
            pub mod $name {
                #![allow(dead_code, non_camel_case_types, unused_unsafe, unused_variables)]
                #![allow(non_upper_case_globals, non_snake_case, unused_imports, missing_docs, clippy::all)]
                use wayland_client;
                use wayland_client::protocol::*;
                $(use $import::{client::*};)*
                pub mod __interfaces {
                    use wayland_client::protocol::__interfaces::*;
                    $(use $import::{client::__interfaces::*};)*
                    wayland_scanner::generate_interfaces!($path);
                }
                use self::__interfaces::*;
                wayland_scanner::generate_client_code!($path);
            }
        };
    }
    client!(mapping, "./protocols/hyprland-toplevel-mapping-v1.xml", [wayland_protocols::ext::foreign_toplevel_list::v1, wayland_protocols_wlr::foreign_toplevel::v1]);
    client!(workspace_source, "./protocols/hyprland-workspace-image-capture-source-v1.xml", [wayland_protocols::ext::image_capture_source::v1, wayland_protocols::ext::workspace::v1]);
    // For sesion.rs.
    client!(lock_notify, "./protocols/hyprland-lock-notify-v1.xml", []);
}

/// What to take a picture of.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    /// A monitor as it is on screen, by its name.
    Output(String),
    /// A window by its address (`hyprctl clients`), on any workspace and
    /// covered or not: only what it paints, no corners, border or shadow.
    Window(u64),
    /// The windows of a workspace by its name, on a clear background, on
    /// screen or not, as Hyprland draws them.
    Workspace(String),
    /// The same with its wallpaper, bars and the rest of its monitor.
    Desktop(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Output {
    pub name: String,
    /// Its pixels, before turning them.
    pub mode: (i32, i32),
    pub scale: i32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Window {
    /// As in `hyprctl clients`; 0 while it isn't known.
    pub address: u64,
    pub app_id: String,
    pub title: String,
}

/// A piece of a picture that changed (its pixels).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// A picture, borrowed from the shared memory it came in.
pub struct Frame<'a> {
    pub w: u32,
    pub h: u32,
    /// Bytes from a row to the next.
    pub stride: u32,
    pub format: wl_shm::Format,
    pub transform: wl_output::Transform,
    pub damage: &'a [Rect],
    pub data: &'a [u8],
}

/// A picture of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub w: u32,
    pub h: u32,
    /// Rows without padding, `[r, g, b, a]`, premultiplied as the compositor
    /// gives them.
    pub rgba: Vec<u8>,
}

impl Frame<'_> {
    /// Rows without padding, `[b, g, r, a]`: what a `wl_shm` buffer of
    /// `Argb8888` is made of.
    pub fn bgra(&self) -> Vec<u8> {
        let row = self.w as usize * 4;
        let rows = self.data.chunks_exact(self.stride as usize).take(self.h as usize);
        if matches!(self.format, wl_shm::Format::Argb8888 | wl_shm::Format::Xrgb8888) {
            let mut all = Vec::with_capacity(row * self.h as usize);
            rows.for_each(|r| all.extend_from_slice(&r[..row]));
            return all;
        }
        let mut all = self.picture().rgba;
        all.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
        all
    }

    pub fn picture(&self) -> Picture {
        let mut rgba = Vec::with_capacity(self.w as usize * self.h as usize * 4);
        for row in self.data.chunks_exact(self.stride as usize).take(self.h as usize) {
            for p in row[..self.w as usize * 4].chunks_exact(4) {
                rgba.extend_from_slice(&pixel(self.format, [p[0], p[1], p[2], p[3]]));
            }
        }
        Picture { w: self.w, h: self.h, rgba }
    }
}

/// Four bytes of a format as `[r, g, b, a]`.
fn pixel(format: wl_shm::Format, p: [u8; 4]) -> [u8; 4] {
    use wl_shm::Format as F;
    // 10 bits of each color and 2 of alpha, those in the high bits.
    let deep = |swap: bool, opaque: bool| {
        let v = u32::from_le_bytes(p);
        let (hi, mid, lo) = ((v >> 22) as u8, (v >> 12) as u8, (v >> 2) as u8);
        let a = if opaque { 255 } else { (v >> 30) as u8 * 85 };
        if swap { [lo, mid, hi, a] } else { [hi, mid, lo, a] }
    };
    match format {
        F::Argb8888 => [p[2], p[1], p[0], p[3]],
        F::Abgr8888 => p,
        F::Xbgr8888 => [p[0], p[1], p[2], 255],
        F::Xrgb2101010 => deep(false, true),
        F::Argb2101010 => deep(false, false),
        F::Xbgr2101010 => deep(true, true),
        F::Abgr2101010 => deep(true, false),
        _ => [p[2], p[1], p[0], 255],
    }
}

/// The best of what is offered that `pixel` reads: 8 bits before 10.
fn choose(offered: &[wl_shm::Format]) -> Option<wl_shm::Format> {
    use wl_shm::Format as F;
    let good = [F::Argb8888, F::Xrgb8888, F::Abgr8888, F::Xbgr8888, F::Argb2101010, F::Xrgb2101010, F::Abgr2101010, F::Xbgr2101010];
    good.into_iter().find(|f| offered.contains(f))
}

// ---------------------------------------------------------------- whose it is

/// Streams open in this process, and when the last one closed.
static OPEN: Mutex<(usize, Option<Instant>)> = Mutex::new((0, None));

/// Hyprland's `screencast` event says so about half a second late.
const ECHO: Duration = Duration::from_millis(1500);

/// Something of nosbar that shares the screen in another process (the
/// recorder), while it is there.
pub struct Ours(());

impl Ours {
    pub fn hold() -> Self {
        OPEN.lock().unwrap_or_else(|e| e.into_inner()).0 += 1;
        Self(())
    }
}

impl Drop for Ours {
    fn drop(&mut self) {
        let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
        *open = (open.0.saturating_sub(1), Some(Instant::now()));
    }
}

/// Nosbar itself is looking at the screen, or was until a moment ago: that
/// `screencast` is no reason for the privacy pill nor to hush the notices.
pub fn ours() -> bool {
    let (open, closed) = *OPEN.lock().unwrap_or_else(|e| e.into_inner());
    open > 0 || closed.is_some_and(|t| t.elapsed() < ECHO)
}

// ---------------------------------------------------------------- memory

/// A buffer the compositor writes and we read (or the other way round).
pub struct Shm {
    pub buffer: wl_buffer::WlBuffer,
    pool: wl_shm_pool::WlShmPool,
    map: *mut u8,
    len: usize,
    pub w: u32,
    pub h: u32,
    pub stride: u32,
    pub format: wl_shm::Format,
}

// SAFETY: the mapping belongs to this value alone and is freed with it.
unsafe impl Send for Shm {}

impl Shm {
    fn new(shm: &wl_shm::WlShm, qh: &QueueHandle<State>, w: u32, h: u32, format: wl_shm::Format) -> Result<Self, String> {
        let len = w as usize * h as usize * 4;
        if len == 0 || len > i32::MAX as usize {
            return Err(format!("a picture of {w}x{h}"));
        }
        let file = wl::memfd(&[]).map_err(|e| e.to_string())?;
        file.set_len(len as u64).map_err(|e| e.to_string())?;
        // SAFETY: a new shared mapping of a file of ours, that long.
        let map = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, file.as_raw_fd(), 0) };
        if map == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let stride = w * 4;
        let pool = shm.create_pool(file.as_fd(), len as i32, qh, ());
        let buffer = pool.create_buffer(0, w as i32, h as i32, stride as i32, format, qh, ());
        Ok(Self { buffer, pool, map: map.cast(), len, w, h, stride, format })
    }

    pub fn bytes(&self) -> &[u8] {
        // SAFETY: the mapping lives as long as `self`. The compositor only
        // writes in it between `capture` and `ready`, and nobody reads then.
        unsafe { std::slice::from_raw_parts(self.map, self.len) }
    }
}

impl Drop for Shm {
    fn drop(&mut self) {
        self.buffer.destroy();
        self.pool.destroy();
        // SAFETY: made in `new` with this length.
        unsafe { libc::munmap(self.map.cast(), self.len) };
    }
}

// ---------------------------------------------------------------- the client

#[derive(Default)]
struct State {
    shm: Option<wl_shm::WlShm>,
    copy: Option<copy::ExtImageCopyCaptureManagerV1>,
    of_output: Option<of_output::ExtOutputImageCaptureSourceManagerV1>,
    of_window: Option<of_window::ExtForeignToplevelImageCaptureSourceManagerV1>,
    of_workspace: Option<of_workspace::HyprlandWorkspaceImageCaptureSourceManagerV1>,
    mapping: Option<mapping::HyprlandToplevelMappingManagerV1>,
    outputs: Vec<(u32, wl_output::WlOutput, Output)>,
    windows: Vec<(toplevel::ExtForeignToplevelHandleV1, Window)>,
    workspaces: Vec<(workspace::ExtWorkspaceHandleV1, String)>,
    /// What the compositor said of each session and of the frame it has.
    sessions: HashMap<u32, Said>,
    frames: HashMap<u32, Got>,
    pieces: Option<pieces::ZwlrScreencopyManagerV1>,
    /// How the piece that was asked for has to be, and how it went.
    piece: Option<(wl_shm::Format, u32, u32, u32)>,
    piece_end: Option<bool>,
    seat: Option<wl_seat::WlSeat>,
    mouse: Option<wl_pointer::WlPointer>,
    pointers: HashMap<u32, Where>,
}

/// How a session wants its buffers. They come in sets that end in `done`.
#[derive(Default)]
struct Said {
    size: (u32, u32),
    formats: Vec<wl_shm::Format>,
    ready: bool,
    stopped: bool,
}

#[derive(Default)]
struct Got {
    transform: Option<wl_output::Transform>,
    damage: Vec<Rect>,
    /// `ready`, or why not.
    end: Option<Result<(), Option<frame::FailureReason>>>,
}

/// Where the pointer is over an output, in its logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Where {
    /// It is over this output.
    pub over: bool,
    pub at: (i32, i32),
    /// Which pixel of its picture points.
    pub hot: (i32, i32),
}

/// The pointer over an output, for as long as this is there.
pub struct Pointer {
    key: u32,
    session: cursor::ExtImageCopyCaptureCursorSessionV1,
    source: source::ExtImageCaptureSourceV1,
    /// Its picture, if it was asked for, a new one only when it changes:
    /// `Client::take`. Clear while it is hidden and when it is one of the
    /// theme's, and black while it isn't over this output.
    pub pictures: Option<Stream>,
}

impl Drop for Pointer {
    fn drop(&mut self) {
        self.session.destroy();
        self.source.destroy();
    }
}

pub struct Client {
    conn: Connection,
    queue: EventQueue<State>,
    st: State,
    next: u32,
}

/// The pictures of a source, one after the other.
pub struct Stream {
    key: u32,
    session: session::ExtImageCopyCaptureSessionV1,
    source: source::ExtImageCaptureSourceV1,
    /// The one being written and the one being read.
    bufs: [Option<Shm>; 2],
    turn: usize,
    /// Asked for and not here yet.
    flying: Option<(u32, frame::ExtImageCopyCaptureFrameV1)>,
    damage: Vec<Rect>,
    every: Duration,
    asked: Option<Instant>,
}

impl Stream {
    /// No more than a picture each `every`.
    pub fn at_most(mut self, every: Duration) -> Self {
        self.every = every;
        self
    }

    /// A picture was asked for and is not here yet.
    pub fn waits(&self) -> bool {
        self.flying.is_some()
    }

    /// Its memory, once its picture was read, for another one to `lend` to:
    /// many slow ones, one at a time, need no more than that (a monitor is 16
    /// megabytes or more, and each has two). None: a picture is on its way.
    pub fn spare(&mut self) -> Option<Shm> {
        if self.flying.is_some() {
            return None;
        }
        let read = self.bufs[1 - self.turn].take();
        read.or_else(|| self.bufs[self.turn].take())
    }

    /// The next picture goes there, if it is of that size.
    pub fn lend(&mut self, memory: Shm) {
        if self.flying.is_none() {
            self.bufs[self.turn] = Some(memory);
        }
    }

    /// The same as `at_most`, on one that is already going.
    pub fn pace(&mut self, every: Duration) {
        self.every = every;
    }

    /// How long until it asks for the next one: zero if it is on its way.
    pub fn rests(&self) -> Duration {
        self.asked.filter(|_| self.flying.is_none()).map_or(Duration::ZERO, |t| self.every.saturating_sub(t.elapsed()))
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        if let Some((_, f)) = &self.flying {
            f.destroy();
        }
        self.session.destroy();
        self.source.destroy();
        let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
        *open = (open.0.saturating_sub(1), Some(Instant::now()));
    }
}

impl Client {
    /// To the session's compositor, with everything it has already told.
    pub fn connect() -> Result<Self, String> {
        let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
        let queue = conn.new_event_queue::<State>();
        conn.display().get_registry(&queue.handle(), ());
        let mut c = Self { conn, queue, st: State::default(), next: 0 };
        // The globals, what they list, and the addresses of the windows.
        for _ in 0..3 {
            c.sync()?;
        }
        Ok(c)
    }

    /// Everything asked so far is answered.
    pub fn sync(&mut self) -> Result<(), String> {
        self.queue.roundtrip(&mut self.st).map(drop).map_err(|e| e.to_string())
    }

    pub fn outputs(&self) -> impl Iterator<Item = &Output> {
        self.st.outputs.iter().map(|(.., o)| o)
    }

    pub fn windows(&self) -> impl Iterator<Item = &Window> {
        self.st.windows.iter().map(|(_, w)| w)
    }

    pub fn workspaces(&self) -> impl Iterator<Item = &str> {
        self.st.workspaces.iter().map(|(_, n)| n.as_str())
    }

    /// Pictures of that kind can be taken here.
    pub fn takes(&self, what: &Source) -> bool {
        self.st.copy.is_some()
            && self.st.shm.is_some()
            && match what {
                Source::Output(_) => self.st.of_output.is_some(),
                Source::Window(_) => self.st.of_window.is_some() && self.st.mapping.is_some(),
                Source::Workspace(_) | Source::Desktop(_) => self.st.of_workspace.is_some(),
            }
    }

    fn source(&self, what: &Source) -> Result<source::ExtImageCaptureSourceV1, String> {
        let qh = self.queue.handle();
        let st = &self.st;
        let gone = || format!("{what:?}: not there");
        let cannot = || format!("{what:?}: the compositor can't");
        let workspace = |name: &str, mode| {
            let (w, _) = st.workspaces.iter().find(|(_, n)| n == name).ok_or_else(gone)?;
            Ok::<_, String>(st.of_workspace.as_ref().ok_or_else(cannot)?.create_source(w, mode, &qh, ()))
        };
        Ok(match what {
            Source::Output(name) => {
                let (_, out, _) = st.outputs.iter().find(|(.., o)| o.name == *name).ok_or_else(gone)?;
                st.of_output.as_ref().ok_or_else(cannot)?.create_source(out, &qh, ())
            }
            Source::Window(address) => {
                let (win, _) = st.windows.iter().find(|(_, w)| w.address == *address && *address != 0).ok_or_else(gone)?;
                st.of_window.as_ref().ok_or_else(cannot)?.create_source(win, &qh, ())
            }
            Source::Workspace(name) => workspace(name, of_workspace::CaptureMode::WindowsOnly)?,
            Source::Desktop(name) => workspace(name, of_workspace::CaptureMode::Everything)?,
        })
    }

    /// Start taking pictures of it. `cursor`: with the pointer.
    pub fn open(&mut self, what: &Source, cursor: bool) -> Result<Stream, String> {
        let copy = self.st.copy.clone().ok_or("the compositor gives no pictures")?;
        let source = self.source(what)?;
        self.next += 1;
        let key = self.next;
        let options = if cursor { copy::Options::PaintCursors } else { copy::Options::empty() };
        let session = copy.create_session(&source, options, &self.queue.handle(), key);
        self.st.sessions.insert(key, Said::default());
        OPEN.lock().unwrap_or_else(|e| e.into_inner()).0 += 1;
        Ok(Stream { key, session, source, bufs: [None, None], turn: 0, flying: None, damage: Vec::new(), every: Duration::ZERO, asked: None })
    }

    /// Ask for the next picture of `s` if none is on its way, it is time and
    /// the compositor has said how it has to be.
    fn ask(&mut self, s: &mut Stream) -> Result<(), String> {
        let said = self.st.sessions.get(&s.key).filter(|said| !said.stopped).ok_or("it is gone")?;
        if s.flying.is_some() || !said.ready || !s.rests().is_zero() {
            return Ok(());
        }
        let format = choose(&said.formats).ok_or_else(|| format!("none of its formats: {:?}", said.formats))?;
        let (w, h) = said.size;
        let qh = self.queue.handle();
        let slot = &mut s.bufs[s.turn];
        let buf = match slot.take().filter(|b| (b.w, b.h, b.format) == (w, h, format)) {
            Some(b) => b,
            None => Shm::new(self.st.shm.as_ref().ok_or("no wl_shm")?, &qh, w, h, format)?,
        };
        self.next += 1;
        let key = self.next;
        let f = s.session.create_frame(&qh, key);
        f.attach_buffer(&buf.buffer);
        // Two buffers in turns: each has to be written whole.
        f.damage_buffer(0, 0, w as i32, h as i32);
        f.capture();
        *slot = Some(buf);
        self.st.frames.insert(key, Got::default());
        s.flying = Some((key, f));
        s.asked = Some(Instant::now());
        Ok(())
    }

    /// Wait at most `wait` for the compositor to say something, and see to
    /// it. `wake`: another descriptor that ends the wait (-1: none).
    pub fn turn(&mut self, wake: RawFd, wait: Duration) -> Result<(), String> {
        if self.queue.dispatch_pending(&mut self.st).map_err(|e| e.to_string())? > 0 {
            return Ok(());
        }
        // Rounded up: less than a millisecond would be a spin.
        let ms = i32::try_from(wait.as_micros().div_ceil(1000)).unwrap_or(i32::MAX);
        wl::wait(&self.queue, wake, ms)?;
        self.queue.dispatch_pending(&mut self.st).map(drop).map_err(|e| e.to_string())
    }

    /// The picture of `s` that came, if one did, and the next one asked for.
    /// The frame can be read until the next `take` of the same stream.
    pub fn take<'a>(&mut self, s: &'a mut Stream) -> Result<Option<Frame<'a>>, String> {
        let end = s.flying.as_ref().and_then(|(key, _)| self.st.frames.get(key)?.end);
        let (Some(end), Some((key, f))) = (end, if end.is_some() { s.flying.take() } else { None }) else {
            self.ask(s)?;
            return Ok(None);
        };
        f.destroy();
        let got = self.st.frames.remove(&key).unwrap_or_default();
        match end {
            Ok(()) => {}
            // It is changing its size: at once with the new one.
            Err(Some(frame::FailureReason::BufferConstraints)) => {
                s.asked = None;
                self.ask(s)?;
                return Ok(None);
            }
            Err(Some(frame::FailureReason::Stopped)) => return Err("it is gone".into()),
            Err(why) => return Err(format!("no picture: {why:?}")),
        }
        let done = s.turn;
        s.turn = 1 - s.turn;
        s.damage = got.damage;
        self.ask(s)?;
        let Some(b) = &s.bufs[done] else { return Ok(None) };
        let transform = got.transform.unwrap_or(wl_output::Transform::Normal);
        Ok(Some(Frame { w: b.w, h: b.h, stride: b.stride, format: b.format, transform, damage: &s.damage, data: b.bytes() }))
    }

    /// No more pictures of it.
    pub fn close(&mut self, s: Stream) {
        self.st.sessions.remove(&s.key);
        if let Some((key, _)) = &s.flying {
            self.st.frames.remove(key);
        }
        drop(s);
        let _ = self.conn.flush();
    }

    /// `r` of the output `name` (its logical pixels) as it is on screen, with
    /// the pointer painted or without it. Unlike `picture`, only that piece
    /// is copied.
    pub fn piece(&mut self, name: &str, r: Rect, cursor: bool) -> Result<Picture, String> {
        let gone = || format!("{name}: not there");
        let out = self.st.outputs.iter().find(|(.., o)| o.name == name).map(|(_, w, _)| w.clone()).ok_or_else(gone)?;
        let all = self.st.pieces.clone().ok_or("the compositor gives no pieces")?;
        let qh = self.queue.handle();
        (self.st.piece, self.st.piece_end) = (None, None);
        let f = all.capture_output_region(cursor.into(), &out, r.x, r.y, r.w, r.h, &qh, ());
        let mut buf = None;
        let until = Instant::now() + Duration::from_millis(500);
        let got = loop {
            if let (None, Some((format, w, h, stride))) = (&buf, self.st.piece) {
                if stride != w * 4 {
                    break Err(format!("{name}: rows of {stride} for {w}"));
                }
                match Shm::new(self.st.shm.as_ref().ok_or("no wl_shm")?, &qh, w, h, format) {
                    Ok(b) => f.copy(&buf.insert(b).buffer),
                    Err(e) => break Err(e),
                }
            }
            match (self.st.piece_end, &buf) {
                (Some(true), Some(b)) => {
                    let frame = Frame { w: b.w, h: b.h, stride: b.stride, format: b.format, transform: wl_output::Transform::Normal, damage: &[], data: b.bytes() };
                    break Ok(frame.picture());
                }
                (Some(_), _) => break Err(format!("{name}: no picture")),
                _ if Instant::now() > until => break Err(format!("{name}: no picture came")),
                _ => {}
            }
            if let Err(e) = self.turn(-1, Duration::from_millis(50)) {
                break Err(e);
            }
        };
        f.destroy();
        got
    }

    /// How big what `s` looks at is now, in pixels, also when no picture of it
    /// is taken: it changes with each step of an animation.
    pub fn size_of(&self, s: &Stream) -> (u32, u32) {
        self.st.sessions.get(&s.key).map_or((0, 0), |said| said.size)
    }

    /// Follow the pointer over the output `name`: `whereabouts`. `pictures`:
    /// those too. If they begin while it is hidden Hyprland closes the
    /// connection: ask with one that can be made again.
    pub fn pointer(&mut self, name: &str, pictures: bool) -> Result<Pointer, String> {
        let copy = self.st.copy.clone().ok_or("the compositor gives no pictures")?;
        let mouse = self.st.mouse.clone().ok_or("no pointer")?;
        let what = Source::Output(name.to_owned());
        let (source, other) = (self.source(&what)?, pictures.then(|| self.source(&what)).transpose()?);
        self.next += 1;
        let key = self.next;
        let qh = self.queue.handle();
        let session = copy.create_pointer_cursor_session(&source, &mouse, &qh, key);
        self.st.pointers.insert(key, Where::default());
        let pictures = other.map(|source| {
            let session = session.get_capture_session(&qh, key);
            self.st.sessions.insert(key, Said::default());
            OPEN.lock().unwrap_or_else(|e| e.into_inner()).0 += 1;
            Stream { key, session, source, bufs: [None, None], turn: 0, flying: None, damage: Vec::new(), every: Duration::ZERO, asked: None }
        });
        Ok(Pointer { key, session, source, pictures })
    }

    /// Follow it no more.
    pub fn forget(&mut self, p: Pointer) {
        self.st.pointers.remove(&p.key);
        self.st.sessions.remove(&p.key);
        drop(p);
        let _ = self.conn.flush();
    }

    pub fn whereabouts(&self, p: &Pointer) -> Where {
        self.st.pointers.get(&p.key).copied().unwrap_or_default()
    }

    /// How big the pointer's picture is. It is known even when the picture
    /// itself comes clear, as Hyprland gives the ones of its own theme.
    pub fn pointer_size(&self, p: &Pointer) -> (u32, u32) {
        self.st.sessions.get(&p.key).map_or((0, 0), |s| s.size)
    }

    /// One picture, now.
    pub fn picture(&mut self, what: &Source, cursor: bool) -> Result<Picture, String> {
        let mut s = self.open(what, cursor)?;
        let until = Instant::now() + Duration::from_secs(2);
        let shot = loop {
            match self.take(&mut s) {
                Ok(Some(f)) => break Ok(f.picture()),
                Ok(None) => {}
                Err(e) => break Err(format!("{what:?}: {e}")),
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break Err(format!("{what:?}: no picture came"));
            }
            if let Err(e) = self.turn(-1, left) {
                break Err(e);
            }
        };
        self.close(s);
        shot
    }

    /// The same of several at once, in their order, each as `keep` leaves it
    /// or why it isn't there; with the pointer or not. `wait`: for the first
    /// `needed`; the rest have a moment more, no matter how long that is.
    pub fn at_once<T>(&mut self, what: &[(Source, bool)], needed: usize, wait: Duration, keep: impl Fn(&Frame) -> T) -> Vec<Result<T, String>> {
        const MOMENT: Duration = Duration::from_millis(150);
        let mut all: Vec<(Option<Stream>, Result<T, String>)> = what
            .iter()
            .map(|(w, cursor)| match self.open(w, *cursor) {
                Ok(s) => (Some(s), Err("no picture came".into())),
                Err(e) => (None, Err(e)),
            })
            .collect();
        let (mut until, mut waiting) = (Instant::now() + wait, true);
        while all.iter().any(|(s, _)| s.is_some()) {
            for (stream, got) in &mut all {
                let Some(s) = stream else { continue };
                match self.take(s) {
                    Ok(None) => continue,
                    Ok(Some(f)) => *got = Ok(keep(&f)),
                    Err(e) => *got = Err(e),
                }
                if let Some(s) = stream.take() {
                    self.close(s);
                }
            }
            if std::mem::replace(&mut waiting, all.iter().take(needed).any(|(s, _)| s.is_some())) && !waiting {
                until = until.min(Instant::now() + MOMENT);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() || all.iter().all(|(s, _)| s.is_none()) || self.turn(-1, left).is_err() {
                break;
            }
        }
        all.into_iter()
            .zip(what)
            .map(|((s, got), (w, _))| {
                s.into_iter().for_each(|s| self.close(s));
                got.map_err(|e| format!("{w:?}: {e}"))
            })
            .collect()
    }
}

// ---------------------------------------------------------------- what comes

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(st: &mut Self, reg: &wl_registry::WlRegistry, ev: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        match ev {
            wl_registry::Event::Global { name, interface, version } => match interface.as_str() {
                "wl_shm" => st.shm = Some(reg.bind(name, 1, qh, ())),
                // v4 says its name.
                "wl_output" if version >= 4 => {
                    let out = reg.bind(name, 4, qh, ());
                    st.outputs.push((name, out, Output { scale: 1, ..Output::default() }));
                }
                "zwlr_screencopy_manager_v1" => st.pieces = Some(reg.bind(name, 1, qh, ())),
                "wl_seat" if st.seat.is_none() => st.seat = Some(reg.bind(name, 1, qh, ())),
                "ext_image_copy_capture_manager_v1" => st.copy = Some(reg.bind(name, 1, qh, ())),
                "ext_output_image_capture_source_manager_v1" => st.of_output = Some(reg.bind(name, 1, qh, ())),
                "ext_foreign_toplevel_image_capture_source_manager_v1" => st.of_window = Some(reg.bind(name, 1, qh, ())),
                "hyprland_workspace_image_capture_source_manager_v1" => st.of_workspace = Some(reg.bind(name, 1, qh, ())),
                "hyprland_toplevel_mapping_manager_v1" => {
                    let m: mapping::HyprlandToplevelMappingManagerV1 = reg.bind(name, 1, qh, ());
                    // The windows may have come before it.
                    for (win, _) in &st.windows {
                        m.get_window_for_toplevel(win, qh, win.id());
                    }
                    st.mapping = Some(m);
                }
                "ext_foreign_toplevel_list_v1" => {
                    reg.bind::<toplevels::ExtForeignToplevelListV1, _, _>(name, 1, qh, ());
                }
                "ext_workspace_manager_v1" => {
                    reg.bind::<workspaces::ExtWorkspaceManagerV1, _, _>(name, 1, qh, ());
                }
                _ => {}
            },
            wl_registry::Event::GlobalRemove { name } => st.outputs.retain(|(n, ..)| *n != name),
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(st: &mut Self, out: &wl_output::WlOutput, ev: wl_output::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let Some((.., o)) = st.outputs.iter_mut().find(|(_, w, _)| w == out) else { return };
        match ev {
            wl_output::Event::Name { name } => o.name = name,
            wl_output::Event::Scale { factor } => o.scale = factor,
            wl_output::Event::Mode { flags: WEnum::Value(f), width, height, .. } if f.contains(wl_output::Mode::Current) => o.mode = (width, height),
            _ => {}
        }
    }
}

impl Dispatch<piece::ZwlrScreencopyFrameV1, ()> for State {
    fn event(st: &mut Self, _: &piece::ZwlrScreencopyFrameV1, ev: piece::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match ev {
            piece::Event::Buffer { format: WEnum::Value(f), width, height, stride } => st.piece = Some((f, width, height, stride)),
            piece::Event::Ready { .. } => st.piece_end = Some(true),
            piece::Event::Failed => st.piece_end = Some(false),
            _ => {}
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(st: &mut Self, seat: &wl_seat::WlSeat, ev: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(c) } = ev {
            if c.contains(wl_seat::Capability::Pointer) && st.mouse.is_none() {
                st.mouse = Some(seat.get_pointer(qh, ()));
            }
        }
    }
}

impl Dispatch<cursor::ExtImageCopyCaptureCursorSessionV1, u32> for State {
    fn event(st: &mut Self, _: &cursor::ExtImageCopyCaptureCursorSessionV1, ev: cursor::Event, key: &u32, _: &Connection, _: &QueueHandle<Self>) {
        let Some(p) = st.pointers.get_mut(key) else { return };
        match ev {
            cursor::Event::Enter => p.over = true,
            cursor::Event::Leave => p.over = false,
            cursor::Event::Position { x, y } => p.at = (x, y),
            cursor::Event::Hotspot { x, y } => p.hot = (x, y),
            _ => {}
        }
    }
}

impl Dispatch<toplevels::ExtForeignToplevelListV1, ()> for State {
    fn event(st: &mut Self, _: &toplevels::ExtForeignToplevelListV1, ev: toplevels::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let toplevels::Event::Toplevel { toplevel } = ev {
            if let Some(m) = &st.mapping {
                m.get_window_for_toplevel(&toplevel, qh, toplevel.id());
            }
            st.windows.push((toplevel, Window::default()));
        }
    }

    event_created_child!(State, toplevels::ExtForeignToplevelListV1, [
        toplevels::EVT_TOPLEVEL_OPCODE => (toplevel::ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<toplevel::ExtForeignToplevelHandleV1, ()> for State {
    fn event(st: &mut Self, win: &toplevel::ExtForeignToplevelHandleV1, ev: toplevel::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if matches!(ev, toplevel::Event::Closed) {
            st.windows.retain(|(w, _)| w != win);
            return win.destroy();
        }
        let Some((_, w)) = st.windows.iter_mut().find(|(w, _)| w == win) else { return };
        match ev {
            toplevel::Event::Title { title } => w.title = title,
            toplevel::Event::AppId { app_id } => w.app_id = app_id,
            _ => {}
        }
    }
}

impl Dispatch<mapped::HyprlandToplevelWindowMappingHandleV1, ObjectId> for State {
    fn event(st: &mut Self, m: &mapped::HyprlandToplevelWindowMappingHandleV1, ev: mapped::Event, win: &ObjectId, _: &Connection, _: &QueueHandle<Self>) {
        if let mapped::Event::WindowAddress { address_hi, address } = ev {
            if let Some((_, w)) = st.windows.iter_mut().find(|(w, _)| w.id() == *win) {
                w.address = u64::from(address_hi) << 32 | u64::from(address);
            }
        }
        m.destroy();
    }
}

impl Dispatch<workspaces::ExtWorkspaceManagerV1, ()> for State {
    fn event(st: &mut Self, _: &workspaces::ExtWorkspaceManagerV1, ev: workspaces::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let workspaces::Event::Workspace { workspace } = ev {
            st.workspaces.push((workspace, String::new()));
        }
    }

    event_created_child!(State, workspaces::ExtWorkspaceManagerV1, [
        workspaces::EVT_WORKSPACE_GROUP_OPCODE => (group::ExtWorkspaceGroupHandleV1, ()),
        workspaces::EVT_WORKSPACE_OPCODE => (workspace::ExtWorkspaceHandleV1, ()),
    ]);
}

impl Dispatch<workspace::ExtWorkspaceHandleV1, ()> for State {
    fn event(st: &mut Self, ws: &workspace::ExtWorkspaceHandleV1, ev: workspace::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match ev {
            workspace::Event::Name { name } => {
                if let Some((_, n)) = st.workspaces.iter_mut().find(|(w, _)| w == ws) {
                    *n = name;
                }
            }
            workspace::Event::Removed => {
                st.workspaces.retain(|(w, _)| w != ws);
                ws.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<session::ExtImageCopyCaptureSessionV1, u32> for State {
    fn event(st: &mut Self, _: &session::ExtImageCopyCaptureSessionV1, ev: session::Event, key: &u32, _: &Connection, _: &QueueHandle<Self>) {
        let Some(s) = st.sessions.get_mut(key) else { return };
        // After a `done`, another set starts from nothing.
        if s.ready && matches!(ev, session::Event::BufferSize { .. } | session::Event::ShmFormat { .. }) {
            s.formats.clear();
            s.ready = false;
        }
        match ev {
            session::Event::BufferSize { width, height } => s.size = (width, height),
            session::Event::ShmFormat { format: WEnum::Value(f) } => s.formats.push(f),
            session::Event::Done => s.ready = true,
            session::Event::Stopped => s.stopped = true,
            _ => {}
        }
    }
}

impl Dispatch<frame::ExtImageCopyCaptureFrameV1, u32> for State {
    fn event(st: &mut Self, _: &frame::ExtImageCopyCaptureFrameV1, ev: frame::Event, key: &u32, _: &Connection, _: &QueueHandle<Self>) {
        let Some(f) = st.frames.get_mut(key) else { return };
        match ev {
            frame::Event::Transform { transform: WEnum::Value(t) } => f.transform = Some(t),
            frame::Event::Damage { x, y, width, height } => f.damage.push(Rect { x, y, w: width, h: height }),
            frame::Event::Ready => f.end = Some(Ok(())),
            frame::Event::Failed { reason } => f.end = Some(Err(reason.into_result().ok())),
            _ => {}
        }
    }
}

delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_pointer::WlPointer);
delegate_noop!(State: ignore pieces::ZwlrScreencopyManagerV1);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore group::ExtWorkspaceGroupHandleV1);
delegate_noop!(State: ignore source::ExtImageCaptureSourceV1);
delegate_noop!(State: ignore copy::ExtImageCopyCaptureManagerV1);
delegate_noop!(State: ignore of_output::ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(State: ignore of_window::ExtForeignToplevelImageCaptureSourceManagerV1);
delegate_noop!(State: ignore of_workspace::HyprlandWorkspaceImageCaptureSourceManagerV1);
delegate_noop!(State: ignore mapping::HyprlandToplevelMappingManagerV1);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_formats_come_out_as_rgba() {
        use wl_shm::Format as F;
        assert_eq!(pixel(F::Argb8888, [0, 128, 255, 40]), [255, 128, 0, 40]);
        assert_eq!(pixel(F::Xrgb8888, [0, 128, 255, 0]), [255, 128, 0, 255]);
        assert_eq!(pixel(F::Abgr8888, [255, 128, 0, 40]), [255, 128, 0, 40]);
        let deep = 3u32 << 30 | 1023 << 20 | 512 << 10;
        assert_eq!(pixel(F::Argb2101010, deep.to_le_bytes()), [255, 128, 0, 255]);
        assert_eq!(pixel(F::Xbgr2101010, deep.to_le_bytes()), [0, 128, 255, 255]);
        assert_eq!(choose(&[F::Xbgr2101010, F::Xrgb8888]), Some(F::Xrgb8888));
        assert_eq!(choose(&[F::Rgb565]), None);
    }

    #[test]
    fn a_row_loses_its_padding() {
        let data = [1, 2, 3, 4, 9, 9, 9, 9, 5, 6, 7, 8, 9, 9, 9, 9];
        let f = Frame { w: 1, h: 2, stride: 8, format: wl_shm::Format::Abgr8888, transform: wl_output::Transform::Normal, damage: &[], data: &data };
        assert_eq!(f.picture(), Picture { w: 1, h: 2, rgba: vec![1, 2, 3, 4, 5, 6, 7, 8] });
        assert_eq!(f.bgra(), [3, 2, 1, 4, 7, 6, 5, 8]);
        let f = Frame { format: wl_shm::Format::Xrgb8888, ..f };
        assert_eq!(f.bgra(), [1, 2, 3, 4, 5, 6, 7, 8]);
    }

    /// Against the Hyprland around it (scripts/dev/hypr/sesion), by hand:
    /// `FOTOS=dir nosbar-HASH --ignored --nocapture pictures_of_a_real`.
    #[test]
    #[ignore]
    fn pictures_of_a_real_hyprland() {
        let dir = std::path::PathBuf::from(std::env::var("FOTOS").expect("FOTOS=dir"));
        let started = Instant::now();
        let mut c = Client::connect().unwrap();
        eprintln!("connected in {:?}", started.elapsed());
        eprintln!("outputs {:?}\nwindows {:?}\nworkspaces {:?}", c.outputs().collect::<Vec<_>>(), c.windows().collect::<Vec<_>>(), c.workspaces().collect::<Vec<_>>());
        let mut all: Vec<Source> = c.outputs().map(|o| Source::Output(o.name.clone())).collect();
        all.extend(c.windows().map(|w| Source::Window(w.address)));
        all.extend(c.workspaces().flat_map(|w| [Source::Workspace(w.into()), Source::Desktop(w.into())]));
        for (i, what) in all.iter().enumerate() {
            let started = Instant::now();
            let p = c.picture(what, false).unwrap();
            eprintln!("{i}.png {what:?}: {}x{} in {:?}", p.w, p.h, started.elapsed());
            image::save_buffer(dir.join(format!("{i}.png")), &p.rgba, p.w, p.h, image::ColorType::Rgba8).unwrap();
        }
        assert!(c.picture(&Source::Window(1), false).is_err());
        for what in [&all[0], all.last().unwrap()] {
            let mut s = c.open(what, false).unwrap().at_most(Duration::from_millis(200));
            let (mut frames, until) = (0, Instant::now() + Duration::from_secs(1));
            while Instant::now() < until {
                frames += i32::from(c.take(&mut s).unwrap().is_some());
                let wait = Some(s.rests()).filter(|r| !r.is_zero()).unwrap_or(until.saturating_duration_since(Instant::now()));
                c.turn(-1, wait).unwrap();
            }
            eprintln!("{what:?}: {frames} pictures in a second, 5 at most");
            c.close(s);
        }
    }
}
