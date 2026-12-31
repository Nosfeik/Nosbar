//! ext-session-lock. Setup falls back to hyprlock before the lock request.
//! After it nothing unlocks except PAM success: a frame that fails is
//! skipped, and a lost connection execs hyprlock, which takes the lock over
//! (`misc:allow_session_lock_restore`) instead of leaving the compositor's
//! "lockscreen crashed" screen.
use super::{
    background,
    compose::{Compose, Step},
    state::{self, Lock, Phase, Secret},
    view::{self, R},
    x, Config, Marker, Ready,
};
use crate::services::wl;
use std::{
    collections::HashMap,
    ffi::{CStr, CString},
    fs::File,
    io::Read,
    os::{
        fd::{AsFd, AsRawFd, FromRawFd},
        unix::{fs::FileExt, process::CommandExt},
    },
    sync::{
        mpsc::{channel, Sender},
        Arc,
    },
    time::Instant,
};
use wayland_client::{
    delegate_noop,
    protocol::{
        wl_buffer, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_registry, wl_seat, wl_shm,
        wl_shm_pool, wl_surface,
    },
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
};
use wayland_protocols::ext::session_lock::v1::client::{
    ext_session_lock_manager_v1::ExtSessionLockManagerV1 as Manager,
    ext_session_lock_surface_v1::{self as role, ExtSessionLockSurfaceV1 as Role},
    ext_session_lock_v1::{self as session, ExtSessionLockV1 as Session},
};
use xkbcommon::xkb;

type Result<T> = std::result::Result<T, String>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// One shm buffer of an output, mapped and reused frame after frame (a key
/// press used to clone the whole background into a new memfd and pool).
struct Slot {
    buffer: wl_buffer::WlBuffer,
    serial: u64,
    size: (i32, i32),
    ptr: *mut u8,
    len: usize,
    /// The compositor still reads it (no `release` yet).
    busy: bool,
    _file: File,
}

impl Slot {
    fn new(shm: &wl_shm::WlShm, q: &QueueHandle<State>, id: u32, w: i32, h: i32) -> Result<Self> {
        static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let len = (w as usize) * (h as usize) * 4;
        // SAFETY: memfd_create returns a new descriptor or -1; File owns it.
        let file = unsafe {
            let fd = libc::memfd_create(c"nosbar-lock".as_ptr(), libc::MFD_CLOEXEC);
            if fd < 0 {
                return Err(err(std::io::Error::last_os_error()));
            }
            File::from_raw_fd(fd)
        };
        file.set_len(len as u64).map_err(err)?;
        // SAFETY: a shared mapping of the whole memfd, unmapped in Drop.
        let ptr = unsafe {
            libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, file.as_raw_fd(), 0)
        };
        if ptr == libc::MAP_FAILED {
            return Err(err(std::io::Error::last_os_error()));
        }
        let serial = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let pool = shm.create_pool(file.as_fd(), len as i32, q, ());
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Xrgb8888, q, (id, serial));
        pool.destroy();
        Ok(Self { buffer, serial, size: (w, h), ptr: ptr as *mut u8, len, busy: false, _file: file })
    }

    fn bytes(&mut self) -> &mut [u8] {
        // SAFETY: ptr/len come from the live mapping owned by this slot.
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.buffer.destroy();
        // SAFETY: the mapping is not used after this.
        unsafe { libc::munmap(self.ptr as *mut libc::c_void, self.len) };
    }
}

struct Output {
    output: wl_output::WlOutput,
    surface: Option<(wl_surface::WlSurface, Role)>,
    logical: (u32, u32),
    scale: i32,
    /// At most two buffers of the current size (one shown, one drawn).
    slots: Vec<Slot>,
    dirty: bool,
    background: Option<Arc<Vec<u8>>>,
    /// What is behind the field, if the theme is of glass.
    glass: Option<Arc<crate::ui::glass::Behind>>,
    requested: Option<(u16, u16)>,
    jobs: Option<Sender<x::BgJob>>,
}

impl Output {
    fn dimensions(&self) -> Option<(u16, u16)> {
        let (w, h) = self.logical;
        if w == 0 || h == 0 {
            return None;
        }
        Some((
            w.checked_mul(self.scale as u32)?.try_into().ok()?,
            h.checked_mul(self.scale as u32)?.try_into().ok()?,
        ))
    }

