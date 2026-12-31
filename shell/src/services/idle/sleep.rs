//! Lock before suspending when nothing else of this session does: on
//! Wayland when there's no hypridle, on X11 when there's no xss-lock (the
//! laptop's i3 runs it with Super+L's script, the VM profile doesn't). One
//! locker: who locks is decided when the sleep comes, not by an earlier look.
//!
//! A logind `sleep` inhibitor of type `delay` is held all the time, also
//! while an xss-lock/hypridle of this session runs (if it exits right before
//! a lid close, the bar still has the whole cycle). Only proof lets the
//! system sleep before logind's deadline: one of our lockscreens covering
//! this session (`L`, or its `.covered` hold), with the sleep marked (see
//! below). An i3lock or a hyprlock that runs proves nothing (nothing they say
//! reaches the bar): the bar keeps its reserve and locks itself, which does
//! nothing while one of them really has the session (no grab, or refused).
//! On `PrepareForSleep(true)`, if xss-lock/hypridle is there its lock gets
//! the first part of the delay (`handoff`) to cover, then the bar locks.
//! Otherwise the lockscreen gets a copy of the inhibitor as
//! `XSS_SLEEP_LOCK_FD`, like `xss-lock --transfer-sleep-lock`, plus a
//! socket (`NOSBAR_LOCKED_FD`) it writes `L` to once this session is covered
//! (by it, or by another lockscreen of this session it saw covering it), and
//! `G` on X11 once it has the grab. The bar keeps its own copy until `L`,
//! and supervises from the thread that got the signal (no new thread to fail
//! to start while it holds the inhibitor). If the lockscreen fails first (it
//! exits, or execs hyprlock, which closes the socket, and that fails too) or
//! hasn't covered with part of logind's `InhibitDelayMaxSec` left
//! (`reserve`), the fallback (hyprlock, or i3lock on X11) gets the rest of
//! the delay, watched (`Fallback`): locked again if it's unlocked before the
//! sleep, a notification if nothing could lock. On X11 a late lockscreen is
//! asked to leave first (`C`): one that has the grab keeps it, since killing
//! it would give the screen back, and one that may have it (asking for it)
//! keeps running with the fallback alongside. Every locker is pointed at
//! the bar's own session (`lock::SessionDisplay`), whatever its environment
//! says by now. A lockscreen checking a password still covers: the bar marks
//! the sleep (`lock::mark_sleep`) before it looks, and PAM's yes then doesn't
//! unlock. Without the mark that yes could unlock before the system sleeps,
//! so a covered session is held to the deadline then, and locked again if
//! the cover goes (`hold_covered`). After the resume (`PrepareForSleep(false)`)
//! the mark goes and a new inhibitor is taken.

use crate::lock::LOCKED_FD_ENV;
use std::fs::File;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use zbus::blocking::{Connection, MessageIterator};

/// The fd numbers the lockscreen gets the inhibitor and the pipe on (i3lock
/// its readiness pipe on the first); a locker gets its Wayland connection on
/// `lock::WAYLAND_FD` when it gets one (`lock::SessionDisplay`).
const SLEEP_FD: i32 = 3;
const LOCKED_FD: i32 = 4;
use crate::lock::WAYLAND_FD;
/// The fallback as Super+L's script runs i3lock: tried again while it can't
/// lock (a key held down, a menu open; hyprlock refused while another lock
/// has the session), 20 times, every 0.5 s.
const LOCKER_TRIES: u32 = 20;
const LOCKER_RETRY: Duration = Duration::from_millis(500);
/// logind's default `InhibitDelayMaxSec`, if it can't be read.
const DEFAULT_DELAY: Duration = Duration::from_secs(5);
/// Before connecting again after the system bus failed.
const RETRY: Duration = Duration::from_secs(5);
/// How often a held inhibitor looks at who has the session.
const POLL: Duration = Duration::from_millis(50);
/// How long an X11 lockscreen asked to leave has to answer.
const ANSWER: Duration = Duration::from_millis(250);

pub(super) fn start() {
    // A test bar must not hold up the real system's suspend (the system
    // bus is shared); `NOSBAR_SLEEP_LOCK_TEST=1` turns it on for a check,
    // `=now` runs one handoff with a stand-in inhibitor and no system bus.
    let test = std::env::var("NOSBAR_SLEEP_LOCK_TEST").ok();
    if test.as_deref() == Some("now") {
        let _ = thread::Builder::new().name("sleep-lock".into()).spawn(|| {
            thread::sleep(Duration::from_secs(2));
            let mark = crate::lock::mark_sleep().map_err(|e| eprintln!("nosbar: idle: sleep lock test: {e}")).ok();
            match File::open("/dev/null") {
                Ok(f) => lock_for_sleep(f.into(), Cycle::new(DEFAULT_DELAY, mark.is_some())),
                Err(e) => eprintln!("nosbar: idle: sleep lock test: {e}"),
            }
            drop(mark);
        });
        return;
    }
    if std::env::var_os("NOSBAR_HEADLESS_TEST").is_some() && test.is_none() {
        eprintln!("nosbar: idle: headless test, no lock before sleep");
        return;
    }
    let _ = thread::Builder::new().name("sleep-lock".into()).spawn(|| loop {
        if let Err(e) = run() {
            eprintln!("nosbar: idle: lock before sleep: {e}");
        }
        thread::sleep(RETRY);
    });
}

/// The daemon of this session that locks before sleep on its own: hypridle
/// on Wayland, xss-lock on X11 (of this screen: one on `:0.1` locks that
/// one), if it runs. Logged when it changes.
fn external() -> Option<&'static str> {
    if crate::session::is_wayland() {
        return super::wayland::external().then_some("hypridle");
    }
    static LAST: AtomicBool = AtomicBool::new(false);
    let active = super::running_in(&["xss-lock"], crate::lock::lock_key, &crate::lock::own_env);
    if LAST.swap(active, Ordering::Relaxed) != active {
        eprintln!(
            "nosbar: idle: xss-lock {} in this session",
            if active { "running" } else { "gone" }
        );
    }
    active.then_some("xss-lock")
}

fn inhibit(c: &Connection) -> zbus::Result<OwnedFd> {
    let reply = c.call_method(
        Some("org.freedesktop.login1"),
        "/org/freedesktop/login1",
        Some("org.freedesktop.login1.Manager"),
        "Inhibit",
        &("sleep", "nosbar", crate::i18n::tr("Bloquear la pantalla antes de suspender", "Lock the screen before suspending"), "delay"),
    )?;
    let fd: zbus::zvariant::OwnedFd = reply.body().deserialize()?;
    Ok(fd.into())
}

