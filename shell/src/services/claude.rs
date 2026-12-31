//! The Claude Code sessions of this user: how many there are, which ones wait
//! for an answer and how many agents each has working.
//!
//! Claude Code writes `sessions/<pid>.json` for each one, every time its state
//! changes (`phase`); no hook has to be set up. Nothing is asked to it nor
//! written there, and of the conversations only the names of the files and
//! two marks are looked at, never a text:
//! - the agents: `projects/<folder>/<session>/subagents/agent-*.meta.json`,
//!   written again with `"finished":true` when one ends;
//! - whether somebody has been at the terminal of one that ended: Claude Code
//!   asks for focus events, so its terminal is read when the focus comes or
//!   goes, and never on its own.
//!
//! Topic `claude`: `{sessions:[{id, name, folder, phase, since, agents}],
//! waiting}`, or null with it off or without sessions. `phase` is
//! `Phase::word`, `since` in Unix ms; the ones that wait go first, the oldest
//! before.
//!
//! One thread, asleep until one of those files changes.

use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

mod phase;
mod watch;

pub use phase::Phase;
use phase::{File, Track};
use watch::{Bell, Watch};

pub const TOPIC: &str = "claude";
static BELL: OnceLock<Bell> = OnceLock::new();

pub fn start() {
    let (Some(bell), Some(watch)) = (Bell::new(), Watch::new()) else {
        eprintln!("nosbar: claude: no inotify, its sessions don't show");
        return;
    };
    let bell = BELL.get_or_init(|| bell);
    let _ = std::thread::Builder::new().name("claude".into()).spawn(move || run(bell, watch));
}

/// `notch.claude` changed.
pub fn reconfigure() {
    if let Some(bell) = BELL.get() {
        bell.ring();
    }
}

fn base() -> PathBuf {
    let own = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from).filter(|p| p.is_absolute());
    own.unwrap_or_else(|| super::util::home().join(".claude"))
}

fn run(bell: &Bell, mut watch: Watch) {
    let base = base();
    let mut all = Sessions::default();
    let mut last = Value::Null;
    loop {
        let on = super::prefs::get().claude;
        if !on {
            all = Sessions::default();
        }
        let now = chrono::Utc::now().timestamp_millis();
        let look = if on { all.read(&base, now) } else { Look::default() };
        let topic = all.topic(&super::util::home());
        if topic != last {
            crate::bus::publish(TOPIC, &topic);
            last = topic;
        }
        // What changed before it was watched is read again.
        if watch.only(&look.paths, &look.pids) {
            continue;
        }
        let ms = look.again.map_or(-1, |t| (t - now).clamp(1, 60_000) as i32);
        for path in watch.wait(bell, ms) {
            all.visited(&path, chrono::Utc::now().timestamp_millis());
        }
    }
}

struct Session {
    file: File,
    track: Track,
    /// Its terminal, and the last time it read something.
    tty: Option<PathBuf>,
    read: i64,
    /// It changes unless the file says otherwise soon.
    settling: bool,
    agents: usize,
}

/// How long the count of agents may be behind, in ms.
const AGENTS: i64 = 30_000;

#[derive(Default)]
struct Sessions(HashMap<(i32, String), Session>);

/// What to wait for.
#[derive(Default)]
struct Look {
    paths: HashMap<PathBuf, u32>,
    pids: HashSet<i32>,
    again: Option<i64>,
}

impl Sessions {
    /// The terminal at `path` read something.
    fn visited(&mut self, path: &Path, now: i64) {
        for s in self.0.values_mut().filter(|s| s.tty.as_deref() == Some(path)) {
            s.read = now;
        }
    }

    fn read(&mut self, base: &Path, now: i64) -> Look {
        let mut look = Look::default();
        let dir = base.join("sessions");
        look.paths.insert(closest(&dir, base), if dir.is_dir() { watch::FILES } else { watch::NEW });
        let mut there = HashSet::new();
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let file = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<File>(&b).ok());
            // One half written: what it said until it is whole.
            let Some(file) = file else {
                let pid = path.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse::<i32>().ok());
                there.extend(self.0.iter().filter(|((p, _), s)| Some(*p) == pid && alive(&s.file)).map(|(key, _)| key.clone()));
                continue;
            };
            if !alive(&file) {
                continue;
            }
            let key = (file.pid, file.session_id.clone());
            there.insert(key.clone());
            let s = self.0.entry(key).or_insert_with(|| {
                let tty = terminal(file.pid);
                let read = tty.as_deref().map_or(0, last_read);
                Session { track: Track::new(&file, tty.as_ref().map(|_| read)), file: file.clone(), tty, read, settling: false, agents: 0 }
            });
            s.file = file;
            if let Some(tty) = &s.tty {
                s.read = s.read.max(last_read(tty));
            }
            let again = s.track.follow(&s.file, s.tty.as_ref().map(|_| s.read), now);
            s.settling = again.is_some();
            look.again = look.again.into_iter().chain(again).min();
        }
        self.0.retain(|key, _| there.contains(key));
        for s in self.0.values_mut() {
            look.pids.insert(s.file.pid);
            let dir = subagents(base, &s.file);
            // With its turn ended it has none, whatever they left written.
            s.agents = match s.track.phase {
                Phase::Done | Phase::Idle => 0,
                _ => dir.as_ref().map_or(0, |d| working(d, s.file.started_at)),
            };
            // One that is stopped only says so at the end of its own file,
            // and to wait on those is to wake with every line they write.
            if s.agents > 0 {
                look.again = look.again.into_iter().chain([now + AGENTS]).min();
            }
            if let Some(dir) = dir {
                look.paths.insert(dir, watch::NEW);
            }
            if let Some(tty) = s.tty.as_ref().filter(|_| s.track.phase == Phase::Done || s.settling) {
                look.paths.insert(tty.clone(), watch::READ);
            }
        }
        look
    }

    fn topic(&self, home: &Path) -> Value {
        let mut all: Vec<&Session> = self.0.values().collect();
        if all.is_empty() {
            return Value::Null;
        }
        let rank = |p: Phase| match p {
            p if p.waits() => 0,
            Phase::Working | Phase::Background => 1,
            _ => 2,
        };
        all.sort_by_key(|s| {
            let rank = rank(s.track.phase);
            // The rest keep their place while they work.
            (rank, if rank == 0 { s.track.since } else { s.file.started_at }, s.file.pid)
        });
        let sessions: Vec<Value> = all
            .iter()
            .map(|s| {
                json!({"id": s.file.session_id, "name": s.file.name, "folder": folder(&s.file.cwd, home), "phase": s.track.phase.word(),
                    "since": s.track.since, "agents": s.agents})
            })
            .collect();
        json!({"sessions": sessions, "waiting": all.iter().filter(|s| s.track.phase.waits()).count()})
    }
}

