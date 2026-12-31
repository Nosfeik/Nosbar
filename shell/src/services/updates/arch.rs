//! Arch: `checkupdates` for the repositories, which syncs a database of its
//! own and never the system's (that would leave a partial upgrade for the next
//! `pacman -S`), and `yay -Qua` or `paru -Qua` for the AUR, which only asks.

use std::collections::HashSet;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::{parse_line, plain, Answer, Core, Manager, Origin, Update};
use crate::services::util;

/// They take the same words.
const HELPERS: [&str; 2] = ["yay", "paru"];
const REPOS_WITHIN: Duration = Duration::from_secs(180);
const AUR_WITHIN: Duration = Duration::from_secs(90);

pub struct Arch {
    /// `DBPath` of pacman.conf.
    db: PathBuf,
}

pub(super) fn find(program: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(program)).find(|p| p.is_file())
}
fn helper() -> Option<PathBuf> {
    HELPERS.iter().find_map(|h| find(h))
}

impl Arch {
    pub fn find() -> Option<Self> {
        find("pacman")?;
        let said = find("pacman-conf").and_then(|p| said(util::command(p).arg("DBPath"), Duration::from_secs(5)).ok());
        let said = said.map(|s| s.out.trim().to_owned()).filter(|s| !s.is_empty());
        let db = PathBuf::from(said.unwrap_or_else(|| "/var/lib/pacman".into()));
        db.join("local").is_dir().then_some(Self { db })
    }

    fn repos(&self) -> Result<Vec<Update>, String> {
        let Some(program) = find("checkupdates") else {
            // Without pacman-contrib: what the user's last `-Sy` left.
            let pacman = find("pacman").ok_or("pacman")?;
            return said(util::command(pacman).arg("-Qu").env("LC_ALL", "C"), REPOS_WITHIN)?.list(Origin::Repo, 1);
        };
        // Not in /tmp, which is memory. Nobody else uses this one: a lock in
        // it is of a look that was cut short.
        let db = util::cache_dir().join("updates-db");
        let _ = std::fs::create_dir_all(util::cache_dir());
        let _ = std::fs::remove_file(db.join("db.lck"));
        said(util::command(program).env("CHECKUPDATES_DB", db).env("LC_ALL", "C"), REPOS_WITHIN)?.list(Origin::Repo, 2)
    }
}

impl Manager for Arch {
    fn look(&self) -> Vec<Answer> {
        let mut all = vec![(Origin::Repo, self.repos())];
        if let Some(helper) = helper() {
            // It asks the repositories of the `-git` ones too: nobody is there
            // to type a password.
            let mut cmd = util::command(helper);
            cmd.arg("-Qua").env("LC_ALL", "C").env("GIT_TERMINAL_PROMPT", "0").env("GIT_ASKPASS", "true");
            all.push((Origin::Aur, said(&mut cmd, AUR_WITHIN).and_then(|s| s.list(Origin::Aur, 1))));
        }
        all
    }

    fn upgrade(&self) -> Vec<String> {
        // Whole paths: a shell with another PATH opens what was found here.
        let path = |p: Option<PathBuf>, name: &str| p.map_or_else(|| name.into(), |p| p.to_string_lossy().into_owned());
        match helper() {
            Some(h) => vec![path(Some(h), ""), "-Syu".into()],
            None => vec![path(find("sudo"), "sudo"), path(find("pacman"), "pacman"), "-Syu".into()],
        }
    }

    fn installed(&self) -> Option<HashSet<String>> {
        let list = std::fs::read_dir(self.db.join("local")).ok()?;
        Some(list.flatten().filter_map(|f| f.file_name().into_string().ok()).collect()).filter(|l: &HashSet<_>| !l.is_empty())
    }

    fn lock(&self) -> Option<PathBuf> {
        Some(self.db.join("db.lck"))
    }

    fn core(&self, name: &str) -> Option<Core> {
        // Packages that only start like the kernel.
        const NOT_KERNEL: [&str; 4] = ["linux-api-headers", "linux-atm", "linux-tools", "linux-wifi-hotspot"];
        let own = name.strip_prefix("lib32-").unwrap_or(name);
        let is = |base: &str| own == base || own.strip_prefix(base).is_some_and(|rest| rest.starts_with('-'));
        Some(match own {
            "gnome-shell" | "mutter" => Core::Shell,
            // The firmware comes in a dozen parts at once: its own says it.
            _ if own.starts_with("linux-firmware-") => return None,
            _ if is("linux") && !NOT_KERNEL.contains(&own) => Core::Kernel,
            "mesa" => Core::Graphics,
            _ if is("nvidia") => Core::Graphics,
            "glibc" => Core::Base,
            "systemd" | "systemd-libs" | "systemd-sysvcompat" => Core::Base,
            _ => return None,
        })
    }
}

/// What a program answered.
pub(super) struct Said {
    pub(super) code: Option<i32>,
    pub(super) out: String,
    err: String,
}

impl Said {
    /// `none`: the exit code that only means there is nothing.
    fn list(self, from: Origin, none: i32) -> Result<Vec<Update>, String> {
        let list: Vec<Update> = self.out.lines().filter_map(|l| parse_line(l, from)).collect();
        let nothing = self.code == Some(none) && plain(&self.err).trim().is_empty();
        if self.code == Some(0) || nothing { Ok(list) } else { Err(self.why()) }
    }

    /// The end of its last line: before it goes what it was doing.
    pub(super) fn why(&self) -> String {
        let err = plain(&self.err);
        let last = err.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("");
        let last = last.trim_start_matches("==>").trim_start_matches("->").trim();
        let end = last.rsplit(": ").next().unwrap_or(last).trim();
        match (end.is_empty(), self.code) {
            (false, _) => end.chars().take(160).collect(),
            (true, Some(code)) => format!("exit {code}"),
            (true, None) => "killed".into(),
        }
    }
}

/// Run it and wait, no longer than `within`: then all it started ends.
pub(super) fn said(cmd: &mut Command, within: Duration) -> Result<Said, String> {
    const MOST: u64 = 4 << 20;
    let program = Path::new(cmd.get_program()).file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("{program}: {e}"))?;
    let (tx, rx) = mpsc::channel();
    let read = |is_err: bool, pipe: Option<Box<dyn Read + Send>>| {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.map(|p| p.take(MOST).read_to_end(&mut bytes));
            let _ = tx.send((is_err, String::from_utf8_lossy(&bytes).into_owned()));
        });
    };
    read(false, child.stdout.take().map(|p| Box::new(p) as _));
    read(true, child.stderr.take().map(|p| Box::new(p) as _));
    let deadline = Instant::now() + within;
    let (mut out, mut err, mut late) = (String::new(), String::new(), false);
    for _ in 0..2 {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok((false, text)) => out = text,
            Ok((true, text)) => err = text,
            Err(_) => late = true,
        }
    }
    if late {
        // Asked first: `checkupdates` takes its lock away.
        let group = -(child.id() as i32);
        for (signal, wait) in [(libc::SIGTERM, 3000), (libc::SIGKILL, 0)] {
            // SAFETY: a group of our own, whose leader is not reaped yet.
            unsafe { libc::kill(group, signal) };
            std::thread::sleep(Duration::from_millis(wait));
        }
    }
    let code = child.wait().map_err(|e| format!("{program}: {e}"))?.code();
    if late {
        return Err(format!("{program}: {} s", within.as_secs()));
    }
    Ok(Said { code, out, err })
}

#[cfg(test)]
#[path = "arch_tests.rs"]
mod tests;
