//! The lock on X11: one override-redirect window the size of the root
//! (every monitor and the gaps between them), mapped first with a solid
//! color so the screen is covered at once, then keyboard and pointer
//! grabbed. The blurred wallpaper becomes the window's background pixmap
//! when its thread has it, so the server repaints it on its own; only the
//! four blocks of `view` are composed here and uploaded, and only when they
//! change.
//!
//! The window goes back on top whenever something could cover it
//! (VisibilityNotify, any other top-level map or restack) and is mapped and
//! grabbed again if someone unmaps it. RandR changes resize it and rebuild
//! the background. PAM runs on its own thread; the UI loop only sleeps in
//! poll() on the X socket and a wake pipe, with timers for the clock, the
//! shake animation and the countdown.

use std::ffi::{CStr, CString};
use std::os::fd::AsRawFd;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::randr::{self, ConnectionExt as _};
use x11rb::protocol::xkb::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ConfigureWindowAux, ConnectionExt as _, CreateGCAux,
    CreateWindowAux, EventMask, GrabMode, GrabStatus, ImageFormat, ImageOrder, MapState, ModMask, PropMode,
    StackMode, Visibility, Window, WindowClass,
};
use x11rb::protocol::Event as XEvent;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{CURRENT_TIME, NONE};
use xkbcommon::xkb as xkbc;

use super::background::{self, Small};
use super::compose::{Compose, Step};
use super::state::{self, Lock, Secret};
use super::view::{self, Block, Layout, Media, Model, BLOCKS, R};
use super::{Config, Ready};
use crate::ui::scale::Scale;

pub const CLASS: &[u8] = b"nosbar-lock\0nosbar-lock\0";
/// Keep trying to grab this long (another client may hold a grab, e.g. a
/// menu that is closing or the key that started us).
const GRAB_FOR: Duration = Duration::from_secs(3);
/// After mapping and grabbing, give the compositor a frame or two before
/// telling the script the screen is covered (it lets the system sleep).
const READY_GRACE: Duration = Duration::from_millis(120);
const SCREEN_DEBOUNCE: Duration = Duration::from_millis(250);
/// Between tries after an error that left the screen locked (`Locker::run`).
const RECOVER_WAIT: Duration = Duration::from_millis(200);
const BATTERY_EVERY: Duration = Duration::from_secs(30);

const XK_SPACE: u32 = 0x20;
const XK_RETURN: u32 = 0xff0d;
const XK_KP_ENTER: u32 = 0xff8d;
const XK_ESCAPE: u32 = 0xff1b;
const XK_BACKSPACE: u32 = 0xff08;
const XK_U: u32 = 0x75;
const XK_U_UPPER: u32 = 0x55;

fn e<E: std::fmt::Display>(err: E) -> String {
    err.to_string()
}

/// What a media or volume key does while locked (same as the i3 binds).
pub fn media_key(sym: u32) -> Option<&'static [&'static str]> {
    Some(match sym {
        0x1008ff14 | 0x1008ff31 | 0x1008ff15 | 0x1008ff32 => &["player", "preferred", "play-pause"],
        0x1008ff16 => &["player", "preferred", "prev"],
        0x1008ff17 => &["player", "preferred", "next"],
        0x1008ff13 => &["volume", "up"],
        0x1008ff11 => &["volume", "down"],
        0x1008ff12 => &["volume", "mute-toggle"],
        0x1008ffb2 => &["volume", "mic-toggle"],
        _ => return None,
    })
}

/// Any other XF86 key (brightness, launchers, display, sleep...) is ignored.
pub fn is_xf86(sym: u32) -> bool {
    (0x1008ff00..=0x1008ffff).contains(&sym)
}

/// "us" → "US", "latam" → "LATAM", "us(intl)" → "US".
pub fn layout_label(code: &str) -> String {
    code.split(['(', ':']).next().unwrap_or(code).trim().to_uppercase()
}

/// Run a media/volume command off the UI thread: players through the lock's
/// own MPRIS client, volume through the bar if it runs.
pub(super) fn run_media(args: &'static [&'static str]) {
    std::thread::spawn(move || {
        let r = match args {
            ["player", rest @ ..] => crate::services::media::command(rest),
            _ => {
                let a: Vec<String> = args.iter().map(|s| s.to_string()).collect();
                match crate::ipc::try_daemon(&a) {
                    Some(r) => r.map(|_| ()),
                    None => Ok(()),
                }
            }
        };
        if let Err(err) = r {
            eprintln!("nosbar: lock: {}: {err}", args.join(" "));
        }
    });
}

// ---------------------------------------------------------------- xkb

/// Keycode → keysym and text with libxkbcommon, fed by the core event state
/// (the group is in bits 13-14), like ui/keys.rs.
struct Keys {
    ctx: xkbc::Context,
    state: Option<xkbc::State>,
    /// Dead keys and Compose sequences (kept across keymap reloads).
    compose: Compose,
}

impl Keys {
    fn new(names: &[String]) -> Self {
        let ctx = xkbc::Context::new(xkbc::CONTEXT_NO_FLAGS);
        let g = |i: usize| names.get(i).cloned().unwrap_or_default();
        let options = Some(g(4)).filter(|s| !s.is_empty());
        let km = xkbc::Keymap::new_from_names(&ctx, &g(0), &g(1), &g(2), &g(3), options, xkbc::KEYMAP_COMPILE_NO_FLAGS)
            .or_else(|| xkbc::Keymap::new_from_names(&ctx, "", "", "", "", None, xkbc::KEYMAP_COMPILE_NO_FLAGS));
        let state = km.map(|km| xkbc::State::new(&km));
        Self { ctx, state, compose: Compose::default() }
    }

    /// The key's keysym with the event's modifiers and group (kept in the
    /// state for `text`).
    fn translate(&mut self, keycode: u8, mask: u16) -> u32 {
        let _ = &self.ctx;
        let Some(st) = self.state.as_mut() else {
            return 0;
        };
        let mods = (mask & 0xff) as u32;
        let lock = mods & (0x02 | 0x10);
        let group = ((mask >> 13) & 3) as u32;
        st.update_mask(mods & !lock, 0, lock, 0, 0, group);
        st.key_get_one_sym(xkbc::Keycode::new(keycode as u32)).raw()
    }

