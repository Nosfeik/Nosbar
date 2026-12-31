//! Updates waiting for the packages of the system, for the bar's piece and
//! its popup (views/notch/pop_updates.rs). Topic `updates`:
//!
//! `{count, checking, failed: [{from, why}], list: [{name, old, new, from,
//! core?, at, end, rebuild}]}`, what the system stands on first; `at..end` are
//! the bytes of `new` that change. Null where no package manager is known.
//!
//! Who asks is a `Manager`: Arch's (`arch.rs`), or apt, dnf or zypper
//! (`others.rs`); another distribution is one more, and without one nothing
//! of this shows. Nothing here changes a package: updating is the
//! manager's own command in the user's terminal, where they type the password.
//!
//! One thread, asleep in one `poll`: until the next look (`Plan`), until the
//! manager lets go of its lock (something was updated here or anywhere else:
//! what is no longer installed leaves the list at once) or, without a network,
//! until there is a route. The last answer is kept in the cache, so the bar
//! has its number from the start and a new session does not ask again.

mod arch;
mod others;
mod wake;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::{guard, prefs, util};
use wake::{Wake, Woke};

/// Where an update comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Repo,
    Aur,
}

/// What the system stands on: these are the ones to look at before updating.
/// In the order they are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Core {
    Shell,
    Kernel,
    Graphics,
    Base,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Update {
    pub name: String,
    pub old: String,
    pub new: String,
    pub from: Origin,
}

/// What an origin has, or why it could not be asked.
type Answer = (Origin, Result<Vec<Update>, String>);

/// A package manager. It only reads.
pub trait Manager: Send {
    fn look(&self) -> Vec<Answer>;
    /// The program and arguments that update everything, for a terminal.
    fn upgrade(&self) -> Vec<String>;
    /// "name-version" of what is installed.
    fn installed(&self) -> Option<HashSet<String>>;
    /// The file that is there while packages change, if one says it.
    fn lock(&self) -> Option<PathBuf>;
    /// The one that goes away, or is replaced, when they have.
    fn settled(&self) -> Option<PathBuf> {
        self.lock()
    }
    fn core(&self, name: &str) -> Option<Core>;
}

fn manager() -> Option<Box<dyn Manager>> {
    let arch = arch::Arch::find().map(|a| Box::new(a) as Box<dyn Manager>);
    arch.or_else(|| others::Other::find().map(|o| Box::new(o) as Box<dyn Manager>))
}

// ---------------------------------------------------------------- versions

/// A line of `pacman -Qu` or of a helper: `name 1.0-1 -> 1.1-1`, and what
/// some add at the end (`[17m]`). None: not one, or `[ignored]`.
fn parse_line(line: &str, from: Origin) -> Option<Update> {
    let line = plain(line);
    let mut words = line.split_whitespace();
    let (name, old, arrow, new) = (words.next()?, words.next()?, words.next()?, words.next()?);
    let ignored = words.any(|w| w.trim_matches(['[', ']', '(', ')']) == "ignored");
    (arrow == "->" && !ignored).then(|| Update { name: name.into(), old: old.into(), new: new.into(), from })
}

/// Without the colors of a terminal.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            chars.by_ref().find(char::is_ascii_alphabetic);
        } else {
            out.push(c);
        }
    }
    out
}

/// What changes in `new`, from the start of its first part that is another
/// one, and whether it is the same version built again.
fn changed(old: &str, new: &str) -> (Range<usize>, bool) {
    // Of what follows a repository: there is no number to compare.
    if new == "latest-commit" {
        return (0..new.len(), false);
    }
    let split = |v: &str| v.rfind('-').unwrap_or(v.len());
    let (old_end, end) = (split(old), split(new));
    if old[..old_end] == new[..end] {
        let from = (end + 1).min(new.len());
        return (from..new.len(), true);
    }
    // A part goes on while its characters are of the same kind.
    let kind = |c: char| match c {
        c if c.is_ascii_digit() => 0,
        c if c.is_alphabetic() => 1,
        _ => 2,
    };
    let (mut start, mut last) = (0, 2);
    let mut others = old[..old_end].chars();
    for (i, c) in new[..end].char_indices() {
        if kind(c) != last || kind(c) == 2 {
            (start, last) = (i, kind(c));
        }
        if others.next() != Some(c) {
            break;
        }
    }
    (start..end, false)
}

