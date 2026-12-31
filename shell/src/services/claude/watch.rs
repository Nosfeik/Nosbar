//! Sleeps until something of the sessions changes: folders and terminals by
//! inotify, processes that end by pidfd, and whoever calls `Bell::ring`.

use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

/// Files that come, go or are written whole.
pub const FILES: u32 = libc::IN_CLOSE_WRITE | libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVED_TO | libc::IN_MOVED_FROM;
/// Files that come, not what is written in them.
pub const NEW: u32 = libc::IN_CREATE | libc::IN_MOVED_TO;
/// A terminal that reads: somebody types, or its focus comes or goes.
pub const READ: u32 = libc::IN_ACCESS;

fn owned(fd: libc::c_int) -> Option<OwnedFd> {
    // SAFETY: a new fd nobody else has, when it is valid.
    (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Wakes `Watch::wait` from another thread.
pub struct Bell(OwnedFd);
impl Bell {
    pub fn new() -> Option<Self> {
        // SAFETY: plain syscall.
        owned(unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) }).map(Self)
    }
    pub fn ring(&self) {
        let one = 1u64.to_ne_bytes();
        // SAFETY: eight bytes, as an eventfd takes.
        unsafe { libc::write(self.0.as_raw_fd(), one.as_ptr().cast(), one.len()) };
    }
}

pub struct Watch {
    ino: OwnedFd,
    have: HashMap<PathBuf, (i32, u32)>,
    processes: HashMap<i32, OwnedFd>,
}

impl Watch {
    pub fn new() -> Option<Self> {
        // SAFETY: plain syscall.
        let ino = owned(unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) })?;
        Some(Self { ino, have: HashMap::new(), processes: HashMap::new() })
    }

    /// Watch these and nothing else. True: one is new, and may have changed
    /// before it was watched.
    pub fn only(&mut self, paths: &HashMap<PathBuf, u32>, pids: &HashSet<i32>) -> bool {
        let ino = self.ino.as_raw_fd();
        self.have.retain(|path, (id, mask)| {
            let stays = paths.get(path) == Some(mask);
            if !stays {
                // SAFETY: plain syscall; one that is gone already is no matter.
                unsafe { libc::inotify_rm_watch(ino, *id) };
            }
            stays
        });
        self.processes.retain(|pid, _| pids.contains(pid));
        let mut new = false;
        for (path, mask) in paths {
            if self.have.contains_key(path) {
                continue;
            }
            let Ok(name) = CString::new(path.as_os_str().as_bytes()) else { continue };
            // SAFETY: a valid fd and a NUL-terminated path.
            let id = unsafe { libc::inotify_add_watch(ino, name.as_ptr(), *mask) };
            if id >= 0 {
                self.have.insert(path.clone(), (id, *mask));
                new = true;
            }
        }
        for pid in pids {
            if !self.processes.contains_key(pid) {
                // SAFETY: plain syscall.
                let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, *pid, 0) };
                if let Some(fd) = owned(fd as libc::c_int) {
                    self.processes.insert(*pid, fd);
                }
            }
        }
        new
    }

    /// Until something happens, or `ms` pass (-1: no limit). The answer: the
    /// terminals and folders that said something.
    pub fn wait(&mut self, bell: &Bell, ms: i32) -> Vec<PathBuf> {
        let one = |fd: &OwnedFd| libc::pollfd { fd: fd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        let mut fds: Vec<_> = [&bell.0, &self.ino].into_iter().chain(self.processes.values()).map(one).collect();
        // SAFETY: as many valid pollfds as we say.
        if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, ms) } <= 0 {
            return Vec::new();
        }
        if fds[0].revents != 0 {
            let mut buf = [0u8; 8];
            // SAFETY: a buffer as long as we say.
            unsafe { libc::read(bell.0.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
        }
        self.said()
    }

    fn said(&mut self) -> Vec<PathBuf> {
        const HEAD: usize = std::mem::size_of::<libc::inotify_event>();
        let (mut out, mut buf) = (Vec::new(), [0u8; 4096]);
        loop {
            // SAFETY: a buffer as long as we say; the fd doesn't block.
            let n = unsafe { libc::read(self.ino.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
            let Some(mut left) = usize::try_from(n).ok().filter(|n| *n > 0).and_then(|n| buf.get(..n)) else { return out };
            while left.len() >= HEAD {
                // SAFETY: the kernel wrote a whole header here; read
                // unaligned because the buffer is bytes.
                let ev = unsafe { left.as_ptr().cast::<libc::inotify_event>().read_unaligned() };
                if let Some(path) = self.have.iter().find(|(_, (id, _))| *id == ev.wd).map(|(p, _)| p.clone()) {
                    // The folder is gone: the next one with its name is another.
                    if ev.mask & libc::IN_IGNORED != 0 {
                        self.have.remove(&path);
                    }
                    if !out.contains(&path) {
                        out.push(path);
                    }
                }
                left = left.get(HEAD + ev.len as usize..).unwrap_or_default();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_wakes_for_what_it_watches_and_only_for_that() {
        let dir = std::env::temp_dir().join(format!("nosbar-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut w, bell) = (Watch::new().unwrap(), Bell::new().unwrap());
        let paths = HashMap::from([(dir.clone(), NEW)]);
        assert!(w.only(&paths, &HashSet::new()) && !w.only(&paths, &HashSet::new()));
        assert!(w.wait(&bell, 0).is_empty());
        std::fs::write(dir.join("a"), "1").unwrap();
        assert_eq!(w.wait(&bell, 1000), [dir.clone()]);
        // What is written in one it knows is not news.
        std::fs::write(dir.join("a"), "2").unwrap();
        assert!(w.wait(&bell, 0).is_empty());
        bell.ring();
        assert!(w.wait(&bell, 60_000).is_empty());
        assert!(w.wait(&bell, 0).is_empty(), "the bell rings once");
        // A process that ends.
        let mut child = crate::services::util::command("sleep").arg("60").spawn().unwrap();
        w.only(&HashMap::new(), &HashSet::from([child.id() as i32]));
        child.kill().unwrap();
        let at = std::time::Instant::now();
        w.wait(&bell, 10_000);
        assert!(at.elapsed().as_secs() < 5);
        child.wait().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
