//! Poll a private service connection together with one local descriptor.
use std::os::fd::{AsFd, AsRawFd, RawFd};
use wayland_client::EventQueue;

pub(crate) fn wait<T: 'static>(
    queue: &EventQueue<T>,
    extra: RawFd,
    timeout: i32,
) -> Result<bool, String> {
    use wayland_client::backend::WaylandError;
    let blocked = |e: &WaylandError| matches!(e, WaylandError::Io(io) if io.kind() == io::ErrorKind::WouldBlock);
    let writable = match queue.flush() {
        Ok(()) => false,
        Err(e) if blocked(&e) => true,
        Err(e) => return Err(e.to_string()),
    };
    let Some(guard) = queue.prepare_read() else {
        return Ok(false);
    };
    let input = |fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let mut fds = [input(queue.as_fd().as_raw_fd()), input(extra)];
    if writable {
        fds[0].events |= libc::POLLOUT;
    }
    // SAFETY: the descriptors remain borrowed for the duration of poll.
    if unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout) } < 0 {
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::Interrupted {
            return Ok(false);
        }
        return Err(err.to_string());
    }
    if fds[0].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
        return Err("Wayland connection closed".into());
    }
    if fds[0].revents & libc::POLLIN != 0 {
        if let Err(e) = guard.read() {
            if !blocked(&e) {
                return Err(e.to_string());
            }
        }
    }
    Ok(fds[1].revents != 0)
}

use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::os::fd::FromRawFd;
use std::sync::OnceLock;

/// Wake a Wayland dispatch thread after sending it a configuration command.
pub(crate) struct Wake(OnceLock<File>);

impl Wake {
    pub const fn new() -> Self {
        Self(OnceLock::new())
    }
    pub fn init(&self) -> io::Result<()> {
        // SAFETY: eventfd returns a new descriptor or -1.
        let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let _ = self.0.set(unsafe { File::from_raw_fd(fd) });
        Ok(())
    }
    pub fn signal(&self) {
        if let Some(mut f) = self.0.get() {
            let _ = f.write(&1u64.to_ne_bytes());
        }
    }
    pub fn wait<T: 'static>(&self, queue: &EventQueue<T>, timeout: i32) -> Result<(), String> {
        let mut f = self.0.get().ok_or("missing eventfd")?;
        if wait(queue, f.as_raw_fd(), timeout)? {
            let _ = f.read(&mut [0; 8]);
        }
        Ok(())
    }
}

/// Private, seekable storage for protocol requests which pass an fd.
pub(crate) fn memfd(bytes: &[u8]) -> io::Result<File> {
    // SAFETY: name is NUL terminated; File takes ownership on success.
    let fd = unsafe { libc::memfd_create(c"nosbar".as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut f = unsafe { File::from_raw_fd(fd) };
    f.write_all(bytes)?;
    f.rewind()?;
    Ok(f)
}