    fn draw(
        &mut self,
        id: u32,
        shm: &wl_shm::WlShm,
        q: &QueueHandle<State>,
        model: &view::Model,
        tx: &Sender<x::Msg>,
        wake: i32,
        light: bool,
    ) -> Result<()> {
        if !self.dirty {
            return Ok(());
        }
        let Some((surface, _)) = &self.surface else {
            return Ok(());
        };
        let Some(size) = self.dimensions() else {
            return Ok(());
        };
        let (w, h) = (i32::from(size.0), i32::from(size.1));
        let len = w
            .checked_mul(h)
            .and_then(|n| n.checked_mul(4))
            .ok_or("lock surface too large")?;
        let rect = R { x: 0, y: 0, w, h };
        let base = super::base_color(light);
        let monitor = crate::ui::Rect { x: 0, y: 0, w: w as u32, h: h as u32 };
        if self.requested != Some(size) {
            (self.background, self.glass) = (None, None);
            let jobs = self
                .jobs
                .get_or_insert_with(|| x::background_thread(tx.clone(), wake));
            let _ = jobs.send((size, vec![rect], light, base, crate::ui::scale::Scale::new(self.scale as f32).reading(monitor).factor()));
            self.requested = Some(size);
        }
        // A free buffer of this size, or a new one while there are fewer
        // than two; else wait for a release.
        self.slots.retain(|s| s.size == (w, h) || s.busy);
        let slot = match self.slots.iter().position(|s| !s.busy && s.size == (w, h)) {
            Some(i) => i,
            None if self.slots.iter().filter(|s| s.size == (w, h)).count() < 2 => {
                self.slots.push(Slot::new(shm, q, id, w, h)?);
                self.slots.len() - 1
            }
            None => return Ok(()),
        };
        let [r, g, b] = base;
        let background = self.background.clone();
        let bytes = self.slots[slot].bytes();
        match background.as_deref().filter(|bg| bg.len() == bytes.len()) {
            Some(bg) => bytes.copy_from_slice(bg),
            None => {
                for px in bytes.chunks_exact_mut(4) {
                    px.copy_from_slice(&[b, g, r, 255]);
                }
            }
        }
        let _ = len;
        let scale = crate::ui::scale::Scale::new(self.scale as f32).reading(monitor);
        let layout = view::layout(rect, scale.factor());
        for block in view::BLOCKS {
            if let Some(el) = view::block(block, model) {
                let (lw, lh) = layout.logical(block);
                if lw < 1. || lh < 1. {
                    continue;
                }
                let r = layout.get(block);
                let pm = view::render(el, (lw, lh), scale, self.glass.as_ref(), r)?;
                background::blend(bytes, w, h, &pm, r.x, r.y);
            }
        }
        let buffer = self.slots[slot].buffer.clone();
        self.slots[slot].busy = true;
        if surface.version() >= 3 {
            surface.set_buffer_scale(self.scale);
        }
        surface.attach(Some(&buffer), 0, 0);
        surface.damage(0, 0, i32::MAX, i32::MAX);
        surface.commit();
        self.dirty = false;
        Ok(())
    }
}

#[derive(Default)]
struct State {
    manager: Option<Manager>,
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    outputs: HashMap<u32, Output>,
    seat: Option<wl_seat::WlSeat>,
    /// The bound seat's global, and seats announced meanwhile (name,
    /// version): a seat replaced during the lock must not leave it without
    /// a keyboard.
    seat_name: Option<u32>,
    spare_seats: Vec<(u32, u32)>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    pointer_pos: Option<(u32, f64, f64)>,
    click: Option<(u32, f64, f64)>,
    keys: Option<xkb::State>,
    compose: Compose,
    caps: bool,
    layout: String,
    session: Option<Session>,
    locked: bool,
    finished: bool,
    lock: Lock,
    auth: Option<Sender<Secret>>,
    /// The bar's sleep count when the password in check was sent.
    sleeps: Option<super::Sleeps>,
    dirty: bool,
}

impl State {
    /// The keyboard went away: what was typed goes with it.
    fn drop_keyboard(&mut self) {
        self.compose.reset();
        if let Some(k) = self.keyboard.take() {
            if k.version() >= 3 {
                k.release();
            }
            self.keys = None;
            self.lock.clear();
            self.dirty = true;
        }
    }