// ---------------------------------------------------------------- what is known

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Found {
    /// The last time every origin answered (Unix time).
    at: i64,
    list: Vec<Update>,
    #[serde(skip)]
    failed: Vec<(Origin, String)>,
}

impl Found {
    /// An origin that did not answer keeps what it had; one that is not asked
    /// any more (its helper is gone), nothing.
    fn take(&mut self, answers: Vec<Answer>, now: i64) {
        self.failed.clear();
        self.list.retain(|u| answers.iter().any(|(from, _)| *from == u.from));
        for (from, answer) in answers {
            match answer {
                Ok(list) => {
                    self.list.retain(|u| u.from != from);
                    for u in list {
                        if self.list.iter().all(|o| o.name != u.name) {
                            self.list.push(u);
                        }
                    }
                }
                Err(why) => self.failed.push((from, why)),
            }
        }
        if self.failed.is_empty() {
            self.at = now;
        }
    }

    /// Forget what is no longer installed as it was. True if there was any.
    fn prune(&mut self, installed: &HashSet<String>) -> bool {
        let before = self.list.len();
        self.list.retain(|u| installed.contains(&format!("{}-{}", u.name, u.old)));
        self.list.len() != before
    }

    fn topic(&self, checking: bool, core: impl Fn(&str) -> Option<Core>) -> Value {
        let mut list: Vec<_> = self
            .list
            .iter()
            .map(|u| {
                let (at, rebuild) = changed(&u.old, &u.new);
                (core(&u.name), u, at, rebuild)
            })
            .collect();
        // What the system stands on; then by origin, the ones with something
        // new before the ones that were only built again.
        list.sort_by(|a, b| {
            let rank = |x: &(Option<Core>, &Update, Range<usize>, bool)| (x.0.is_none(), x.0, x.0.is_none().then_some((x.1.from, x.3)));
            rank(a).cmp(&rank(b)).then_with(|| a.1.name.cmp(&b.1.name))
        });
        let list: Vec<Value> = list
            .into_iter()
            .map(|(core, u, at, rebuild)| {
                json!({"name": u.name, "old": u.old, "new": u.new, "from": u.from, "core": core, "at": at.start, "end": at.end, "rebuild": rebuild})
            })
            .collect();
        let failed: Vec<Value> = self.failed.iter().map(|(from, why)| json!({"from": from, "why": why})).collect();
        json!({"count": list.len(), "checking": checking, "failed": failed, "list": list})
    }
}

fn cache_path() -> PathBuf {
    util::cache_dir().join("updates.json")
}
fn load() -> Found {
    std::fs::read_to_string(cache_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}
fn save(found: &Found) {
    let (path, tmp) = (cache_path(), cache_path().with_extension("json.tmp"));
    let _ = std::fs::create_dir_all(util::cache_dir());
    let text = serde_json::to_string(found).unwrap_or_default();
    if std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, &path)).is_err() {
        eprintln!("nosbar: updates: cannot write {}", path.display());
    }
}

// ---------------------------------------------------------------- when

/// After the session starts: it has better things to do.
const FIRST: i64 = 60;
/// What the popup shows is not asked for again before this.
const FRESH: i64 = 10 * 60;
const FRESH_FAILED: i64 = 20;
/// From the last package that changed, or the network, to the next look.
const SETTLE: i64 = 15;
const ROUTED: i64 = 5;
/// Packages are changing: not now. It is told when they are done, and if a
/// lock was left behind it is not waited for all day.
const BUSY: i64 = 10 * 60;
const STALE_LOCK: Duration = Duration::from_secs(3600);

