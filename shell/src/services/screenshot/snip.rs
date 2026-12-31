//! The capture bar (Super+Shift+S), like Windows' Snipping Tool: the screen
//! freezes under the overlay and the bar (a popup of the UI, `views::snip`)
//! floats on top of it. The bar picks photo or video and the mode; the
//! overlay takes the selection:
//!
//! - Rectangle: drag, as with Super+S.
//! - Window: the window under the pointer (i3's tree) lights up; click.
//! - Full screen: the monitor under the pointer; picking it in the bar's
//!   menu takes the one the bar is on right away.
//! - Freeform: a lasso; the PNG keeps what is inside, transparent outside.
//!
//! A photo is saved next to the other captures (same folder and name, no
//! frame) and opened in the editor (`nosbar screenshot edit FILE`, its
//! own process); if that fails it is copied and notified instead. A video
//! records the selection (its bounding box for a lasso) with `record`.
//!
//! The session runs on the daemon's screenshot thread. The overlay only
//! grabs the keyboard (Escape), so clicks on the bar, which is stacked
//! above it, reach the UI. The UI talks to the session through `configure`,
//! `fire` and `cancel`, which wake its poll through a pipe; the session
//! opens and closes the bar with the internal commands `snip-open` and
//! `snip-close`.

use crate::i18n::tr;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::xproto::KeyButMask;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

use super::capture::{self, pick_monitor, Frame};
use super::geom::Rect;
use super::overlay::{self, Overlay};
use super::record::{self, BarKey};
use super::{edit, lasso, windows};

/// The bar's window in the UI.
pub const WINDOW: &str = "snip";

/// Keysym of `s` (Super+Shift+S).
const XK_S: u32 = 0x73;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Rectangle,
    Window,
    Full,
    Freeform,
}

/// Setting values of the modes, in menu order.
pub const MODE_KEYS: &[&str] = &["rectangle", "window", "full", "freeform"];

impl Mode {
    pub const ALL: [Mode; 4] = [Mode::Rectangle, Mode::Window, Mode::Full, Mode::Freeform];

    pub fn key(self) -> &'static str {
        MODE_KEYS[self as usize]
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.key() == s)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Photo,
    Video,
}

/// What the bar shows, pushed by the UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Config {
    pub mode: Mode,
    pub kind: Kind,
    pub audio: record::Audio,
    /// Notifications in English.
    /// Seconds between choosing and taking it (GNOME).
    pub delay: u8,
    /// The mouse pointer too (GNOME).
    pub cursor: bool,
    /// Adjust the rectangle before taking the photo (GNOME).
    pub adjust: bool,
    /// A video for the editor instead of a finished one (GNOME), with the
    /// camera and without the controls.
    pub project: bool,
    pub camera: bool,
    pub hide: bool,
    /// How far the bar reaches from the top edge, logical.
    pub covers: u16,
}

// ------------------------------------------------------------ selection

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selection {
    Rect(Rect),
    Lasso(Vec<(i32, i32)>),
}

/// Pointer and bar input, already in root coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Press(i32, i32),
    Motion(i32, i32),
    Release(i32, i32),
    Mode(Mode),
    /// Full screen picked in the menu: the monitor under the pointer, now.
    Fire,
    Cancel,
}

/// What the overlay has to do after an input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Continue,
    /// Draw this piece of the lasso.
    Segment((i32, i32), (i32, i32)),
    /// Erase the lasso.
    ClearTrace,
    /// Finished: the selection, or None if cancelled.
    Done(Option<Selection>),
}

/// The selection logic of the overlay, without X.
pub struct Picker<'a> {
    pub mode: Mode,
    bounds: Rect,
    windows: &'a [Rect],
    monitors: &'a [Rect],
    pub pointer: (i32, i32),
    press: Option<(i32, i32)>,
    trace: Vec<(i32, i32)>,
}

impl<'a> Picker<'a> {
    pub fn new(mode: Mode, bounds: Rect, windows: &'a [Rect], monitors: &'a [Rect], pointer: (i32, i32)) -> Self {
        Self {
            mode,
            bounds,
            windows,
            monitors,
            pointer,
            press: None,
            trace: Vec::new(),
        }
    }

