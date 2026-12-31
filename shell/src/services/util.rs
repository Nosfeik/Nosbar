use std::ffi::OsStr;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

pub fn cache_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".cache"));
    base.join("bar-daemon")
}

/// This bar was called aylur-shell. The first time it starts as nosbar it
/// copies what it kept with that name (settings, notes, kanban, what is used
/// most); an older one, in i3, goes on with its own.
pub fn adopt_old_files() {
    if crate::settings::path().exists() {
        return;
    }
    // The settings last: with them it is done.
    for (var, rest, deep) in
        [("XDG_DATA_HOME", ".local/share", true), ("XDG_STATE_HOME", ".local/state", false), ("XDG_CONFIG_HOME", ".config", true)]
    {
        let base = std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(rest));
        if let Err(e) = adopt(&base.join("aylur-shell"), &base.join("nosbar"), deep) {
            eprintln!("nosbar: files of aylur-shell: {e}");
        }
    }
}
/// Copies what `to` doesn't have; its folders too if `deep`.
fn adopt(from: &Path, to: &Path, deep: bool) -> std::io::Result<()> {
    let Ok(list) = std::fs::read_dir(from) else { return Ok(()) };
    std::fs::create_dir_all(to)?;
    for f in list {
        let f = f?;
        let (kind, new) = (f.file_type()?, to.join(f.file_name()));
        if kind.is_dir() {
            if deep {
                adopt(&f.path(), &new, true)?;
            }
        // picom.conf is made again, with the windows' new name.
        } else if new.symlink_metadata().is_ok() || f.file_name() == "picom.conf" {
        } else if kind.is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(f.path())?, new)?;
        } else {
            std::fs::copy(f.path(), new)?;
        }
    }
    Ok(())
}

/// `Command::new(program)` for every process the shell starts. The child
/// begins like one from a login: empty signal mask and every standard
/// signal at its default action. Exec keeps both, and std resets only
/// SIGPIPE: with one of them blocked or ignored here `kill` or Ctrl+C would
/// do nothing to its children, so what is not as it should is undone in the child.
///
/// The daemon has nothing to undo (`shutdown`), and that is what lets std start
/// it without a copy of all of this process (`posix_spawn`): while there is one being
/// made no thread gets any memory, and a frame was as late as that takes.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let program = program.as_ref();
    // What the garbage opens must not open for real (`views::notch::garbage`).
    #[cfg(test)]
    let program = if std::env::var_os("NOSBAR_BASURA").is_some() { OsStr::new("/nada") } else { program };
    let mut cmd = Command::new(program);
    if plain_signals() {
        return cmd;
    }
    // SAFETY: runs in the child between fork and exec; sigemptyset,
    // sigprocmask and signal are async-signal-safe and touch no Rust state.
    unsafe {
        cmd.pre_exec(|| {
            reset_signals();
            Ok(())
        });
    }
    cmd
}

/// A child of this thread has no signal blocked nor ignored, whoever starts it. (Of SIGPIPE
/// std sees to it, and what has a handler goes back by itself.)
fn plain_signals() -> bool {
    // SAFETY: only asks, into what is on the stack.
    unsafe {
        let mut mask: libc::sigset_t = std::mem::zeroed();
        if libc::pthread_sigmask(libc::SIG_SETMASK, std::ptr::null(), &mut mask) != 0 {
            return false;
        }
        (1..=31).filter(|s| *s != libc::SIGPIPE).all(|s| {
            let mut a: libc::sigaction = std::mem::zeroed();
            libc::sigismember(&mask, s) == 0 && (libc::sigaction(s, std::ptr::null(), &mut a) != 0 || a.sa_sigaction != libc::SIG_IGN)
        }) && libc::sigismember(&mask, libc::SIGPIPE) == 0
    }
}