/// When to look, in seconds of `wake::now` (which also counts the sleep).
#[derive(Clone, Debug, Default, PartialEq)]
struct Plan {
    /// Between two looks. None: only when somebody asks.
    every: Option<i64>,
    /// The last look, and the last one that went well.
    tried: Option<i64>,
    good: Option<i64>,
    failures: u32,
    /// Not on its own before this.
    from: i64,
    /// Asked for.
    soon: Option<i64>,
}

impl Plan {
    fn due(&self) -> Option<i64> {
        let own = self.every.map(|every| {
            let next = match (self.failures, self.good, self.tried) {
                (0, Some(good), _) => good + every,
                (n, _, Some(tried)) if n > 0 => tried + retry(n).min(every),
                _ => self.from,
            };
            next.max(self.from)
        });
        own.into_iter().chain(self.soon).min()
    }
    fn done(&mut self, now: i64, well: bool) {
        self.tried = Some(now);
        if well {
            (self.good, self.failures) = (Some(now), 0);
        } else {
            self.failures += 1;
        }
    }
    /// Then, and not before.
    fn wait(&mut self, at: i64) {
        (self.from, self.soon) = (at, Some(at));
    }
    /// The packages rest, after a change of what is listed, or with a look
    /// that waits for it.
    fn rested(&mut self, now: i64, changed: bool, waits: bool) {
        // Off, a change made somewhere else is no reason to go and look.
        if (changed && self.every.is_some()) || waits || self.soon.is_some() {
            self.wait(now + SETTLE);
        }
    }
    /// The popup opened.
    fn opened(&mut self, now: i64) {
        let fresh = if self.failures > 0 { FRESH_FAILED } else { FRESH };
        if self.tried.max(self.good).is_none_or(|t| now - t >= fresh) {
            self.soon = Some(now);
        }
    }
}
/// After `n` failures in a row: 2 min, 4, 8... up to an hour.
fn retry(n: u32) -> i64 {
    (120 << (n.max(1) - 1).min(5)).min(3600)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    /// The popup is on screen.
    Opened,
    Now,
    /// The terminal is updating.
    Ran,
    Settings,
}

struct Worker {
    manager: Box<dyn Manager>,
    wake: Wake,
    plan: Plan,
    found: Found,
    /// Look again once the packages rest, whatever changed.
    waits: bool,
}

pub fn start() {
    let _ = std::thread::Builder::new().name("updates".into()).stack_size(512 << 10).spawn(|| {
        let Some(manager) = manager() else {
            return crate::bus::publish("updates", &Value::Null);
        };
        let Some(wake) = Wake::new(manager.settled().as_deref()) else {
            return eprintln!("nosbar: updates: nothing to wait on");
        };
        let mut found = load();
        if let Some(installed) = manager.installed() {
            found.prune(&installed);
        }
        let now = wake::now();
        // The cache has the time of the wall. One from the future is not.
        let age = Some(unix() - found.at).filter(|age| *age >= 0 && found.at > 0);
        let plan = Plan { every: every(), good: age.map(|a| now - a), from: now + FIRST, ..Plan::default() };
        Worker { manager, wake, plan, found, waits: false }.run();
    });
}

fn unix() -> i64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}
fn every() -> Option<i64> {
    Some(prefs::get().updates_every).filter(|h| *h > 0).map(|h| h * 3600)
}

impl Worker {
    fn run(mut self) {
        self.publish(false);
        loop {
            // Without a network, only it.
            let due = if self.wake.routes() { None } else { self.plan.due() };
            match self.wake.wait(due) {
                Woke::Time => self.look(),
                Woke::Asked(all) => all.into_iter().for_each(|a| self.asked(a)),
                Woke::Unlocked => self.unlocked(),
                Woke::Route => {
                    if online() {
                        self.wake.watch_routes(false);
                        self.plan.wait(wake::now() + ROUTED);
                    }
                }
            }
        }
    }