/// How long logind waits for delay inhibitors before sleeping anyway.
fn delay_max(c: &Connection) -> Duration {
    zbus::blocking::Proxy::new(
        c,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )
    .and_then(|p| p.get_property::<u64>("InhibitDelayMaxUSec"))
    .map(Duration::from_micros)
    .unwrap_or(DEFAULT_DELAY)
}

fn run() -> zbus::Result<()> {
    let c = Connection::system()?;
    let dbus = zbus::blocking::fdo::DBusProxy::new(&c)?;
    dbus.add_match_rule(
        zbus::MatchRule::builder()
            .msg_type(zbus::MessageType::Signal)
            .sender("org.freedesktop.login1")?
            .interface("org.freedesktop.login1.Manager")?
            .member("PrepareForSleep")?
            .build(),
    )?;
    let delay = delay_max(&c);
    let mut held = Some(inhibit(&c)?);
    // From PrepareForSleep(true) to (false): a password our lockscreen is
    // checking then doesn't unlock (`lock::Sleeps`).
    let mut sleeping = None;
    for msg in MessageIterator::from(&c) {
        let Ok(msg) = msg else { continue };
        if !msg.header().member().is_some_and(|m| m.as_str() == "PrepareForSleep") {
            continue;
        }
        let Ok(going) = msg.body().deserialize::<bool>() else { continue };
        if going {
            // Before anything looks at "covered". Unmarked, a lockscreen
            // checking a password only goes by the clock, which sees the
            // sleep once it happened (`lock::Sleeps`).
            let mark = crate::lock::mark_sleep()
                .map_err(|e| {
                    eprintln!("nosbar: idle: lock before sleep: can't mark the sleep ({e}): held to the deadline")
                })
                .ok();
            let cy = Cycle::new(delay, mark.is_some());
            drop(std::mem::replace(&mut sleeping, mark));
            let Some(fd) = held.take() else { continue };
            match external() {
                Some(name) => after_external(fd, name, cy),
                None => lock_for_sleep(fd, cy),
            }
        } else {
            drop(sleeping.take());
            if held.is_none() {
                held = Some(inhibit(&c)?);
            }
        }
    }
    Ok(())
}

/// Part of logind's delay kept for the fallback when the lockscreen hasn't
/// covered yet: hyprlock and i3lock start well within it.
fn reserve(delay: Duration) -> Duration {
    (delay * 2 / 5).min(Duration::from_secs(2))
}

/// Part of the delay for the lock of xss-lock/hypridle; the bar's own
/// lockscreen gets as much after it, then the fallback its `reserve`.
fn handoff(delay: Duration) -> Duration {
    (delay - reserve(delay)) / 2
}

/// One sleep: logind's deadline, its whole delay, and whether the bar
/// marked it (`lock::mark_sleep`): only then does a covered session let the
/// system sleep early.
#[derive(Clone, Copy, Debug)]
struct Cycle {
    deadline: Instant,
    delay: Duration,
    marked: bool,
}

impl Cycle {
    fn new(delay: Duration, marked: bool) -> Self {
        Self { deadline: Instant::now() + delay, delay, marked }
    }
}

/// xss-lock/hypridle of this session locks before sleep too, but it may be
/// exiting, or its lock may fail or get stuck: the inhibitor stays until
/// one of our lockscreens covers this screen (`covered`). hyprlock: one of
/// ours asks the compositor right away (refused while hyprlock has the
/// session, then the fallback tries). Nothing in `handoff`: the bar locks
/// (one of its lockscreens waits for one of theirs that's still starting).
fn after_external(inhibitor: OwnedFd, name: &str, cy: Cycle) {
    let until = Instant::now() + handoff(cy.delay);
    loop {
        if crate::lock::covered_here() {
            eprintln!("nosbar: idle: lock before sleep: covered by {name}'s lock");
            return covered(inhibitor, cy, None);
        }
        if crate::session::is_wayland() && super::locker_running_here() {
            eprintln!("nosbar: idle: lock before sleep: {name} started hyprlock, asking the compositor");
            return lock_for_sleep(inhibitor, cy);
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        thread::sleep(left.min(POLL));
    }
    eprintln!("nosbar: idle: lock before sleep: {name}'s lock didn't cover this screen, locking");
    lock_for_sleep(inhibitor, cy)
}

/// A lockscreen of ours covers this session: the system may sleep now if
/// the sleep is marked (a yes from PAM then doesn't unlock). Otherwise held
/// to the deadline (`hold_covered`). `ours`, still running, is watched after.
fn covered(inhibitor: OwnedFd, cy: Cycle, ours: Option<Child>) {
    if cy.marked {
        drop(inhibitor);
        return after(ours, None);
    }
    hold_covered(inhibitor, cy, ours)
}

/// Covered, but the sleep isn't marked: a lockscreen would take a yes from
/// PAM before the sleep for an unlock, so the inhibitor stays until
/// logind's deadline, and the session is locked again if the cover goes
/// first (`ours` exited and no lockscreen of ours covers).
fn hold_covered(inhibitor: OwnedFd, cy: Cycle, mut ours: Option<Child>) {
    eprintln!("nosbar: idle: lock before sleep: covered, but the sleep isn't marked: held to the deadline");
    loop {
        if ours.as_mut().is_some_and(|c| !matches!(c.try_wait(), Ok(None))) {
            ours = None;
        }
        if ours.is_none() && !crate::lock::covered_here() {
            eprintln!("nosbar: idle: lock before sleep: the cover went before the sleep, locking again");
            return relock(inhibitor, cy);
        }
        let left = cy.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        thread::sleep(left.min(POLL));
    }
    drop(inhibitor);
    after(ours, None);
}

/// Lock with a copy of the inhibitor handed over and keep ours until the
/// lockscreen says this session is covered; hyprlock or i3lock (and a
/// notification) if it fails. Returns once the inhibitor is let go (at the
/// latest at logind's deadline). On Wayland never skipped because
/// "something is locked": a lock of another session doesn't cover this one,
/// and one of this session that is still starting isn't covering it yet (the
/// lockscreen waits for those). On X11 a lockscreen of this screen that
/// covers it is enough. An i3lock that runs isn't: ours tries too, and only
/// gets nowhere if that one really has the grabs.
fn lock_for_sleep(inhibitor: OwnedFd, cy: Cycle) {
    if !crate::session::is_wayland() && crate::lock::covered_here() {
        eprintln!("nosbar: idle: lock before sleep: already covered");
        return covered(inhibitor, cy, None);
    }
    // Pointed at this session, not at whatever the environment says now.
    let display = match crate::lock::SessionDisplay::get() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("nosbar: idle: lock before sleep: {e}");
            return fall_back(inhibitor, cy);
        }
    };
    let mut fds = [0; 2];
    // SAFETY: socketpair fills both on success; each is owned once below.
    let pair = unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0, fds.as_mut_ptr()) };
    if pair != 0 {
        eprintln!("nosbar: idle: lock before sleep: {}", std::io::Error::last_os_error());
        return fall_back(inhibitor, cy);
    }
    let (rd, wr) = unsafe { (File::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    // Signals reset like every child (util::command), then the fd handoff.
    let mut cmd = crate::services::util::command(super::self_exe());
    cmd.arg("lock")
        .env("XSS_SLEEP_LOCK_FD", SLEEP_FD.to_string())
        .env(LOCKED_FD_ENV, LOCKED_FD.to_string())
        .current_dir(crate::services::util::home())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    display.apply(&mut cmd, WAYLAND_FD);
    let mut moves = vec![(inhibitor.as_raw_fd(), SLEEP_FD), (wr.as_raw_fd(), LOCKED_FD)];
    moves.extend(display.socket_fd().map(|fd| (fd, WAYLAND_FD)));
    let spawned = spawn_with(&mut cmd, moves);
    // Only the child's copies are left: EOF once it exits or execs.
    drop(wr);
    drop(display);
    match spawned {
        Ok(child) => supervise(child, rd, inhibitor, cy),
        Err(e) => {
            eprintln!("nosbar: idle: lock before sleep: {e}");
            fall_back(inhibitor, cy);
        }
    }
}

/// Spawn `cmd` with each `(fd, target)` of `moves` (at most 4) at its
/// target in the child.
fn spawn_with(cmd: &mut Command, moves: Vec<(i32, i32)>) -> std::io::Result<Child> {
    crate::lock::hand_fds(cmd, moves);
    cmd.spawn()
}

/// hyprlock/i3lock with the rest of the delay, watched (`guard`).
fn fall_back(inhibitor: OwnedFd, cy: Cycle) {
    guard(inhibitor, cy, None, Fallback::start());
}

/// What the fallback is up to (`Fallback::look`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Look {
    /// Starting, between tries, or running without a word (hyprlock says
    /// nothing).
    Locking,
    /// i3lock closed its `XSS_SLEEP_LOCK_FD` and still runs: it has the
    /// screen.
    Locked,
    /// Exited 0: unlocked with the password.
    Unlocked,
    /// A lockscreen of ours covers this session (`Fallback::covered`): no
    /// try while it does, before the sleep; none any more after it (then
    /// also while another locker runs: a try would only fight it).
    Elsewhere,
    /// Out of tries, nothing locked.
    GaveUp,
}

