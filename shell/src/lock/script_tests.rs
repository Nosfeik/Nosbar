//! profiles/laptop/bin/lock with fake `nosbar`, `i3lock` and `pgrep`:
//! i3lock runs whenever the lockscreen doesn't exit 0 (and again if it fails
//! too), xss-lock's sleep lock fd is released on "ready" (or kept for i3lock
//! if it never comes), and only an i3lock of this display counts as locked
//! (before a sleep the lockscreen judges it).

use std::io::Read;
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const FAKE_LOCK: &str = r#"#!/bin/sh
echo "nosbar $*" >> "$T/log"
case "$MODE" in
    ok) exit 0 ;;
    fail) exit 1 ;;
    segv) ulimit -c 0; kill -SEGV $$ ;;
    ready)
        # Like the real one: say ready, drop both fds, wait to be unlocked.
        echo ready >&3
        exec 3>&-
        [ -n "$XSS_SLEEP_LOCK_FD" ] && eval "exec $XSS_SLEEP_LOCK_FD>&-"
        while [ ! -e "$T/unlock" ]; do sleep 0.02; done
        exit 0 ;;
esac
exit 2
"#;

/// Fails (can't grab) the first $I3LOCK_FAILS times, then "unlocks".
const FAKE_I3LOCK: &str = r#"#!/bin/sh
if [ -n "$XSS_SLEEP_LOCK_FD" ] && [ -e "/dev/fd/$XSS_SLEEP_LOCK_FD" ]; then
    echo "i3lock $* (sleep fd)" >> "$T/log"
else
    echo "i3lock $*" >> "$T/log"
fi
n=$(cat "$T/i3lock-runs" 2>/dev/null || echo 0)
echo $((n + 1)) > "$T/i3lock-runs"
[ "$n" -ge "${I3LOCK_FAILS:-0}" ]
"#;

/// The idle timer's sleep: records its pid when it's the 1500 s one.
const FAKE_SLEEP: &str = r#"#!/bin/sh
[ "$1" = 1500 ] && echo $$ > "$T/timer.pid"
exec /usr/bin/sleep "$@"
"#;

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../profiles/laptop/bin/lock")
}

struct Env {
    dir: PathBuf,
}

