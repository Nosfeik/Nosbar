//! `nosbar lock`: the lockscreen. Its own process (same binary, not the
//! bar daemon), started by `~/.config/i3-local/bin/lock` (Super+L, the bar's
//! idle lock and xss-lock before suspend) or by the bar itself (before
//! suspend without xss-lock/hypridle, and without the script). The script
//! or the bar runs i3lock (hyprlock on Wayland) whenever this exits with
//! anything but 0, and 0 only ever means "unlocked with the
//! right password" (or "another lock already has the screen"), so a
//! crash, a kill, an X error or a failed grab never leaves the session open.
//!
//! - `state.rs`: password buffer, attempts and backoff, animation (pure).
//! - `pam.rs`: PAM (`/etc/pam.d/i3lock`) through dlopen'd libpam.
//! - `compose.rs`: dead keys and Compose sequences, as i3lock types them.
//! - `background.rs`: the wallpaper blurred and darkened, cached.
//! - `view.rs`: the blocks drawn with `ui` and where they go.
//! - `x.rs`: windows, grabs, input and the event loop.
//!
//! The process names itself `nosbar-lock` (`pgrep -x nosbar-lock`), so the
//! script can tell it is running and `pkill -x nosbar` (bar restart)
//! leaves it alone. The bar tells by its session's marker file (`Marker`,
//! `running_here`), so a lock of another session of the user doesn't count.

pub mod background;
pub(crate) mod compose;
pub mod pam;
pub mod state;
pub mod view;
mod wayland;
pub mod x;

#[cfg(test)]
mod script_tests;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use crate::i18n::tr;
use crate::settings::{self, Settings};

fn usage() -> &'static str {
    tr(
        "uso: nosbar lock [--ready-fd N]\n\
       nosbar lock --render-preview SALIDA.png [--size WxH] [--scale S] \
[--state idle|typing|verifying|wrong[@MS]|wait|caps] [--media]\n\
Bloquea la pantalla hasta que se escribe la contraseña del usuario (servicio\n\
i3lock de PAM). Sale con 0 solo después de desbloquear; con otra cosa, no fue\n\
él quien bloqueó (el guion corre entonces i3lock). --ready-fd N: escribe\n\
\"ready\" en el fd N y lo cierra cuando la pantalla está cubierta y tiene el\n\
teclado; con XSS_SLEEP_LOCK_FD (xss-lock --transfer-sleep-lock) también cierra\n\
ese. --render-preview dibuja la pantalla en un PNG sin tocar nada.",
        "usage: nosbar lock [--ready-fd N]\n\
       nosbar lock --render-preview OUT.png [--size WxH] [--scale S] \
[--state idle|typing|verifying|wrong[@MS]|wait|caps] [--media]\n\
Locks the screen until the user's password is typed (PAM service i3lock).\n\
Exit status 0 only after unlocking; anything else means the screen was not\n\
locked by it (the lock script then runs i3lock). --ready-fd N: write \"ready\"\n\
to fd N and close it once the screen is covered and input is grabbed; with\n\
XSS_SLEEP_LOCK_FD (xss-lock --transfer-sleep-lock) that fd is closed then too.\n\
--render-preview draws the lockscreen into a PNG without touching the display.",
    )
}

/// What the lock needs from the settings.
#[derive(Clone, Debug)]
pub struct Config {
    pub en: bool,
    pub clock_format: String,
    pub seconds: bool,
    pub avatar: Option<PathBuf>,
    /// The layout switch is Super+Space (an i3 bind, which can't run while
    /// the keyboard is grabbed); the other switches are XKB options and work
    /// by themselves.
    pub super_space: bool,
    pub light: bool,
    /// Accent from the wallpaper (Ajustes → Wallpaper).
    pub wall_accent: bool,
    /// The field shakes on a wrong password: off with Ajustes → Animaciones
    /// off or Movimiento reducido (it still turns red and says why).
    pub motion: bool,
}

impl Config {
    pub fn from_settings(s: &Settings) -> Self {
        let fmt = s.clock_format();
        let chosen = (!s.avatar().is_empty())
            .then(crate::services::avatars::avatar_file)
            .filter(|p| p.is_file());
        let avatar = chosen.or_else(|| {
            Some(crate::views::assets_dir().join("avatar.png")).filter(|p| p.is_file())
        });
        Self {
            en: s.english(),
            seconds: state::shows_seconds(&fmt),
            clock_format: fmt,
            avatar,
            super_space: s.get("keyboard.switch").as_str().unwrap_or("super_space") == "super_space",
            light: s.theme() == crate::theme::Theme::Light,
            // Midnight keeps its own accent (Ajustes → Barra → Estilo).
            wall_accent: s.get("wallpaper.accent").as_bool() == Some(true)
                && s.style() != crate::theme::ColorStyle::Midnight,
            motion: s.get("animations.enabled").as_bool() != Some(false)
                && !s.effects(false).reduced,
        }
    }
}

/// Solid color shown before the wallpaper is ready (and without one):
/// i3lock's #171717 in the dark theme, the bar's background in the light one.
pub fn base_color(light: bool) -> [u8; 3] {
    use crate::theme::{palette, ColorStyle, Palette};
    let of = |rgb: u32| [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8];
    let midnight = Palette::Midnight.tones();
    if palette() != Palette::Nosbar {
        // In light a step under the panel, as the grey below.
        let own = palette().tones();
        of(if light { own.common.1 } else { own.bg.0 })
    } else if light {
        [0xf2, 0xf2, 0xf2]
    } else if crate::theme::style() == ColorStyle::Midnight {
        of(midnight.bg.0)
    } else {
        [0x17, 0x17, 0x17]
    }
}

pub fn clock_text<Tz: chrono::TimeZone>(fmt: &str, now: &chrono::DateTime<Tz>) -> String
where
    Tz::Offset: std::fmt::Display,
{
    settings::format_clock(fmt, now)
        .or_else(|| settings::format_clock(settings::DEFAULT_CLOCK, now))
        .unwrap_or_default()
}

// ---------------------------------------------------------------- ready

/// "The screen is covered": tell the script (`--ready-fd`), let the system
/// sleep (xss-lock's `XSS_SLEEP_LOCK_FD`) and tell the bar's sleep handler
/// (`NOSBAR_LOCKED_FD`, a socket: `L`; it holds its own copy of the inhibitor
/// until then). All fds are made close-on-exec right away so nothing the lock
/// starts keeps them open: an exec of hyprlock closes them, which the bar
/// reads as "not covered by the lockscreen".
pub struct Ready {
    fd: Option<i32>,
    sleep_fd: Option<i32>,
    locked_fd: Option<i32>,
    /// Between `covering` and `uncover`.
    covering: bool,
    /// The shared hold on the cover file while this one covers the session.
    cover: Option<std::fs::File>,
    /// Said `G`: no cancel counts from then on.
    grabbed: bool,
}

fn open_fd(fd: i32) -> Option<i32> {
    // 0-2 are stdio: never ours to close.
    (fd > 2 && unsafe { libc::fcntl(fd, libc::F_GETFD) } != -1).then(|| {
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
        fd
    })
}

fn env_fd(var: &str) -> Option<i32> {
    std::env::var(var).ok().and_then(|v| v.trim().parse().ok())
}

impl Ready {
    pub fn new(ready_fd: Option<i32>) -> Self {
        Self {
            fd: ready_fd.and_then(open_fd),
            sleep_fd: env_fd("XSS_SLEEP_LOCK_FD").and_then(open_fd),
            locked_fd: env_fd(LOCKED_FD_ENV).and_then(open_fd),
            covering: false,
            cover: None,
            grabbed: false,
        }
    }

    pub fn none() -> Self {
        Self { fd: None, sleep_fd: None, locked_fd: None, covering: false, cover: None, grabbed: false }
    }