type Launch = Box<dyn FnMut() -> Result<(Child, Option<File>), String> + Send>;

/// The fallback locker, started and watched by the bar: hyprlock, or i3lock
/// tried again like the lock script does, which closes the
/// `XSS_SLEEP_LOCK_FD` it gets once it has locked.
struct Fallback {
    launch: Launch,
    /// Proof that a lockscreen of ours covers this session.
    covered: fn() -> bool,
    /// Another locker of this session runs (no proof of anything).
    external: fn() -> bool,
    /// The sleep is still to come: a cover that goes, or a locker that
    /// only runs, doesn't stop the tries.
    pending: bool,
    child: Option<Child>,
    /// i3lock's readiness pipe.
    ready: Option<File>,
    /// When it was first seen closed.
    shut: Option<Instant>,
    locked: bool,
    tries: u32,
    left: u32,
    retry: Duration,
    next_try: Option<Instant>,
    over: Option<Look>,
    /// The notification went (`tend`).
    said: bool,
}

impl Fallback {
    fn start() -> Self {
        Self::new(Box::new(launch_locker), crate::lock::covered_here, super::locker_running_here, LOCKER_TRIES, LOCKER_RETRY)
    }

    fn new(launch: Launch, covered: fn() -> bool, external: fn() -> bool, tries: u32, retry: Duration) -> Self {
        let mut f = Self {
            launch,
            covered,
            external,
            pending: true,
            child: None,
            ready: None,
            shut: None,
            locked: false,
            tries,
            left: tries,
            retry,
            next_try: Some(Instant::now()),
            over: None,
            said: false,
        };
        f.look();
        f
    }

    /// One look, without blocking: the next try when it's due.
    fn look(&mut self) -> Look {
        if let Some(l) = self.over {
            return l;
        }
        if let Some(child) = &mut self.child {
            match child.try_wait() {
                Ok(None) => {
                    if !self.locked && self.ready.as_mut().is_some_and(closed) {
                        // One that exits closes it too, a moment before its
                        // exit shows.
                        self.locked = self.shut.get_or_insert_with(Instant::now).elapsed() >= POLL;
                    }
                    return if self.locked { Look::Locked } else { Look::Locking };
                }
                Ok(Some(status)) => {
                    self.child = None;
                    self.ready = None;
                    self.locked = false;
                    if status.success() {
                        self.over = Some(Look::Unlocked);
                        return Look::Unlocked;
                    }
                    self.next_try = Some(Instant::now() + self.retry);
                }
                Err(e) => {
                    eprintln!("nosbar: idle: fallback lock: {e}");
                    self.child = None;
                    self.ready = None;
                    self.locked = false;
                    self.next_try = Some(Instant::now() + self.retry);
                }
            }
        }
        if self.next_try.is_some_and(|t| Instant::now() >= t) {
            self.next_try = None;
            if (self.covered)() || (!self.pending && (self.external)()) {
                if self.pending {
                    // Looked at again: tries go on once the cover goes.
                    self.next_try = Some(Instant::now() + self.retry.max(POLL));
                } else {
                    self.over = Some(Look::Elsewhere);
                }
                return Look::Elsewhere;
            }
            if self.left == 0 {
                self.over = Some(Look::GaveUp);
                return Look::GaveUp;
            }
            self.left -= 1;
            match (self.launch)() {
                Ok((child, ready)) => {
                    self.child = Some(child);
                    self.ready = ready;
                    self.shut = None;
                }
                Err(e) => {
                    eprintln!("nosbar: idle: fallback lock: {e}");
                    self.next_try = Some(Instant::now() + self.retry);
                }
            }
        }
        Look::Locking
    }

    /// Unlocked before the sleep: lock again, the tries start over.
    fn again(&mut self) {
        self.over = None;
        self.left = self.tries;
        self.next_try = Some(Instant::now());
    }

    /// Our lockscreen covers this session after all: a try still running
    /// holds nothing (it would need the grabs that one has), so it goes.
    fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            unsafe { libc::kill(-(c.id() as i32), libc::SIGKILL) };
            let _ = c.wait();
        }
        self.ready = None;
        self.locked = false;
        self.over = Some(Look::Elsewhere);
    }
}

/// The other end of `f` is closed (EOF), without blocking.
fn closed(f: &mut File) -> bool {
    let mut p = libc::pollfd { fd: f.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    if unsafe { libc::poll(&mut p, 1, 0) } != 1 {
        return false;
    }
    let mut b = [0u8; 8];
    matches!(f.read(&mut b), Ok(0))
}

fn cloexec_pipe() -> Result<(File, File), String> {
    let mut fds = [0; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    // SAFETY: pipe2 filled both; each is owned once.
    Ok(unsafe { (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])) })
}

