//! Ajustes → Pantalla: turn the screen off and lock after some idle time.
//!
//! The bar measures idle time itself with the X ScreenSaver extension
//! (`QueryInfo.ms_since_user_input`), polled only while a timer is set and
//! never more often than every 2 s. Locking runs the same command as Super+L
//! (`~/.config/i3-local/bin/lock`: `nosbar lock`, with i3lock as its
//! fallback), or the same two without the script. The lock before suspend
//! is xss-lock's where the profile runs it (the laptop), and the bar's own
//! otherwise (`sleep.rs`). `xset s off -dpms` stays as i3 sets it, the
//! screen is turned off with DPMS ForceLevel and DPMS is disabled again (with
//! its old timeouts) as soon as there is input. A playing MPRIS player
//! counts as activity, so a video doesn't get locked; so does caffeine
//! (`caffeine.rs`). On GNOME all of it is GNOME's (`idle/gnome.rs`).

mod gnome;
mod sleep;
mod wayland;

use crate::i18n::tr;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::dpms::{ConnectionExt as _, DPMSMode};
use x11rb::protocol::screensaver::ConnectionExt as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Config {
    /// Minutes; 0 = never.
    pub lock_after: u32,
    pub screen_off_after: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Done {
    pub locked: bool,
    pub off: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Lock,
    ScreenOff,
}

/// What to do at `idle_ms` given what was already done in this idle period,
/// and how long to sleep before looking again.
pub fn step(c: &Config, idle_ms: u64, done: Done) -> (Vec<Action>, Duration) {
    let mut acts = Vec::new();
    let mut next = u64::MAX;
    for (mins, already, act) in [
        (c.screen_off_after, done.off, Action::ScreenOff),
        (c.lock_after, done.locked, Action::Lock),
    ] {
        if mins == 0 {
            continue;
        }
        let at = u64::from(mins) * 60_000;
        if idle_ms >= at {
            if !already {
                acts.push(act);
            }
        } else {
            next = next.min(at - idle_ms);
        }
    }
    // Lock before blanking when both are due.
    acts.sort_by_key(|a| matches!(a, Action::ScreenOff));
    let any_done = done.locked || done.off || !acts.is_empty();
    // While something is done, look often to notice input (restore DPMS).
    let wait = if any_done { 2_000 } else { next.clamp(2_000, 60_000) };
    (acts, Duration::from_millis(wait))
}

fn media_playing() -> bool {
    crate::bus::last("media")
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .is_some_and(|v| playing_in(&v))
}

/// Something keeps the session awake: idle time doesn't count.
fn awake() -> bool {
    media_playing() || super::caffeine::on() || super::caffeine::kept()
}

/// The media service's `playing` counts every real player, also one the
/// list leaves out as a copy of another; the list is the fallback.
fn playing_in(media: &serde_json::Value) -> bool {
    media["playing"].as_bool().unwrap_or_else(|| {
        media["players"]
            .as_array()
            .is_some_and(|p| p.iter().any(|p| p["status"] == "Playing"))
    })
}

/// The running binary, for `nosbar lock`. After a reinstall (a rename
/// over it) `/proc/self/exe` reads `... (deleted)`: the new file at that
/// path is the same program. Then the installed one, then `PATH`.
pub fn self_exe() -> String {
    if let Ok(p) = std::fs::read_link("/proc/self/exe") {
        let p = p.to_string_lossy();
        let p = p.strip_suffix(" (deleted)").unwrap_or(&p);
        if is_executable(std::path::Path::new(p)) {
            return p.to_owned();
        }
    }
    // A full desktop runs its own copy (`gnome/instalar.sh`).
    let own = std::env::var("HOME").unwrap_or_default() + "/.local/lib/nosbar/nosbar";
    let installed = if crate::session::full() { own } else { "/usr/local/bin/nosbar".into() };
    if is_executable(std::path::Path::new(&installed)) {
        return installed;
    }
    "nosbar".into()
}

/// Super+L's script on X11 (`profiles/*/bin/lock`), under the config dir
/// like the rest of i3-local.
fn lock_script() -> std::path::PathBuf {
    crate::settings::config_dir().join("i3-local/bin/lock")
}

/// The shell line that locks the session now, for every lock button and the
/// X11 idle timer (Wayland's runs the same in `lock_wayland`). On Wayland
/// the lockscreen (`nosbar lock`, which takes over with hyprlock while
/// it starts), hyprlock if it fails, and a notification if nothing locked;
/// never i3lock, which only covers X clients there. On X11 the same as Super+L, or what the script does
/// (the lockscreen, i3lock if it fails) where there is none.
pub fn lock_shell() -> String {
    if crate::session::is_gnome() {
        // GNOME's own lock (`lock::main`); no other locker works there.
        return format!("{} lock", shell_quote(&self_exe()));
    }
    if crate::session::is_wayland() {
        format!(
            "{} lock || hyprlock || notify-send -u critical {}",
            shell_quote(&self_exe()),
            shell_quote(not_locked())
        )
    } else {
        format!(
            "l={}; if [ -x \"$l\" ]; then exec \"$l\"; fi; {} lock || exec i3lock -n -e -f -c 171717",
            shell_quote(&lock_script().to_string_lossy()),
            shell_quote(&self_exe())
        )
    }
}

pub(super) fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Same lock as Super+L (`lock_shell`).
pub fn lock_command() -> (String, Vec<String>) {
    ("sh".into(), vec!["-c".into(), lock_shell()])
}

fn is_executable(p: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Lockers of this session: other sessions of the same user (i3 on one VT,
/// Hyprland on another) and lockers that can't lock this one (i3lock under
/// Wayland only covers X clients) don't count.
fn locker_names() -> &'static [&'static str] {
    if crate::session::is_wayland() {
        &["hyprlock"]
    } else {
        &["i3lock"]
    }
}

/// `KEY`'s value in a NUL-separated `/proc/PID/environ` (`UNREADABLE` if
/// it isn't UTF-8: no session is told from it).
fn environ_get(env: &[u8], key: &str) -> Option<String> {
    env.split(|&b| b == 0).find_map(|kv| {
        let v = kv.strip_prefix(key.as_bytes())?.strip_prefix(b"=")?;
        Some(String::from_utf8(v.to_vec()).unwrap_or_else(|_| crate::lock::UNREADABLE.into()))
    })
}

/// A process of this user named `names` (its comm) runs in this graphical
/// session: the same Wayland socket or X display in its environment. One
/// whose environment can't be read doesn't count.
pub(crate) fn running_here(names: &[&str]) -> bool {
    running_in(names, crate::lock::session_key, &crate::lock::own_env)
}

type Key = fn(&dyn Fn(&str) -> Option<String>) -> Option<String>;

/// Like `running_here`, with `key` saying what "here" is for the
/// environment `me`.
fn running_in(names: &[&str], key: Key, me: &dyn Fn(&str) -> Option<String>) -> bool {
    running_where(names, key, me, &|_| true)
}

/// Like `running_in`, for processes that also pass `also` (given
/// `/proc/PID`).
fn running_where(
    names: &[&str],
    key: Key,
    me: &dyn Fn(&str) -> Option<String>,
    also: &dyn Fn(&std::path::Path) -> bool,
) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Some(me) = key(me) else {
        return false;
    };
    let uid = unsafe { libc::getuid() };
    std::fs::read_dir("/proc").into_iter().flatten().flatten().any(|e| {
        e.file_name().as_encoded_bytes().iter().all(u8::is_ascii_digit)
            && e.metadata().is_ok_and(|m| m.uid() == uid)
            && std::fs::read_to_string(e.path().join("comm")).is_ok_and(|n| names.contains(&n.trim()))
            && std::fs::read(e.path().join("environ"))
                .is_ok_and(|env| key(&|k| environ_get(&env, k)).as_ref() == Some(&me))
            && also(&e.path())
    })
}

/// hyprlock (Wayland) or i3lock (X11) runs in this session. On X11 on this
/// screen too, like the lockscreen's files: i3lock on `:0.1` doesn't cover
/// `:0.0`.
pub(crate) fn locker_running_here() -> bool {
    running_in(locker_names(), crate::lock::lock_key, &crate::lock::own_env)
}

/// Like `locker_running_here`, one that has run at least `age` and isn't
/// stopped (or a zombie).
pub(crate) fn locker_settled_here(age: Duration) -> bool {
    running_where(locker_names(), crate::lock::lock_key, &crate::lock::own_env, &|p| {
        process_age(p).is_some_and(|(a, state)| a >= age && !matches!(state, 'T' | 't' | 'Z' | 'X'))
    })
}

/// How long the process at `/proc/PID` has run, and its state letter.
fn process_age(proc: &std::path::Path) -> Option<(Duration, char)> {
    let stat = std::fs::read_to_string(proc.join("stat")).ok()?;
    let (_, rest) = stat.rsplit_once(") ")?;
    let mut fields = rest.split_whitespace();
    let state = fields.next()?.chars().next()?;
    // Field 22 (from 1, the state is 3): clock ticks after boot.
    let started: u64 = fields.nth(18)?.parse().ok()?;
    let hz = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).ok().filter(|&h| h > 0)?;
    // SAFETY: clock_gettime fills the zeroed timespec.
    let mut t: libc::timespec = unsafe { std::mem::zeroed() };
    if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut t) } != 0 {
        return None;
    }
    let now = Duration::new(t.tv_sec.max(0) as u64, t.tv_nsec.clamp(0, 999_999_999) as u32);
    let started = Duration::from_secs(started / hz) + Duration::from_secs(started % hz) / hz as u32;
    Some((now.saturating_sub(started), state))
}

