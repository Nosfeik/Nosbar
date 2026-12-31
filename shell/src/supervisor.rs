//! `nosbar session`: start the bar and keep it up where no GNOME Shell does
//! it. What `puente.js` is on GNOME, as a small process of the same binary
//! that the session's config starts and that ends with its compositor.
//!
//! * The bar dies: it starts again, a little later each time (`WAITS`). A
//!   run of `STABLE` puts the count back to the start.
//! * It keeps dying: no more tries, and the compositor says so on the
//!   screen. The next command for it (a shortcut, a terminal) tries again.
//! * It stops answering: killed, and started again. It is only watched while
//!   somebody waits for it: a command for its windows writes `ASKED` in the
//!   pipe they share, and the UI thread `ALIVE` once it has seen to it.
//!   Nothing runs at rest.
//!
//! `nosbar session restart` starts the installed binary (an update), and
//! `nosbar session stop` ends both.

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, ExitCode, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Until the next try, by the ones before it.
const WAITS: [Duration; 6] = [
    Duration::from_millis(100),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(10),
];
const STABLE: Duration = Duration::from_secs(60);
/// How long the UI thread can take with what it was asked.
const ANSWERS: Duration = Duration::from_millis(4500);
/// From SIGTERM to SIGKILL: the bar puts back what it changed before leaving.
const LEAVES: Duration = Duration::from_secs(3);

/// The bar's end of the pipe, in the environment.
const FD: &str = "NOSBAR_SESSION_FD";
const ASKED: u8 = b'c';
const ALIVE: u8 = b'v';

// ---------------------------------------------------------------- the bar's side

static PIPE: Mutex<Option<UnixStream>> = Mutex::new(None);

fn pipe() -> std::sync::MutexGuard<'static, Option<UnixStream>> {
    PIPE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Take the pipe if a supervisor started this process. In `main`, before any
/// thread: its children get neither the variable nor the descriptor.
pub fn adopt() {
    let Some(fd) = std::env::var(FD).ok().and_then(|v| v.parse::<RawFd>().ok()) else { return };
    std::env::remove_var(FD);
    // SAFETY: the supervisor left this descriptor open for us and nobody
    // else knows it; one that is not open fails here.
    let stream = unsafe {
        if libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) < 0 {
            return;
        }
        UnixStream::from_raw_fd(fd)
    };
    let _ = stream.set_nonblocking(true);
    *pipe() = Some(stream);
}

pub fn supervised() -> bool {
    pipe().is_some()
}

fn tell(what: u8) {
    if let Some(p) = pipe().as_mut() {
        let _ = p.write(&[what]);
    }
}

/// Somebody waits for the UI thread. Before asking it, which may be what
/// hangs; `answers` once it is asked.
pub fn asked() {
    tell(ASKED);
}

/// It has to say it is there, after what it was asked.
pub fn answers() {
    if supervised() {
        crate::bus::alive();
    }
}

/// The bar is about to come up: it shows itself, as GNOME's extension asks it
/// to, and says when it is there.
pub fn up() {
    if !supervised() {
        return;
    }
    let _ = std::thread::Builder::new().name("session".into()).spawn(|| {
        if let Err(e) = crate::ipc::dispatch(&["bar", "default", "left"].map(String::from)) {
            eprintln!("nosbar: session: {e}");
        }
    });
}

/// The UI thread goes round (the method `vivo`).
pub fn beat() {
    tell(ALIVE);
}

// ---------------------------------------------------------------- one per session

/// Locked while a supervisor runs, with its pid inside.
fn lock_path() -> PathBuf {
    crate::ipc::socket_path().with_file_name("nosbar-session.pid")
}

fn try_lock(f: &File) -> bool {
    // SAFETY: a valid descriptor for the length of the call.
    unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 }
}

fn claim() -> Result<File, String> {
    let path = lock_path();
    let e = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut f = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path).map_err(e)?;
    if !try_lock(&f) {
        return Err("a session is already running".into());
    }
    f.set_len(0).map_err(e)?;
    write!(f, "{}", std::process::id()).map_err(e)?;
    Ok(f)
}

/// The pid of the supervisor of this session, if there is one.
fn running() -> Option<i32> {
    let mut f = File::open(lock_path()).ok()?;
    if try_lock(&f) {
        return None;
    }
    let mut pid = String::new();
    f.read_to_string(&mut pid).ok()?;
    pid.trim().parse().ok().filter(|p| *p > 1)
}

fn signal(sig: i32) -> bool {
    // SAFETY: plain syscall; the pid holds the lock, so it is ours.
    running().is_some_and(|pid| unsafe { libc::kill(pid, sig) } == 0)
}

/// Somebody wants the bar and it is not there: no more waiting for the next
/// try. False: no supervisor to tell.
pub fn wanted() -> bool {
    signal(libc::SIGUSR1)
}

// ---------------------------------------------------------------- the supervisor