    /// The text of the key `translate` saw, straight into `buf` (the caller
    /// wipes it): `key_get_utf8` would copy it through a stack temporary it
    /// leaves behind. Its length; 0 if none or it doesn't fit.
    fn text(&self, keycode: u8, buf: &mut [u8; 64]) -> usize {
        let Some(st) = self.state.as_ref() else {
            return 0;
        };
        // SAFETY: the state is alive; libxkbcommon writes at most buf.len()
        // bytes, the NUL included.
        let n = unsafe {
            xkbc::ffi::xkb_state_key_get_utf8(st.get_raw_ptr(), keycode as u32, buf.as_mut_ptr().cast(), buf.len())
        };
        // Negative: error; buf.len() or more: it didn't fit.
        usize::try_from(n).ok().filter(|&n| n < buf.len()).unwrap_or(0)
    }
}

fn rules_names(conn: &RustConnection, root: Window, atom: u32) -> Vec<String> {
    conn.get_property(false, root, atom, AtomEnum::STRING, 0, 1024)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| {
            r.value
                .split(|b| *b == 0)
                .map(|f| String::from_utf8_lossy(f).into_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn core_kbd() -> xkb::DeviceSpec {
    xkb::ID::USE_CORE_KBD.into()
}

// ---------------------------------------------------------------- threads

pub(super) enum Msg {
    Auth(Result<(), Vec<String>>),
    /// `glass`: what is behind the field, if the theme is of glass.
    Background { size: (u16, u16), buf: Vec<u8>, accent: &'static str, glass: Option<std::sync::Arc<crate::ui::glass::Behind>> },
    Battery(Option<view::Battery>),
}

fn wake(fd: i32) {
    let b = 1u8;
    // Non-blocking pipe: a full pipe already means "wake up".
    unsafe { libc::write(fd, &b as *const u8 as *const libc::c_void, 1) };
}

/// PAM thread: one attempt at a time; the secret is zeroed when dropped here.
pub(super) fn auth_thread(service: &'static CStr, user: CString, tx: Sender<Msg>, wake_fd: i32) -> Sender<Secret> {
    let (stx, srx) = channel::<Secret>();
    std::thread::Builder::new()
        .name("lock-auth".into())
        .spawn(move || {
            for secret in srx {
                let r = super::pam::authenticate(service, &user, &secret);
                drop(secret);
                if tx.send(Msg::Auth(r)).is_err() {
                    return;
                }
                wake(wake_fd);
            }
        })
        .expect("auth thread");
    stx
}

/// How big it all is, its monitors, whether it is light, the color until there is a
/// picture, and how many pixels a logical one is.
pub(super) type BgJob = ((u16, u16), Vec<R>, bool, [u8; 3], f32);

/// The wallpaper composer. If its thread can't start (thread limit, e.g.
/// while a monitor is plugged in), the jobs go nowhere and the lock keeps
/// drawing the solid color and the field: never a panic once locked.
pub(super) fn background_thread(tx: Sender<Msg>, wake_fd: i32) -> Sender<BgJob> {
    let (jtx, jrx) = channel::<BgJob>();
    let spawned = std::thread::Builder::new()
        .name("lock-background".into())
        .spawn(move || {
            let mut small: Option<Small> = None;
            while let Ok(mut job) = jrx.recv() {
                // Only the newest screen layout matters.
                while let Ok(newer) = jrx.try_recv() {
                    job = newer;
                }
                let ((w, h), monitors, light, base, scale) = job;
                let s = small.get_or_insert_with(|| {
                    background::current_wallpaper()
                        .and_then(|p| match background::small_for(&p) {
                            Ok(s) => Some(s),
                            Err(err) => {
                                eprintln!("nosbar: lock: {err}");
                                None
                            }
                        })
                        .unwrap_or_else(|| Small::solid(base))
                });
                let accent = s.accent();
                let (buf, glass) = match background::frosted(w as u32, h as u32, &monitors, scale, base) {
                    Some((buf, behind)) => (buf, Some(behind)),
                    None => (background::compose_root(w as u32, h as u32, &monitors, s, light, base), None),
                };
                if tx.send(Msg::Background { size: (w, h), buf, accent, glass }).is_err() {
                    return;
                }
                wake(wake_fd);
            }
        });
    if let Err(e) = spawned {
        eprintln!("nosbar: lock: background thread: {e}");
    }
    jtx
}

pub(super) fn battery_thread(tx: Sender<Msg>, wake_fd: i32) {
    let _ = std::thread::Builder::new().name("lock-battery".into()).spawn(move || loop {
        let b = view::Battery::from_json(&crate::services::sys::battery_now());
        if tx.send(Msg::Battery(b)).is_err() {
            return;
        }
        wake(wake_fd);
        std::thread::sleep(BATTERY_EVERY);
    });
}

/// Ask the bar to close its popups (a popup or dialog holds the keyboard
/// grab). Never waits long: a hung bar must not keep the screen unlocked.
fn close_bar_popups() {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(crate::ipc::try_daemon(&["close-all".to_string()]));
    });
    let _ = rx.recv_timeout(Duration::from_millis(400));
}

fn left_ptr(conn: &RustConnection, screen: usize) -> u32 {
    x11rb::resource_manager::new_from_default(conn)
        .ok()
        .and_then(|db| {
            let handle = x11rb::cursor::Handle::new(conn, screen, &db).ok()?.reply().ok()?;
            handle.load_cursor(conn, "left_ptr").ok().filter(|c| *c != NONE)
        })
        .unwrap_or(NONE)
}

fn monitors(conn: &RustConnection, root: Window, w: u16, h: u16) -> Vec<R> {
    let screen = R { x: 0, y: 0, w: w as i32, h: h as i32 };
    let list: Vec<R> = conn
        .randr_get_monitors(root, true)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| {
            r.monitors
                .iter()
                .map(|m| R { x: m.x as i32, y: m.y as i32, w: m.width as i32, h: m.height as i32 }.intersect(screen))
                .filter(|m| !m.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if list.is_empty() {
        vec![screen]
    } else {
        list
    }
}

/// Whether a window at `x`,`y` of `w`x`h` covers the whole root of `size`.
fn covers_root(x: i16, y: i16, w: u16, h: u16, size: (u16, u16)) -> bool {
    x <= 0 && y <= 0 && i32::from(x) + i32::from(w) >= i32::from(size.0) && i32::from(y) + i32::from(h) >= i32::from(size.1)
}

fn monitor_at(mons: &[R], x: i32, y: i32) -> Option<usize> {
    mons.iter().position(|m| m.contains(x, y))
}

// ---------------------------------------------------------------- locker

struct Locker {
    conn: RustConnection,
    root: Window,
    win: Window,
    gc: u32,
    depth: u8,
    cursor: u32,
    scale: Scale,
    f: f32,
    size: (u16, u16),
    monitors: Vec<R>,
    active: usize,
    layout: Layout,
    base: [u8; 3],
    bg: Option<Vec<u8>>,
    cfg: Config,
    lock: Lock,
    caps: bool,
    group: usize,
    layouts: Vec<String>,
    rules_atom: u32,
    keys: Keys,
    battery: Option<view::Battery>,
    media: Option<Media>,
    clock: String,
    date: String,
    drawn: [Option<R>; 4],
    dirty: [bool; 4],
    rx: Receiver<Msg>,
    auth: Sender<Secret>,
    bg_jobs: Sender<BgJob>,
    /// What is behind the field, if the theme is of glass.
    glass: Option<std::sync::Arc<crate::ui::glass::Behind>>,
    wake_r: i32,
    clock_due: Instant,
    screen_due: Option<Instant>,
    raise: bool,
    regrab: bool,
    /// Put the window back over the whole root: it grew or someone moved us.
    refit: bool,
    ready: Ready,
    ready_at: Option<Instant>,
    /// The bar's sleep count when the password in check was sent.
    sleeps: Option<super::Sleeps>,
    unlocked: bool,
    /// Test harnesses only (`test_x_error`).
    x_error_at: Option<Instant>,
}

impl Locker {
    fn idx(b: Block) -> usize {
        BLOCKS.iter().position(|x| *x == b).unwrap_or(0)
    }

    fn mark(&mut self, b: Block) {
        self.dirty[Self::idx(b)] = true;
    }

    fn mark_all(&mut self) {
        self.dirty = [true; 4];
    }

    fn base_pixel(&self) -> u32 {
        let [r, g, b] = self.base;
        (r as u32) << 16 | (g as u32) << 8 | b as u32
    }

    fn model(&self, now: Instant) -> Model<'_> {
        Model {
            lock: &self.lock,
            now,
            motion: self.cfg.motion,
            en: self.cfg.en,
            clock: self.clock.clone(),
            date: self.date.clone(),
            avatar: self.cfg.avatar.clone(),
            caps: self.caps,
            layout: self.layouts.get(self.group).map(|c| layout_label(c)).unwrap_or_default(),
            battery: self.battery.clone(),
            media: self.media.clone(),
        }
    }

    fn update_clock(&mut self) {
        let now = chrono::Local::now();
        let clock = super::clock_text(&self.cfg.clock_format, &now);
        let date = state::date_text(now.date_naive(), self.cfg.en);
        if clock != self.clock || date != self.date {
            self.clock = clock;
            self.date = date;
            self.mark(Block::Header);
        }
        self.clock_due = Instant::now() + state::clock_wait(&now, self.cfg.seconds);
    }

    fn raise_now(&self) -> Result<(), String> {
        self.conn
            .configure_window(self.win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))
            .map_err(e)?;
        Ok(())
    }

    /// Grab keyboard and pointer, retrying while another client holds them.
    /// It says `A` first, after its last look for a cancel from the bar's
    /// sleep handler: from then on that never kills it (the grabs may be
    /// granted before it says `G`). A cancel still makes it leave while it
    /// holds neither.
    fn grab(&self) -> Result<(), String> {
        let deadline = Instant::now() + GRAB_FOR;
        let (mut kbd, mut ptr) = (false, false);
        let mut first = true;
        loop {
            // Holding neither grab, it can still leave on a cancel.
            if !kbd && !ptr && self.ready.cancelled() {
                return Err("the sleep handler stopped waiting before the grab".into());
            }
            if std::mem::take(&mut first) {
                self.ready.acquiring();
                test_stall("NOSBAR_TEST_LOCK_GRAB_STALL_MS");
            }
            if !ptr {
                ptr = self
                    .conn
                    .grab_pointer(
                        false,
                        self.win,
                        EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION,
                        GrabMode::ASYNC,
                        GrabMode::ASYNC,
                        NONE,
                        self.cursor,
                        CURRENT_TIME,
                    )
                    .map_err(e)?
                    .reply()
                    .map_err(e)?
                    .status
                    == GrabStatus::SUCCESS;
            }
            if !kbd {
                kbd = self
                    .conn
                    .grab_keyboard(false, self.win, CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)
                    .map_err(e)?
                    .reply()
                    .map_err(e)?
                    .status
                    == GrabStatus::SUCCESS;
            }
            if kbd && ptr {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "could not grab the {}",
                    if kbd { "pointer" } else { "keyboard" }
                ));
            }
            let _ = self.raise_now();
            let _ = self.conn.flush();
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn put(&self, drawable: u32, x: i32, y: i32, w: u16, h: u16, data: &[u8]) -> Result<(), String> {
        let stride = w as usize * 4;
        if stride == 0 {
            return Ok(());
        }
        let max = self.conn.maximum_request_bytes().saturating_sub(64);
        let rows_per = (max / stride).max(1);
        let mut row = 0usize;
        while row < h as usize {
            let n = rows_per.min(h as usize - row);
            self.conn
                .put_image(
                    ImageFormat::Z_PIXMAP,
                    drawable,
                    self.gc,
                    w,
                    n as u16,
                    x as i16,
                    (y + row as i32) as i16,
                    0,
                    self.depth,
                    &data[row * stride..(row + n) * stride],
                )
                .map_err(e)?;
            row += n;
        }
        Ok(())
    }

    /// Ask for a background for the current screen; the solid color shows
    /// until it arrives.
    fn request_background(&self) {
        let _ = self.bg_jobs.send((self.size, self.monitors.clone(), self.cfg.light, self.base, self.f));
    }

    fn set_background(&mut self, size: (u16, u16), buf: Vec<u8>) -> Result<(), String> {
        if size != self.size || buf.len() != size.0 as usize * size.1 as usize * 4 {
            return Ok(());
        }
        let pm = self.conn.generate_id().map_err(e)?;
        self.conn.create_pixmap(self.depth, pm, self.win, size.0, size.1).map_err(e)?;
        self.put(pm, 0, 0, size.0, size.1, &buf)?;
        self.conn
            .change_window_attributes(self.win, &ChangeWindowAttributesAux::new().background_pixmap(pm))
            .map_err(e)?;
        // The window keeps its own reference.
        self.conn.free_pixmap(pm).map_err(e)?;
        self.conn.clear_area(false, self.win, 0, 0, 0, 0).map_err(e)?;
        self.bg = Some(buf);
        self.drawn = [None; 4];
        self.mark_all();
        Ok(())
    }

    fn relayout(&mut self) {
        let mon = self.monitors.get(self.active).copied().unwrap_or(R { x: 0, y: 0, w: self.size.0 as i32, h: self.size.1 as i32 });
        self.layout = view::layout(mon, self.f);
        self.mark_all();
    }

    /// Cover the whole root again, at once (not debounced): a monitor that
    /// was just added must not show the desktop until the layout catches
    /// up, and nobody else gets to move or shrink the window. A new size
    /// drops the background (its size no longer matches) for the solid color.
    fn cover(&mut self) -> Result<(), String> {
        let geo = self.conn.get_geometry(self.root).map_err(e)?.reply().map_err(e)?;
        let size = (geo.width, geo.height);
        let resized = size != self.size;
        if resized {
            self.size = size;
            self.conn
                .change_window_attributes(self.win, &ChangeWindowAttributesAux::new().background_pixel(self.base_pixel()))
                .map_err(e)?;
            self.bg = None;
            self.drawn = [None; 4];
            self.mark_all();
        }
        self.conn
            .configure_window(
                self.win,
                &ConfigureWindowAux::new().x(0).y(0).width(size.0 as u32).height(size.1 as u32).stack_mode(StackMode::ABOVE),
            )
            .map_err(e)?;
        // Moved back: the server repaints and sends Expose for the blocks.
        if resized {
            self.conn.clear_area(false, self.win, 0, 0, 0, 0).map_err(e)?;
        }
        Ok(())
    }

    /// RandR or root size change, debounced: monitors, layout, background.
    fn screen_changed(&mut self) -> Result<(), String> {
        self.cover()?;
        self.monitors = monitors(&self.conn, self.root, self.size.0, self.size.1);
        // Back to the solid color until the new background is ready.
        self.conn
            .change_window_attributes(self.win, &ChangeWindowAttributesAux::new().background_pixel(self.base_pixel()))
            .map_err(e)?;
        self.conn.clear_area(false, self.win, 0, 0, 0, 0).map_err(e)?;
        self.bg = None;
        self.drawn = [None; 4];
        let p = self.conn.query_pointer(self.root).map_err(e)?.reply().map_err(e)?;
        self.active = monitor_at(&self.monitors, p.root_x as i32, p.root_y as i32).unwrap_or(0);
        self.relayout();
        self.request_background();
        Ok(())
    }

    /// Compose block `b` over the background and upload it.
    fn draw_block(&mut self, b: Block, now: Instant) -> Result<(), String> {
        let i = Self::idx(b);
        let screen = R { x: 0, y: 0, w: self.size.0 as i32, h: self.size.1 as i32 };
        let full = self.layout.get(b);
        let rect = full.intersect(screen);
        let el = view::block(b, &self.model(now));
        let old = self.drawn[i];
        let Some(el) = el.filter(|_| !rect.is_empty()) else {
            if let Some(r) = old {
                self.conn.clear_area(false, self.win, r.x as i16, r.y as i16, r.w as u16, r.h as u16).map_err(e)?;
            }
            self.drawn[i] = None;
            return Ok(());
        };
        if let Some(r) = old.filter(|r| *r != rect) {
            self.conn.clear_area(false, self.win, r.x as i16, r.y as i16, r.w as u16, r.h as u16).map_err(e)?;
        }
        let (lw, lh) = self.layout.logical(b);
        let pm = view::render(el, (lw, lh), self.scale, self.glass.as_ref(), full)?;
        let (w, h) = (rect.w as usize, rect.h as usize);
        let mut buf = vec![0u8; w * h * 4];
        match &self.bg {
            Some(bg) => {
                let stride = self.size.0 as usize * 4;
                for y in 0..h {
                    let src = (rect.y as usize + y) * stride + rect.x as usize * 4;
                    buf[y * w * 4..(y + 1) * w * 4].copy_from_slice(&bg[src..src + w * 4]);
                }
            }
            None => {
                let [r, g, bl] = self.base;
                for px in buf.chunks_exact_mut(4) {
                    px.copy_from_slice(&[bl, g, r, 0xff]);
                }
            }
        }
        background::blend(&mut buf, w as i32, h as i32, &pm, full.x - rect.x, full.y - rect.y);
        self.put(self.win, rect.x, rect.y, w as u16, h as u16, &buf)?;
        self.drawn[i] = Some(rect);
        Ok(())
    }

    fn paint(&mut self, now: Instant) -> Result<(), String> {
        // Blocks that moved or went away are cleared first, then drawn.
        for b in BLOCKS {
            let i = Self::idx(b);
            if self.dirty[i] {
                self.dirty[i] = false;
                self.draw_block(b, now)?;
            }
        }
        Ok(())
    }

    fn next_group(&mut self) {
        let n = self.layouts.len();
        if n < 2 {
            return;
        }
        let none = ModMask::from(0u16);
        let next = ((self.group + 1) % n) as u8;
        let _ = self.conn.xkb_latch_lock_state(core_kbd(), none, none, true, xkb::Group::from(next), none, false, 0);
    }

    fn on_key(&mut self, keycode: u8, state: u16) {
        let sym = self.keys.translate(keycode, state);
        if let Some(args) = media_key(sym) {
            run_media(args);
            return;
        }
        if is_xf86(sym) {
            return;
        }
        let ctrl = state & u16::from(ModMask::CONTROL) != 0;
        let sup = state & u16::from(ModMask::M4) != 0;
        if sup {
            if sym == XK_SPACE && self.cfg.super_space {
                self.next_group();
            }
            return;
        }
        // Dead keys and Compose first, like i3lock: a sequence in progress
        // or cancelled types nothing, a finished one its character. Nothing
        // while PAM checks (`Compose::key`).
        let mut buf = [0u8; 64];
        let verifying = self.lock.phase == state::Phase::Verifying;
        let Some(step) = self.keys.compose.key(sym, ctrl, verifying, &mut buf) else {
            return;
        };
        let typed = |lock: &mut Lock, bytes: &[u8]| {
            let t = std::str::from_utf8(bytes).unwrap_or_default();
            !t.is_empty() && !t.chars().any(|c| c.is_control()) && lock.type_text(t)
        };
        let changed = match step {
            Step::Wait => false,
            Step::Composed(n) => typed(&mut self.lock, &buf[..n]),
            Step::Pass => match sym {
                XK_RETURN | XK_KP_ENTER => match self.lock.submit(Instant::now()) {
                    Some(secret) => {
                        self.keys.compose.reset();
                        self.sleeps = Some(super::Sleeps::now());
                        if self.auth.send(secret).is_err() {
                            self.lock.failed(Instant::now(), &[]);
                        }
                        true
                    }
                    None => false,
                },
                XK_ESCAPE => self.lock.clear(),
                XK_BACKSPACE if ctrl => self.lock.clear(),
                XK_BACKSPACE => self.lock.backspace(),
                XK_U | XK_U_UPPER if ctrl => self.lock.clear(),
                _ if ctrl => false,
                _ => {
                    let n = self.keys.text(keycode, &mut buf);
                    typed(&mut self.lock, &buf[..n])
                }
            },
        };
        // `buf` may hold a typed character: zero it before it goes.
        for b in buf.iter_mut() {
            unsafe { std::ptr::write_volatile(b, 0) };
        }
        if changed {
            self.mark(Block::Field);
        }
    }

    fn on_click(&mut self, x: i32, y: i32) {
        if self.drawn[Self::idx(Block::Media)].is_none_or(|r| !r.contains(x, y)) {
            return;
        }
        let r = self.layout.get(Block::Media);
        let (lx, ly) = ((x - r.x) as f32 / self.f, (y - r.y) as f32 / self.f);
        let hit = view::media_hit(&self.model(Instant::now()), self.layout.logical(Block::Media), lx, ly);
        let args: Option<&'static [&'static str]> = match hit {
            Some("prev") => Some(&["player", "preferred", "prev"]),
            Some("next") => Some(&["player", "preferred", "next"]),
            Some("play-pause") => Some(&["player", "preferred", "play-pause"]),
            _ => None,
        };
        if let Some(a) = args {
            run_media(a);
        }
    }

    fn on_x(&mut self, ev: XEvent) -> Result<(), String> {
        match ev {
            XEvent::Expose(x) if x.window == self.win => {
                let r = R { x: x.x as i32, y: x.y as i32, w: x.width as i32, h: x.height as i32 };
                for b in BLOCKS {
                    if self.drawn[Self::idx(b)].is_some_and(|d| d.intersects(r)) {
                        self.mark(b);
                    }
                }
            }
            XEvent::KeyPress(k) => self.on_key(k.detail, u16::from(k.state)),
            XEvent::ButtonPress(b) if b.detail == 1 => self.on_click(b.root_x as i32, b.root_y as i32),
            XEvent::MotionNotify(m) => {
                if let Some(i) = monitor_at(&self.monitors, m.root_x as i32, m.root_y as i32) {
                    if i != self.active {
                        self.active = i;
                        self.relayout();
                    }
                }
            }
            XEvent::VisibilityNotify(v) if v.window == self.win && v.state != Visibility::UNOBSCURED => {
                self.raise = true;
            }
            XEvent::MapNotify(m) if m.window != self.win => self.raise = true,
            XEvent::ConfigureNotify(c) if c.window == self.root => {
                self.refit = true;
                self.screen_due = Some(Instant::now() + SCREEN_DEBOUNCE);
            }
            XEvent::ConfigureNotify(c) if c.window == self.win => {
                if !covers_root(c.x, c.y, c.width, c.height, self.size) {
                    self.refit = true;
                }
            }
            XEvent::ConfigureNotify(_) => self.raise = true,
            XEvent::UnmapNotify(u) if u.window == self.win => {
                // Someone unmapped us (the grabs went with it): back at once.
                self.conn.map_window(self.win).map_err(e)?;
                self.raise = true;
                self.regrab = true;
            }
            // Nothing covers the screen any more (or not from the root):
            // exit with an error so the script runs i3lock, never stay up
            // thinking we lock. Nobody legit does either to our window.
            XEvent::DestroyNotify(d) if d.window == self.win => {
                return Err("the lock window was destroyed".into());
            }
            XEvent::ReparentNotify(r) if r.window == self.win && r.parent != self.root => {
                return Err("the lock window was reparented".into());
            }
            XEvent::RandrScreenChangeNotify(_) | XEvent::RandrNotify(_) => {
                self.refit = true;
                self.screen_due = Some(Instant::now() + SCREEN_DEBOUNCE);
            }
            XEvent::XkbStateNotify(s) => {
                let caps = u16::from(s.locked_mods) & u16::from(ModMask::LOCK) != 0;
                let group = usize::from(u8::from(s.group));
                if caps != self.caps {
                    self.caps = caps;
                    self.mark(Block::Field);
                }
                if group != self.group {
                    self.group = group;
                    self.mark(Block::Status);
                }
            }
            XEvent::XkbNewKeyboardNotify(_) => self.reload_keymap(),
            XEvent::PropertyNotify(p) if p.window == self.root && p.atom == self.rules_atom => self.reload_keymap(),
            XEvent::Error(err) => eprintln!("nosbar: lock: X error {:?}", err.error_kind),
            _ => {}
        }
        Ok(())
    }

    fn reload_keymap(&mut self) {
        let names = rules_names(&self.conn, self.root, self.rules_atom);
        self.layouts = names
            .get(2)
            .map(|l| l.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect())
            .unwrap_or_default();
        let compose = std::mem::take(&mut self.keys.compose);
        self.keys = Keys { compose, ..Keys::new(&names) };
        self.mark(Block::Status);
    }

    fn on_msg(&mut self, m: Msg) -> Result<(), String> {
        match m {
            Msg::Auth(Ok(())) => {
                // Not vouching any more, then a look for a sleep since the
                // password went (the bar marks first, then looks).
                self.ready.uncover();
                if self.sleeps.take().is_none_or(super::Sleeps::came_since) {
                    eprintln!("nosbar: lock: a sleep came while the password was checked, still locked");
                    self.lock.slept();
                    self.mark(Block::Field);
                    // Unless the grace before the first time hasn't run out
                    // (`timers` does it then).
                    if self.ready_at.is_none() {
                        self.ready.covering();
                    }
                } else {
                    self.unlocked = true;
                }
            }
            Msg::Auth(Err(messages)) => {
                self.lock.failed(Instant::now(), &messages);
                self.mark(Block::Field);
            }
            Msg::Background { size, buf, accent, glass } => {
                if self.cfg.wall_accent {
                    crate::theme::set_accent(accent);
                }
                if size == self.size {
                    self.glass = glass;
                }
                self.set_background(size, buf)?;
            }
            Msg::Battery(b) => {
                if b != self.battery {
                    self.battery = b;
                    self.mark(Block::Status);
                }
            }
        }
        Ok(())
    }

    fn on_bus(&mut self) {
        for item in crate::bus::drain() {
            if let crate::bus::Inbound::Topic("media", v) = item {
                let m = Media::from_topic(&v);
                if m != self.media {
                    self.media = m;
                    self.mark(Block::Media);
                }
            }
        }
    }

    fn timers(&mut self, now: Instant) -> Result<(), String> {
        if now >= self.clock_due {
            self.update_clock();
        }
        if self.lock.tick(now) {
            self.mark(Block::Field);
        }
        if self.refit {
            self.refit = false;
            self.cover()?;
        }
        if self.screen_due.is_some_and(|t| now >= t) {
            self.screen_due = None;
            self.screen_changed()?;
        }
        if self.regrab {
            self.regrab = false;
            self.raise_now()?;
            self.grab()?;
        }
        if self.raise {
            self.raise = false;
            self.raise_now()?;
        }
        if self.ready_at.is_some_and(|t| now >= t) {
            self.ready_at = None;
            self.ready.covering();
        }
        Ok(())
    }

    /// Only under the test harnesses (`test_ms`): one request the server
    /// refuses (a window that doesn't exist), a real X error with the
    /// server still there, NOSBAR_TEST_LOCK_X_ERROR_MS after the grab.
    fn test_x_error(&mut self, now: Instant) -> Result<(), String> {
        if self.x_error_at.is_some_and(|t| now >= t) {
            self.x_error_at = None;
            eprintln!("nosbar: lock: test X error");
            self.conn.get_geometry(0x1fff_fffe).map_err(e)?.reply().map_err(e)?;
        }
        Ok(())
    }

    fn timeout(&self, now: Instant) -> i32 {
        let mut next = self.clock_due;
        for t in [self.lock.next_deadline(now), self.screen_due, self.ready_at, self.x_error_at].into_iter().flatten() {
            next = next.min(t);
        }
        let d = next.saturating_duration_since(now);
        (d.as_millis().min(60_000) as i32).max(if d.is_zero() { 0 } else { 1 })
    }

    fn drain_wake(&self) {
        let mut buf = [0u8; 64];
        while unsafe { libc::read(self.wake_r, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) } > 0 {}
    }

    /// Until the right password is typed: Ok only then. An error while the
    /// X server still answers (a request it refused, a picture it couldn't
    /// take, a grab lost and not had back in time) never gives the screen
    /// back: the window stays on top with its solid color, the grabs are
    /// asked for again, the blocks are drawn again, and the password still
    /// unlocks (`recover`). Err only once the connection is gone (the
    /// window and the grabs went with it).
    fn run(&mut self) -> Result<(), String> {
        let mut pending: Option<XEvent> = None;
        loop {
            match self.turn(&mut pending) {
                Ok(true) => return Ok(()),
                Ok(false) => {}
                Err(err) if self.alive() => {
                    eprintln!("nosbar: lock: {err} (still locked)");
                    self.recover();
                    std::thread::sleep(RECOVER_WAIT);
                }
                Err(err) => return Err(err),
            }
        }
    }

    /// One pass of the loop: events, messages, timers, painting, then the
    /// wait for the next thing. Ok(true) once unlocked.
    fn turn(&mut self, pending: &mut Option<XEvent>) -> Result<bool, String> {
        let xfd = self.conn.stream().as_raw_fd();
        if let Some(ev) = pending.take() {
            self.on_x(ev)?;
        }
        while let Some(ev) = self.conn.poll_for_event().map_err(e)? {
            self.on_x(ev)?;
        }
        self.drain_wake();
        while let Ok(m) = self.rx.try_recv() {
            self.on_msg(m)?;
        }
        if self.unlocked {
            return Ok(true);
        }
        self.on_bus();
        let now = Instant::now();
        self.timers(now)?;
        self.test_x_error(now)?;
        self.paint(now)?;
        self.conn.flush().map_err(e)?;
        if let Some(ev) = self.conn.poll_for_event().map_err(e)? {
            *pending = Some(ev);
            return Ok(false);
        }
        let mut fds = [
            libc::pollfd { fd: xfd, events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: self.wake_r, events: libc::POLLIN, revents: 0 },
        ];
        let t = self.timeout(Instant::now());
        let r = unsafe { libc::poll(fds.as_mut_ptr(), 2, t) };
        if r < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return Err(format!("poll: {}", std::io::Error::last_os_error()));
        }
        if fds[0].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
            return Err("X connection closed".into());
        }
        Ok(false)
    }

    /// The X server still answers this connection.
    fn alive(&self) -> bool {
        self.conn.get_input_focus().ok().and_then(|c| c.reply().ok()).is_some()
    }

    /// After an error with the server still there: back on top, its solid
    /// color showing until the blocks are drawn again, and the grabs asked
    /// for again on the next pass (kept if they're still ours).
    fn recover(&mut self) {
        let _ = self.raise_now();
        let _ = self.conn.clear_area(false, self.win, 0, 0, 0, 0);
        let _ = self.conn.flush();
        self.drawn = [None; 4];
        self.mark_all();
        self.regrab = true;
    }

    fn finish(&self) {
        let c = &self.conn;
        let _ = c.ungrab_keyboard(CURRENT_TIME);
        let _ = c.ungrab_pointer(CURRENT_TIME);
        let _ = c.destroy_window(self.win);
        let _ = c.free_gc(self.gc);
        if self.cursor != NONE {
            let _ = c.free_cursor(self.cursor);
        }
        let _ = c.flush();
        let _ = c.get_input_focus().map(|c| c.reply());
    }
}