/// One try of the fallback, pointed at this session
/// (`lock::SessionDisplay`): hyprlock, or i3lock with a pipe as its
/// `XSS_SLEEP_LOCK_FD` (the read end comes back).
fn launch_locker() -> Result<(Child, Option<File>), String> {
    let display = crate::lock::SessionDisplay::get()?;
    let wayland = crate::session::is_wayland();
    let name = if wayland { "hyprlock" } else { "i3lock" };
    let mut cmd = crate::services::util::command(name);
    if !wayland {
        cmd.args(["-n", "-e", "-f", "-c", "171717"]);
    }
    cmd.current_dir(crate::services::util::home())
        .env_remove("XSS_SLEEP_LOCK_FD")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    display.apply(&mut cmd, WAYLAND_FD);
    let mut moves: Vec<_> = display.socket_fd().map(|fd| (fd, WAYLAND_FD)).into_iter().collect();
    let pipe = if wayland {
        None
    } else {
        let (r, w) = cloexec_pipe()?;
        cmd.env("XSS_SLEEP_LOCK_FD", SLEEP_FD.to_string());
        moves.push((w.as_raw_fd(), SLEEP_FD));
        Some((r, w))
    };
    let child = spawn_with(&mut cmd, moves).map_err(|e| format!("{name}: {e}"))?;
    // Our copy of the write end goes: EOF once i3lock closes or exits.
    Ok((child, pipe.map(|(r, _)| r)))
}

/// Nothing could lock this session.
fn notify_failed() {
    super::notify_failed(if crate::session::is_wayland() { "hyprlock" } else { "i3lock" });
}

/// One look at the fallback, acted on: before the sleep (`pending`) one
/// that was unlocked locks again; out of tries, a notification once our
/// lockscreen can't cover any more (`ours`), unless one of our lockscreens
/// covers the session by then. Not while another locker of the session
/// runs either: proof of nothing, but its grabs or its hold on the session
/// are likely what the tries ran into (said in the log).
fn tend(fb: &mut Fallback, pending: bool, ours: bool) -> Look {
    fb.pending = pending;
    let look = fb.look();
    match look {
        Look::Unlocked if pending => {
            eprintln!("nosbar: idle: lock before sleep: the fallback lock was unlocked before the sleep, locking again");
            fb.again();
        }
        Look::GaveUp if !ours && !fb.said => {
            fb.said = true;
            if crate::lock::covered_here() {
                eprintln!("nosbar: idle: lock before sleep: the fallback gave up, a lockscreen covers this session");
            } else if super::locker_running_here() {
                eprintln!("nosbar: idle: lock before sleep: the fallback gave up while another locker runs (not proved locked)");
            } else {
                eprintln!("nosbar: idle: lock before sleep: nothing could lock this session");
                notify_failed();
            }
        }
        _ => {}
    }
    look
}

/// Until logind's deadline with the fallback locking, and maybe our
/// lockscreen alongside, still asking for its grabs (`Wait::Acquiring`):
/// the inhibitor goes early only once that one covers (`L`; the fallback
/// stops then). A fallback unlocked before the sleep locks again. After the
/// deadline both are left to `after`.
fn guard(inhibitor: OwnedFd, cy: Cycle, mut ours: Option<(Child, Option<File>)>, mut fb: Fallback) {
    loop {
        let said = ours.as_mut().and_then(|(_, rd)| listen(rd.as_mut()?, Instant::now(), &mut Heard::default()));
        match said {
            Some(Wait::Covered) => {
                eprintln!("nosbar: idle: lock before sleep: the lockscreen covered after all, fallback stopped");
                fb.stop();
                return covered(inhibitor, cy, ours.map(|(c, _)| c));
            }
            // Its socket closed: it's exiting (X11 doesn't exec).
            Some(_) => {
                if let Some((_, rd)) = &mut ours {
                    *rd = None;
                }
            }
            None => {}
        }
        if let Some((c, None)) = &mut ours {
            if !matches!(c.try_wait(), Ok(None)) {
                ours = None;
            }
        }
        tend(&mut fb, true, ours.is_some());
        let left = cy.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        thread::sleep(left.min(POLL));
    }
    drop(inhibitor);
    after(ours.map(|(c, _)| c), Some(fb));
}

/// After logind's deadline (the inhibitor is gone), on a thread of its
/// own: our lockscreen until it exits, and then the fallback unless it
/// was unlocked (0 only after unlocking, or "already locked"; hyprlock also
/// picks up a lock whose client died); the fallback until it's unlocked,
/// a lockscreen of ours covers the session or another locker runs (no try
/// any more), or it gives up (a notification).
fn after(ours: Option<Child>, fb: Option<Fallback>) {
    if ours.is_none() && fb.is_none() {
        return;
    }
    let run = move || {
        let (mut ours, mut fb) = (ours, fb);
        loop {
            if let Some(c) = &mut ours {
                // Alone: blocked on it.
                let status = if fb.is_none() { Some(c.wait()) } else { c.try_wait().transpose() };
                if let Some(status) = status {
                    ours = None;
                    if !status.is_ok_and(|s| s.success()) && fb.is_none() {
                        fb = Some(Fallback::start());
                    }
                }
            }
            if let Some(f) = &mut fb {
                match tend(f, false, ours.is_some()) {
                    Look::Unlocked | Look::Elsewhere => fb = None,
                    Look::GaveUp if ours.is_none() => fb = None,
                    _ => {}
                }
            }
            if ours.is_none() {
                let Some(f) = &mut fb else { return };
                // A try running alone: blocked until it exits (its status
                // stays for `look`).
                if let Some(c) = &mut f.child {
                    let _ = c.wait();
                    continue;
                }
            }
            thread::sleep(POLL);
        }
    };
    if let Err(e) = thread::Builder::new().name("sleep-lock-wait".into()).spawn(run) {
        eprintln!("nosbar: idle: lock before sleep: no thread to wait for the unlock: {e}");
    }
}

#[derive(Debug, PartialEq)]
enum Wait {
    /// The lockscreen wrote its byte.
    Covered,
    /// The socket closed (or got something else) first.
    Closed,
    /// Silent before the fallback's share of the delay (on X11 also when
    /// asked to leave, and proved stopped before it started asking for the
    /// grabs).
    Late,
    /// X11: mapped and grabbed (`G`), but not covered by logind's deadline.
    /// Killing it would give the screen back; it keeps it.
    Grabbed,
    /// X11: asking for the grabs (`A`) when asked to leave, maybe granted
    /// already (or it can't be told whether it stopped before asking):
    /// never killed, the fallback locks alongside within its share.
    Acquiring,
}