/// This session is locked as far as the bar can prove it: a lockscreen of
/// ours covers it. An i3lock or a hyprlock that runs doesn't count (nothing
/// they say reaches the bar: a window on top with the keyboard grabbed can
/// be two clients, and hyprlock doesn't say when it covers), nor one still
/// starting: the bar keeps trying to lock, which does nothing while one of
/// them really has the session (refused, or no grab).
pub(crate) fn locked_here() -> bool {
    crate::lock::covered_here()
}

/// A lock screen of this session is up or on its way, ours or another.
pub(crate) fn locker_here() -> bool {
    crate::lock::running_here() || locker_running_here()
}

/// How long a lock the idle timer started has to cover the session before
/// it's started again (`lock`).
const LOCK_CONFIRM: Duration = Duration::from_secs(10);

/// Lock now unless the session is locked already (`locked_here`). One that
/// is only starting (or stuck starting) doesn't count: the lockscreen
/// started here waits for it, and takes over if it fails. The idle timers
/// look again after `LOCK_CONFIRM` and lock again if nothing covers the
/// session by then.
pub(crate) fn lock() {
    if crate::session::is_gnome() {
        if let Err(e) = super::leave::lock() {
            eprintln!("nosbar: idle: lock: {e}");
        }
        return;
    }
    if locked_here() {
        return;
    }
    if crate::session::is_wayland() {
        super::hypr::sesion::locking();
        if let Err(e) = thread::Builder::new().name("idle-lock".into()).spawn(lock_wayland) {
            eprintln!("nosbar: idle: lock: {e}");
            let _ = crate::services::util::spawn("notify-send", &["-u", "critical", not_locked(), &e.to_string()]);
        }
        return;
    }
    // Pointed at this session (`lock::SessionDisplay`).
    let spawned = crate::lock::SessionDisplay::get().and_then(|display| {
        use std::os::unix::process::CommandExt;
        use std::process::Stdio;
        let (prog, args) = lock_command();
        let mut cmd = crate::services::util::command(&prog);
        cmd.args(&args)
            .current_dir(crate::services::util::home())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        display.apply_vars(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| format!("{prog}: {e}"))?;
        thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    });
    if let Err(e) = spawned {
        eprintln!("nosbar: idle: lock: {e}");
        let _ = crate::services::util::spawn("notify-send", &["-u", "critical", not_locked(), &e]);
    }
}