    /// This lockscreen covers the session now (Wayland: the compositor said
    /// `locked`; X11: mapped and grabbed): other lockscreens of the session
    /// may say so too from now on, until `uncover` (also while PAM checks a
    /// password: see `Sleeps`). Again after `uncover` when a sleep came.
    pub fn covering(&mut self) {
        if !self.covering {
            self.covering = true;
            self.cover = hold_cover();
        }
        self.signal();
    }

    /// About to unlock (or just unlocked): stop vouching for the session.
    /// Also while PAM's yes is weighed against a sleep (`Sleeps`).
    pub fn uncover(&mut self) {
        self.covering = false;
        self.cover = None;
    }

    fn tell(&self, b: u8) {
        if let Some(fd) = self.locked_fd {
            unsafe { libc::write(fd, &b as *const u8 as *const libc::c_void, 1) };
        }
    }

    /// X11: about to ask for the grabs (`A`), after the last look for a
    /// cancel. From then on the bar's sleep handler never kills it for
    /// being slow to answer: the grabs may already be granted.
    pub fn acquiring(&self) {
        self.tell(b'A');
    }

    /// X11: mapped and grabbed (`G`), not yet "covered" (that comes a
    /// moment later). The bar's sleep handler doesn't kill a lockscreen
    /// that has the screen: killing it would give the screen back.
    pub fn grabbed(&mut self) {
        self.grabbed = true;
        self.tell(b'G');
    }

    /// The bar's sleep handler gave up waiting for this lockscreen (`C` on
    /// its socket): one that holds no grab yet leaves (the fallback locks
    /// then); one that has the screen keeps it and says `G`. Read without
    /// taking it, so every look agrees.
    pub fn cancelled(&self) -> bool {
        if self.grabbed {
            return false;
        }
        let Some(fd) = self.locked_fd else {
            return false;
        };
        let mut b = 0u8;
        // A pipe (ENOTSOCK) or the bar gone (0, EOF): nobody cancels.
        let n = unsafe {
            libc::recv(fd, &mut b as *mut u8 as *mut libc::c_void, 1, libc::MSG_PEEK | libc::MSG_DONTWAIT)
        };
        n == 1 && b == CANCEL
    }

    /// Tell the script, logind and the bar. Only after this lockscreen
    /// covers, or another one of the session was seen covering it.
    pub fn signal(&mut self) {
        for (fd, msg) in [(self.fd.take(), &b"ready\n"[..]), (self.locked_fd.take(), &b"L"[..])] {
            if let Some(fd) = fd {
                unsafe {
                    libc::write(fd, msg.as_ptr() as *const libc::c_void, msg.len());
                    libc::close(fd);
                }
            }
        }
        if let Some(fd) = self.sleep_fd.take() {
            unsafe { libc::close(fd) };
        }
    }
}

/// The bar's sleep handler passes one end of a socket pair here (see
/// `Ready`): `G` and `L` from the lockscreen, `CANCEL` from the bar.
pub const LOCKED_FD_ENV: &str = "NOSBAR_LOCKED_FD";
pub const CANCEL: u8 = b'C';

// ---------------------------------------------------------------- session

/// What an environment getter gives for a variable that is set but isn't
/// UTF-8: no session can be told from it (`wayland_socket`, `x_display`
/// give None), rather than a lossy name that could match another one.
pub(crate) const UNREADABLE: &str = "\0";

fn readable(v: String) -> Option<String> {
    (!v.contains('\0')).then_some(v)
}

/// The Wayland socket a process with environment `get` talks to:
/// `$WAYLAND_DISPLAY` (default `wayland-0`) under `$XDG_RUNTIME_DIR`. None
/// when that can't be known: a connection handed over as `$WAYLAND_SOCKET`
/// (an fd, from whichever compositor), or a name that isn't UTF-8.
pub(crate) fn wayland_socket(get: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if get("WAYLAND_SOCKET").is_some() {
        return None;
    }
    let name = match get("WAYLAND_DISPLAY") {
        Some(v) => readable(v)?,
        None => String::new(),
    };
    let name = if name.is_empty() { "wayland-0".into() } else { name };
    if name.starts_with('/') {
        return Some(PathBuf::from(name));
    }
    get("XDG_RUNTIME_DIR").and_then(readable).filter(|d| d.starts_with('/')).map(|d| PathBuf::from(d).join(name))
}

/// `$DISPLAY` without the screen number (`:0.0` and `:0` are one server).
pub(crate) fn x_display(get: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let d = get("DISPLAY").and_then(readable).filter(|v| !v.is_empty())?;
    let (host, rest) = d.split_at(d.rfind(':')?);
    let num = rest[1..].split('.').next().unwrap_or_default();
    Some(format!("{host}:{num}"))
}

/// The graphical session a process with environment `get` belongs to, as
/// this session's backend sees it: two sessions of one user (i3 on one VT,
/// Hyprland on another) never compare equal.
pub(crate) fn session_key(get: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    if crate::session::is_wayland() {
        wayland_socket(get).map(|p| format!("wl:{}", p.display()))
    } else {
        x_display(get).map(|d| format!("x:{d}"))
    }
}

/// The variables that say which session this process belongs to.
const SESSION_VARS: [&str; 4] = ["WAYLAND_SOCKET", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "DISPLAY"];