    fn drop_pointer(&mut self) {
        if let Some(p) = self.pointer.take() {
            if p.version() >= 3 {
                p.release();
            }
            self.pointer_pos = None;
        }
    }

    fn cover(&mut self, q: &QueueHandle<Self>) {
        let (Some(session), Some(compositor)) = (&self.session, &self.compositor) else {
            return;
        };
        for (&id, o) in &mut self.outputs {
            if o.surface.is_none() {
                let surface = compositor.create_surface(q, ());
                let role = session.get_lock_surface(&surface, &o.output, q, id);
                if surface.version() < 3 {
                    o.scale = 1;
                }
                o.surface = Some((surface, role));
            }
        }
    }

    fn key(&mut self, key: u32) {
        if !self.locked || self.finished {
            return;
        }
        let Some(keys) = self.keys.as_ref() else {
            return;
        };
        let code = xkb::Keycode::new(key + 8);
        let sym = keys.key_get_one_sym(code).raw();
        if let Some(args) = x::media_key(sym) {
            x::run_media(args);
            return;
        }
        if x::is_xf86(sym) || keys.mod_name_is_active(xkb::MOD_NAME_LOGO, xkb::STATE_MODS_EFFECTIVE)
        {
            return;
        }
        let ctrl = keys.mod_name_is_active(xkb::MOD_NAME_CTRL, xkb::STATE_MODS_EFFECTIVE);
        // Text goes straight into a buffer of ours, wiped before it goes
        // (`key_get_utf8` copies through a stack temporary it leaves).
        let mut buf = [0u8; 64];
        let typed = |lock: &mut Lock, bytes: &[u8]| {
            let text = std::str::from_utf8(bytes).unwrap_or_default();
            !text.is_empty() && !text.chars().any(char::is_control) && lock.type_text(text)
        };
        // Dead keys and Compose first, like i3lock: a sequence in progress
        // or cancelled types nothing, a finished one its character. Nothing
        // while PAM checks (`Compose::key`).
        let verifying = self.lock.phase == Phase::Verifying;
        let Some(step) = self.compose.key(sym, ctrl, verifying, &mut buf) else {
            return;
        };
        self.dirty |= match step {
            Step::Wait => false,
            Step::Composed(n) => typed(&mut self.lock, &buf[..n]),
            Step::Pass => match sym {
                0xff0d | 0xff8d => {
                    if let Some(secret) = self.lock.submit(Instant::now()) {
                        self.compose.reset();
                        self.sleeps = Some(super::Sleeps::now());
                        if self.auth.as_ref().is_none_or(|tx| tx.send(secret).is_err()) {
                            self.lock.failed(Instant::now(), &[]);
                        }
                        true
                    } else {
                        false
                    }
                }
                0xff1b => self.lock.clear(),
                0xff08 | 0x75 | 0x55 if ctrl => self.lock.clear(),
                0xff08 => self.lock.backspace(),
                _ if ctrl => false,
                _ => {
                    // SAFETY: the state is alive; libxkbcommon writes at most
                    // buf.len() bytes, the NUL included.
                    let n = unsafe {
                        xkb::ffi::xkb_state_key_get_utf8(keys.get_raw_ptr(), code.into(), buf.as_mut_ptr().cast(), buf.len())
                    };
                    // Negative: error; buf.len() or more: it didn't fit.
                    let len = usize::try_from(n).ok().filter(|&n| n < buf.len()).unwrap_or(0);
                    typed(&mut self.lock, &buf[..len])
                }
            },
        };
        for b in &mut buf {
            unsafe {
                std::ptr::write_volatile(b, 0);
            }
        }
    }

