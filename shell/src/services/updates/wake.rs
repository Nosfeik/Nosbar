//! What the updates thread sleeps on, all in one poll: a time, somebody
//! asking, the lock of the package manager going away and, while there is no
//! network, the routes.

use std::mem::{size_of, zeroed};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use super::Ask;
use crate::services::sys::wake::{drain, route_events};

#[derive(Debug, PartialEq, Eq)]
pub enum Woke {
    Time,
    Asked(Vec<Ask>),
    Unlocked,
    Route,
}

pub struct Wake {
    timer: OwnedFd,
    /// The folder of the lock (or of what is replaced when packages changed),
    /// and its name there. Without it, only what
    /// `every` says.
    lock: Option<(OwnedFd, Vec<u8>)>,
    route: Option<OwnedFd>,
}

static ASKED: Mutex<Vec<Ask>> = Mutex::new(Vec::new());
static BELL: OnceLock<OwnedFd> = OnceLock::new();

fn own(fd: i32) -> Option<OwnedFd> {
    // SAFETY: a descriptor just made, or -1.
    (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) })
}

/// From any thread.
pub fn ask(what: Ask) {
    let Some(bell) = BELL.get() else { return };
    let mut all = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    if !all.contains(&what) {
        all.push(what);
    }
    let one = 1u64;
    // SAFETY: eight bytes to an eventfd of ours.
    unsafe { libc::write(bell.as_raw_fd(), (&raw const one).cast(), 8) };
}

/// Seconds since the machine started, asleep or not.
pub fn now() -> i64 {
    // SAFETY: a plain syscall on a value of ours.
    unsafe {
        let mut t: libc::timespec = zeroed();
        libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut t);
        t.tv_sec
    }
}

fn watch(lock: &Path) -> Option<(OwnedFd, Vec<u8>)> {
    let folder = std::ffi::CString::new(lock.parent()?.as_os_str().as_bytes()).ok()?;
    // SAFETY: plain syscalls with a string that ends.
    let fd = own(unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) })?;
    let added = unsafe { libc::inotify_add_watch(fd.as_raw_fd(), folder.as_ptr(), libc::IN_DELETE | libc::IN_MOVED_TO | libc::IN_ONLYDIR) };
    (added >= 0).then(|| (fd, lock.file_name().unwrap_or_default().as_bytes().to_vec()))
}

/// Some event of an inotify buffer is about `name`.
fn about(mut events: &[u8], name: &[u8]) -> bool {
    const HEAD: usize = size_of::<libc::inotify_event>();
    while events.len() >= HEAD {
        // SAFETY: the kernel writes whole events; read without alignment.
        let len = unsafe { events.as_ptr().cast::<libc::inotify_event>().read_unaligned() }.len as usize;
        let end = (HEAD + len).min(events.len());
        if events[HEAD..end].split(|b| *b == 0).next() == Some(name) {
            return true;
        }
        events = &events[end..];
    }
    false
}

impl Wake {
    pub fn new(lock: Option<&Path>) -> Option<Self> {
        // SAFETY: plain syscalls.
        let bell = own(unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) })?;
        // It also goes off for what passed while the laptop slept.
        let timer = own(unsafe { libc::timerfd_create(libc::CLOCK_BOOTTIME, libc::TFD_CLOEXEC | libc::TFD_NONBLOCK) })?;
        let _ = BELL.set(bell);
        Some(Self { timer, lock: lock.and_then(watch), route: None })
    }

    /// It is waiting for a network.
    pub fn routes(&self) -> bool {
        self.route.is_some()
    }
    pub fn watch_routes(&mut self, on: bool) {
        if on != self.routes() {
            self.route = if on { route_events() } else { None };
        }
    }

    /// Until something happens or it is `due` (`now`).
    pub fn wait(&self, due: Option<i64>) -> Woke {
        if due.is_some_and(|d| d <= now()) {
            return Woke::Time;
        }
        // SAFETY: descriptors of ours and values that outlive the calls.
        let mut at: libc::itimerspec = unsafe { zeroed() };
        at.it_value.tv_sec = due.unwrap_or(0);
        unsafe { libc::timerfd_settime(self.timer.as_raw_fd(), libc::TFD_TIMER_ABSTIME, &at, std::ptr::null_mut()) };
        let fd = |fd: Option<&OwnedFd>| libc::pollfd { fd: fd.map_or(-1, |f| f.as_raw_fd()), events: libc::POLLIN, revents: 0 };
        let mut fds = [fd(BELL.get()), fd(self.lock.as_ref().map(|l| &l.0)), fd(self.route.as_ref()), fd(Some(&self.timer))];
        loop {
            let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) };
            if n < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                std::thread::sleep(std::time::Duration::from_secs(5));
            }
            for (i, f) in fds.iter_mut().enumerate() {
                if n <= 0 || f.revents == 0 {
                    continue;
                }
                // A broken one would wake the poll for good.
                if f.revents & libc::POLLIN == 0 {
                    f.fd = -1;
                    continue;
                }
                let name = self.lock.as_ref().map_or(&[][..], |l| &l.1);
                let heard = drain(f.fd, |m| i != 1 || about(m, name));
                match i {
                    0 => return Woke::Asked(std::mem::take(&mut *ASKED.lock().unwrap_or_else(|e| e.into_inner()))),
                    1 if heard => return Woke::Unlocked,
                    2 if heard => return Woke::Route,
                    3 => return Woke::Time,
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn it_wakes_for_the_lock_that_goes_and_nothing_else_there() {
        let dir = std::env::temp_dir().join(format!("nosbar-updates-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let lock = dir.join("db.lck");
        let wake = Wake::new(Some(&lock)).unwrap();
        for f in ["db.lck", "other"] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        std::fs::remove_file(dir.join("other")).unwrap();
        assert_eq!(wake.wait(Some(now() + 1)), Woke::Time);
        let to = lock.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            std::fs::remove_file(to).unwrap();
        });
        assert_eq!(wake.wait(Some(now() + 20)), Woke::Unlocked);
        t.join().unwrap();
        // The past is now; somebody asking comes before a time far away.
        assert_eq!(wake.wait(Some(now() - 5)), Woke::Time);
        ask(Ask::Now);
        ask(Ask::Now);
        assert_eq!(wake.wait(Some(now() + 20)), Woke::Asked(vec![Ask::Now]));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