    fn monitor(&self, p: (i32, i32)) -> Rect {
        pick_monitor(self.monitors, Some(p), self.bounds)
    }

    fn window(&self, p: (i32, i32)) -> Option<Rect> {
        windows::at(self.windows, p.0, p.1)
            .map(|w| w.intersect(self.bounds))
            .filter(|w| !w.is_empty())
    }

    /// What lights up: the rectangle being dragged, the window or the
    /// monitor under the pointer. Nothing in freeform (the trace shows).
    pub fn highlight(&self) -> Option<Rect> {
        match self.mode {
            Mode::Rectangle => self.press.map(|s| Rect::from_drag(s, self.pointer, self.bounds)),
            Mode::Window => self.window(self.pointer),
            Mode::Full => Some(self.monitor(self.pointer)),
            Mode::Freeform => None,
        }
    }

    pub fn input(&mut self, input: Input) -> Step {
        match input {
            Input::Cancel => Step::Done(None),
            Input::Fire => Step::Done(Some(Selection::Rect(self.monitor(self.pointer)))),
            Input::Mode(m) if m != self.mode => {
                self.mode = m;
                self.press = None;
                if std::mem::take(&mut self.trace).is_empty() {
                    Step::Continue
                } else {
                    Step::ClearTrace
                }
            }
            Input::Mode(_) => Step::Continue,
            Input::Press(x, y) => {
                self.pointer = (x, y);
                self.press = Some((x, y));
                if self.mode == Mode::Freeform {
                    self.trace = vec![(x, y)];
                    return Step::Segment((x, y), (x, y));
                }
                Step::Continue
            }
            Input::Motion(x, y) => {
                self.pointer = (x, y);
                match self.trace.last().copied() {
                    Some(last) if self.press.is_some() && self.mode == Mode::Freeform && last != (x, y) => {
                        self.trace.push((x, y));
                        Step::Segment(last, (x, y))
                    }
                    _ => Step::Continue,
                }
            }
            Input::Release(x, y) => {
                self.pointer = (x, y);
                let Some(start) = self.press.take() else {
                    return Step::Continue;
                };
                match self.mode {
                    Mode::Rectangle => {
                        let r = Rect::from_drag(start, (x, y), self.bounds);
                        // A click without dragging keeps the bar open.
                        match r.is_capture() {
                            true => Step::Done(Some(Selection::Rect(r))),
                            false => Step::Continue,
                        }
                    }
                    Mode::Window => match self.window((x, y)) {
                        Some(w) => Step::Done(Some(Selection::Rect(w))),
                        None => Step::Continue,
                    },
                    Mode::Full => Step::Done(Some(Selection::Rect(self.monitor((x, y))))),
                    Mode::Freeform => {
                        if self.trace.last() != Some(&(x, y)) {
                            self.trace.push((x, y));
                        }
                        if lasso::is_capture(&self.trace, self.bounds) {
                            Step::Done(Some(Selection::Lasso(std::mem::take(&mut self.trace))))
                        } else {
                            self.trace.clear();
                            Step::ClearTrace
                        }
                    }
                }
            }
        }
    }
}

// ------------------------------------------------------------ control

struct Ctl {
    config: Config,
    active: bool,
    cancel: bool,
    fire: bool,
    accept: bool,
    /// The camera's window, on the monitor of the bar (logical).
    camera: Option<Rect>,
    /// Photo or video for the bar that opens next.
    next: Option<Kind>,
    /// Write end of the session's wake pipe.
    wake: Option<OwnedFd>,
}

fn ctl() -> MutexGuard<'static, Ctl> {
    static CTL: Mutex<Ctl> = Mutex::new(Ctl {
        config: Config {
            mode: Mode::Rectangle,
            kind: Kind::Photo,
            audio: record::Audio {
                system: false,
                mic: false,
            },
            delay: 0,
            cursor: false,
            adjust: false,
            project: false,
            camera: false,
            hide: false,
            covers: 0,
        },
        active: false,
        cancel: false,
        fire: false,
        accept: false,
        camera: None,
        next: None,
        wake: None,
    });
    CTL.lock().unwrap_or_else(|e| e.into_inner())
}