    fn pam_reply(&mut self, result: std::result::Result<(), Vec<String>>) -> bool {
        if !self.locked || self.finished || self.lock.phase != Phase::Verifying {
            return false;
        }
        match result {
            Ok(()) => true,
            Err(messages) => {
                self.lock.failed(Instant::now(), &messages);
                self.dirty = true;
                false
            }
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        s: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        q: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => match interface.as_str() {
                "wl_compositor" => s.compositor = Some(registry.bind(name, version.min(4), q, ())),
                "wl_shm" => s.shm = Some(registry.bind(name, 1, q, ())),
                "wl_seat" if s.seat.is_none() => {
                    s.seat = Some(registry.bind(name, version.min(5), q, ()));
                    s.seat_name = Some(name);
                }
                "wl_seat" => s.spare_seats.push((name, version)),
                "ext_session_lock_manager_v1" => s.manager = Some(registry.bind(name, 1, q, ())),
                "wl_output" => {
                    let output = registry.bind(name, version.min(3), q, name);
                    s.outputs.insert(
                        name,
                        Output {
                            output,
                            surface: None,
                            logical: (0, 0),
                            scale: 1,
                            slots: Vec::new(),
                            dirty: false,
                            background: None,
                            glass: None,
                            requested: None,
                            jobs: None,
                        },
                    );
                    s.cover(q);
                }
                _ => (),
            },
            wl_registry::Event::GlobalRemove { name } if s.seat_name == Some(name) => {
                s.drop_keyboard();
                s.drop_pointer();
                if let Some(seat) = s.seat.take() {
                    if seat.version() >= 5 {
                        seat.release();
                    }
                }
                s.seat_name = None;
                if let Some((name, version)) = s.spare_seats.pop() {
                    s.seat = Some(registry.bind(name, version.min(5), q, ()));
                    s.seat_name = Some(name);
                }
            }
            wl_registry::Event::GlobalRemove { name } => {
                s.spare_seats.retain(|(n, _)| *n != name);
                if let Some(o) = s.outputs.remove(&name) {
                    if let Some((surface, role)) = o.surface {
                        role.destroy();
                        surface.destroy();
                    }
                    if o.output.version() >= 3 {
                        o.output.release();
                    }
                }
            }
            _ => (),
        }
    }
}
impl Dispatch<wl_output::WlOutput, u32> for State {
    fn event(
        s: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Scale { factor } = event {
            if let Some(o) = s.outputs.get_mut(id) {
                if o.surface
                    .as_ref()
                    .is_none_or(|(surf, _)| surf.version() >= 3)
                {
                    o.scale = factor.clamp(1, 4);
                    o.dirty = true;
                }
            }
        }
    }
}
impl Dispatch<Role, u32> for State {
    fn event(
        s: &mut Self,
        role: &Role,
        event: role::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let role::Event::Configure {
            serial,
            width,
            height,
        } = event
        {
            if let Some(o) = s.outputs.get_mut(id) {
                role.ack_configure(serial);
                o.logical = (width, height);
                o.dirty = true;
            }
        }
    }
}
impl Dispatch<Session, ()> for State {
    fn event(
        s: &mut Self,
        _: &Session,
        e: session::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            session::Event::Locked => s.locked = true,
            session::Event::Finished => s.finished = true,
            _ => (),
        }
    }
}
impl Dispatch<wl_buffer::WlBuffer, (u32, u64)> for State {
    fn event(
        s: &mut Self,
        _: &wl_buffer::WlBuffer,
        _: wl_buffer::Event,
        (id, serial): &(u32, u64),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // Released: the slot is drawn into again.
        if let Some(slot) = s.outputs.get_mut(id).and_then(|o| o.slots.iter_mut().find(|x| x.serial == *serial)) {
            slot.busy = false;
        }
    }
}
delegate_noop!(State: ignore Manager);
delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(
        s: &mut Self,
        seat: &wl_seat::WlSeat,
        e: wl_seat::Event,
        _: &(),
        _: &Connection,
        q: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(c),
        } = e
        {
            if s.seat.as_ref() != Some(seat) {
                return;
            }
            if c.contains(wl_seat::Capability::Keyboard) {
                s.keyboard.get_or_insert_with(|| seat.get_keyboard(q, ()));
            } else {
                s.drop_keyboard();
            }
            if c.contains(wl_seat::Capability::Pointer) {
                s.pointer.get_or_insert_with(|| seat.get_pointer(q, ()));
            } else {
                s.drop_pointer();
            }
        }
    }
}