pub fn main(args: &[String]) -> ExitCode {
    let done = match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] => run(),
        ["restart"] if signal(libc::SIGUSR2) => Ok(()),
        ["stop"] if signal(libc::SIGTERM) => Ok(()),
        ["restart" | "stop"] => Err("session: none running".into()),
        _ => Err("usage: nosbar session [restart|stop]".into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nosbar: {e}");
            ExitCode::FAILURE
        }
    }
}

/// How the tries go: what to do when a run ends.
#[derive(Default)]
struct Tries(usize);

impl Tries {
    /// The wait after a run that lasted this long. None: no more.
    fn next(&mut self, lasted: Duration) -> Option<Duration> {
        if lasted >= STABLE {
            self.0 = 0;
        }
        let wait = WAITS.get(self.0).copied();
        self.0 = if wait.is_some() { self.0 + 1 } else { 0 };
        wait
    }
}

/// What the supervisor knows of the bar by what comes from the pipe.
#[derive(Default)]
struct Pulse {
    /// It answered once: before that it is starting, which can take long.
    up: bool,
    due: Option<Instant>,
}

impl Pulse {
    fn hear(&mut self, bytes: &[u8], now: Instant) {
        for b in bytes {
            match *b {
                ASKED if self.up => {
                    self.due.get_or_insert(now + ANSWERS);
                }
                ALIVE => {
                    self.up = true;
                    self.due = None;
                }
                _ => {}
            }
        }
    }
}

struct Bar {
    child: Child,
    pipe: UnixStream,
    since: Instant,
    pulse: Pulse,
}

