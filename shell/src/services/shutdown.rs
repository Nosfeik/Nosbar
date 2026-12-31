//! Clean exit on SIGTERM / SIGINT / SIGHUP (`pkill nosbar`, i3 restart
//! chain): put back what the bar changed in X (night light gamma, DPMS).
//!
//! A handler says which one came to a thread that waits for it, runs the hooks and exits with
//! the usual 128 + signal. They are not blocked: a child would start with them blocked too, and
//! to undo that in it (`util::command`) this process had to be copied for each program that is
//! started, with the memory of all its threads held meanwhile: 2 or 3 ms, that a change of theme
//! had in its first turn. What is handled a new program has as it comes.

use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Mutex;

static HOOKS: Mutex<Vec<fn()>> = Mutex::new(Vec::new());

pub fn on_exit(f: fn()) {
    HOOKS.lock().unwrap_or_else(|e| e.into_inner()).push(f);
}

/// Where the handler says it.
static SAYS: AtomicI32 = AtomicI32::new(-1);

extern "C" fn came(sig: libc::c_int) {
    // SAFETY: `write` may be called in a handler; what it leaves in errno is put back.
    unsafe {
        let errno = *libc::__errno_location();
        let _ = libc::write(SAYS.load(Ordering::Relaxed), std::ptr::from_ref(&sig).cast(), size_of_val(&sig));
        *libc::__errno_location() = errno;
    }
}
extern "C" fn nothing(_: libc::c_int) {}

/// Call from main before starting services or the UI.
pub fn install() {
    // SAFETY: a pipe that is never closed, and handlers that do nothing but write to it.
    unsafe {
        let mut ends = [0; 2];
        if libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
            return;
        }
        SAYS.store(ends[1], Ordering::Relaxed);
        let handle = |sig: libc::c_int, f: extern "C" fn(libc::c_int)| {
            let mut a: libc::sigaction = std::mem::zeroed();
            a.sa_sigaction = f as *const () as libc::sighandler_t;
            a.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut a.sa_mask);
            libc::sigaction(sig, &a, std::ptr::null_mut())
        };
        for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            handle(sig, came);
        }
        // Started in the background it is ignored, and its children would ignore it.
        let mut was: libc::sigaction = std::mem::zeroed();
        if libc::sigaction(libc::SIGQUIT, std::ptr::null(), &mut was) == 0 && was.sa_sigaction == libc::SIG_IGN {
            handle(libc::SIGQUIT, nothing);
        }
        let mut none: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut none);
        libc::pthread_sigmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
        let from = ends[0];
        std::thread::spawn(move || {
            let mut sig: libc::c_int = 0;
            let n = size_of_val(&sig);
            loop {
                let got = libc::read(from, std::ptr::from_mut(&mut sig).cast(), n);
                if got == n as isize {
                    break;
                }
                if got >= 0 || std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                    return;
                }
            }
            let hooks = HOOKS.lock().unwrap_or_else(|e| e.into_inner()).clone();
            for h in hooks {
                h();
            }
            libc::_exit(128 + sig);
        });
    }
}