/// Wayland: `lock_shell`'s line (the lockscreen, hyprlock if it fails, a
/// notification if that fails too), each locker with a connection of its
/// own to this session (`lock::SessionDisplay`): not just its socket's
/// path, which a shell would hand on.
fn lock_wayland() {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    let run = |prog: &str, args: &[&str]| -> Result<bool, String> {
        let display = crate::lock::SessionDisplay::get()?;
        let mut cmd = crate::services::util::command(prog);
        cmd.args(args)
            .current_dir(crate::services::util::home())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        display.apply(&mut cmd, crate::lock::WAYLAND_FD);
        crate::lock::hand_fds(&mut cmd, display.socket_fd().map(|fd| (fd, crate::lock::WAYLAND_FD)).into_iter().collect());
        let mut child = cmd.spawn().map_err(|e| format!("{prog}: {e}"))?;
        drop(display);
        Ok(child.wait().map_err(|e| format!("{prog}: {e}"))?.success())
    };
    // Ours covered the session and died: Hyprland keeps it locked, with
    // nothing on it to unlock it. Ours again before any other.
    let left_locked = || crate::session::is_hyprland() && super::hypr::sesion::is_locked();
    let ours = (self_exe(), &["lock"][..]);
    for (again, (prog, args)) in [(false, ours.clone()), (true, ours), (false, ("hyprlock".to_owned(), &[][..]))] {
        if again && !left_locked() {
            continue;
        }
        match run(&prog, args) {
            Ok(true) => return,
            Ok(false) => {}
            Err(e) => eprintln!("nosbar: idle: lock: {e}"),
        }
    }
    // Locked all the same: `hypr/sesion.rs` goes on trying.
    if !left_locked() {
        notify_failed("hyprlock");
    }
}