impl Bar {
    fn start(program: &PathBuf) -> std::io::Result<Self> {
        let (pipe, theirs) = UnixStream::pair()?;
        pipe.set_nonblocking(true)?;
        let fd = theirs.as_raw_fd();
        let mut c = crate::services::util::command(program);
        c.env(FD, fd.to_string()).stdin(Stdio::null());
        // SAFETY: only async-signal-safe calls between fork and exec.
        unsafe {
            c.pre_exec(move || {
                // Ours ends, however it ends, and the bar goes too.
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = c.spawn()?;
        Ok(Self { child, pipe, since: Instant::now(), pulse: Pulse::default() })
    }

    /// Everything in the pipe. Its end only says the bar closed it: that it
    /// died comes with SIGCHLD.
    fn listen(&mut self) {
        let mut buf = [0; 64];
        while let Ok(n @ 1..) = self.pipe.read(&mut buf) {
            self.pulse.hear(&buf[..n], Instant::now());
        }
    }

    fn kill(&mut self, sig: i32) {
        // SAFETY: our own child, not waited for yet.
        unsafe { libc::kill(self.child.id() as i32, sig) };
    }

    /// Ask it to leave, and wait for it.
    fn end(mut self) {
        self.kill(libc::SIGTERM);
        let until = Instant::now() + LEAVES;
        while Instant::now() < until {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The compositor still takes connections. Without a Wayland session there
/// is nothing to look at: it is there.
fn compositor() -> bool {
    let Some(name) = std::env::var_os("WAYLAND_DISPLAY").filter(|v| !v.is_empty()) else { return true };
    let path = match PathBuf::from(&name) {
        p if p.is_absolute() => p,
        p => PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default()).join(p),
    };
    UnixStream::connect(path).is_ok()
}

/// The signals that say something to a supervisor, to be read from a
/// descriptor.
fn signals() -> Result<File, String> {
    // SAFETY: `set` is initialised by sigemptyset; signalfd returns a new
    // descriptor or -1.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for s in [libc::SIGCHLD, libc::SIGTERM, libc::SIGINT, libc::SIGHUP, libc::SIGUSR1, libc::SIGUSR2] {
            libc::sigaddset(&mut set, s);
        }
        if libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) != 0 {
            return Err("session: signals".into());
        }
        match libc::signalfd(-1, &set, libc::SFD_CLOEXEC | libc::SFD_NONBLOCK) {
            fd if fd < 0 => Err(std::io::Error::last_os_error().to_string()),
            fd => Ok(File::from_raw_fd(fd)),
        }
    }
}

/// The numbers of the signals that came.
fn came(f: &mut File) -> Vec<i32> {
    const SIZE: usize = std::mem::size_of::<libc::signalfd_siginfo>();
    let mut out = Vec::new();
    let mut one = [0u8; SIZE];
    while matches!(f.read(&mut one), Ok(SIZE)) {
        // `ssi_signo` is the first field.
        out.push(u32::from_ne_bytes([one[0], one[1], one[2], one[3]]) as i32);
    }
    out
}

/// Wait for a signal, the pipe or `until`.
fn wait(signals: &File, pipe: Option<&UnixStream>, until: Option<Instant>) {
    let input = |fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
    let mut fds = [input(signals.as_raw_fd()), input(pipe.map_or(-1, |p| p.as_raw_fd()))];
    let ms = until.map_or(-1, |t| t.saturating_duration_since(Instant::now()).as_millis() as i32 + 1);
    // SAFETY: both descriptors are open for the length of the call; -1 is skipped.
    unsafe { libc::poll(fds.as_mut_ptr(), 2, ms) };
    if fds[1].revents & libc::POLLHUP != 0 {
        // The bar closed it and SIGCHLD is on its way: not in a spin.
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn run() -> Result<(), String> {
    let _claim = claim()?;
    if UnixStream::connect(crate::ipc::socket_path()).is_ok() {
        return Err("session: a bar is already running without one".into());
    }
    // `pkill -x nosbar` restarts the bar, not this.
    // SAFETY: a NUL terminated name.
    unsafe { libc::prctl(libc::PR_SET_NAME, c"nosbar-session".as_ptr() as libc::c_ulong, 0, 0, 0) };
    // By path, and once: after an update it is another file.
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut signals = signals()?;
    let mut tries = Tries::default();
    let mut bar: Option<Bar> = None;
    // When the next one starts. None with no bar: only if it is asked for.
    let mut next = Some(Instant::now());
    loop {
        if bar.is_none() && next.is_some_and(|t| t <= Instant::now()) {
            if !compositor() {
                return Ok(());
            }
            next = None;
            match Bar::start(&program) {
                Ok(b) => bar = Some(b),
                Err(e) => {
                    eprintln!("nosbar: session: {}: {e}", program.display());
                    next = after(&mut tries, Duration::ZERO);
                }
            }
        }
        let due = bar.as_ref().map_or(next, |b| b.pulse.due);
        wait(&signals, bar.as_ref().map(|b| &b.pipe), due);
        if let Some(b) = &mut bar {
            b.listen();
            if b.pulse.due.is_some_and(|t| t <= Instant::now()) {
                eprintln!("nosbar: session: the bar does not answer, starting it again");
                b.pulse.due = None;
                b.kill(libc::SIGKILL);
            }
        }
        for sig in came(&mut signals) {
            match sig {
                libc::SIGTERM | libc::SIGINT | libc::SIGHUP => {
                    if let Some(b) = bar.take() {
                        b.end();
                    }
                    return Ok(());
                }
                // Another binary, or a new start: not one of the tries.
                libc::SIGUSR2 => {
                    if let Some(b) = bar.take() {
                        b.end();
                    }
                    tries = Tries::default();
                    next = Some(Instant::now());
                }
                libc::SIGUSR1 if bar.is_none() => {
                    tries = Tries::default();
                    next = Some(Instant::now());
                }
                _ => {}
            }
        }
        // SIGCHLD or not, one of them stands for several.
        let ended = bar.as_mut().and_then(|b| b.child.try_wait().ok().flatten());
        if let (Some(status), Some(b)) = (ended, &bar) {
            let lasted = b.since.elapsed();
            bar = None;
            if !compositor() {
                return Ok(());
            }
            eprintln!("nosbar: session: the bar ended ({status}) after {} s", lasted.as_secs());
            next = after(&mut tries, lasted);
        }
    }
}

/// When the next try is, and the word on the screen if there is none.
fn after(tries: &mut Tries, lasted: Duration) -> Option<Instant> {
    let wait = tries.next(lasted);
    if wait.is_none() {
        eprintln!("nosbar: session: it keeps ending, no more tries until it is asked for");
        if crate::session::is_hyprland() {
            crate::settings::install(crate::settings::load());
            let text = crate::settings::tr("La barra se cerró varias veces", "The bar quit several times");
            if let Err(e) = crate::services::hyprland_notice(&format!("nosbar: {text}")) {
                eprintln!("nosbar: session: {e}");
            }
        }
    }
    wait.map(|w| Instant::now() + w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_gives_up_on_a_bar_that_dies_at_the_start() {
        let mut t = Tries::default();
        let short = Duration::from_secs(2);
        assert_eq!((0..WAITS.len()).filter_map(|_| t.next(short)).collect::<Vec<_>>(), WAITS);
        assert_eq!(t.next(short), None, "no loop");
        // Asked for again: as new.
        assert_eq!(t.next(short), Some(WAITS[0]));
    }

    #[test]
    fn a_long_run_forgives_the_ones_before() {
        let mut t = Tries::default();
        for _ in 0..4 {
            t.next(Duration::ZERO);
        }
        assert_eq!(t.next(STABLE), Some(WAITS[0]));
    }

    #[test]
    fn it_only_waits_for_what_was_asked() {
        let now = Instant::now();
        let mut p = Pulse::default();
        p.hear(&[ASKED], now);
        assert!(p.due.is_none(), "it is still starting");
        p.hear(&[ALIVE], now);
        assert!(p.up && p.due.is_none());
        p.hear(&[ASKED], now);
        // A second one doesn't give it more time.
        p.hear(&[ASKED], now + Duration::from_secs(3));
        assert_eq!(p.due, Some(now + ANSWERS));
        p.hear(&[ALIVE], now + Duration::from_secs(4));
        assert!(p.due.is_none());
    }
}