impl Env {
    fn new(name: &str, with_lock: bool) -> Self {
        let dir = std::env::temp_dir().join(format!("nosbar-lock-script-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let write = |n: &str, body: &str| {
            use std::os::unix::fs::PermissionsExt;
            let p = dir.join("bin").join(n);
            std::fs::write(&p, body).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        if with_lock {
            write("nosbar", FAKE_LOCK);
        }
        write("i3lock", FAKE_I3LOCK);
        write("sleep", FAKE_SLEEP);
        write("systemctl", "#!/bin/sh\necho \"systemctl $*\" >> \"$T/log\"\n");
        // The "i3lock" pids the test put there, if any.
        write("pgrep", "#!/bin/sh\ncat \"$T/i3lock-pids\" 2>/dev/null\n");
        Self { dir }
    }

    fn command(&self, mode: &str) -> Command {
        let mut c = crate::services::util::command("/bin/sh");
        c.arg(script())
            .env("PATH", format!("{}:/usr/bin:/bin", self.dir.join("bin").display()))
            .env("T", &self.dir)
            .env("MODE", mode)
            .env("XDG_RUNTIME_DIR", &self.dir)
            .env("DISPLAY", ":77")
            .env_remove("XSS_SLEEP_LOCK_FD")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        c
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("log")).unwrap_or_default()
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn run(env: &Env, mode: &str) -> String {
    assert!(env.command(mode).status().unwrap().success(), "the script always exits 0");
    env.log()
}

/// Run the script as xss-lock would before suspending: `XSS_SLEEP_LOCK_FD`
/// is the write end of a pipe we keep the read end of (EOF = released).
fn spawn_with_sleep_fd(env: &Env, mode: &str) -> (std::process::Child, std::fs::File) {
    let mut p = [0i32; 2];
    assert_eq!(unsafe { libc::pipe2(p.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
    let (r, w) = unsafe { (OwnedFd::from_raw_fd(p[0]), OwnedFd::from_raw_fd(p[1])) };
    const FD: i32 = 47;
    let raw = p[1];
    let mut c = env.command(mode);
    c.env("XSS_SLEEP_LOCK_FD", FD.to_string());
    // Only this child gets the fd (dup2 clears close-on-exec on the copy).
    unsafe {
        c.pre_exec(move || {
            if libc::dup2(raw, FD) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = c.spawn().unwrap();
    drop(w);
    (child, std::fs::File::from(r))
}

#[test]
fn falls_back_to_i3lock_unless_unlocked() {
    let env = Env::new("plain", true);
    assert_eq!(run(&env, "ok"), "nosbar lock\n");
    std::fs::remove_file(env.dir.join("log")).unwrap();
    assert_eq!(run(&env, "fail"), "nosbar lock\ni3lock -n -e -f -c 171717\n");
    std::fs::remove_file(env.dir.join("log")).unwrap();
    assert_eq!(run(&env, "segv"), "nosbar lock\ni3lock -n -e -f -c 171717\n");
    // Not installed: straight to i3lock.
    let env = Env::new("missing", false);
    assert_eq!(run(&env, "ok"), "i3lock -n -e -f -c 171717\n");
    // An i3lock already up: nothing at all if it's on this display (the
    // fake pgrep lists a process with that DISPLAY), the usual lock if it's
    // on another one.
    let env = Env::new("running", true);
    for (display, log) in [(":77", ""), (":78", "nosbar lock\ni3lock -n -e -f -c 171717\n")] {
        let mut other = crate::services::util::command("/usr/bin/sleep");
        let mut other = other.arg("30").env("DISPLAY", display).spawn().unwrap();
        std::fs::write(env.dir.join("i3lock-pids"), format!("{}\n", other.id())).unwrap();
        let _ = std::fs::remove_file(env.dir.join("log"));
        assert_eq!(run(&env, "fail"), log, "i3lock on {display}");
        let _ = other.kill();
        let _ = other.wait();
    }
}

#[test]
fn i3lock_is_retried_when_it_cannot_lock() {
    // i3lock exits 1 when it can't grab (a key held down, a menu): the
    // script tries again instead of leaving the session open.
    let env = Env::new("retry", true);
    let status = env.command("fail").env("I3LOCK_FAILS", "2").status().unwrap();
    assert!(status.success());
    let i3 = "i3lock -n -e -f -c 171717\n";
    assert_eq!(env.log(), format!("nosbar lock\n{i3}{i3}{i3}"));
}

#[test]
fn sleep_fd_is_released_on_ready_and_kept_for_i3lock() {
    let env = Env::new("ready", true);
    let (mut child, mut sleep) = spawn_with_sleep_fd(&env, "ready");
    // EOF on the sleep lock while the lock is still up: logind may suspend.
    let start = Instant::now();
    let mut buf = [0u8; 8];
    assert_eq!(sleep.read(&mut buf).unwrap(), 0);
    assert!(start.elapsed() < Duration::from_secs(5));
    assert!(child.try_wait().unwrap().is_none(), "still locked");
    std::fs::write(env.dir.join("unlock"), "").unwrap();
    assert!(child.wait().unwrap().success());
    assert_eq!(env.log(), "nosbar lock --ready-fd 3\n");
    assert!(!env.dir.join(format!("nosbar-lock-ready.{}", child.id())).exists());

    // Crash before "ready": i3lock gets the fd, so the screen is covered first.
    let env = Env::new("crash", true);
    let (mut child, mut sleep) = spawn_with_sleep_fd(&env, "segv");
    assert_eq!(sleep.read(&mut buf).unwrap(), 0);
    assert!(child.wait().unwrap().success());
    assert_eq!(env.log(), "nosbar lock --ready-fd 3\ni3lock -n -e -f -c 171717 (sleep fd)\n");
}

#[test]
fn before_sleep_the_lockscreen_judges_a_running_i3lock() {
    // An i3lock of this display, as xss-lock calls the script before
    // suspending: running isn't locked (it may be starting or stuck), so
    // `nosbar lock` decides (it checks the screen itself).
    let env = Env::new("before-sleep", true);
    let mut other = crate::services::util::command("/usr/bin/sleep");
    let mut other = other.arg("30").env("DISPLAY", ":77").spawn().unwrap();
    std::fs::write(env.dir.join("i3lock-pids"), format!("{}\n", other.id())).unwrap();
    let (mut child, mut sleep) = spawn_with_sleep_fd(&env, "ok");
    let mut buf = [0u8; 8];
    assert_eq!(sleep.read(&mut buf).unwrap(), 0);
    assert!(child.wait().unwrap().success());
    assert_eq!(env.log(), "nosbar lock --ready-fd 3\n");
    let _ = other.kill();
    let _ = other.wait();
}

#[test]
fn idle_timer_goes_away_with_the_lock() {
    let env = Env::new("idle", true);
    assert!(env.command("ok").arg("--idle").status().unwrap().success());
    let pid: i32 = (0..100)
        .find_map(|_| {
            let p = std::fs::read_to_string(env.dir.join("timer.pid")).ok()?.trim().parse().ok();
            if p.is_none() {
                std::thread::sleep(Duration::from_millis(10));
            }
            p
        })
        .expect("the timer started");
    let gone = (0..100).any(|_| {
        std::thread::sleep(Duration::from_millis(10));
        (unsafe { libc::kill(pid, 0) }) != 0
    });
    assert!(gone, "no sleep left behind");
    assert_eq!(env.log(), "nosbar lock\n", "and no suspend");
}