/// Lock until the right password is typed. Ok only then; any Err makes the
/// caller exit non-zero and the script fall back to i3lock.
pub fn run(cfg: Config, ready: Ready, user: CString, service: &'static CStr) -> Result<(), String> {
    let (conn, screen_num) = x11rb::connect(None).map_err(e)?;
    let (root, depth, visual, size) = {
        let s = &conn.setup().roots[screen_num];
        (s.root, s.root_depth, s.root_visual, (s.width_in_pixels, s.height_in_pixels))
    };
    let bpp = conn.setup().pixmap_formats.iter().find(|f| f.depth == depth).map(|f| f.bits_per_pixel);
    if bpp != Some(32) || conn.setup().image_byte_order != ImageOrder::LSB_FIRST {
        return Err(format!("unsupported screen format (depth {depth})"));
    }
    let base = super::base_color(cfg.light);

    // 1. Cover the screen: the window with a solid background, on top.
    let win = conn.generate_id().map_err(e)?;
    let cursor = left_ptr(&conn, screen_num);
    let [r, g, b] = base;
    let aux = CreateWindowAux::new()
        .override_redirect(1)
        .background_pixel((r as u32) << 16 | (g as u32) << 8 | b as u32)
        .border_pixel(0)
        .cursor(cursor)
        .event_mask(
            EventMask::EXPOSURE
                | EventMask::KEY_PRESS
                | EventMask::BUTTON_PRESS
                | EventMask::POINTER_MOTION
                | EventMask::VISIBILITY_CHANGE
                | EventMask::STRUCTURE_NOTIFY,
        );
    conn.create_window(depth, win, root, 0, 0, size.0, size.1, 0, WindowClass::INPUT_OUTPUT, visual, &aux)
        .map_err(e)?;
    conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_CLASS, AtomEnum::STRING, CLASS).map_err(e)?;
    conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_NAME, AtomEnum::STRING, b"lock").map_err(e)?;
    conn.map_window(win).map_err(e)?;
    conn.configure_window(win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE)).map_err(e)?;
    conn.flush().map_err(e)?;

    // 2. Everything else we listen to: top-level changes (to stay on top),
    //    root size, RandR, XKB state and keymap changes.
    conn.change_window_attributes(
        root,
        &ChangeWindowAttributesAux::new()
            .event_mask(EventMask::SUBSTRUCTURE_NOTIFY | EventMask::STRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE),
    )
    .map_err(e)?;
    if conn.randr_query_version(1, 5).ok().and_then(|c| c.reply().ok()).is_some() {
        let _ = conn.randr_select_input(
            root,
            randr::NotifyMask::SCREEN_CHANGE | randr::NotifyMask::CRTC_CHANGE | randr::NotifyMask::OUTPUT_CHANGE,
        );
    }
    let rules_atom = conn.intern_atom(false, b"_XKB_RULES_NAMES").map_err(e)?.reply().map_err(e)?.atom;
    let (mut caps, mut group) = (false, 0usize);
    if conn.xkb_use_extension(1, 0).ok().and_then(|c| c.reply().ok()).is_some_and(|r| r.supported) {
        let _ = conn.xkb_select_events(
            core_kbd(),
            xkb::EventType::from(0u16),
            xkb::EventType::STATE_NOTIFY | xkb::EventType::NEW_KEYBOARD_NOTIFY,
            xkb::MapPart::from(0u16),
            xkb::MapPart::from(0u16),
            &xkb::SelectEventsAux::new(),
        );
        if let Some(st) = conn.xkb_get_state(core_kbd()).ok().and_then(|c| c.reply().ok()) {
            caps = u16::from(st.locked_mods) & u16::from(ModMask::LOCK) != 0;
            group = usize::from(u8::from(st.group));
        }
    }
    let gc = conn.generate_id().map_err(e)?;
    conn.create_gc(gc, win, &CreateGCAux::new().graphics_exposures(0)).map_err(e)?;

    // 3. Threads report through one wake pipe (the bus uses it too).
    let mut pipe = [0i32; 2];
    if unsafe { libc::pipe2(pipe.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } != 0 {
        return Err(format!("pipe: {}", std::io::Error::last_os_error()));
    }
    let (wake_r, wake_w) = (pipe[0], pipe[1]);
    crate::bus::set_wake_fd(wake_w);
    let (tx, rx) = channel();
    let auth = auth_thread(service, user, tx.clone(), wake_w);
    let bg_jobs = background_thread(tx.clone(), wake_w);

    let scale = crate::ui::scale::global();
    let names = rules_names(&conn, root, rules_atom);
    let mut locker = Locker {
        root,
        win,
        gc,
        depth,
        cursor,
        scale,
        f: scale.px(1000.0) / 1000.0,
        size,
        monitors: monitors(&conn, root, size.0, size.1),
        active: 0,
        layout: Layout::default(),
        base,
        bg: None,
        cfg,
        lock: Lock::new(),
        caps,
        group,
        layouts: Vec::new(),
        rules_atom,
        keys: Keys { compose: Compose::new(), ..Keys::new(&names) },
        battery: None,
        media: None,
        clock: String::new(),
        date: String::new(),
        drawn: [None; 4],
        dirty: [true; 4],
        rx,
        auth,
        bg_jobs,
        glass: None,
        wake_r,
        clock_due: Instant::now(),
        screen_due: None,
        raise: false,
        regrab: false,
        refit: false,
        ready,
        ready_at: None,
        sleeps: None,
        unlocked: false,
        x_error_at: None,
        conn,
    };
    locker.request_background();
    locker.reload_keymap();
    locker.group = group;

    // 4. Grab (closing the bar's popups first: they hold the keyboard).
    close_bar_popups();
    locker.grab()?;
    // Mapped and grabbed: the bar's sleep handler no longer kills it (a
    // cancel that came after the last look is answered by this too).
    locker.ready.grabbed();
    locker.x_error_at = test_ms("NOSBAR_TEST_LOCK_X_ERROR_MS").map(|d| Instant::now() + d);
    test_stall("NOSBAR_TEST_LOCK_STALL_MS");
    locker.ready_at = Some(Instant::now() + READY_GRACE);

    // 5. The rest: the card on the monitor under the pointer, battery and
    //    players (the lock's own MPRIS client, so it works without the bar).
    if let Some(p) = locker.conn.query_pointer(root).ok().and_then(|c| c.reply().ok()) {
        locker.active = monitor_at(&locker.monitors, p.root_x as i32, p.root_y as i32).unwrap_or(0);
    }
    locker.relayout();
    locker.update_clock();
    battery_thread(tx, wake_w);
    crate::services::media::start();

    let r = locker.run();
    // No longer vouching for the screen before it is given back.
    locker.ready.uncover();
    locker.finish();
    r
}