/// Empty signal mask and SIG_DFL for signals 1..=31 (SIGKILL and SIGSTOP
/// can't change). Async-signal-safe: only for `pre_exec`.
unsafe fn reset_signals() {
    let mut set: libc::sigset_t = std::mem::zeroed();
    libc::sigemptyset(&mut set);
    libc::sigprocmask(libc::SIG_SETMASK, &set, std::ptr::null_mut());
    for sig in 1..=31 {
        if sig != libc::SIGKILL && sig != libc::SIGSTOP {
            libc::signal(sig, libc::SIG_DFL);
        }
    }
}

/// Why `program` did not start, for a person: which one to install, if that
/// is all.
pub fn unable(program: &str, e: &std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::NotFound {
        return crate::settings::tr("Falta", "Missing").to_owned() + " " + program;
    }
    format!("{program}: {e}")
}

/// Start a program detached from the daemon (own process group, no stdio)
/// and reap it from a small waiter thread so no zombies are left behind.
pub fn spawn(program: &str, args: &[&str]) -> Result<(), String> {
    let mut child = command(program)
        .args(args)
        .current_dir(home())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| unable(program, &e))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Like `spawn`, feeding `input` to the program's stdin (e.g. xclip).
pub fn spawn_with_stdin(program: &str, args: &[&str], input: Vec<u8>) -> Result<(), String> {
    use std::io::Write;
    let mut child = command(program)
        .args(args)
        .current_dir(home())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("{program}: {e}"))?;
    let stdin = child.stdin.take();
    std::thread::spawn(move || {
        if let Some(mut stdin) = stdin {
            let _ = stdin.write_all(&input);
        }
        let _ = child.wait();
    });
    Ok(())
}

/// A path another program gave as a picture (a tray icon, a cover) is a
/// plain file and not a huge one: opening a pipe waits for ever.
pub fn is_picture(path: &std::path::Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() < 128 << 20)
}

/// `file:///a%20b` -> `/a b`. Returns None for non-file URIs.
pub fn file_uri_to_path(uri: &str) -> Option<String> {
    percent_decode(uri.strip_prefix("file://")?)
}