static SESSION_ENV: std::sync::OnceLock<Vec<(&'static str, Option<String>)>> = std::sync::OnceLock::new();

/// The compositor at the other end of `$WAYLAND_SOCKET` when this process
/// started (its pid), read before anything connects through it.
static HANDED_BY: std::sync::OnceLock<Option<i32>> = std::sync::OnceLock::new();

/// Handed its connection, the socket where that same compositor answers
/// (`$WAYLAND_DISPLAY`'s, checked with `SO_PEERCRED`): what this process's
/// session goes by (`own_env`), so its lockscreen files and the bar's sleep
/// mark are found as in any other session. None when not handed one, or
/// that compositor isn't there.
static HANDED_PATH: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();

fn live_env(k: &str) -> Option<String> {
    match std::env::var(k) {
        Ok(v) => Some(v),
        Err(std::env::VarError::NotUnicode(_)) => Some(UNREADABLE.into()),
        Err(std::env::VarError::NotPresent) => None,
    }
}

/// Taken once, before any Wayland connection: connecting through
/// `$WAYLAND_SOCKET` removes it from the environment, and the session this
/// process belongs to mustn't change after that.
pub fn session_env_init() {
    let env = SESSION_ENV.get_or_init(|| SESSION_VARS.iter().map(|&k| (k, live_env(k))).collect());
    let raw = |k: &str| env.iter().find(|(n, _)| *n == k).and_then(|(_, v)| v.clone());
    let by = *HANDED_BY.get_or_init(|| peer_pid(raw("WAYLAND_SOCKET")?.trim().parse().ok()?));
    HANDED_PATH.get_or_init(|| {
        use std::os::fd::AsRawFd;
        let path = wayland_socket(&|k| if k == "WAYLAND_SOCKET" { None } else { raw(k) })?;
        let s = std::os::unix::net::UnixStream::connect(&path).ok()?;
        (by.is_some() && peer_pid(s.as_raw_fd()) == by).then_some(path)
    });
}

/// This process was handed its Wayland connection (`$WAYLAND_SOCKET`).
pub(crate) fn handed() -> bool {
    session_env_init();
    SESSION_ENV.get().is_some_and(|v| v.iter().any(|(k, v)| *k == "WAYLAND_SOCKET" && v.is_some()))
}

/// Children started with this process's environment (apps, the lock
/// buttons' shell line) reach the compositor that handed this process its
/// connection, not whatever `$WAYLAND_DISPLAY` names: its checked socket,
/// or a name nothing listens on when there's none (they fail rather than
/// open on, or lock, another session). Only from `main`, before any thread.
pub fn point_children_at_session() {
    if !handed() {
        return;
    }
    match HANDED_PATH.get().cloned().flatten() {
        Some(path) => std::env::set_var("WAYLAND_DISPLAY", path),
        None => {
            eprintln!("nosbar: the compositor that handed this process its connection doesn't answer at $WAYLAND_DISPLAY: children get none");
            std::env::set_var("WAYLAND_DISPLAY", "nosbar-no-checked-compositor");
        }
    }
}

/// The fd number a child gets its Wayland connection on (`SessionDisplay`).
pub(crate) const WAYLAND_FD: i32 = 5;

/// Before `cmd` runs, each `(fd, target)` of `moves` (at most 4) is put at
/// `target` in the child (by `spawn` or `exec`).
pub(crate) fn hand_fds(cmd: &mut std::process::Command, moves: Vec<(i32, i32)>) {
    use std::os::unix::process::CommandExt;
    assert!(moves.len() <= 4);
    // SAFETY: only async-signal-safe calls between fork and exec.
    unsafe {
        cmd.pre_exec(move || {
            // Close-on-exec copies above every target first, so no dup2
            // replaces another's source; dup2 clears close-on-exec.
            let mut copies = [-1; 4];
            for (c, (fd, _)) in copies.iter_mut().zip(&moves) {
                *c = libc::fcntl(*fd, libc::F_DUPFD_CLOEXEC, 10);
                if *c < 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            for (c, (_, target)) in copies.iter().zip(&moves) {
                if libc::dup2(*c, *target) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
}

/// The process at the other end of socket `fd`, as it was when the socket
/// was made (`SO_PEERCRED`).
fn peer_pid(fd: i32) -> Option<i32> {
    // SAFETY: getsockopt fills at most `len` bytes of the zeroed ucred.
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let r = unsafe {
        libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_PEERCRED, (&mut cred as *mut libc::ucred).cast(), &mut len)
    };
    (r == 0 && cred.pid > 0).then_some(cred.pid)
}

/// How a locker this process starts reaches this session: the display
/// variables as they were at start (`own_env`), never a `$WAYLAND_SOCKET`
/// left in the environment, nor a `$WAYLAND_DISPLAY` that was only a
/// fallback for one (connecting through `$WAYLAND_SOCKET` removes it, and
/// what's left can be another compositor's). A process handed its
/// connection gets the child a fresh one to `$WAYLAND_DISPLAY`'s socket,
/// only if the compositor that handed it answers there (`SO_PEERCRED`): the
/// child gets that connection as its `$WAYLAND_SOCKET` (what it locks is
/// what was checked), and the socket's path as `$WAYLAND_DISPLAY` for what
/// it starts (hyprlock).
#[derive(Debug)]
pub(crate) struct SessionDisplay {
    vars: Vec<(&'static str, Option<String>)>,
    socket: Option<std::os::fd::OwnedFd>,
}

impl SessionDisplay {
    pub(crate) fn get() -> Result<Self, String> {
        let vars = ["WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "DISPLAY"].into_iter().map(|k| (k, own_env(k))).collect();
        if !crate::session::is_wayland() || !handed() {
            return Ok(Self { vars, socket: None });
        }
        let want = HANDED_BY
            .get()
            .copied()
            .flatten()
            .ok_or("this session's compositor is unknown (its connection was handed over, not as a socket)")?;
        let path = wayland_socket(&|k| if k == "WAYLAND_SOCKET" { None } else { own_env(k) })
            .ok_or("no Wayland socket to reach this session's compositor")?;
        Self::verified(vars, &path, want)
    }

    /// A connection to `path` if the compositor `want` answers there.
    fn verified(mut vars: Vec<(&'static str, Option<String>)>, path: &std::path::Path, want: i32) -> Result<Self, String> {
        use std::os::fd::AsRawFd;
        let s = std::os::unix::net::UnixStream::connect(path).map_err(|e| format!("{}: {e}", path.display()))?;
        match peer_pid(s.as_raw_fd()) {
            Some(pid) if pid == want => {}
            other => {
                return Err(format!(
                    "{} is another compositor's (pid {}, this session's is {want})",
                    path.display(),
                    other.map_or("?".into(), |p| p.to_string())
                ))
            }
        }
        let path = path.to_str().ok_or("the compositor's socket path isn't UTF-8")?;
        if let Some(v) = vars.iter_mut().find(|(k, _)| *k == "WAYLAND_DISPLAY") {
            v.1 = Some(path.to_owned());
        }
        Ok(Self { vars, socket: Some(s.into()) })
    }

    /// Set on `cmd`. The connection, if there is one, is the child's fd
    /// `target`: the caller's `pre_exec` moves `socket_fd` there.
    pub(crate) fn apply(&self, cmd: &mut std::process::Command, target: i32) {
        self.apply_vars(cmd);
        if self.socket.is_some() {
            cmd.env("WAYLAND_SOCKET", target.to_string());
        }
    }

    /// Only the variables (the checked socket's path, no connection): for
    /// a shell line, whose programs can't share one connection.
    pub(crate) fn apply_vars(&self, cmd: &mut std::process::Command) {
        cmd.env_remove("WAYLAND_SOCKET");
        for (k, v) in &self.vars {
            match v.as_deref() {
                None => {
                    cmd.env_remove(k);
                }
                // Not UTF-8: as inherited, nothing better to go by.
                Some(UNREADABLE) => {}
                Some(v) => {
                    cmd.env(k, v);
                }
            }
        }
    }

    pub(crate) fn socket_fd(&self) -> Option<i32> {
        use std::os::fd::AsRawFd;
        self.socket.as_ref().map(AsRawFd::as_raw_fd)
    }
}

/// This process's environment as session keys read it (see
/// `session_env_init`). Handed its connection by a compositor that answers
/// at a known socket (`HANDED_PATH`): that socket, as if it had connected
/// there.
pub(crate) fn own_env(k: &str) -> Option<String> {
    session_env_init();
    if let Some(path) = HANDED_PATH.get().and_then(Option::as_ref) {
        match k {
            "WAYLAND_SOCKET" => return None,
            "WAYLAND_DISPLAY" => return Some(path.to_str().map_or_else(|| UNREADABLE.into(), str::to_owned)),
            _ => {}
        }
    }
    match SESSION_ENV.get().and_then(|v| v.iter().find(|(n, _)| *n == k)) {
        Some((_, v)) => v.clone(),
        None => live_env(k),
    }
}

/// What a lockscreen covers: the Wayland socket, or the X display and
/// screen (`:0` and `:1`, or `:0.0` and `:0.1`, are different sessions).
pub(crate) fn lock_key(get: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    if crate::session::is_wayland() {
        session_key(get)
    } else {
        x_lock_key(get)
    }
}

pub(crate) fn x_lock_key(get: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let server = x_display(get)?;
    let d = get("DISPLAY")?;
    let screen = d.rsplit_once(':').and_then(|(_, r)| r.split_once('.')).map_or("0", |(_, s)| s);
    Some(format!("x:{server}.{screen}"))
}

/// Files under the private runtime dir, one set per `lock_key`:
/// - `.lock`: every lockscreen of the session holds an OFD lock on it while
///   it runs or starts. Wayland: shared (the compositor arbitrates between
///   two lockscreens starting at once); X11: `single_instance`'s, exclusive.
/// - `.covered`: held (shared) only while one covers the session, so a
///   second lockscreen, the bar and the script can tell "covered" from
///   "starting".
///
/// OFD locks can be tested without taking them (`F_OFD_GETLK`), so looking
/// never makes a lockscreen that starts at that moment think it's a second
/// one. The lockscreen is non-dumpable, so its environment can't be read.
fn marker_file(kind: &str) -> Result<PathBuf, String> {
    let dir = private_dir(std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from))?;
    let key = lock_key(&own_env).ok_or("no display")?;
    Ok(dir.join(format!("nosbar-lock.{}.{kind}", file_key(&key)?)))
}

/// `key` as part of a file name, one name per session: letters, digits,
/// `-` and `.` as they are, every other byte `_XX` (hex), so two keys never
/// share a name. A Wayland socket path too long for that goes by its device
/// and inode (`@`, which the encoding never makes).
fn file_key(key: &str) -> Result<String, String> {
    use std::fmt::Write;
    let mut out = String::with_capacity(key.len());
    for &b in key.as_bytes() {
        if b.is_ascii_alphanumeric() || b == b'-' || b == b'.' {
            out.push(b as char);
        } else {
            let _ = write!(out, "_{b:02x}");
        }
    }
    if out.len() <= 200 {
        return Ok(out);
    }
    use std::os::unix::fs::MetadataExt;
    let path = key.strip_prefix("wl:").ok_or("session name too long")?;
    let m = std::fs::metadata(path).map_err(|e| format!("{path}: {e}"))?;
    Ok(format!("@{:x}-{:x}", m.dev(), m.ino()))
}

fn marker_path() -> Result<PathBuf, String> {
    marker_file("lock")
}

fn open_marker(path: PathBuf) -> Option<std::fs::File> {
    std::fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(path).ok()
}

fn hold_cover() -> Option<std::fs::File> {
    marker_file("covered")
        .ok()
        .and_then(open_marker)
        .filter(|f| ofd(f, libc::F_OFD_SETLK, libc::F_RDLCK).is_ok())
}

/// A lockscreen of this session covers it right now.
pub(crate) fn covered_here() -> bool {
    marker_file("covered")
        .ok()
        .and_then(|p| std::fs::File::open(p).ok())
        .is_some_and(|f| held_by_others(&f))
}

/// The bar's mark of a sleep of this session (`.sleep`): from
/// `PrepareForSleep(true)` to `(false)` it holds a lock on the file, and the
/// file counts the sleeps. Taken before anything looks at "covered".
pub(crate) struct SleepMark {
    _hold: std::fs::File,
}

/// Err when no lockscreen could see it: they're then left with the clock
/// (`Sleeps`), which only sees a sleep once it happened.
pub(crate) fn mark_sleep() -> Result<SleepMark, String> {
    mark_sleep_at(marker_file("sleep")?)
}

fn mark_sleep_at(path: PathBuf) -> Result<SleepMark, String> {
    use std::os::unix::fs::FileExt;
    let f = open_marker(path.clone()).ok_or_else(|| format!("{}: can't open", path.display()))?;
    // Under way first, then counted: a reader that sees a count being
    // written sees the hold too.
    ofd(&f, libc::F_OFD_SETLK, libc::F_RDLCK)
        .map_err(|e| format!("{}: {}", path.display(), std::io::Error::from_raw_os_error(e)))?;
    let n = sleep_count(&f).unwrap_or(0).wrapping_add(1);
    if let Err(e) = f.write_all_at(format!("{n:020}").as_bytes(), 0) {
        // Still under way while held; after the resume only the clock tells.
        eprintln!("nosbar: lock: {}: sleep not counted: {e}", path.display());
    }
    Ok(SleepMark { _hold: f })
}

/// None when the count can't be read.
fn sleep_count(f: &std::fs::File) -> Option<u64> {
    use std::os::unix::fs::FileExt;
    let mut buf = [0u8; 20];
    let n = f.read_at(&mut buf, 0).ok()?;
    if n == 0 {
        return Some(0);
    }
    std::str::from_utf8(&buf[..n]).ok()?.trim().parse().ok()
}

/// The bar's mark as one look saw it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SleepState {
    count: u64,
    under_way: bool,
}

/// None when it can't be told (the file is there but can't be read or
/// tested); a file that isn't there yet means no sleep so far.
fn sleeps_at(path: &std::path::Path) -> Option<SleepState> {
    match std::fs::File::open(path) {
        Ok(f) => {
            let held = ofd(&f, libc::F_OFD_GETLK, libc::F_WRLCK).ok()?;
            Some(SleepState { count: sleep_count(&f)?, under_way: i32::from(held.l_type) != libc::F_UNLCK })
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(SleepState { count: 0, under_way: false }),
        Err(_) => None,
    }
}

/// How long the system has been suspended since boot: CLOCK_BOOTTIME goes
/// on through a suspend, CLOCK_MONOTONIC doesn't, and nothing else moves
/// one against the other.
fn asleep() -> Duration {
    let read = |clock| {
        // SAFETY: clock_gettime fills the zeroed timespec.
        let mut t: libc::timespec = unsafe { std::mem::zeroed() };
        unsafe { libc::clock_gettime(clock, &mut t) };
        Duration::new(t.tv_sec.max(0) as u64, t.tv_nsec.clamp(0, 999_999_999) as u32)
    };
    let mono = read(libc::CLOCK_MONOTONIC);
    read(libc::CLOCK_BOOTTIME).saturating_sub(mono)
}

/// More suspended time than this between two looks (`asleep`) was a sleep.
const SLEPT: Duration = Duration::from_millis(250);

/// The bar's mark when a password went to PAM, and the time suspended so
/// far. A yes doesn't unlock when a sleep was under way when the password
/// went or when PAM answered, another one was counted in between, or the
/// system was suspended in between: the session went to sleep covered by
/// this lockscreen (it kept covering while PAM checked, so the bar let the
/// sleep go) and must wake up locked. The clock needs no mark, so it holds
/// a yes back after a sleep even when the mark can't be read or the bar
/// couldn't make one; a mark that can't be read is said once, and isn't
/// taken as "a sleep" (that would never unlock).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sleeps {
    mark: Option<SleepState>,
    asleep: Duration,
}

impl Sleeps {
    pub(crate) fn now() -> Self {
        let mark = match marker_file("sleep") {
            Ok(p) => sleeps_at(&p),
            Err(e) => {
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| eprintln!("nosbar: lock: no sleep mark to read ({e}), going by the clock"));
                None
            }
        };
        Self { mark, asleep: asleep() }
    }

    /// Looked at after `Ready::uncover` (the bar marks before it looks at
    /// "covered"): one of the two always sees the other.
    pub(crate) fn came_since(self) -> bool {
        came(self, Self::now())
    }
}

fn came(before: Sleeps, now: Sleeps) -> bool {
    let slept = now.asleep.saturating_sub(before.asleep) >= SLEPT;
    let marked = match (before.mark, now.mark) {
        (Some(b), Some(n)) => b.under_way || n.under_way || n.count != b.count,
        (b, n) => b.is_some_and(|b| b.under_way) || n.is_some_and(|n| n.under_way),
    };
    slept || marked
}

/// How long a second lockscreen waits for the first one to cover.
const OTHER_WAIT: Duration = Duration::from_secs(10);

/// Another lockscreen of this session has it (`others` while it runs):
/// wait until it covers the session, then say so. Err if it goes away or
/// doesn't cover in time: the caller's fallback locks then.
fn wait_for_other(ready: &mut Ready, others: &dyn Fn() -> bool) -> Result<(), String> {
    let until = Instant::now() + OTHER_WAIT;
    loop {
        if ready.cancelled() {
            return Err("the sleep handler stopped waiting for this lockscreen".into());
        }
        if covered_here() {
            eprintln!("nosbar: lock: this session is already locked");
            ready.signal();
            return Ok(());
        }
        // hyprlock or i3lock has it: 0 without "covered", which the bar
        // takes for no proof (its fallback tries too). Wayland (only after
        // a refusal): some lock client holds the session, which isn't
        // saying it covers yet (see `wayland::run`). X11: an i3lock that
        // seems to have locked the screen (`x::i3lock_holds`).
        if crate::services::idle::locker_running_here() {
            if crate::session::is_wayland() {
                eprintln!("nosbar: lock: hyprlock has this session (not said covered)");
                return Ok(());
            }
            if x::i3lock_holds() {
                eprintln!("nosbar: lock: i3lock locked this screen");
                return Ok(());
            }
        }
        if !others() {
            return Err("the other lockscreen of this session exited before covering it".into());
        }
        if Instant::now() >= until {
            return Err("the other lockscreen of this session did not cover it in time".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn ofd(f: &std::fs::File, cmd: i32, kind: i32) -> Result<libc::flock, i32> {
    use std::os::fd::AsRawFd;
    // SAFETY: a zeroed flock is a valid "whole file" range (OFD wants l_pid 0).
    let mut l: libc::flock = unsafe { std::mem::zeroed() };
    l.l_type = kind as libc::c_short;
    l.l_whence = libc::SEEK_SET as libc::c_short;
    if unsafe { libc::fcntl(f.as_raw_fd(), cmd, &mut l) } == 0 {
        Ok(l)
    } else {
        Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(0))
    }
}

/// Another open file holds a lock on `f`'s file (ours never conflict).
fn held_by_others(f: &std::fs::File) -> bool {
    ofd(f, libc::F_OFD_GETLK, libc::F_WRLCK).is_ok_and(|l| i32::from(l.l_type) != libc::F_UNLCK)
}

/// A lockscreen of this session runs or is starting.
pub(crate) fn running_here() -> bool {
    marker_path()
        .ok()
        .and_then(|p| std::fs::File::open(p).ok())
        .is_some_and(|f| held_by_others(&f))
}

/// This Wayland lockscreen's shared hold on the marker. None if it can't
/// be had; the lock still runs (it's only how the others see it).
pub(crate) struct Marker(Option<std::fs::File>);

impl Marker {
    fn hold() -> Self {
        let f = marker_path().ok().and_then(open_marker);
        Self(f.filter(|f| ofd(f, libc::F_OFD_SETLK, libc::F_RDLCK).is_ok()))
    }

    /// Another lockscreen of this session runs too.
    pub(crate) fn others(&self) -> bool {
        match &self.0 {
            Some(f) => held_by_others(f),
            None => running_here(),
        }
    }

    /// Refused by the compositor because another lockscreen of ours has
    /// the session: wait until it covers it (see `wait_for_other`).
    pub(crate) fn wait_for_other(&self, ready: &mut Ready) -> Result<(), String> {
        wait_for_other(ready, &|| self.others())
    }
}

// ---------------------------------------------------------------- cli

#[derive(Debug, PartialEq)]
enum Cmd {
    Help,
    Lock { ready_fd: Option<i32> },
    Preview { out: PathBuf, size: (u32, u32), scale: Option<f32>, state: String, media: bool },
}

fn parse(args: &[String]) -> Result<Cmd, String> {
    let mut ready_fd = None;
    let mut out = None;
    let mut size = (2560, 1600);
    let mut scale = None;
    let mut st = "typing".to_string();
    let mut media = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().ok_or_else(|| format!("{a}: missing value"));
        match a.as_str() {
            "-h" | "--help" | "help" => return Ok(Cmd::Help),
            "--ready-fd" => ready_fd = Some(val()?.parse().map_err(|_| "--ready-fd: expected a number")?),
            "--render-preview" => out = Some(PathBuf::from(val()?)),
            "--size" => {
                let v = val()?;
                let (w, h) = v.split_once('x').ok_or("--size: expected WxH")?;
                size = (
                    w.parse().map_err(|_| "--size: bad width")?,
                    h.parse().map_err(|_| "--size: bad height")?,
                );
                if size.0 < 64 || size.1 < 64 || size.0 > 16384 || size.1 > 16384 {
                    return Err("--size: out of range".into());
                }
            }
            "--scale" => scale = Some(val()?.parse().map_err(|_| "--scale: expected a number")?),
            "--state" => st = val()?,
            "--media" => media = true,
            other => return Err(format!("lock: unknown argument {other}\n{}", usage())),
        }
    }
    Ok(match out {
        Some(out) => Cmd::Preview { out, size, scale, state: st, media },
        None => Cmd::Lock { ready_fd },
    })
}

/// Name the process `nosbar-lock` (/proc/PID/comm, what pgrep -x matches).
fn set_process_name() {
    let name = c"nosbar-lock";
    unsafe { libc::prctl(libc::PR_SET_NAME, name.as_ptr() as libc::c_ulong, 0, 0, 0) };
}

/// One lock at a time: an exclusive OFD lock in $XDG_RUNTIME_DIR, held
/// until exit. Ok(None) = another lock holds it. That is the only way out
/// with 0 and no password, so the file must live where only this user can
/// create it: never a shared /tmp, where another user could hold the lock
/// and turn every lock into a no-op. Without a private runtime dir: Err, and
/// the script runs i3lock.
fn single_instance() -> Result<Option<std::fs::File>, String> {
    let path = marker_path()?;
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    match ofd(&f, libc::F_OFD_SETLK, libc::F_WRLCK) {
        Ok(_) => Ok(Some(f)),
        Err(libc::EAGAIN | libc::EACCES) => Ok(None),
        Err(e) => Err(format!("{}: {}", path.display(), std::io::Error::from_raw_os_error(e))),
    }
}

/// `dir` if it is an absolute path to a directory of ours that nobody else
/// can write to (what pam_systemd makes $XDG_RUNTIME_DIR).
fn private_dir(dir: Option<PathBuf>) -> Result<PathBuf, String> {
    use std::os::unix::fs::MetadataExt;
    let dir = dir.filter(|d| d.is_absolute()).ok_or("XDG_RUNTIME_DIR is not set")?;
    let m = std::fs::metadata(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if !m.is_dir() || m.uid() != unsafe { libc::getuid() } || m.mode() & 0o022 != 0 {
        return Err(format!("{}: not a private directory of this user", dir.display()));
    }
    Ok(dir)
}

fn load_settings() -> Settings {
    let s = settings::load();
    settings::install(s.clone());
    crate::views::reads(&s);
    crate::theme::set(s.theme());
    crate::theme::set_style(s.style());
    crate::theme::set_accent(&s.accent());
    let palette = s.palette();
    crate::theme::set_palette(palette);
    if let Some(own) = palette.hue(&s.s("notch.palette_accent")) {
        crate::theme::set_notch_accent(own.color);
    }
    s
}

/// The password lives in this process while it's typed: no core dumps of it
/// on a crash, and no ptrace or /proc/PID/mem from other processes of the
/// user (non-dumpable).
fn no_dumps() {
    let zero = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    unsafe {
        libc::setrlimit(libc::RLIMIT_CORE, &zero);
        libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0);
    }
}

fn lock(ready_fd: Option<i32>) -> Result<(), String> {
    no_dumps();
    let ready = Ready::new(ready_fd);
    // Nothing started from here (hyprlock, helpers) gets the fd numbers:
    // they're closed (CLOEXEC) and the numbers could be reused.
    std::env::remove_var("XSS_SLEEP_LOCK_FD");
    std::env::remove_var(LOCKED_FD_ENV);
    if crate::session::is_wayland() {
        crate::services::hypr::sesion::before_lock();
        // The compositor arbitrates duplicate lock requests per session; the
        // marker only lets the bar and a refused lock see this one.
        let marker = Marker::hold();
        let user = match pam::preload().and_then(|_| pam::user_name()) {
            Ok(user) => user,
            Err(e) => return wayland::fallback(e),
        };
        let cfg = Config::from_settings(&load_settings());
        return wayland::run(cfg, ready, user, pam::service(), marker);
    }
    let mut ready = ready;
    // i3lock of this screen that seems to have locked it
    // (`x::i3lock_holds`): a second locker would only fight it for the
    // grab. No "covered": the bar takes it for no proof (its fallback tries
    // too, and gets no grab if that i3lock has them). One that hasn't shown
    // it within a moment (stuck, failing to grab, or too new to tell)
    // doesn't count.
    if i3lock_locked(&ready) {
        eprintln!("nosbar: lock: i3lock already locked this screen");
        return Ok(());
    }
    let _guard = loop {
        if let Some(guard) = single_instance()? {
            break guard;
        }
        // Another lockscreen of this display runs: done once it covers (a
        // sleep can go ahead), like Wayland's refused lock. If it exits
        // first, this one takes over. Never an unlock.
        match wait_for_other(&mut ready, &running_here) {
            Ok(()) => return Ok(()),
            Err(e) if running_here() || ready.cancelled() => return Err(e),
            Err(_) => {}
        }
    };
    // Everything that can fail cheaply fails before the screen is covered.
    pam::preload()?;
    let user = pam::user_name()?;
    let service = pam::service();
    let cfg = Config::from_settings(&load_settings());
    x::run(cfg, ready, user, service)
}

/// How long a lockscreen gives an i3lock of its screen to show it locked.
const I3LOCK_WAIT: Duration = Duration::from_millis(500);

/// An i3lock of this screen runs and has locked it, within `I3LOCK_WAIT`
/// (one look when the bar's sleep handler started this lockscreen: it gave
/// i3lock that time already).
fn i3lock_locked(ready: &Ready) -> bool {
    let until = Instant::now() + if ready.locked_fd.is_some() { Duration::ZERO } else { I3LOCK_WAIT };
    while crate::services::idle::locker_running_here() && !ready.cancelled() {
        if x::i3lock_holds() {
            return true;
        }
        if Instant::now() >= until {
            eprintln!("nosbar: lock: i3lock runs but hasn't locked this screen, locking too");
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

pub fn main(args: &[String]) -> ExitCode {
    // libwayland-style protocol logging prints wl_keyboard.key arguments:
    // the key codes of the password. Gone before any connection or thread,
    // and for the hyprlock this may exec.
    std::env::remove_var("WAYLAND_DEBUG");
    let result = match parse(args) {
        Ok(Cmd::Help) => {
            println!("{}", usage());
            Ok(())
        }
        // Mutter has no session lock for clients: GNOME locks itself.
        Ok(Cmd::Lock { .. }) if crate::session::is_gnome() => crate::services::leave::lock(),
        Ok(Cmd::Lock { ready_fd }) => {
            // Only the real lock: the script and the bar skip locking while a
            // process with this name runs (a --render-preview must not count).
            set_process_name();
            lock(ready_fd)
        }
        Ok(Cmd::Preview { out, size, scale, state, media }) => preview(&out, size, scale, &state, media),
        Err(e) => Err(e),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nosbar: lock: {e}");
            ExitCode::FAILURE
        }
    }
}

// ---------------------------------------------------------------- preview

/// Draw the lockscreen of one `size` monitor into a PNG, offscreen: the real
/// wallpaper, settings, avatar and battery, with a made-up `state`.
fn preview(out: &std::path::Path, size: (u32, u32), scale: Option<f32>, st: &str, media: bool) -> Result<(), String> {
    use std::time::{Duration, Instant};
    let s = load_settings();
    let cfg = Config::from_settings(&s);
    let scale = match scale {
        Some(v) => crate::ui::scale::Scale::new(v),
        None => crate::ui::scale::global(),
    };
    let scale = scale.reading(crate::ui::Rect { x: 0, y: 0, w: size.0, h: size.1 });
    let f = scale.factor();
    let base = base_color(cfg.light);
    let small = background::current_wallpaper()
        .map(|p| background::small_for(&p))
        .transpose()?
        .unwrap_or_else(|| background::Small::solid(base));
    if cfg.wall_accent {
        crate::theme::set_accent(small.accent());
    }
    let mon = view::R { x: 0, y: 0, w: size.0 as i32, h: size.1 as i32 };
    let (mut buf, glass) = match background::frosted(size.0, size.1, &[mon], f, base) {
        Some((buf, behind)) => (buf, Some(behind)),
        None => (background::compose_root(size.0, size.1, &[mon], &small, cfg.light, base), None),
    };

    let now = Instant::now();
    let mut lock = state::Lock::new();
    let mut caps = false;
    // `wrong@MS`: the wrong-password frame MS milliseconds into the shake.
    let (st, wrong_ms) = match st.split_once('@') {
        Some(("wrong", ms)) => ("wrong", ms.parse().map_err(|_| "--state wrong@MS: expected milliseconds")?),
        _ => (st, 40),
    };
    match st {
        "idle" => {}
        "typing" => {
            lock.type_text("password");
        }
        "verifying" => {
            lock.type_text("password");
            let _ = lock.submit(now);
        }
        "wrong" => {
            lock.type_text("password");
            let _ = lock.submit(now);
            // A frame of the shake (40 ms in by default).
            lock.failed(now - Duration::from_millis(wrong_ms), &[]);
        }
        "wait" => {
            lock.failures = 3;
            lock.type_text("password");
            let _ = lock.submit(now);
            lock.failed(now - Duration::from_millis(1500), &[
                "The account is locked due to 3 failed logins.".into(),
                "(10 minutes left to unlock)".into(),
            ]);
            lock.tick(now);
        }
        "caps" => {
            caps = true;
            lock.type_text("pass");
        }
        other => return Err(format!("--state: unknown state {other}")),
    }
    let clock_now = chrono::Local::now();
    let model = view::Model {
        lock: &lock,
        now,
        motion: cfg.motion,
        en: cfg.en,
        clock: clock_text(&cfg.clock_format, &clock_now),
        date: state::date_text(clock_now.date_naive(), cfg.en),
        avatar: cfg.avatar.clone(),
        caps,
        layout: "US".into(),
        battery: view::Battery::from_json(&crate::services::sys::battery_now()),
        media: media.then(|| view::Media {
            title: "Midnight City".into(),
            artist: "M83".into(),
            icon: String::new(),
            playing: true,
            can_prev: true,
            can_next: true,
        }),
    };
    let layout = view::layout(mon, f);
    for b in view::BLOCKS {
        if let Some(el) = view::block(b, &model) {
            let (lw, lh) = layout.logical(b);
            let r = layout.get(b);
            let pm = view::render(el, (lw, lh), scale, glass.as_ref(), r)?;
            background::blend(&mut buf, size.0 as i32, size.1 as i32, &pm, r.x, r.y);
        }
    }
    let rgb: Vec<u8> = buf.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
    let img = image::RgbImage::from_raw(size.0, size.1, rgb).ok_or("bad buffer")?;
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    img.save(out).map_err(|e| format!("{}: {e}", out.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each state of it as `--render-preview` draws it, with the settings and the wallpaper
    /// of `XDG_CONFIG_HOME`, into `NOSBAR_SHOTS`.
    #[test]
    #[ignore = "writes review PNGs"]
    fn lock_shots() {
        let out = PathBuf::from(std::env::var("NOSBAR_SHOTS").expect("a folder"));
        let tag = std::env::var("NOSBAR_TAG").unwrap_or_default();
        for (state, media) in [("idle", true), ("typing", false), ("verifying", false), ("wrong", false), ("wait", false), ("caps", true)] {
            preview(&out.join(format!("lock-{state}{tag}.png")), (2560, 1600), Some(1.25), state, media).unwrap();
        }
    }

    #[test]
    fn reduced_motion_or_no_animations_stop_the_shake() {
        use crate::settings::{Settings, Val};
        let mut s = Settings::builtin();
        assert!(Config::from_settings(&s).motion);
        s.set("animations.reduced", Val::Bool(true)).unwrap();
        assert!(!Config::from_settings(&s).motion);
        s.set("animations.reduced", Val::Bool(false)).unwrap();
        s.set("animations.enabled", Val::Bool(false)).unwrap();
        assert!(!Config::from_settings(&s).motion);
    }

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn cli() {
        assert_eq!(parse(&args(&[])), Ok(Cmd::Lock { ready_fd: None }));
        assert_eq!(parse(&args(&["--ready-fd", "3"])), Ok(Cmd::Lock { ready_fd: Some(3) }));
        assert_eq!(parse(&args(&["--help"])), Ok(Cmd::Help));
        assert!(parse(&args(&["--ready-fd"])).is_err());
        assert!(parse(&args(&["--nope"])).is_err());
        assert!(parse(&args(&["--render-preview", "/tmp/x.png", "--size", "10x10"])).is_err());
        assert_eq!(
            parse(&args(&["--render-preview", "o.png", "--size", "1920x1080", "--scale", "1.5", "--state", "wrong", "--media"])),
            Ok(Cmd::Preview {
                out: "o.png".into(),
                size: (1920, 1080),
                scale: Some(1.5),
                state: "wrong".into(),
                media: true
            })
        );
    }

    #[test]
    fn ready_ignores_stdio_and_closed_fds() {
        let r = Ready::new(Some(1));
        assert_eq!(r.fd, None);
        assert_eq!(open_fd(987_654), None);
        // A real pipe: "ready" arrives and the write end gets closed.
        let mut p = [0i32; 2];
        assert_eq!(unsafe { libc::pipe(p.as_mut_ptr()) }, 0);
        let mut r = Ready { fd: open_fd(p[1]), ..Ready::none() };
        assert_eq!(r.fd, Some(p[1]));
        assert_ne!(unsafe { libc::fcntl(p[1], libc::F_GETFD) } & libc::FD_CLOEXEC, 0);
        r.signal();
        let mut buf = [0u8; 16];
        let n = unsafe { libc::read(p[0], buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
        assert_eq!(&buf[..n as usize], b"ready\n");
        // EOF: the write end is closed.
        assert_eq!(unsafe { libc::read(p[0], buf.as_mut_ptr() as *mut libc::c_void, buf.len()) }, 0);
        unsafe { libc::close(p[0]) };
        r.signal();
    }

    #[test]
    fn a_sleep_during_the_check_keeps_the_session_locked() {
        let path = std::env::temp_dir().join(format!("nosbar-lock-sleep-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let look = |asleep_ms: u64| Sleeps { mark: sleeps_at(&path), asleep: Duration::from_millis(asleep_ms) };
        assert_eq!(sleeps_at(&path), Some(SleepState { count: 0, under_way: false }));
        // A program another test starts right now has the mark too until it
        // runs: the hold ends with its last copy.
        let over = |mark: SleepMark| {
            drop(mark);
            let until = std::time::Instant::now() + Duration::from_secs(5);
            while sleeps_at(&path).is_some_and(|s| s.under_way) && std::time::Instant::now() < until {
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        let at_submit = look(0);
        // The bar's PrepareForSleep(true): under way and counted.
        let mark = mark_sleep_at(path.clone()).unwrap();
        assert_eq!(sleeps_at(&path), Some(SleepState { count: 1, under_way: true }));
        assert!(came(at_submit, look(0)));
        // A password sent while the sleep was being prepared: its yes
        // doesn't unlock after the resume either, with nothing else to go
        // by (no time suspended, the count as it was).
        let during = look(0);
        over(mark);
        assert_eq!(sleeps_at(&path), Some(SleepState { count: 1, under_way: false }));
        assert!(came(during, look(0)));
        // Resumed: it came since the submit before it.
        assert!(came(at_submit, look(0)));
        // A password sent after the resume unlocks.
        assert!(!came(look(0), look(0)));
        over(mark_sleep_at(path.clone()).unwrap());
        assert_eq!(sleeps_at(&path), Some(SleepState { count: 2, under_way: false }));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn the_clock_tells_a_sleep_without_the_mark() {
        let at = |mark, ms| Sleeps { mark, asleep: Duration::from_millis(ms) };
        let quiet = Some(SleepState { count: 3, under_way: false });
        // Suspended in between: held back, mark or no mark.
        assert!(came(at(quiet, 1000), at(quiet, 4000)));
        assert!(came(at(None, 1000), at(None, 4000)));
        assert!(came(at(quiet, 0), at(None, 400)));
        // A mark that can't be read is no sleep by itself (that would
        // never unlock), and neither is a reading jitter.
        assert!(!came(at(None, 1000), at(None, 1001)));
        assert!(!came(at(quiet, 0), at(None, 0)));
        assert!(!came(at(None, 0), at(quiet, 0)));
        // Under way at either end still counts when the other can't be read.
        let going = Some(SleepState { count: 4, under_way: true });
        assert!(came(at(going, 0), at(None, 0)));
        assert!(came(at(None, 0), at(going, 0)));
        // The real clocks: no sleep between two looks right now.
        let a = Sleeps { mark: None, asleep: asleep() };
        assert!(!came(a, Sleeps { mark: None, asleep: asleep() }));
    }

    #[test]
    fn a_locker_only_gets_a_connection_to_the_same_compositor() {
        use std::os::fd::AsRawFd;
        let dir = std::env::temp_dir().join(format!("nosbar-lock-wl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let vars = || vec![("WAYLAND_DISPLAY", Some("wayland-9".to_string())), ("XDG_RUNTIME_DIR", None)];
        // This process listens: the peer of a connection to it is this pid.
        let path = dir.join("mine");
        let _listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let me = std::process::id() as i32;
        let d = SessionDisplay::verified(vars(), &path, me).unwrap();
        assert!(d.socket_fd().is_some_and(|fd| peer_pid(fd) == Some(me)));
        assert!(d.vars.contains(&("WAYLAND_DISPLAY", Some(path.to_str().unwrap().to_string()))));
        let mut cmd = crate::services::util::command("true");
        d.apply(&mut cmd, 5);
        let envs: Vec<_> = cmd.get_envs().map(|(k, v)| (k.to_owned(), v.map(|v| v.to_owned()))).collect();
        assert!(envs.contains(&("WAYLAND_SOCKET".into(), Some("5".into()))));
        assert!(envs.contains(&("XDG_RUNTIME_DIR".into(), None)));
        // Another process's socket there: refused.
        assert!(SessionDisplay::verified(vars(), &path, me + 1).unwrap_err().contains("another compositor"));
        // Nobody there.
        assert!(SessionDisplay::verified(vars(), &dir.join("none"), me).is_err());
        // The handed connection's peer, as `session_env_init` reads it.
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        assert_eq!(peer_pid(a.as_raw_fd()), Some(me));
        drop(b);
        let f = std::fs::File::open("/dev/null").unwrap();
        assert_eq!(peer_pid(f.as_raw_fd()), None);
        // No handed connection: the variables as they were, no socket.
        let mut cmd = crate::services::util::command("true");
        SessionDisplay { vars: vars(), socket: None }.apply(&mut cmd, 5);
        let envs: Vec<_> = cmd.get_envs().map(|(k, v)| (k.to_owned(), v.map(|v| v.to_owned()))).collect();
        assert!(envs.contains(&("WAYLAND_SOCKET".into(), None)));
        assert!(envs.contains(&("WAYLAND_DISPLAY".into(), Some("wayland-9".into()))));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_the_bars_cancel_byte_cancels() {
        let pair = || {
            let mut p = [0i32; 2];
            assert_eq!(unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0, p.as_mut_ptr()) }, 0);
            p
        };
        let send = |fd: i32, b: &[u8]| assert_eq!(unsafe { libc::write(fd, b.as_ptr() as *const libc::c_void, b.len()) }, b.len() as isize);
        let [bar, lock] = pair();
        let mut r = Ready { locked_fd: Some(lock), ..Ready::none() };
        assert!(!r.cancelled());
        send(bar, &[CANCEL]);
        // Peeked, not taken: it stays cancelled.
        assert!(r.cancelled() && r.cancelled());
        // It still reports to the bar on the same socket; once it has the
        // grabs no cancel counts.
        r.acquiring();
        r.grabbed();
        assert!(!r.cancelled());
        let mut buf = [0u8; 4];
        assert_eq!(unsafe { libc::read(bar, buf.as_mut_ptr() as *mut libc::c_void, 4) }, 2);
        assert_eq!(&buf[..2], b"AG");
        r.signal();
        unsafe { libc::close(bar) };
        // Another byte, the bar gone, a pipe, no fd: nothing cancels.
        let [bar, lock] = pair();
        send(bar, b"x");
        assert!(!Ready { locked_fd: Some(lock), ..Ready::none() }.cancelled());
        unsafe { libc::close(bar) };
        let [bar, lock] = pair();
        unsafe { libc::close(bar) };
        assert!(!Ready { locked_fd: Some(lock), ..Ready::none() }.cancelled());
        let mut p = [0i32; 2];
        assert_eq!(unsafe { libc::pipe(p.as_mut_ptr()) }, 0);
        send(p[1], &[CANCEL]);
        assert!(!Ready { locked_fd: Some(p[0]), ..Ready::none() }.cancelled());
        unsafe { libc::close(p[1]) };
        assert!(!Ready::none().cancelled());
        unsafe { libc::close(lock) };
        unsafe { libc::close(p[0]) };
    }

    #[test]
    fn every_session_gets_its_own_lock_files() {
        // Different keys that `_` for every odd character made one name.
        let keys = [
            "wl:/run/user/1000/wayland-1",
            "wl:/run/user/1000_wayland-1",
            "wl:/run/user/1000/wayland_1",
            "wl:/run/user/1000/wayland:1",
            "x::0.0",
            "x:_0.0",
            "x:host:10.1",
            "x:host_10.1",
        ];
        let names: Vec<String> = keys.iter().map(|k| file_key(k).unwrap()).collect();
        for (i, a) in names.iter().enumerate() {
            assert!(a.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b)), "{a}");
            for b in &names[i + 1..] {
                assert_ne!(a, b);
            }
        }
        assert_eq!(file_key("x::0.0").unwrap(), "x_3a_3a0.0");
        // Decodes back to the key.
        let decode = |s: &str| {
            let b = s.as_bytes();
            let (mut out, mut i) = (Vec::new(), 0);
            while i < b.len() {
                if b[i] == b'_' {
                    out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
                    i += 3;
                } else {
                    out.push(b[i]);
                    i += 1;
                }
            }
            String::from_utf8(out).unwrap()
        };
        for (k, n) in keys.iter().zip(&names) {
            assert_eq!(&decode(n), k);
        }
        // Too long: an existing socket by device and inode, anything else refused.
        let long = format!("wl:{}", "/".repeat(80));
        assert!(file_key(&long).unwrap().starts_with('@'));
        assert!(file_key(&format!("x:{}", ":".repeat(80))).is_err());
        assert!(file_key(&format!("wl:/nonexistent{}", "/".repeat(80))).is_err());
    }

    #[test]
    fn x11_lock_files_are_per_display_and_screen() {
        let key = |d: &str| {
            let d = d.to_string();
            x_lock_key(&move |k: &str| (k == "DISPLAY").then(|| d.clone()))
        };
        assert_eq!(key(":0").as_deref(), Some("x::0.0"));
        assert_eq!(key(":0.0"), key(":0"));
        assert_ne!(key(":1"), key(":0"));
        assert_ne!(key(":0.1"), key(":0"));
        assert_eq!(key("host:10.1").as_deref(), Some("x:host:10.1"));
        assert_eq!(x_lock_key(&|_: &str| None), None);
    }

    #[test]
    fn the_lock_file_only_goes_in_a_private_dir() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("nosbar-lock-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let set = |mode| std::fs::set_permissions(&base, std::fs::Permissions::from_mode(mode)).unwrap();
        set(0o700);
        assert_eq!(private_dir(Some(base.clone())), Ok(base.clone()));
        // Writable by others (a shared /tmp-like dir): refused.
        set(0o777);
        assert!(private_dir(Some(base.clone())).is_err());
        set(0o1777);
        assert!(private_dir(Some(base.clone())).is_err());
        set(0o700);
        assert!(private_dir(Some("/tmp".into())).is_err());
        assert!(private_dir(Some("relative/dir".into())).is_err());
        assert!(private_dir(None).is_err());
        let file = base.join("f");
        std::fs::write(&file, "").unwrap();
        assert!(private_dir(Some(file)).is_err());
        assert!(private_dir(Some(base.join("missing"))).is_err());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn sessions_compare_by_wayland_socket_or_x_display() {
        fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
            move |k| pairs.iter().find(|(a, _)| *a == k).map(|(_, v)| v.to_string())
        }
        const RT: (&str, &str) = ("XDG_RUNTIME_DIR", "/run/user/1000");
        assert_eq!(
            wayland_socket(&env(&[("WAYLAND_DISPLAY", "wayland-1"), RT])),
            Some(PathBuf::from("/run/user/1000/wayland-1"))
        );
        assert_eq!(wayland_socket(&env(&[RT])), Some(PathBuf::from("/run/user/1000/wayland-0")));
        assert_eq!(
            wayland_socket(&env(&[("WAYLAND_DISPLAY", "/tmp/w/sock"), RT])),
            Some(PathBuf::from("/tmp/w/sock"))
        );
        assert_eq!(wayland_socket(&env(&[("WAYLAND_DISPLAY", "wayland-1")])), None);
        assert_eq!(x_display(&env(&[("DISPLAY", ":0.0")])), Some(":0".into()));
        assert_eq!(x_display(&env(&[("DISPLAY", ":1")])), Some(":1".into()));
        assert_eq!(x_display(&env(&[("DISPLAY", "localhost:10.0")])), Some("localhost:10".into()));
        assert_eq!(x_display(&env(&[("DISPLAY", "")])), None);
        assert_eq!(x_display(&env(&[])), None);
        // Not known: a connection handed over as an fd, names that aren't
        // UTF-8 (not a lossy name, and not wayland-0).
        assert_eq!(wayland_socket(&env(&[("WAYLAND_SOCKET", "5"), ("WAYLAND_DISPLAY", "wayland-1"), RT])), None);
        assert_eq!(wayland_socket(&env(&[("WAYLAND_DISPLAY", UNREADABLE), RT])), None);
        assert_eq!(wayland_socket(&env(&[("WAYLAND_DISPLAY", "wayland-1"), ("XDG_RUNTIME_DIR", UNREADABLE)])), None);
        assert_eq!(x_display(&env(&[("DISPLAY", UNREADABLE)])), None);
        assert_eq!(x_lock_key(&env(&[("DISPLAY", UNREADABLE)])), None);
    }

    #[test]
    fn markers_show_other_holders_without_taking_the_lock() {
        let path = std::env::temp_dir().join(format!("nosbar-lock-marker-{}", std::process::id()));
        let open = || {
            std::fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(&path).unwrap()
        };
        // A program that another test starts has our files until its `exec`:
        // letting go takes effect a moment later.
        let gone = |f: &std::fs::File| {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while held_by_others(f) && std::time::Instant::now() < until {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            !held_by_others(f)
        };
        let a = open();
        assert!(ofd(&a, libc::F_OFD_SETLK, libc::F_RDLCK).is_ok());
        // Its own hold never counts; a second file sees it.
        assert!(!held_by_others(&a));
        let b = open();
        assert!(held_by_others(&b));
        // Shared: two Wayland lockscreens can hold it, and see each other.
        assert!(ofd(&b, libc::F_OFD_SETLK, libc::F_RDLCK).is_ok());
        assert!(held_by_others(&a));
        drop(b);
        assert!(gone(&a));
        // Looking took nothing: X11's exclusive hold still works.
        let c = open();
        assert!(held_by_others(&c));
        drop(a);
        assert!(gone(&c));
        assert!(ofd(&c, libc::F_OFD_SETLK, libc::F_WRLCK).is_ok());
        let d = open();
        assert!(matches!(ofd(&d, libc::F_OFD_SETLK, libc::F_WRLCK), Err(libc::EAGAIN | libc::EACCES)));
        drop((c, d));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn clock_text_falls_back_to_the_default() {
        use chrono::TimeZone;
        let t = chrono::Utc.with_ymd_and_hms(2026, 12, 7, 22, 5, 0).unwrap();
        assert_eq!(clock_text("%I:%M %p", &t), "10:05 PM");
        assert_eq!(clock_text("%", &t), "22:05");
    }
}