pub(super) fn not_locked() -> &'static str {
    tr("No se pudo bloquear la pantalla", "Couldn't lock the screen")
}

/// Nothing could lock this session: neither ours nor `other`.
fn notify_failed(other: &str) {
    let body = format!("nosbar lock, {other}: {}", tr("ninguno pudo bloquear la sesión", "neither could lock the session"));
    if let Err(e) = crate::services::util::spawn("notify-send", &["-u", "critical", not_locked(), &body]) {
        eprintln!("nosbar: idle: lock: {e}");
    }
}

enum Cmd {
    Config(Config),
    Restore(Sender<()>),
}

static TX: OnceLock<Mutex<Sender<Cmd>>> = OnceLock::new();

fn send(c: Cmd) {
    if let Some(tx) = TX.get() {
        let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(c);
        wayland::WAKE.signal();
    }
}

pub fn configure(c: Config) {
    if crate::session::is_gnome() {
        return gnome::configure(c);
    }
    send(Cmd::Config(c));
}

/// `nosbar idle lock|screen-off MINUTES`: GNOME's own times. Elsewhere
/// they are settings (`settings set display.lock N`).
pub fn command(args: &[&str]) -> Result<(), String> {
    if crate::session::is_gnome() {
        return gnome::command(args);
    }
    Err("idle: only on GNOME; use settings set display.lock|display.screen_off MINUTES".into())
}

/// Exit hook: give DPMS back as it was.
pub fn restore_now() {
    let (tx, rx) = channel();
    send(Cmd::Restore(tx));
    let _ = rx.recv_timeout(Duration::from_secs(1));
}

struct X {
    conn: x11rb::rust_connection::RustConnection,
    root: u32,
    /// DPMS state and timeouts before we forced the screen off.
    dpms_saved: Option<(bool, [u16; 3])>,
}

impl X {
    fn connect() -> Option<X> {
        let (conn, screen) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots[screen].root;
        conn.screensaver_query_version(1, 1).ok()?.reply().ok()?;
        Some(X { conn, root, dpms_saved: None })
    }

    fn idle_ms(&self) -> Option<u64> {
        let r = self.conn.screensaver_query_info(self.root).ok()?.reply().ok()?;
        Some(u64::from(r.ms_since_user_input))
    }

    fn screen_off(&mut self) {
        let Some(info) = self.conn.dpms_info().ok().and_then(|c| c.reply().ok()) else {
            return;
        };
        if self.dpms_saved.is_none() {
            let t = self
                .conn
                .dpms_get_timeouts()
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|t| [t.standby_timeout, t.suspend_timeout, t.off_timeout])
                .unwrap_or_default();
            self.dpms_saved = Some((info.state, t));
        }
        // No server timers of its own while we hold DPMS enabled.
        let _ = self.conn.dpms_set_timeouts(0, 0, 0);
        let _ = self.conn.dpms_enable();
        let _ = self.conn.dpms_force_level(DPMSMode::OFF);
        let _ = self.conn.flush();
    }

    fn restore_dpms(&mut self) {
        if let Some((enabled, [a, b, c])) = self.dpms_saved.take() {
            // Input normally wakes the monitor already; make sure of it.
            let _ = self.conn.dpms_force_level(DPMSMode::ON);
            let _ = self.conn.dpms_set_timeouts(a, b, c);
            if !enabled {
                let _ = self.conn.dpms_disable();
            }
            let _ = self.conn.flush();
            // Round trip so the requests are done before we exit.
            let _ = x11rb::protocol::xproto::ConnectionExt::get_input_focus(&self.conn).map(|c| c.reply());
        }
    }
}