fn wake(c: &Ctl) {
    if let Some(fd) = &c.wake {
        let b = 1u8;
        // SAFETY: one byte to our own non-blocking pipe; full = already awake.
        unsafe { libc::write(fd.as_raw_fd(), &b as *const u8 as *const libc::c_void, 1) };
    }
}

/// New bar state from the UI.
pub fn configure(config: Config) {
    let mut c = ctl();
    c.config = config;
    wake(&c);
}

pub fn config() -> Config {
    ctl().config
}

/// The theme changed: what the overlay draws of it, it draws again.
pub fn redraw() {
    let c = ctl();
    if c.active {
        wake(&c);
    }
}

/// The menu picked Full screen: take the monitor under the pointer now.
pub fn fire() {
    let mut c = ctl();
    if c.active {
        c.fire = true;
        wake(&c);
    }
}

/// The bar's main button: take the selection as it is (GNOME).
pub fn accept() {
    let mut c = ctl();
    if c.active {
        c.accept = true;
        wake(&c);
    }
}

/// Where the camera's window is while the bar is up: nothing to press goes
/// under it.
pub fn camera_at(at: Option<Rect>) {
    let mut c = ctl();
    if c.camera != at {
        c.camera = at;
        wake(&c);
    }
}

/// Close the bar without capturing (its X, Escape, another popup).
pub fn cancel() {
    let mut c = ctl();
    if c.active {
        c.cancel = true;
        wake(&c);
    }
}

/// A session is running (the overlay and the bar are up).
pub fn active() -> bool {
    ctl().active
}

/// Super+Shift+S: stop a recording, close the bar or open it.
pub fn bar_key() -> Result<(), String> {
    match record::bar_key(record::recording(), active()) {
        BarKey::Stop => record::stop().map(|_| ()),
        BarKey::Close => {
            cancel();
            Ok(())
        }
        BarKey::Open => super::start_snip(),
    }
}

/// What the bar asked for since the last call.
pub(super) struct Commands {
    pub config: Config,
    pub fire: bool,
    pub accept: bool,
    pub cancel: bool,
    pub camera: Option<Rect>,
}

pub(super) fn commands() -> Commands {
    let mut c = ctl();
    Commands {
        config: c.config,
        fire: std::mem::take(&mut c.fire),
        accept: std::mem::take(&mut c.accept),
        cancel: std::mem::take(&mut c.cancel),
        camera: c.camera,
    }
}

/// The bar opens next on `kind`.
pub(super) fn start_with(kind: Kind) {
    ctl().next = Some(kind);
}

pub fn take_kind() -> Option<Kind> {
    ctl().next.take()
}

/// `{ready}`: there is a selection waiting for the bar's main button.
pub const TOPIC: &str = "snip";

pub(super) fn ready(on: bool) {
    crate::bus::publish(TOPIC, &serde_json::json!({ "ready": on }));
}

/// A session is running from this until it is dropped.
pub(super) struct Live(OwnedFd);

impl Live {
    /// Readable when `commands` has something.
    pub fn wake(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        let mut c = ctl();
        c.active = false;
        c.wake = None;
    }
}

pub(super) fn begin() -> Result<Live, String> {
    let (read, write) = pipe()?;
    let mut c = ctl();
    c.active = true;
    c.cancel = false;
    c.fire = false;
    c.accept = false;
    c.camera = None;
    c.wake = Some(write);
    Ok(Live(read))
}

// ------------------------------------------------------------ session

fn e<E: std::fmt::Display>(err: E) -> String {
    err.to_string()
}

/// Ask the UI to show or hide the bar and wait (briefly) until it did.
pub(super) fn ui(cmd: &str) {
    ui_at(cmd, None);
}