/// What the lockscreen said on its socket so far (X11).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Heard {
    /// `A`: asking for the grabs.
    acquiring: bool,
    /// `G`: has them.
    grabbed: bool,
}

/// Read the lockscreen's socket until `until` (what's there at least once):
/// Some(Covered) on `L`, Some(Closed) on EOF or a byte that isn't its own
/// (a failed exec can leave others), None at `until`.
fn listen(rd: &mut File, until: Instant, heard: &mut Heard) -> Option<Wait> {
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let mut p = libc::pollfd { fd: rd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        let ms = left.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32;
        match unsafe { libc::poll(&mut p, 1, ms) } {
            0 if left.is_zero() => return None,
            0 => continue,
            n if n < 0 => {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Some(Wait::Closed);
            }
            _ => {}
        }
        let mut buf = [0u8; 16];
        match rd.read(&mut buf) {
            Ok(n) if n > 0 => {
                for &b in &buf[..n] {
                    match b {
                        b'L' => return Some(Wait::Covered),
                        b'A' => heard.acquiring = true,
                        b'G' => *heard = Heard { acquiring: true, grabbed: true },
                        _ => return Some(Wait::Closed),
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            _ => return Some(Wait::Closed),
        }
    }
}

/// Wait for the lockscreen to cover until `soft`. Then on X11 (`answer`)
/// one without the grabs is asked to leave (`C`): before asking for them
/// it exits, and one that said `A` is never killed, since the grabs may be
/// granted before it says `G`: Acquiring right then, so the fallback gets
/// its share alongside. One that stays silent before `A` is stopped first
/// so it can't start asking behind the last look (`stop_and_look`), and
/// Late only with proof it stopped before asking. One that said `G` is
/// waited for until `hard`. Wayland: Late at `soft` (killing it is safe
/// there).
fn wait_lockscreen(pid: i32, rd: &mut File, soft: Instant, hard: Instant, answer: Option<Duration>) -> Wait {
    let mut heard = Heard::default();
    if let Some(w) = listen(rd, soft, &mut heard) {
        return w;
    }
    let Some(answer) = answer else {
        return Wait::Late;
    };
    if !heard.grabbed {
        eprintln!("nosbar: idle: lock before sleep: no grab by the soft limit, asking it to leave");
        // A closed socket shows as EOF below.
        unsafe {
            libc::send(rd.as_raw_fd(), [crate::lock::CANCEL].as_ptr().cast(), 1, libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT)
        };
        if let Some(w) = listen(rd, (Instant::now() + answer).min(hard), &mut heard) {
            return w;
        }
        if !heard.acquiring {
            if let Some(w) = stop_and_look(pid, rd, &mut heard, (Instant::now() + answer).min(hard)) {
                return w;
            }
        }
        if !heard.grabbed {
            return Wait::Acquiring;
        }
    }
    if let Some(w) = listen(rd, hard, &mut heard) {
        return w;
    }
    Wait::Grabbed
}

/// What `waitid` told of a child sent SIGSTOP.
#[derive(Debug, PartialEq)]
enum Stop {
    Stopped,
    Exited,
    /// Not by `until` (stuck in the kernel, it stops once it's out), or not
    /// a child of ours.
    Unknown,
}

/// Wait for child `pid` to stop or exit, until `until` at most: the
/// fallback's share of the delay isn't spent on it.
fn stopped_by(pid: i32, until: Instant) -> Stop {
    loop {
        // SAFETY: a zeroed siginfo_t is valid for waitid to fill (si_pid
        // stays 0 when nothing changed, with WNOHANG); WNOWAIT leaves the
        // child to `Child::wait`.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let flags = libc::WSTOPPED | libc::WEXITED | libc::WNOWAIT | libc::WNOHANG;
        let r = unsafe { libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, flags) };
        if r != 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Stop::Unknown;
        }
        if unsafe { info.si_pid() } != 0 {
            return if info.si_code == libc::CLD_STOPPED { Stop::Stopped } else { Stop::Exited };
        }
        if Instant::now() >= until {
            return Stop::Unknown;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// Silent after a cancel: stop it, then read what it wrote before it
/// stopped. Late (left stopped for the kill) only with proof: stopped
/// (`waitid`, by `until`) and no `A`/`G` read. Otherwise it's resumed (a
/// stop still on its way is dropped too): its answer if it gave one, else
/// None (it said `A`/`G`, or whether it stopped can't be told: the fallback
/// locks alongside). It exited meanwhile: its socket says how.
fn stop_and_look(pid: i32, rd: &mut File, heard: &mut Heard, until: Instant) -> Option<Wait> {
    unsafe { libc::kill(pid, libc::SIGSTOP) };
    let stop = stopped_by(pid, until);
    let said = listen(rd, Instant::now(), heard);
    match stop {
        Stop::Exited => return Some(said.unwrap_or(Wait::Closed)),
        Stop::Stopped if !heard.acquiring && said.is_none() => return Some(Wait::Late),
        _ => {}
    }
    unsafe { libc::kill(pid, libc::SIGCONT) };
    said
}

/// The socket closed: did the child exit (Some(it succeeded)), or exec
/// hyprlock, which keeps running (None; Wayland only)? Its exit can show a
/// moment after the close.
fn exited_soon(child: &mut Child) -> Option<bool> {
    for _ in 0..30 {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status.success()),
            Ok(None) => {}
            Err(_) => return Some(false),
        }
        thread::sleep(Duration::from_millis(10));
    }
    None
}

/// What to do once the lockscreen's pipe said something (or didn't).
#[derive(Debug, PartialEq)]
enum Next {
    /// Covered: let the system sleep now.
    Release,
    /// Keep the inhibitor until the deadline; `fallback` locks first.
    Hold { fallback: bool },
    /// X11: kept running (it may have the grabs), with the fallback locking
    /// alongside until the deadline.
    Alongside,
}

fn next(wait: &Wait, exited: impl FnOnce() -> Option<bool>) -> Next {
    match wait {
        Wait::Covered => Next::Release,
        // Exited: a failure, or 0 without "covered" (it saw another locker,
        // hyprlock or an i3lock, which proves nothing): the fallback, which
        // gets nowhere if that one has the session. Still running: it
        // exec'd hyprlock, watched.
        Wait::Closed => Next::Hold { fallback: exited().is_some() },
        Wait::Late => Next::Hold { fallback: true },
        // It has the screen: if it exits with an error later, the fallback
        // locks then.
        Wait::Grabbed => Next::Hold { fallback: false },
        Wait::Acquiring => Next::Alongside,
    }
}

fn supervise(mut child: Child, mut rd: File, inhibitor: OwnedFd, cy: Cycle) {
    let start = Instant::now();
    let answer = (!crate::session::is_wayland()).then(|| ANSWER.min(reserve(cy.delay) / 4));
    let wait = wait_lockscreen(child.id() as i32, &mut rd, cy.deadline - reserve(cy.delay), cy.deadline, answer);
    let mut exited = None;
    let next = next(&wait, || {
        exited = exited_soon(&mut child);
        exited
    });
    match (&wait, &next) {
        (Wait::Covered, _) => {
            eprintln!("nosbar: idle: lock before sleep: covered in {} ms", start.elapsed().as_millis());
        }
        (Wait::Grabbed, _) => {
            eprintln!("nosbar: idle: lock before sleep: grabbed but not covered by the deadline, left running");
        }
        (Wait::Acquiring, _) => {
            eprintln!("nosbar: idle: lock before sleep: still asking for the grabs, left running with the fallback alongside");
        }
        (Wait::Late, _) => {
            // Stuck before covering (on X11 proved stopped before asking
            // for the grab): out of the fallback's way (it may hold the
            // compositor's lock).
            eprintln!("nosbar: idle: lock before sleep: not covered in time, fallback lock");
            unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
            let _ = child.wait();
        }
        (_, Next::Hold { fallback: true }) if exited == Some(true) => {
            eprintln!("nosbar: idle: lock before sleep: the lockscreen left another locker the session (not proved), fallback lock");
        }
        (_, Next::Hold { fallback: true }) => {
            eprintln!("nosbar: idle: lock before sleep: the lockscreen exited first, fallback lock");
        }
        _ => eprintln!("nosbar: idle: lock before sleep: hyprlock took over"),
    }
    match next {
        Next::Release => covered(inhibitor, cy, Some(child)),
        Next::Alongside => guard(inhibitor, cy, Some((child, Some(rd))), Fallback::start()),
        Next::Hold { fallback: true } => fall_back(inhibitor, cy),
        // Still running (grabbed, or hyprlock now): watched while the
        // inhibitor is held, so what it does before the sleep is dealt
        // with before the sleep.
        Next::Hold { fallback: false } => match watch(&mut child, cy.deadline) {
            Some(false) => {
                eprintln!("nosbar: idle: lock before sleep: the lock failed before the deadline, fallback lock");
                fall_back(inhibitor, cy);
            }
            Some(true) => {
                eprintln!("nosbar: idle: lock before sleep: unlocked before the sleep, locking again");
                relock(inhibitor, cy);
            }
            None => {
                // Still locked; it's watched until it exits.
                drop(inhibitor);
                after(Some(child), None);
            }
        },
    }
}

/// Wait for the lockscreen (or the hyprlock it became) until the deadline:
/// Some(it succeeded) if it exited by then, None if it still runs (or
/// can't be told; the wait after the deadline decides).
fn watch(child: &mut Child, deadline: Instant) -> Option<bool> {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status.success()),
            Ok(None) => {}
            Err(_) => {
                thread::sleep(deadline.saturating_duration_since(Instant::now()));
                return None;
            }
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        thread::sleep(left.min(POLL));
    }
}