pub(super) fn media_changed() {
    wayland::WAKE.signal();
}

/// How often a bar standing by for this session's hypridle looks again.
const EXTERNAL_POLL: Duration = Duration::from_secs(30);

pub fn start() {
    if crate::session::is_gnome() {
        return gnome::start();
    }
    let (tx, rx) = channel::<Cmd>();
    if TX.set(Mutex::new(tx)).is_err() {
        return;
    }
    // Lock before the system sleeps, unless xss-lock/hypridle of this
    // session does it.
    sleep::start();
    if crate::session::is_wayland() {
        if let Err(e) = wayland::WAKE.init() {
            return eprintln!("nosbar: idle: {e}");
        }
        thread::spawn(move || {
            let mut cfg = Config::default();
            loop {
                // hypridle of this session does it: stand by, and take over
                // when it exits.
                if wayland::external() {
                    match rx.recv_timeout(EXTERNAL_POLL) {
                        Ok(Cmd::Config(c)) => cfg = c,
                        Ok(Cmd::Restore(done)) => {
                            let _ = done.send(());
                            return;
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                    continue;
                }
                match wayland::run(&rx, &mut cfg) {
                    Ok(false) => {}
                    Ok(true) => return,
                    Err(e) => return eprintln!("nosbar: idle: {e}"),
                }
            }
        });
        return;
    }
    thread::spawn(move || {
        let mut cfg = Config::default();
        let mut x: Option<X> = None;
        let mut done = Done::default();
        // When the lock this idle period started has to cover the session.
        let mut confirm: Option<Instant> = None;
        let mut last_idle = 0u64;
        // Raw idle time at the last poll, and while media plays: idle counts
        // from when it stopped, not from the last key press (a film ending
        // doesn't lock the screen right away).
        let mut last_raw = 0u64;
        let mut media_base: Option<u64> = None;
        loop {
            let enabled = cfg.lock_after > 0 || cfg.screen_off_after > 0;
            let wait = if !enabled {
                if let Some(x) = &mut x {
                    x.restore_dpms();
                }
                x = None;
                done = Done::default();
                confirm = None;
                Duration::from_secs(24 * 3600)
            } else {
                if x.is_none() {
                    x = X::connect();
                    if x.is_none() {
                        eprintln!("nosbar: idle: no X ScreenSaver extension");
                    }
                }
                match x.as_mut().and_then(|xx| xx.idle_ms().map(|i| (xx, i))) {
                    Some((xx, raw)) => {
                        if raw < last_raw {
                            media_base = None;
                        }
                        last_raw = raw;
                        if awake() {
                            media_base = Some(raw);
                        }
                        let idle = raw.saturating_sub(media_base.unwrap_or(0));
                        if idle < last_idle {
                            // Input since the last look: a new idle period.
                            xx.restore_dpms();
                            done = Done::default();
                            confirm = None;
                        }
                        last_idle = idle;
                        if confirm.is_some_and(|t| Instant::now() >= t) {
                            confirm = None;
                            if done.locked && !locked_here() {
                                eprintln!("nosbar: idle: the lock didn't cover this session in time, locking again");
                                done.locked = false;
                            }
                        }
                        let (acts, wait) = step(&cfg, idle, done);
                        for a in acts {
                            match a {
                                Action::Lock => {
                                    lock();
                                    done.locked = true;
                                    confirm = Some(Instant::now() + LOCK_CONFIRM);
                                }
                                Action::ScreenOff => {
                                    xx.screen_off();
                                    done.off = true;
                                }
                            }
                        }
                        wait
                    }
                    None => {
                        x = None;
                        Duration::from_secs(30)
                    }
                }
            };
            match rx.recv_timeout(wait) {
                Ok(Cmd::Config(c)) => cfg = c,
                Ok(Cmd::Restore(tx)) => {
                    if let Some(x) = &mut x {
                        x.restore_dpms();
                    }
                    let _ = tx.send(());
                    return;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_playing_uses_the_services_count_over_the_list() {
        use serde_json::json;
        // A player playing that the list left out as a copy still counts.
        assert!(playing_in(&json!({"playing": true, "players": [{"status": "Paused"}]})));
        assert!(!playing_in(&json!({"playing": false, "players": [{"status": "Paused"}]})));
        // Without the flag: the list.
        assert!(playing_in(&json!({"players": [{"status": "Paused"}, {"status": "Playing"}]})));
        assert!(!playing_in(&json!({"players": []})));
    }

    #[test]
    fn an_i3lock_of_another_screen_doesnt_count() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("nosbar-i3lock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("i3lock");
        std::fs::write(&fake, "#!/bin/sh\nsleep 30 & p=$!\ntrap 'kill $p; exit 0' TERM\nwait $p\n").unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Another test that starts a program at this moment has the file open
        // for a while: "text file busy".
        let busy = |e: &std::io::Error| e.kind() == std::io::ErrorKind::ExecutableFileBusy;
        let mut child = loop {
            match crate::services::util::command(&fake).env("DISPLAY", ":77.1").spawn() {
                Err(e) if busy(&e) => std::thread::sleep(std::time::Duration::from_millis(5)),
                child => break child.unwrap(),
            }
        };
        let at = |d: &'static str| move |k: &str| (k == "DISPLAY").then(|| d.to_string());
        let key: Key = crate::lock::x_lock_key;
        // Its name comes before its variables do.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !running_in(&["i3lock"], key, &at(":77.1")) {
            assert!(std::time::Instant::now() < until, "it never started");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!running_in(&["i3lock"], key, &at(":77.0")), "another screen of the server");
        assert!(!running_in(&["i3lock"], key, &at(":78.1")));
        unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
        let _ = child.wait();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn nothing_set_means_nothing_happens() {
        let (a, w) = step(&Config::default(), 10_000_000, Done::default());
        assert!(a.is_empty());
        assert_eq!(w, Duration::from_secs(60));
    }

    #[test]
    fn lock_then_screen_off_once_per_idle_period() {
        let c = Config { lock_after: 5, screen_off_after: 10 };
        let (a, w) = step(&c, 60_000, Done::default());
        assert!(a.is_empty());
        assert_eq!(w, Duration::from_secs(60));
        let (a, w) = step(&c, 299_000, Done::default());
        assert!(a.is_empty());
        assert_eq!(w, Duration::from_secs(2));
        let (a, _) = step(&c, 300_000, Done::default());
        assert_eq!(a, vec![Action::Lock]);
        let (a, w) = step(&c, 400_000, Done { locked: true, off: false });
        assert!(a.is_empty());
        assert_eq!(w, Duration::from_secs(2));
        let (a, _) = step(&c, 600_000, Done { locked: true, off: false });
        assert_eq!(a, vec![Action::ScreenOff]);
        let (a, _) = step(&c, 700_000, Done { locked: true, off: true });
        assert!(a.is_empty());
        // Both due at once (e.g. after a resume): lock first.
        let (a, _) = step(&Config { lock_after: 1, screen_off_after: 1 }, 90_000, Done::default());
        assert_eq!(a, vec![Action::Lock, Action::ScreenOff]);
    }

    #[test]
    fn environ_values_are_read_by_exact_key() {
        let env = b"WAYLAND_DISPLAY_X=no\0WAYLAND_DISPLAY=wayland-1\0EMPTY=\0";
        assert_eq!(environ_get(env, "WAYLAND_DISPLAY").as_deref(), Some("wayland-1"));
        assert_eq!(environ_get(env, "EMPTY").as_deref(), Some(""));
        assert_eq!(environ_get(env, "DISPLAY"), None);
        assert_eq!(environ_get(b"", "DISPLAY"), None);
    }

    #[test]
    fn lock_shell_quotes_the_binary() {
        assert_eq!(shell_quote("/a b/it's"), "'/a b/it'\\''s'");
        assert!(!self_exe().ends_with(" (deleted)"));
    }

    #[test]
    fn x11_lock_uses_the_script_or_the_lockscreen_then_i3lock() {
        let line = lock_shell();
        if !crate::session::is_wayland() {
            let script = shell_quote(&lock_script().to_string_lossy());
            assert!(line.starts_with(&format!("l={script}; if [ -x \"$l\" ]; then exec \"$l\"; fi; ")), "{line}");
            assert!(
                line.ends_with(&format!("{} lock || exec i3lock -n -e -f -c 171717", shell_quote(&self_exe()))),
                "{line}"
            );
        }
        assert_eq!(lock_command(), ("sh".into(), vec!["-c".into(), line]));
    }
}
