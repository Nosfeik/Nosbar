//! Every process the recorder's renderer starts. None of them outlives this
//! one: whatever way it goes, a crash or SIGKILL too, the kernel ends them.

use std::ffi::OsStr;
use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::services::util;

/// `util::command`, for a process that dies with this one. Run it here with
/// `output` or `status`, or start it with `spawn`.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut cmd = util::command(program);
    let us = std::process::id() as i32;
    // SAFETY: between fork and exec; prctl and getppid are async-signal-safe
    // and touch no Rust state.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                return Err(io::Error::last_os_error());
            }
            // Gone before it was asked for: there will be no signal.
            if libc::getppid() == us { Ok(()) } else { Err(io::Error::from_raw_os_error(libc::ESRCH)) }
        });
    }
    cmd
}

type Order = (Command, Sender<io::Result<Child>>);

/// Start it and go on. The signal comes when the THREAD that started it
/// ends, so one that is always there starts them all: who asks can come and
/// go, and hand what it got to another.
pub fn spawn(mut cmd: Command) -> io::Result<Child> {
    static KEEPER: OnceLock<Option<Sender<Order>>> = OnceLock::new();
    let keeper = KEEPER.get_or_init(|| {
        let (tx, rx) = channel::<Order>();
        let work = move || {
            for (mut cmd, back) in rx {
                if let Err(gone) = back.send(cmd.spawn()) {
                    // Nobody waits for it any more.
                    if let Ok(mut c) = gone.0 {
                        end(&mut c);
                    }
                }
            }
        };
        std::thread::Builder::new().name("rec-children".into()).spawn(work).ok().map(|_| tx)
    });
    let Some(keeper) = keeper else { return cmd.spawn() };
    let (tx, rx) = channel();
    keeper.send((cmd, tx)).map_err(|_| io::Error::other("no thread to start it"))?;
    rx.recv().map_err(|_| io::Error::other("it was not started"))?
}

/// Kill it and take it away.
pub fn end(c: &mut Child) {
    let _ = c.kill();
    let _ = c.wait();
}

/// Wait for it to end, or end it: when `stop` is set or after `most`.
pub fn wait(c: &mut Child, stop: &AtomicBool, most: Option<Duration>) -> io::Result<ExitStatus> {
    let since = Instant::now();
    loop {
        if let Some(s) = c.try_wait()? {
            return Ok(s);
        }
        if stop.load(Ordering::Relaxed) || most.is_some_and(|m| since.elapsed() > m) {
            let _ = c.kill();
            return c.wait();
        }
        std::thread::sleep(Duration::from_millis(8));
    }
}

/// The process a file is named after is not there any more.
pub fn gone(pid: &str) -> bool {
    !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()) && !std::path::Path::new("/proc").join(pid).exists()
}

#[cfg(test)]
mod tests {
    #[test]
    fn everything_is_started_from_here() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file!()).parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let mut seen = 0;
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".rs") || name == "child.rs" || name == "tests.rs" {
                continue;
            }
            seen += 1;
            let text = std::fs::read_to_string(e.path()).unwrap();
            // `.spawn()` without a closure is a process; `util::command` would
            // outlive us, and `util` has a test for what goes around it.
            for no in ["util::command(", ".spawn()"] {
                assert!(!text.contains(no), "{name}: {no} instead of child::command and child::spawn");
            }
        }
        assert!(seen > 10, "{}", dir.display());
    }
}