/// `ui` on the monitor with this connector.
pub(super) fn ui_at(cmd: &str, out: Option<&str>) {
    let (tx, rx) = channel();
    crate::bus::command_at(vec![cmd.to_string()], out.map(str::to_owned), tx);
    let _ = rx.recv_timeout(Duration::from_secs(1));
}

/// A key of the overlay that is a button of the bar.
pub(crate) fn ui_act(words: &[&str]) {
    let mut cmd = vec!["snip-act".to_string()];
    cmd.extend(words.iter().map(|w| w.to_string()));
    crate::bus::command(cmd, channel().0);
}

fn pipe() -> Result<(OwnedFd, OwnedFd), String> {
    let mut fds = [0; 2];
    // SAFETY: pipe2 fills two new descriptors that we then own.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    // SAFETY: both are fresh descriptors owned by nobody else.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

/// The whole capture: overlay and bar, then the photo or the recording.
pub fn session() -> Result<(), String> {
    let live = begin()?;
    run(live.wake())
}

fn run(wake: RawFd) -> Result<(), String> {
    let (conn, screen_num) = x11rb::connect(None).map_err(e)?;
    let (root, sw, sh) = {
        let s = &conn.setup().roots[screen_num];
        (s.root, s.width_in_pixels, s.height_in_pixels)
    };
    let frame = capture::grab_root(&conn, root, sw, sh)?;
    let bounds = frame.bounds();
    let wins = crate::services::i3::tree()
        .map(|t| windows::visible(&t))
        .unwrap_or_default();
    let monitors = capture::monitors(&conn, root, bounds);
    let picked = {
        let mut ov = Overlay::open(&conn, screen_num, &frame, crate::ui::scale::global())?;
        // Mapped after the overlay, the bar stays above it. An open popup
        // stays too, under the overlay, and lends it the keyboard.
        ui("snip-open");
        super::release_keyboard();
        let picked = ov.grab(false).and_then(|_| {
            let pointer = capture::pointer(&conn, root).unwrap_or((0, 0));
            let mut p = Picker::new(config().mode, bounds, &wins, &monitors, pointer);
            interact(&conn, root, &mut ov, wake, &mut p)
        });
        ui("snip-close");
        picked
    }?;
    drop(conn);
    let Some(sel) = picked else {
        return Ok(());
    };
    let config = config();
    match config.kind {
        Kind::Photo => photo(&frame, &sel),
        Kind::Video => {
            let rect = match &sel {
                Selection::Rect(r) => *r,
                Selection::Lasso(pts) => lasso::bounds(pts, bounds),
            };
            drop(frame);
            // Let the bar and the overlay leave the screen before recording.
            std::thread::sleep(Duration::from_millis(250));
            record::start(record::region(rect, &monitors), config.audio)
        }
    }
}

fn wait(xfd: RawFd, wake: RawFd) -> Result<(), String> {
    let mut fds = [
        libc::pollfd { fd: xfd, events: libc::POLLIN, revents: 0 },
        libc::pollfd { fd: wake, events: libc::POLLIN, revents: 0 },
    ];
    loop {
        // SAFETY: two valid pollfds.
        let r = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        if r >= 0 {
            break;
        }
        let err = std::io::Error::last_os_error();
        if err.kind() != std::io::ErrorKind::Interrupted {
            return Err(err.to_string());
        }
    }
    let mut buf = [0u8; 64];
    // SAFETY: draining our own non-blocking pipe into a local buffer.
    while unsafe { libc::read(wake, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) } > 0 {}
    Ok(())
}

/// The overlay's loop: X events and the bar's changes until a selection.
fn interact(
    conn: &RustConnection,
    root: u32,
    ov: &mut Overlay,
    wake: RawFd,
    p: &mut Picker,
) -> Result<Option<Selection>, String> {
    let escape = overlay::escape_keycodes(conn);
    // The overlay holds the keyboard, so i3 never sees Super+Shift+S again:
    // it closes the bar here.
    let s_key = overlay::keycodes(conn, XK_S, 39);
    let bar_key = KeyButMask::MOD4 | KeyButMask::SHIFT;
    let xfd = conn.stream().as_raw_fd();
    let mut carry: Option<Event> = None;
    ov.set_label(p.mode == Mode::Rectangle);
    ov.update(p.highlight(), p.pointer)?;
    loop {
        let mut inputs = Vec::new();
        let mut exposed = Vec::new();
        let (mode, fire, cancel) = {
            let mut c = ctl();
            (c.config.mode, std::mem::take(&mut c.fire), std::mem::take(&mut c.cancel))
        };
        if mode != p.mode {
            inputs.push(Input::Mode(mode));
        }
        if fire {
            // The pointer was over the bar, where the overlay sees no
            // motion: ask X where it is.
            if let Some((x, y)) = capture::pointer(conn, root) {
                inputs.push(Input::Motion(x, y));
            }
            inputs.push(Input::Fire);
        }
        if cancel {
            inputs.push(Input::Cancel);
        }
        let mut events: Vec<Event> = carry.take().into_iter().collect();
        while let Some(ev) = conn.poll_for_event().map_err(e)? {
            events.push(ev);
        }
        for ev in events {
            match ev {
                Event::Expose(x) if x.window == ov.win => {
                    exposed.push(Rect::new(x.x as i32, x.y as i32, x.width as i32, x.height as i32))
                }
                Event::KeyPress(k) if escape.contains(&k.detail) => inputs.push(Input::Cancel),
                Event::KeyPress(k) if s_key.contains(&k.detail) && k.state.contains(bar_key) => {
                    inputs.push(Input::Cancel)
                }
                Event::ButtonPress(b) if b.detail == 1 => inputs.push(Input::Press(b.root_x as i32, b.root_y as i32)),
                Event::ButtonPress(b) if b.detail == 3 => inputs.push(Input::Cancel),
                Event::ButtonRelease(b) if b.detail == 1 => {
                    inputs.push(Input::Release(b.root_x as i32, b.root_y as i32))
                }
                Event::MotionNotify(m) => inputs.push(Input::Motion(m.root_x as i32, m.root_y as i32)),
                _ => {}
            }
        }
        for i in inputs {
            match p.input(i) {
                Step::Continue => {}
                Step::Segment(a, b) => ov.stroke(a, b)?,
                Step::ClearTrace => ov.clear_stroke()?,
                Step::Done(sel) => return Ok(sel),
            }
        }
        ov.set_label(p.mode == Mode::Rectangle);
        ov.expose(&exposed)?;
        ov.update(p.highlight(), p.pointer)?;
        // Drawing reads replies, which can queue events: handle them first.
        carry = conn.poll_for_event().map_err(e)?;
        if carry.is_none() {
            conn.flush().map_err(e)?;
            wait(xfd, wake)?;
        }
    }
}

// ------------------------------------------------------------ photo

/// Save the selection next to the other captures and open the editor.
fn photo(frame: &Frame, sel: &Selection) -> Result<(), String> {
    let (png, w, h) = match sel {
        Selection::Rect(r) => {
            let shot = frame.crop_rgb(*r);
            (edit::encode_png(&shot)?, shot.w, shot.h)
        }
        Selection::Lasso(pts) => {
            let area = lasso::bounds(pts, frame.bounds());
            let alpha = lasso::mask(pts, area).ok_or("empty selection")?;
            let img = lasso::cut(&frame.crop_rgb(area), &alpha);
            (edit::encode(img.w, img.h, png::ColorType::Rgba, &img.data)?, img.w, img.h)
        }
    };
    let dir = super::output_dir();
    make_dir(&dir)?;
    let base = super::file_base(&crate::services::prefs::get().shot_name, &chrono::Local::now());
    let (path, _) = super::free_paths(&dir, &base);
    edit::write_atomic(&path, &png)?;
    open_editor(path, dir, png, (w, h));
    Ok(())
}

fn make_dir(dir: &std::path::Path) -> Result<(), String> {
    if !crate::services::guard::may_write(dir) {
        return Ok(());
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))
}