pub fn percent_decode(rest: &str) -> Option<String> {
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            // `get`: what follows may be the middle of another character.
            if let Some(Ok(v)) = rest.get(i + 1..i + 3).map(|h| u8::from_str_radix(h, 16)) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// The reverse of `file_uri_to_path`.
pub fn path_to_file_uri(path: &std::path::Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::from("file://");
    for b in path.as_os_str().as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'.' | b'_' | b'~' => out.push(char::from(*b)),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Human readable byte size, e.g. `1.2G`, `340K`.
pub fn human_bytes(v: f64) -> String {
    const UNITS: [&str; 5] = ["B", "K", "M", "G", "T"];
    let mut v = v;
    let mut unit = 0;
    while v >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    if v >= 10.0 || unit == 0 {
        format!("{:.0}{}", v, UNITS[unit])
    } else {
        format!("{:.1}{}", v, UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_files_come_along_without_stepping_on_new_ones() {
        let base = std::env::temp_dir().join(format!("nosbar-adopt-{}", std::process::id()));
        let (old, new) = (base.join("old"), base.join("new"));
        std::fs::create_dir_all(old.join("notes")).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(old.join("settings.toml"), "old").unwrap();
        std::fs::write(old.join("kanban.json"), "old").unwrap();
        std::fs::write(old.join("notes/a.md"), "a").unwrap();
        std::fs::write(old.join("picom.conf"), "old").unwrap();
        std::os::unix::fs::symlink("/nowhere/on-theme", old.join("on-theme")).unwrap();
        std::fs::write(new.join("kanban.json"), "new").unwrap();

        adopt(&old, &new, false).unwrap();
        assert!(!new.join("notes").exists());
        adopt(&old, &new, true).unwrap();
        adopt(&base.join("missing"), &new, true).unwrap();

        let read = |f: &str| std::fs::read_to_string(new.join(f)).unwrap();
        assert_eq!((read("settings.toml"), read("kanban.json"), read("notes/a.md")), ("old".into(), "new".into(), "a".into()));
        assert_eq!(std::fs::read_link(new.join("on-theme")).unwrap(), Path::new("/nowhere/on-theme"));
        assert!(old.join("settings.toml").exists() && !new.join("picom.conf").exists());
        std::fs::remove_dir_all(base).unwrap();
    }

    /// `SigBlk`, `SigIgn`... of a /proc status file, as a bit mask.
    fn mask(status: &str, field: &str) -> u64 {
        let v = status
            .lines()
            .find_map(|l| l.strip_prefix(field)?.strip_prefix(':'))
            .unwrap_or_else(|| panic!("no {field} in {status}"));
        u64::from_str_radix(v.trim(), 16).unwrap()
    }

    fn bit(sig: libc::c_int) -> u64 {
        1 << (sig - 1)
    }

    /// From a thread that blocks SIGHUP/SIGINT/SIGTERM like the daemon
    /// (`shutdown`) and with SIGUSR2 ignored, the child still starts with
    /// nothing blocked or ignored. And from one that has nothing to undo, as the daemon's are, it
    /// is known: that one is not copied for each of them.
    #[test]
    fn children_start_with_clean_signals() {
        let me = std::fs::read_to_string("/proc/thread-self/status").unwrap();
        let standard = (1u64 << 31) - 1;
        let undone = mask(&me, "SigBlk") | mask(&me, "SigIgn") & !bit(libc::SIGPIPE);
        assert_eq!(plain_signals(), undone & standard == 0, "{me}");
        let out = command("grep").args(["-E", "^Sig(Blk|Ign):", "/proc/self/status"]).output().unwrap();
        let child = String::from_utf8_lossy(&out.stdout);
        assert_eq!((mask(&child, "SigBlk"), mask(&child, "SigIgn")), (0, 0), "{child}");
        std::thread::spawn(|| unsafe {
            let blocked = [libc::SIGHUP, libc::SIGINT, libc::SIGTERM];
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            for s in blocked {
                libc::sigaddset(&mut set, s);
            }
            assert_eq!(
                libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()),
                0
            );
            let me = std::fs::read_to_string("/proc/thread-self/status").unwrap();
            let want = blocked.iter().fold(0, |m, &s| m | bit(s));
            assert_eq!(mask(&me, "SigBlk") & want, want, "the thread blocks them");
            assert!(!plain_signals());

            // Process-wide, so only for the spawn; nothing else here uses SIGUSR2.
            let old = libc::signal(libc::SIGUSR2, libc::SIG_IGN);
            let out = command("sh")
                .args(["-c", "grep -E '^Sig(Blk|Ign):' /proc/self/status"])
                .output();
            libc::signal(libc::SIGUSR2, old);

            let out = out.unwrap();
            assert!(out.status.success());
            let child = String::from_utf8_lossy(&out.stdout);
            assert_eq!(mask(&child, "SigBlk"), 0, "{child}");
            assert_eq!(mask(&child, "SigIgn"), 0, "{child}");
        })
        .join()
        .unwrap();
    }

    /// Every child goes through `command`: no other `Command::new` in src/.
    #[test]
    fn every_child_goes_through_command() {
        fn walk(dir: &Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, found);
                } else if path.extension().is_some_and(|e| e == "rs")
                    && !path.ends_with("services/util.rs")
                    // The test guard's trampoline execs in place: the real
                    // program keeps the signals its own parent gave it.
                    && !path.ends_with("services/guard.rs")
                {
                    let text = std::fs::read_to_string(&path).unwrap();
                    for (n, line) in text.lines().enumerate() {
                        if line.contains("Command::new(") && !line.trim_start().starts_with("//") {
                            found.push(format!("{}:{}", path.display(), n + 1));
                        }
                    }
                }
            }
        }
        let mut found = Vec::new();
        walk(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut found,
        );
        assert!(
            found.is_empty(),
            "use services::util::command, not Command::new: {found:#?}"
        );
    }
}