/// Unlocked (the right password, typed in time) with the sleep still to
/// come: locked again before the inhibitor goes. Ours if there's time for
/// it, else the fallback.
fn relock(inhibitor: OwnedFd, cy: Cycle) {
    if cy.deadline.saturating_duration_since(Instant::now()) > reserve(cy.delay) {
        lock_for_sleep(inhibitor, cy);
    } else {
        fall_back(inhibitor, cy);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pipe() -> (File, File) {
        let mut fds = [0; 2];
        assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        unsafe { (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])) }
    }

    fn socket_pair() -> (File, File) {
        let mut fds = [0; 2];
        assert_eq!(unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0, fds.as_mut_ptr()) }, 0);
        unsafe { (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])) }
    }

    #[test]
    fn the_fallback_gets_its_share_of_the_delay() {
        assert_eq!(reserve(Duration::from_secs(5)), Duration::from_secs(2));
        assert_eq!(reserve(Duration::from_secs(3)), Duration::from_millis(1200));
        assert_eq!(reserve(Duration::from_secs(30)), Duration::from_secs(2));
        assert!(reserve(Duration::from_millis(100)) < Duration::from_millis(100));
        // xss-lock/hypridle's lock, then ours, then the fallback.
        assert_eq!(handoff(Duration::from_secs(5)), Duration::from_millis(1500));
        assert_eq!(handoff(Duration::from_secs(3)), Duration::from_millis(900));
        for d in [3, 5, 30] {
            let d = Duration::from_secs(d);
            assert!(handoff(d) * 2 + reserve(d) <= d);
        }
    }

    /// A stand-in lockscreen: `sh -c LINE` with its end of the socket on
    /// fd 3 (what it writes the bar reads; `head -c1 <&3` reads a cancel).
    fn lockscreen(line: &str) -> (Child, File) {
        let (rd, end) = socket_pair();
        let fd = end.as_raw_fd();
        let mut c = crate::services::util::command("/bin/sh");
        c.args(["-c", line]);
        unsafe {
            c.pre_exec(move || {
                if libc::dup2(fd, 3) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = c.spawn().unwrap();
        drop(end);
        (child, rd)
    }

    fn state(child: &Child) -> char {
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", child.id())).unwrap_or_default();
        stat.rsplit_once(") ").and_then(|(_, r)| r.chars().next()).unwrap_or('?')
    }

    fn done(mut child: Child) {
        unsafe { libc::kill(child.id() as i32, libc::SIGKILL) };
        let _ = child.wait();
    }

    #[test]
    fn a_lockscreen_asking_for_the_grabs_is_never_killed() {
        let ms = |n| Instant::now() + Duration::from_millis(n);
        let x11 = Some(Duration::from_millis(300));
        let wait = |c: &Child, rd: &mut File, soft, hard, answer| wait_lockscreen(c.id() as i32, rd, soft, hard, answer);
        // Grabbed before the soft limit: no cancel, covered later.
        let (c, mut rd) = lockscreen("printf G >&3; sleep 0.25; printf L >&3; sleep 5");
        assert_eq!(wait(&c, &mut rd, ms(50), ms(3000), x11), Wait::Covered);
        done(c);
        // Asking for the grabs (`A`) and then silent: never stopped or
        // killed, and Acquiring once asked to leave (the fallback goes
        // alongside), not at the deadline.
        let (c, mut rd) = lockscreen("printf A >&3; sleep 5");
        let t = Instant::now();
        assert_eq!(wait(&c, &mut rd, ms(50), ms(3000), x11), Wait::Acquiring);
        assert!(t.elapsed() >= Duration::from_millis(350) && t.elapsed() < Duration::from_millis(1500));
        assert_ne!(state(&c), 'T');
        done(c);
        // `A` while the cancel was on its way: the same.
        let (c, mut rd) = lockscreen("sleep 0.15; printf A >&3; sleep 5");
        assert_eq!(wait(&c, &mut rd, ms(50), ms(3000), x11), Wait::Acquiring);
        assert_ne!(state(&c), 'T');
        done(c);
        // It got the grabs as the cancel came: `G`, kept.
        let (c, mut rd) = lockscreen("head -c1 <&3 >/dev/null; printf G >&3; sleep 5");
        assert_eq!(wait(&c, &mut rd, ms(50), ms(600), x11), Wait::Grabbed);
        done(c);
        // Before the grabs it leaves on the cancel.
        let (c, mut rd) = lockscreen("head -c1 <&3 >/dev/null; exit 1");
        assert_eq!(wait(&c, &mut rd, ms(50), ms(3000), x11), Wait::Closed);
        done(c);
        // Silent before asking: stopped, so it can't start asking behind
        // the last look, then Late (the caller kills it). It would have said
        // `A` later.
        let (c, mut rd) = lockscreen("sleep 4; printf A >&3; sleep 5");
        let t = Instant::now();
        assert_eq!(wait(&c, &mut rd, ms(50), ms(3000), x11), Wait::Late);
        assert!(t.elapsed() < Duration::from_millis(2500));
        assert_eq!(state(&c), 'T');
        done(c);
        // Wayland: Late at the soft limit, nothing asked or stopped.
        let (c, mut rd) = lockscreen("sleep 5");
        assert_eq!(wait(&c, &mut rd, ms(50), ms(3000), None), Wait::Late);
        assert_ne!(state(&c), 'T');
        done(c);
    }

    #[test]
    fn a_lock_that_ends_while_held_is_seen_before_the_deadline() {
        let sh = |line: &str| crate::services::util::command("/bin/sh").args(["-c", line]).spawn().unwrap();
        // Fails 100 ms in: seen then (the fallback locks), not at the deadline.
        let t = Instant::now();
        let mut child = sh("sleep 0.1; exit 3");
        assert_eq!(watch(&mut child, t + Duration::from_millis(2000)), Some(false));
        assert!(t.elapsed() < Duration::from_millis(1000));
        // Unlocked (0) with the sleep still to come: seen too (it's locked
        // again).
        let mut child = sh("sleep 0.1; exit 0");
        assert_eq!(watch(&mut child, Instant::now() + Duration::from_millis(2000)), Some(true));
        // Still running at the deadline: left to the wait after it.
        let mut child = sh("sleep 5");
        let t = Instant::now();
        assert_eq!(watch(&mut child, t + Duration::from_millis(200)), None);
        assert!(t.elapsed() >= Duration::from_millis(200) && t.elapsed() < Duration::from_secs(2));
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn only_a_covered_session_lets_the_system_sleep_early() {
        assert_eq!(next(&Wait::Covered, || unreachable!()), Next::Release);
        // It saw another locker (exit 0, no byte): proof of nothing, the
        // fallback tries too.
        assert_eq!(next(&Wait::Closed, || Some(true)), Next::Hold { fallback: true });
        // Failed, or exec'd hyprlock (still running: watched).
        assert_eq!(next(&Wait::Closed, || Some(false)), Next::Hold { fallback: true });
        assert_eq!(next(&Wait::Closed, || None), Next::Hold { fallback: false });
        // Stuck before asking for the grabs: the fallback with the reserve.
        assert_eq!(next(&Wait::Late, || unreachable!()), Next::Hold { fallback: true });
        // Grabbed (X11) but slow to cover: not killed, no second locker.
        assert_eq!(next(&Wait::Grabbed, || unreachable!()), Next::Hold { fallback: false });
        // Asking for the grabs: not killed, the fallback alongside.
        assert_eq!(next(&Wait::Acquiring, || unreachable!()), Next::Alongside);
    }

    #[test]
    fn only_the_lockscreens_bytes_count() {
        use std::io::Write;
        let soon = || Instant::now() + Duration::from_secs(2);
        let mut h = Heard::default();
        let (mut rd, mut wr) = pipe();
        wr.write_all(b"L").unwrap();
        assert_eq!(listen(&mut rd, soon(), &mut h), Some(Wait::Covered));
        let (mut rd, mut wr) = pipe();
        wr.write_all(b"AGL").unwrap();
        let mut h = Heard::default();
        assert_eq!(listen(&mut rd, soon(), &mut h), Some(Wait::Covered));
        assert_eq!(h, Heard { acquiring: true, grabbed: true });
        // A failed exec's report (errno + "NOEX"), or a plain close.
        let (mut rd, mut wr) = pipe();
        wr.write_all(&[0, 0, 0, 2, b'N', b'O', b'E', b'X']).unwrap();
        assert_eq!(listen(&mut rd, soon(), &mut Heard::default()), Some(Wait::Closed));
        let (mut rd, wr) = pipe();
        drop(wr);
        assert_eq!(listen(&mut rd, soon(), &mut Heard::default()), Some(Wait::Closed));
        // Nothing by `until`; what's there is read even when `until` passed.
        let (mut rd, mut wr) = pipe();
        let t = Instant::now();
        assert_eq!(listen(&mut rd, t + Duration::from_millis(50), &mut Heard::default()), None);
        assert!(t.elapsed() >= Duration::from_millis(50) && t.elapsed() < Duration::from_millis(400));
        wr.write_all(b"A").unwrap();
        let mut h = Heard::default();
        assert_eq!(listen(&mut rd, Instant::now(), &mut h), None);
        assert!(h.acquiring && !h.grabbed);
    }

    #[test]
    fn no_kill_without_proof_it_stopped_before_asking() {
        // Not our child (a grandchild): `waitid` can't tell whether it
        // stopped. Resumed, nothing to go by: None (the caller keeps it and
        // the fallback locks alongside), never Late.
        let (mut c, mut rd) = lockscreen("sleep 30 & echo $! >&3; wait");
        let mut buf = String::new();
        let mut b = [0u8; 1];
        while rd.read(&mut b).is_ok_and(|n| n == 1) && b[0] != b'\n' {
            buf.push(b[0] as char);
        }
        let grandchild: i32 = buf.trim().parse().unwrap();
        let (_other_end, mut quiet) = socket_pair();
        let mut heard = Heard::default();
        let soon = || Instant::now() + Duration::from_millis(300);
        assert_eq!(stop_and_look(grandchild, &mut quiet, &mut heard, soon()), None);
        let st = std::fs::read_to_string(format!("/proc/{grandchild}/stat")).unwrap();
        assert_ne!(st.rsplit_once(") ").unwrap().1.chars().next(), Some('T'));
        // Our child, stopped, but it said `A` before it stopped: resumed.
        let (c2, mut rd2) = lockscreen("printf A >&3; sleep 5");
        thread::sleep(Duration::from_millis(150));
        let mut heard = Heard::default();
        assert_eq!(stop_and_look(c2.id() as i32, &mut rd2, &mut heard, soon()), None);
        assert!(heard.acquiring);
        assert_ne!(state(&c2), 'T');
        done(c2);
        unsafe { libc::kill(grandchild, libc::SIGKILL) };
        let _ = c.kill();
        let _ = c.wait();
    }

    /// A stand-in fallback: try N runs `lines[N]` (the last one again
    /// after that), with a readiness pipe on fd 3 like i3lock's.
    fn fake_fallback(lines: &'static [&'static str], covered: fn() -> bool, tries: u32) -> (Fallback, std::sync::Arc<std::sync::atomic::AtomicU32>) {
        let n = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let count = n.clone();
        let launch: Launch = Box::new(move || {
            let i = count.fetch_add(1, Ordering::SeqCst) as usize;
            let line = lines[i.min(lines.len() - 1)];
            let (r, w) = cloexec_pipe()?;
            let mut cmd = crate::services::util::command("/bin/sh");
            cmd.args(["-c", line]).process_group(0);
            let child = spawn_with(&mut cmd, vec![(w.as_raw_fd(), 3)]).map_err(|e| e.to_string())?;
            Ok((child, Some(r)))
        });
        (Fallback::new(launch, covered, nobody, tries, Duration::from_millis(30)), n)
    }

    fn nobody() -> bool {
        false
    }

    fn settle(fb: &mut Fallback, until: impl Fn(Look) -> bool) -> Look {
        let t = Instant::now();
        loop {
            let l = fb.look();
            if until(l) || t.elapsed() > Duration::from_secs(5) {
                return l;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn the_fallback_is_watched_until_it_locks() {
        fn somebody() -> bool {
            true
        }
        // Fails twice (can't grab), then locks: says so by closing fd 3.
        let (mut fb, n) = fake_fallback(&["exit 1", "exit 1", "exec 3>&-; sleep 5"], nobody, 20);
        assert_eq!(settle(&mut fb, |l| l == Look::Locked), Look::Locked);
        assert_eq!(n.load(Ordering::SeqCst), 3);
        fb.stop();
        assert_eq!(fb.look(), Look::Elsewhere);
        // Running without a word yet: still locking, not locked.
        let (mut fb, _) = fake_fallback(&["sleep 5"], nobody, 20);
        thread::sleep(Duration::from_millis(100));
        assert_eq!(fb.look(), Look::Locking);
        fb.stop();
        // Unlocked (0): said once, and it locks again when asked to.
        let (mut fb, n) = fake_fallback(&["exit 0", "exec 3>&-; sleep 5"], nobody, 20);
        assert_eq!(settle(&mut fb, |l| l != Look::Locking), Look::Unlocked);
        assert_eq!(fb.look(), Look::Unlocked);
        fb.again();
        assert_eq!(settle(&mut fb, |l| l == Look::Locked), Look::Locked);
        assert_eq!(n.load(Ordering::SeqCst), 2);
        fb.stop();
        // Out of tries.
        let (mut fb, n) = fake_fallback(&["exit 1"], nobody, 3);
        assert_eq!(settle(&mut fb, |l| l != Look::Locking), Look::GaveUp);
        assert_eq!(n.load(Ordering::SeqCst), 3);
        // A lockscreen of ours covers the session: no try at all.
        let (mut fb, n) = fake_fallback(&["exit 1"], somebody, 3);
        thread::sleep(Duration::from_millis(80));
        assert_eq!(fb.look(), Look::Elsewhere);
        assert_eq!(n.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn the_fallback_locks_once_the_cover_goes_before_the_sleep() {
        static COVERED: AtomicBool = AtomicBool::new(true);
        static OTHER: AtomicBool = AtomicBool::new(false);
        fn covered() -> bool {
            COVERED.load(Ordering::SeqCst)
        }
        fn other() -> bool {
            OTHER.load(Ordering::SeqCst)
        }
        let n = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let count = n.clone();
        let launch: Launch = Box::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
            let (r, w) = cloexec_pipe()?;
            let mut cmd = crate::services::util::command("/bin/sh");
            cmd.args(["-c", "exec 3>&-; sleep 5"]).process_group(0);
            let child = spawn_with(&mut cmd, vec![(w.as_raw_fd(), 3)]).map_err(|e| e.to_string())?;
            Ok((child, Some(r)))
        });
        // Covered when the sleep comes: no try, but not for good.
        let mut fb = Fallback::new(launch, covered, other, 20, Duration::from_millis(30));
        for _ in 0..12 {
            assert_ne!(fb.look(), Look::GaveUp);
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(n.load(Ordering::SeqCst), 0);
        assert_eq!(fb.over, None);
        // Unlocked before the sleep: it locks.
        COVERED.store(false, Ordering::SeqCst);
        assert_eq!(settle(&mut fb, |l| l == Look::Locked), Look::Locked);
        assert_eq!(n.load(Ordering::SeqCst), 1);
        fb.stop();
        // Before the sleep a locker that only runs stops no try; after it,
        // the tries stop for good (it would only fight it).
        OTHER.store(true, Ordering::SeqCst);
        let mut fb = Fallback::new(Box::new(|| Err("no locker".into())), covered, other, 20, Duration::from_millis(30));
        assert_eq!(fb.left, 19);
        assert_eq!(fb.look(), Look::Locking);
        fb.pending = false;
        assert_eq!(settle(&mut fb, |l| l != Look::Locking), Look::Elsewhere);
        OTHER.store(false, Ordering::SeqCst);
        assert_eq!(fb.look(), Look::Elsewhere);
    }

    #[test]
    fn waiting_for_a_stop_never_outlasts_its_bound() {
        let ms = |n| Instant::now() + Duration::from_millis(n);
        // A child that never stops (as one stuck in the kernel): Unknown by
        // the bound, not blocked in waitid.
        let c = crate::services::util::command("/bin/sh").args(["-c", "sleep 5"]).spawn().unwrap();
        let t = Instant::now();
        assert_eq!(stopped_by(c.id() as i32, ms(120)), Stop::Unknown);
        assert!(t.elapsed() >= Duration::from_millis(120) && t.elapsed() < Duration::from_millis(600));
        // Stopped: told at once, and left for `Child::wait`.
        unsafe { libc::kill(c.id() as i32, libc::SIGSTOP) };
        let t = Instant::now();
        assert_eq!(stopped_by(c.id() as i32, ms(2000)), Stop::Stopped);
        assert!(t.elapsed() < Duration::from_millis(1000));
        unsafe { libc::kill(c.id() as i32, libc::SIGCONT) };
        done(c);
        // Not a child of ours: Unknown, without waiting.
        let t = Instant::now();
        assert_eq!(stopped_by(1, ms(2000)), Stop::Unknown);
        assert!(t.elapsed() < Duration::from_millis(100));
    }
}