/// An X locker holds this screen: the window on top of the stack is a
/// mapped override-redirect one covering the whole root (i3lock's, or
/// ours), and the keyboard is grabbed (ours fails with AlreadyGrabbed).
/// i3lock maps its window first and grabs after, so both mean it locked.
/// The grab is only tried with such a window on top: never a blip of
/// focus in an ordinary session.
pub(crate) fn screen_locked() -> bool {
    let Ok((conn, screen)) = x11rb::connect(None) else {
        return false;
    };
    let s = &conn.setup().roots[screen];
    let (root, w, h) = (s.root, s.width_in_pixels, s.height_in_pixels);
    let top = conn.query_tree(root).ok().and_then(|c| c.reply().ok()).and_then(|t| t.children.last().copied());
    let Some(top) = top else {
        return false;
    };
    let covers = conn.get_window_attributes(top).ok().and_then(|c| c.reply().ok()).is_some_and(|a| {
        a.override_redirect && a.map_state == MapState::VIEWABLE
    }) && conn.get_geometry(top).ok().and_then(|c| c.reply().ok()).is_some_and(|g| {
        g.x <= 0 && g.y <= 0 && i32::from(g.x) + i32::from(g.width) >= i32::from(w) && i32::from(g.y) + i32::from(g.height) >= i32::from(h)
    });
    if !covers {
        return false;
    }
    match conn.grab_keyboard(false, root, CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC).ok().and_then(|c| c.reply().ok()) {
        Some(r) if r.status == GrabStatus::ALREADY_GRABBED => true,
        Some(r) => {
            if r.status == GrabStatus::SUCCESS {
                let _ = conn.ungrab_keyboard(CURRENT_TIME);
                let _ = conn.flush();
            }
            false
        }
        None => false,
    }
}