/// `screenshot region|full --edit`: the same as a photo of the capture bar
/// (saved unframed next to the other captures, opened in the editor).
pub(super) fn edit_shot(shot: &edit::Rgb) -> Result<(), String> {
    let png = edit::encode_png(shot)?;
    let dir = super::output_dir();
    make_dir(&dir)?;
    let base = super::file_base(&crate::services::prefs::get().shot_name, &chrono::Local::now());
    let (path, _) = super::free_paths(&dir, &base);
    edit::write_atomic(&path, &png)?;
    open_editor(path, dir, png, (shot.w, shot.h));
    Ok(())
}

/// A full desktop: save it with the folder and name from Ajustes, copy it and
/// show it in a notification with what can be done with it.
pub(super) fn keep(shot: &super::freeze::Shot) -> Result<(), String> {
    let png = shot.png()?;
    let dir = super::output_dir();
    make_dir(&dir)?;
    let base = super::file_base(&crate::services::prefs::get().shot_name, &chrono::Local::now());
    let (path, _) = super::free_paths(&dir, &base);
    edit::write_atomic(&path, &png)?;
    let (w, h) = shot.size();
    super::announce(&path, &dir, (w, h));
    Ok(())
}

/// How long a missing or broken editor takes to fail, at most.
const EDITOR_GRACE: Duration = Duration::from_secs(3);