/// `dir`, or what there is of the way to it from the folder over `base`.
fn closest(dir: &Path, base: &Path) -> PathBuf {
    let top = base.parent().unwrap_or(base);
    dir.ancestors().take_while(|p| p.starts_with(top)).find(|p| p.is_dir()).unwrap_or(top).to_owned()
}

/// `~` for the home.
fn folder(cwd: &str, home: &Path) -> String {
    match Path::new(cwd).strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => cwd.to_owned(),
    }
}

/// Its process is the one that wrote the file: a session that is killed
/// leaves it, and its number goes to another process.
fn alive(f: &File) -> bool {
    f.pid > 0 && began(f.pid).is_some_and(|t| f.proc_start.is_empty() || t == f.proc_start)
}
/// When a process began, in clock ticks. None: it ended, though its parent
/// hasn't asked.
fn began(pid: i32) -> Option<String> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // Its name goes in parentheses and can have anything.
    let mut rest = stat[stat.rfind(')')? + 1..].split_whitespace();
    let state = rest.next()?;
    rest.nth(18).filter(|_| !matches!(state, "Z" | "X")).map(str::to_owned)
}

/// The terminal it reads from.
fn terminal(pid: i32) -> Option<PathBuf> {
    let path = std::fs::read_link(format!("/proc/{pid}/fd/0")).ok()?;
    (path.starts_with("/dev/pts") || path.to_str().is_some_and(|p| p.starts_with("/dev/tty"))).then_some(path)
}

/// The last time a terminal read something, or up to 8 s before: the kernel
/// doesn't write each one.
fn last_read(tty: &Path) -> i64 {
    std::fs::metadata(tty).map_or(0, |m| m.atime() * 1000)
}

/// Where the agents of a session are written, or the folder where that one
/// will be.
fn subagents(base: &Path, f: &File) -> Option<PathBuf> {
    if f.session_id.is_empty() || f.session_id.contains('/') {
        return None;
    }
    let projects = base.join("projects");
    let own: String = f.cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let own = projects.join(own);
    let transcript = format!("{}.jsonl", f.session_id);
    // It stays in the folder it began in, though it moves to another.
    let own = if own.join(&transcript).exists() || own.join(&f.session_id).is_dir() {
        own
    } else {
        let all = std::fs::read_dir(&projects).into_iter().flatten().flatten().map(|e| e.path());
        all.into_iter().find(|p| p.join(&transcript).exists()).unwrap_or(own)
    };
    [own.join(&f.session_id).join("subagents"), own.join(&f.session_id), own, projects].into_iter().find(|p| p.is_dir())
}

#[derive(serde::Deserialize)]
struct Agent {
    #[serde(default)]
    finished: bool,
}

/// The agents of `dir` that haven't finished, of the ones since `start`:
/// another run of the session may have left its own half way.
fn working(dir: &Path, start: i64) -> usize {
    if dir.file_name().is_none_or(|n| n != "subagents") {
        return 0;
    }
    let all = std::fs::read_dir(dir).into_iter().flatten().flatten();
    all.filter(|e| {
        let path = e.path();
        let new = || e.metadata().is_ok_and(|m| m.mtime() * 1000 + 999 >= start);
        path.to_str().is_some_and(|p| p.ends_with(".meta.json"))
            && new()
            && std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Agent>(&b).ok()).is_some_and(|a| !a.finished)
            && !stopped(&PathBuf::from(path.to_string_lossy().replace(".meta.json", ".jsonl")))
    })
    .count()
}

/// One that was stopped is never marked as finished: its last line has a mark
/// of its own.
fn stopped(transcript: &Path) -> bool {
    const TAIL: u64 = 4096;
    let tail = || -> std::io::Result<Vec<u8>> {
        let mut f = std::fs::File::open(transcript)?;
        let len = f.metadata()?.len();
        f.seek(SeekFrom::Start(len.saturating_sub(TAIL)))?;
        let mut out = Vec::new();
        f.take(TAIL).read_to_end(&mut out)?;
        Ok(out)
    };
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Line {
        #[serde(rename = "type")]
        kind: String,
        interrupted_by_system: Option<serde::de::IgnoredAny>,
    }
    let Ok(tail) = tail() else { return false };
    // A longer line is work, not that mark.
    let line = tail.trim_ascii_end().rsplit(|b| *b == b'\n').next().unwrap_or_default();
    serde_json::from_slice::<Line>(line).is_ok_and(|l| l.kind == "user" && l.interrupted_by_system.is_some())
}

#[cfg(test)]
mod tests;