/// How long an i3lock has to have run before its hold on the screen
/// counts: i3lock (2.16) retries its grabs for ~2.2 s while another client
/// holds the keyboard or the pointer, then gives up and exits. One still
/// running after this has the grabs it asked for.
pub(crate) const I3LOCK_SETTLED: Duration = Duration::from_secs(3);

/// An i3lock of this screen seems to have locked it: `screen_locked` (a
/// locker's window on top, the keyboard grabbed), and an i3lock of this
/// screen that has run past its grab retries (`I3LOCK_SETTLED`). X11
/// doesn't say who holds a grab: while that i3lock is newer, the grab can
/// be another client's that it's still waiting out, and even an older one
/// may not be the one holding it. Only the lockscreen goes by this (not to
/// fight that i3lock); for the bar it proves nothing.
pub(crate) fn i3lock_holds() -> bool {
    crate::services::idle::locker_settled_here(I3LOCK_SETTLED) && screen_locked()
}

/// Only under the test harnesses (`services::guard`), like a machine too
/// loaded to keep up, to check the bar's sleep handler against it:
/// NOSBAR_TEST_LOCK_STALL_MS stops the lockscreen that long right after the
/// grab (before "covered"), NOSBAR_TEST_LOCK_GRAB_STALL_MS between its first
/// look for a cancel and its first grab. They only delay; they unlock
/// nothing.
fn test_stall(var: &str) {
    if let Some(d) = test_ms(var) {
        eprintln!("nosbar: lock: test stall {var} of {} ms", d.as_millis());
        std::thread::sleep(d);
    }
}