    fn asked(&mut self, ask: Ask) {
        let now = wake::now();
        match ask {
            Ask::Opened => self.plan.opened(now),
            Ask::Now => self.plan.soon = Some(now),
            Ask::Ran => self.waits = true,
            Ask::Settings => self.plan.every = every(),
        }
        if self.plan.soon == Some(now) && self.wake.routes() {
            // The kernel told nothing, but somebody is waiting.
            self.wake.watch_routes(!online());
        }
    }

    fn publish(&self, checking: bool) {
        crate::bus::publish("updates", &self.found.topic(checking, |n| self.manager.core(n)));
    }

    fn look(&mut self) {
        self.plan.soon = None;
        if self.manager.lock().is_some_and(|l| busy(&l, SystemTime::now())) {
            self.plan.from = wake::now() + BUSY;
            self.waits = true;
            return;
        }
        if !online() {
            self.wake.watch_routes(true);
            // Told by nobody: see for ourselves in a while.
            self.plan.from = wake::now() + retry(1);
            return;
        }
        self.publish(true);
        let answers = self.manager.look();
        for (from, why) in answers.iter().filter_map(|(f, a)| Some((f, a.as_ref().err()?))) {
            eprintln!("nosbar: updates: {from:?}: {why}");
        }
        self.found.take(answers, unix());
        // Something may have been updated meanwhile.
        if let Some(installed) = self.manager.installed() {
            self.found.prune(&installed);
        }
        self.plan.done(wake::now(), self.found.failed.is_empty());
        self.publish(false);
        save(&self.found);
    }

    /// Whoever was changing packages is done.
    fn unlocked(&mut self) {
        let changed = self.manager.installed().is_some_and(|i| self.found.prune(&i));
        if changed {
            self.publish(false);
            save(&self.found);
        }
        // A helper goes package by package: once, after the last one.
        self.plan.rested(wake::now(), changed, std::mem::take(&mut self.waits));
    }
}

/// `lock` is there and not forgotten.
fn busy(lock: &Path, now: SystemTime) -> bool {
    let since = std::fs::metadata(lock).and_then(|m| m.modified());
    since.is_ok_and(|t| now.duration_since(t).unwrap_or_default() < STALE_LOCK)
}

fn online() -> bool {
    super::weather::has_default_route()
}

/// Ajustes changed how often, or whether the piece is there.
pub fn reconfigure() {
    wake::ask(Ask::Settings);
}

/// `nosbar updates check|run`; `opened` is the popup's.
pub fn command(args: &[&str]) -> Result<(), String> {
    match args {
        ["check"] => wake::ask(Ask::Now),
        ["opened"] => wake::ask(Ask::Opened),
        ["run"] => return run(),
        _ => return Err("usage: updates check|run".into()),
    }
    Ok(())
}

/// The manager's own update in the user's terminal, which stays with what it
/// said. The password is asked for there, by whoever needs it.
fn run() -> Result<(), String> {
    let words = manager().ok_or("updates: no package manager known here")?.upgrade();
    if !allowed(&words) {
        return Ok(());
    }
    super::apps::run(&line(&words), true)?;
    wake::ask(Ask::Ran);
    Ok(())
}

/// In test mode, only the stand-ins of the harness (`FALSOS=1 sesion …`).
fn allowed(words: &[String]) -> bool {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let ours = |w: &&String| runtime.as_ref().is_some_and(|r| !r.starts_with("/run") && Path::new(w).starts_with(r));
    let programs = words.iter().filter(|w| !w.starts_with('-'));
    !guard::active() || programs.clone().all(|w| ours(&w)) || guard::side_effects_allowed(&words.join(" "))
}

/// Words as a line of a shell.
fn line(words: &[String]) -> String {
    let safe = |w: &str| !w.is_empty() && w.bytes().all(|b| b.is_ascii_alphanumeric() || b"/-_.+".contains(&b));
    let quoted = words.iter().map(|w| if safe(w) { w.clone() } else { format!("'{}'", w.replace('\'', "'\\''")) });
    quoted.collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests;