fn keymap(file: File, size: u32) -> Option<xkb::State> {
    if !(1..=16 * 1024 * 1024).contains(&size) {
        return None;
    }
    let mut data = vec![0; size as usize];
    file.read_exact_at(&mut data, 0).ok()?;
    if data.last() == Some(&0) {
        data.pop();
    }
    let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let map = xkb::Keymap::new_from_string(
        &ctx,
        String::from_utf8(data).ok()?,
        xkb::KEYMAP_FORMAT_TEXT_V1,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )?;
    Some(xkb::State::new(&map))
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
    fn event(
        s: &mut Self,
        k: &wl_keyboard::WlKeyboard,
        e: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if s.keyboard.as_ref() != Some(k) {
            return;
        }
        use wl_keyboard::Event as K;
        match e {
            K::Keymap {
                format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1),
                fd,
                size,
            } => s.keys = keymap(fd.into(), size),
            K::Keymap { .. } => s.keys = None,
            K::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                if let Some(keys) = &mut s.keys {
                    keys.update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
                    let caps = keys.mod_name_is_active(xkb::MOD_NAME_CAPS, xkb::STATE_MODS_LOCKED);
                    let layout = keys.get_keymap().layout_get_name(group).to_string();
                    s.dirty |= caps != s.caps || layout != s.layout;
                    s.caps = caps;
                    s.layout = layout;
                }
            }
            K::Key {
                key,
                state: WEnum::Value(wl_keyboard::KeyState::Pressed),
                ..
            } => s.key(key),
            _ => (),
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for State {
    fn event(
        s: &mut Self,
        _: &wl_pointer::WlPointer,
        e: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_pointer::Event as P;
        match e {
            P::Enter {
                surface,
                surface_x,
                surface_y,
                ..
            } => {
                s.pointer_pos = s
                    .outputs
                    .iter()
                    .find(|(_, o)| o.surface.as_ref().is_some_and(|(surf, _)| surf == &surface))
                    .map(|(&id, _)| (id, surface_x, surface_y));
            }
            P::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                if let Some((_, x, y)) = &mut s.pointer_pos {
                    *x = surface_x;
                    *y = surface_y;
                }
            }
            P::Leave { .. } => s.pointer_pos = None,
            P::Button {
                button: 0x110,
                state: WEnum::Value(wl_pointer::ButtonState::Pressed),
                ..
            } if s.locked => s.click = s.pointer_pos,
            _ => (),
        }
    }
}

fn media_click(output: &Output, model: &view::Model, x: f64, y: f64) {
    let (w, h) = output.logical;
    let layout = view::layout(
        R {
            x: 0,
            y: 0,
            w: w as i32,
            h: h as i32,
        },
        1.,
    );
    let r = layout.media;
    if let Some(action) = view::media_hit(
        model,
        layout.logical(view::Block::Media),
        x as f32 - r.x as f32,
        y as f32 - r.y as f32,
    ) {
        match action {
            "prev" => x::run_media(&["player", "preferred", "prev"]),
            "next" => x::run_media(&["player", "preferred", "next"]),
            "play-pause" => x::run_media(&["player", "preferred", "play-pause"]),
            _ => (),
        }
    }
}

fn prepare() -> Result<(Connection, EventQueue<State>, State, File, File)> {
    let conn = Connection::connect_to_env().map_err(err)?;
    let mut queue = conn.new_event_queue();
    let mut s = State { compose: Compose::new(), ..State::default() };
    conn.display().get_registry(&queue.handle(), ());
    // Globals, then seat capabilities, then the compositor's XKB map.
    for _ in 0..3 {
        queue.roundtrip(&mut s).map_err(err)?;
    }
    if s.manager.is_none()
        || s.shm.is_none()
        || s.compositor.is_none()
        || s.outputs.is_empty()
        || s.keys.is_none()
    {
        return Err("session lock, output, shm or keyboard unavailable".into());
    }
    // Only under the test harnesses (`services::guard`): setup fails once
    // the handed connection is used up, to check where hyprlock goes then.
    if crate::services::guard::active() && std::env::var_os("NOSBAR_TEST_LOCK_SETUP_FAILS").is_some() {
        return Err("test: setup fails after connecting".into());
    }
    let mut fds = [0; 2];
    // SAFETY: pipe2 initializes both entries on success. The two Files own them.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        return Err(err(std::io::Error::last_os_error()));
    }
    let (reader, writer) = unsafe { (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])) };
    Ok((conn, queue, s, reader, writer))
}