/// `var` in ms, only under the test harnesses (`services::guard`).
fn test_ms(var: &str) -> Option<Duration> {
    if !crate::services::guard::active() {
        return None;
    }
    std::env::var(var).ok().and_then(|v| v.parse().ok()).map(Duration::from_millis)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_keys_and_other_xf86_keys() {
        assert_eq!(media_key(0x1008ff14), Some(&["player", "preferred", "play-pause"][..]));
        assert_eq!(media_key(0x1008ff17), Some(&["player", "preferred", "next"][..]));
        assert_eq!(media_key(0x1008ff13), Some(&["volume", "up"][..]));
        // XF86MonBrightnessUp, XF86Sleep, XF86Display: ignored, not typed.
        for sym in [0x1008ff02, 0x1008ff2f, 0x1008ff59] {
            assert!(media_key(sym).is_none());
            assert!(is_xf86(sym));
        }
        assert!(!is_xf86(0x61));
    }

    #[test]
    fn layout_labels() {
        assert_eq!(layout_label("us"), "US");
        assert_eq!(layout_label("latam"), "LATAM");
        assert_eq!(layout_label("us(intl)"), "US");
        assert_eq!(layout_label("es:nodeadkeys"), "ES");
    }

    #[test]
    fn keys_translate_with_the_group() {
        let names: Vec<String> = ["evdev", "pc105", "us,latam", ",", ""].map(String::from).to_vec();
        let mut k = Keys::new(&names);
        // Keycode 47 is ';' on us and 'ñ' on latam (group 2 = bit 13).
        let text = |k: &mut Keys, code: u8, mask: u16| {
            k.translate(code, mask);
            let mut buf = [0u8; 64];
            let n = k.text(code, &mut buf);
            String::from_utf8(buf[..n].to_vec()).unwrap()
        };
        assert_eq!(text(&mut k, 47, 0), ";");
        assert_eq!(text(&mut k, 47, 1 << 13), "ñ");
        // Caps Lock (Lock bit) uppercases letters.
        assert_eq!(text(&mut k, 38, 0x02), "A");
        assert_eq!(k.translate(36, 0), XK_RETURN);
    }

    #[test]
    fn x11_dead_keys_go_through_compose() {
        let names: Vec<String> = ["evdev", "pc105", "us", "intl", ""].map(String::from).to_vec();
        let mut k = Keys { compose: Compose::for_locale("en_US.UTF-8"), ..Keys::new(&names) };
        let mut buf = [0u8; 64];
        // Keycode 48 is the apostrophe key (dead acute on us(intl)), 38 is 'a'.
        let dead = k.translate(48, 0);
        assert_eq!(k.compose.feed(dead, &mut buf), Step::Wait);
        let a = k.translate(38, 0);
        let Step::Composed(n) = k.compose.feed(a, &mut buf) else { panic!("not composed") };
        assert_eq!(std::str::from_utf8(&buf[..n]).unwrap(), "á");
        // Plain keys pass untouched.
        assert_eq!(k.compose.feed(a, &mut buf), Step::Pass);
    }

    #[test]
    fn moved_or_shrunk_windows_are_put_back() {
        assert!(covers_root(0, 0, 2560, 1600, (2560, 1600)));
        // Bigger than the root (it shrank, we follow soon): still covered.
        assert!(covers_root(0, 0, 4480, 1600, (2560, 1600)));
        // A monitor was added to the right: the new part isn't covered.
        assert!(!covers_root(0, 0, 2560, 1600, (4480, 1600)));
        // Moved or shrunk by another client.
        assert!(!covers_root(10, 0, 2560, 1600, (2560, 1600)));
        assert!(!covers_root(0, -5, 2560, 1600, (2560, 1600)));
        assert!(!covers_root(0, 0, 100, 100, (2560, 1600)));
    }

    #[test]
    fn monitor_lookup() {
        let mons = [R { x: 0, y: 0, w: 100, h: 50 }, R { x: 100, y: 0, w: 80, h: 80 }];
        assert_eq!(monitor_at(&mons, 10, 10), Some(0));
        assert_eq!(monitor_at(&mons, 150, 70), Some(1));
        assert_eq!(monitor_at(&mons, 50, 70), None);
    }
}