/// `nosbar screenshot edit FILE` as its own process. If it can't start
/// or fails right away, the capture is copied and notified like Super+S.
fn open_editor(path: PathBuf, dir: PathBuf, png: Vec<u8>, size: (u32, u32)) {
    use std::os::unix::process::CommandExt;
    let spawned = super::own_exe().map_err(std::io::Error::other).and_then(|exe| {
        crate::services::util::command(exe)
            .arg("screenshot")
            .arg("edit")
            .arg(&path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .process_group(0)
            .spawn()
    });
    let fallback = move || copy_and_notify(&path, &dir, png, size);
    let mut child = match spawned {
        Ok(c) => c,
        Err(err) => {
            eprintln!("nosbar: screenshot: editor: {err}");
            fallback();
            return;
        }
    };
    std::thread::spawn(move || {
        let deadline = Instant::now() + EDITOR_GRACE;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    if !status.success() {
                        fallback();
                    }
                    return;
                }
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
                // Running: the editor is up. Reap it when it closes.
                Ok(None) => {
                    let _ = child.wait();
                    return;
                }
                Err(_) => return,
            }
        }
    });
}

fn copy_and_notify(path: &Path, dir: &Path, png: Vec<u8>, (w, h): (u32, u32)) {
    let copied = if crate::session::is_wayland() {
        super::copy_wayland(path)
    } else {
        super::owner::daemon().and_then(|o| o.set_png(png))
    };
    if let Err(err) = copied {
        eprintln!("nosbar: screenshot: clipboard: {err}");
    }
    let (p, d) = (path.to_string_lossy(), dir.to_string_lossy());
    crate::services::notifications::post_local(
        super::app(),
        super::copied(),
        &super::notification_body(w, h, dir),
        Some(&p),
        &[(tr("Abrir", "Open"), &p), (tr("Carpeta", "Folder"), &d)],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect::new(0, 0, 4480, 1600);
    const MONS: [Rect; 2] = [Rect::new(0, 0, 2560, 1600), Rect::new(2560, 0, 1920, 1080)];
    const WINS: [Rect; 3] = [
        Rect::new(300, 200, 400, 300),
        Rect::new(0, 0, 1280, 1600),
        Rect::new(2560, 0, 1920, 1080),
    ];

    fn picker(mode: Mode) -> Picker<'static> {
        Picker::new(mode, SCREEN, &WINS, &MONS, (10, 10))
    }

    #[test]
    fn modes_parse_and_round_trip() {
        for m in Mode::ALL {
            assert_eq!(Mode::parse(m.key()), Some(m));
        }
        assert_eq!(Mode::parse("lasso"), None);
        assert_eq!(Mode::default(), Mode::Rectangle);
    }

    #[test]
    fn rectangle_drags_and_a_click_keeps_going() {
        let mut p = picker(Mode::Rectangle);
        assert_eq!(p.highlight(), None);
        assert_eq!(p.input(Input::Press(100, 100)), Step::Continue);
        assert_eq!(p.input(Input::Release(101, 101)), Step::Continue);
        p.input(Input::Press(100, 100));
        p.input(Input::Motion(300, 250));
        assert_eq!(p.highlight(), Some(Rect::new(100, 100, 201, 151)));
        assert_eq!(
            p.input(Input::Release(300, 250)),
            Step::Done(Some(Selection::Rect(Rect::new(100, 100, 201, 151))))
        );
    }

    #[test]
    fn window_mode_picks_the_window_under_the_click() {
        let mut p = picker(Mode::Window);
        p.input(Input::Motion(350, 250));
        assert_eq!(p.highlight(), Some(WINS[0]));
        p.input(Input::Motion(100, 1000));
        assert_eq!(p.highlight(), Some(WINS[1]));
        // Nothing under the pointer (below the small monitor): nothing happens.
        p.input(Input::Press(3000, 1500));
        assert_eq!(p.highlight(), None);
        assert_eq!(p.input(Input::Release(3000, 1500)), Step::Continue);
        p.input(Input::Press(350, 250));
        assert_eq!(p.input(Input::Release(350, 250)), Step::Done(Some(Selection::Rect(WINS[0]))));
    }

    #[test]
    fn full_screen_takes_the_monitor() {
        let mut p = picker(Mode::Full);
        p.input(Input::Motion(3000, 500));
        assert_eq!(p.highlight(), Some(MONS[1]));
        p.input(Input::Press(100, 100));
        assert_eq!(p.input(Input::Release(100, 100)), Step::Done(Some(Selection::Rect(MONS[0]))));
        // Picked in the menu: the monitor under the pointer, without a click.
        let mut p = picker(Mode::Rectangle);
        p.input(Input::Mode(Mode::Full));
        p.input(Input::Motion(2600, 50));
        assert_eq!(p.input(Input::Fire), Step::Done(Some(Selection::Rect(MONS[1]))));
    }

    #[test]
    fn freeform_draws_and_closes_the_lasso() {
        let mut p = picker(Mode::Freeform);
        assert_eq!(p.input(Input::Press(10, 10)), Step::Segment((10, 10), (10, 10)));
        assert_eq!(p.input(Input::Motion(60, 10)), Step::Segment((10, 10), (60, 10)));
        assert_eq!(p.input(Input::Motion(60, 10)), Step::Continue);
        assert_eq!(p.input(Input::Motion(60, 50)), Step::Segment((60, 10), (60, 50)));
        assert_eq!(p.highlight(), None);
        assert_eq!(
            p.input(Input::Release(10, 50)),
            Step::Done(Some(Selection::Lasso(vec![(10, 10), (60, 10), (60, 50), (10, 50)])))
        );
        // A scribble too small to be an area is erased and the bar stays.
        let mut p = picker(Mode::Freeform);
        p.input(Input::Press(10, 10));
        p.input(Input::Motion(12, 11));
        assert_eq!(p.input(Input::Release(13, 11)), Step::ClearTrace);
        // Hovering without the button draws nothing.
        assert_eq!(p.input(Input::Motion(100, 100)), Step::Continue);
    }

    #[test]
    fn changing_mode_drops_the_half_done_selection() {
        let mut p = picker(Mode::Freeform);
        p.input(Input::Press(10, 10));
        p.input(Input::Motion(50, 50));
        assert_eq!(p.input(Input::Mode(Mode::Freeform)), Step::Continue);
        assert_eq!(p.input(Input::Mode(Mode::Rectangle)), Step::ClearTrace);
        assert_eq!(p.input(Input::Release(80, 80)), Step::Continue);
        assert_eq!(p.input(Input::Mode(Mode::Window)), Step::Continue);
        assert_eq!(p.input(Input::Cancel), Step::Done(None));
    }

    #[test]
    fn control_only_acts_on_a_running_session() {
        // No session: the bar's X and the menu do nothing.
        cancel();
        fire();
        assert!(!active());
        let c = ctl();
        assert!(!c.cancel && !c.fire);
    }
}