/// hyprlock in this process's place, pointed at this session like the
/// bar's lockers (`SessionDisplay`): a connection of its own, checked
/// again, when this one was handed its connection (which may be used up by
/// now), never whatever `$WAYLAND_DISPLAY` says. Not run if that can't be
/// had (whoever started this one falls back then).
pub(super) fn fallback(reason: String) -> Result<()> {
    eprintln!("nosbar: lock: {reason}, starting hyprlock");
    let display = super::SessionDisplay::get().map_err(|e| format!("hyprlock: {e}"))?;
    let mut cmd = crate::services::util::command("hyprlock");
    display.apply(&mut cmd, super::WAYLAND_FD);
    super::hand_fds(&mut cmd, display.socket_fd().map(|fd| (fd, super::WAYLAND_FD)).into_iter().collect());
    Err(format!("hyprlock: {}", cmd.exec()))
}

pub(super) fn run(
    cfg: Config,
    mut ready: Ready,
    user: CString,
    service: &'static CStr,
    marker: Marker,
) -> Result<()> {
    let (conn, mut queue, mut s, mut reader, writer) = match prepare() {
        Ok(v) => v,
        Err(e) => return fallback(e),
    };
    let q = queue.handle();
    let wake = writer.as_raw_fd();
    let (tx, rx) = channel();
    crate::bus::set_wake_fd(wake);
    s.auth = Some(x::auth_thread(service, user, tx.clone(), wake));

    // No fallback, success return or protocol unlock on any subsequent error.
    let session = s.manager.as_ref().unwrap().lock(&q, ());
    s.session = Some(session.clone());
    s.cover(&q);
    // From here on the session is (being) locked: an error must not leave
    // the compositor's "lockscreen crashed" screen behind. hyprlock takes
    // the lock over (with `misc:allow_session_lock_restore`).
    macro_rules! or_hyprlock {
        ($e:expr) => {
            match $e {
                Ok(v) => v,
                Err(e) => return fallback(format!("lock lost: {e}")),
            }
        };
    }
    or_hyprlock!(queue.flush());
    x::battery_thread(tx.clone(), wake);
    crate::services::media::start();
    let mut battery = None;
    let mut media = None;
    let mut clock_due = Instant::now();
    let mut tick_due = None;
    loop {
        or_hyprlock!(queue.dispatch_pending(&mut s));
        if s.finished {
            // Refused before it ever locked: the compositor gives this
            // session to one lock client at a time (`finished` doesn't say
            // why). Another lockscreen of ours: "covered" once it says it
            // covers, an error if it exits first (the fallback locks then).
            // Only hyprlock: 0 without "covered" (no second lock to fight
            // it). The refusal doesn't say hyprlock's lock covers the
            // screen yet (only `locked` does, and only to hyprlock), nor
            // that it's hyprlock's: the bar takes it for no proof, keeps its
            // inhibitor and has its fallback try. Never an unlock.
            if !s.locked {
                if marker.others() {
                    return marker.wait_for_other(&mut ready);
                }
                if crate::services::idle::locker_running_here() {
                    eprintln!("nosbar: lock: refused while hyprlock runs: it has this session (not said covered)");
                    return Ok(());
                }
            }
            return Err("compositor finished the lock session".into());
        }
        // Also while PAM checks a password: a yes that comes with a sleep
        // under way, or after one came, doesn't unlock (`Sleeps`).
        if s.locked {
            ready.covering();
        }
        while let Ok(msg) = rx.try_recv() {
            match msg {
                x::Msg::Auth(result) => {
                    if s.pam_reply(result) {
                        // Not vouching any more, then a look for a sleep
                        // since the password went (the bar marks first, then
                        // looks).
                        ready.uncover();
                        if s.sleeps.take().is_none_or(super::Sleeps::came_since) {
                            eprintln!("nosbar: lock: a sleep came while the password was checked, still locked");
                            s.lock.slept();
                            s.dirty = true;
                            ready.covering();
                            continue;
                        }
                        // This is the only unlock path. Wait for the server to
                        // process the request before closing the connection.
                        session.unlock_and_destroy();
                        conn.roundtrip().map_err(err)?;
                        return Ok(());
                    }
                }
                x::Msg::Battery(b) => {
                    s.dirty |= battery != b;
                    battery = b;
                }
                x::Msg::Background { size, buf, accent, glass } => {
                    if cfg.wall_accent {
                        crate::theme::set_accent(accent);
                    }
                    let bytes = Arc::new(buf);
                    for o in s.outputs.values_mut().filter(|o| o.requested == Some(size)) {
                        (o.background, o.glass) = (Some(bytes.clone()), glass.clone());
                        o.dirty = true;
                    }
                }
            }
        }
        for item in crate::bus::drain() {
            if let crate::bus::Inbound::Topic("media", v) = item {
                let m = view::Media::from_topic(&v);
                s.dirty |= media != m;
                media = m;
            }
        }
        let now = Instant::now();
        let wall = chrono::Local::now();
        if now >= clock_due {
            clock_due = now + state::clock_wait(&wall, cfg.seconds);
            s.dirty = true;
        }
        if tick_due.is_some_and(|at| now >= at) {
            s.lock.tick(now);
            s.dirty = true;
        }
        if s.dirty {
            tick_due = s.lock.next_deadline(now);
            for o in s.outputs.values_mut() {
                o.dirty = true;
            }
            s.dirty = false;
        }
        let model = view::Model {
            lock: &s.lock,
            now,
            motion: cfg.motion,
            en: cfg.en,
            clock: super::clock_text(&cfg.clock_format, &wall),
            date: state::date_text(wall.date_naive(), cfg.en),
            avatar: cfg.avatar.clone(),
            caps: s.caps,
            layout: s.layout.clone(),
            battery: battery.clone(),
            media: media.clone(),
        };
        if let Some((id, x, y)) = s.click.take() {
            if let Some(output) = s.outputs.get(&id) {
                media_click(output, &model, x, y);
            }
        }
        for (&id, o) in &mut s.outputs {
            // A frame that could not be drawn is skipped, not fatal: the
            // next change tries again.
            if let Err(e) = o.draw(id, s.shm.as_ref().unwrap(), &q, &model, &tx, wake, cfg.light) {
                eprintln!("nosbar: lock: draw: {e}");
                o.dirty = false;
            }
        }
        let deadline = tick_due.map_or(clock_due, |d| d.min(clock_due));
        let ms = deadline
            .saturating_duration_since(Instant::now())
            .as_micros()
            .div_ceil(1000) as i32;
        if or_hyprlock!(wl::wait(&queue, reader.as_raw_fd(), ms)) {
            while matches!(reader.read(&mut [0;128]),Ok(n) if n>0) {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compositor_keymap_and_editing_stay_gated_until_locked() {
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let map =
            xkb::Keymap::new_from_names(&ctx, "", "", "us", "", None, xkb::KEYMAP_COMPILE_NO_FLAGS)
                .unwrap();
        let mut data = map.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1).into_bytes();
        data.push(0);
        let keys = keymap(wl::memfd(&data).unwrap(), data.len() as u32).unwrap();
        let (tx, rx) = channel();
        let mut s = State {
            keys: Some(keys),
            auth: Some(tx),
            ..State::default()
        };
        s.key(30);
        assert_eq!(s.lock.dots(), 0);
        s.locked = true;
        s.key(30);
        assert_eq!(s.lock.secret.as_bytes(), b"a");
        s.key(14); // Backspace
        assert!(s.lock.secret.is_empty());
        s.key(30);
        s.key(1); // Escape clears, never unlocks.
        assert!(s.lock.secret.is_empty() && s.locked);
        s.key(30);
        s.key(28); // Enter hands the secret to the auth thread.
        assert_eq!(rx.try_recv().unwrap().as_bytes(), b"a");
        assert!(s.lock.secret.is_empty());
        assert_eq!(s.lock.phase, Phase::Verifying);
    }

    #[test]
    fn only_an_in_flight_success_on_a_live_lock_can_unlock() {
        let mut s = State::default();
        let now = Instant::now();
        assert!(!s.pam_reply(Ok(())));
        s.lock.type_text("fixture");
        drop(s.lock.submit(now).unwrap());
        assert!(!s.pam_reply(Ok(())));
        s.locked = true;
        assert!(!s.pam_reply(Err(vec![])));
        assert_eq!(s.lock.failures, 1);
        assert!(!s.pam_reply(Ok(())));
        s.lock.type_text("fixture");
        drop(s.lock.submit(now).unwrap());
        s.finished = true;
        assert!(!s.pam_reply(Ok(())));
        s.finished = false;
        assert!(s.pam_reply(Ok(())));
    }
}
