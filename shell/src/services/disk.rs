//! The small files that a change leaves written (the settings, the theme), by a thread of
//! their own. To put a file in the place of another waits for whatever the disk is at: with a
//! build beside it 40 to 250 ms on btrfs, however small it is, and the turn that took a change
//! of theme did it twice.
//!
//! In the order they were asked for, and of each only the last. Without `start` (the commands,
//! the tests) it is written before it returns.
//!
//! Who says to somebody else that it is done (`ipc`) waits for it first (`safe`).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// What is to be in a file, once somebody asks.
type Text = Box<dyn FnOnce() -> String + Send>;
struct File {
    path: PathBuf,
    text: Text,
    /// Which one it was of all that were asked for, and the first of the ones it took the place of.
    turn: u64,
    first: u64,
}
struct Left {
    /// There is somebody to do it.
    runs: bool,
    files: VecDeque<File>,
    /// The one it is at, and the first that is in it.
    at: Option<(PathBuf, u64)>,
    /// How many were asked for, and the ones whose last text is not in them, with which and why.
    asked: u64,
    wrong: Vec<(PathBuf, u64, String)>,
}
impl Left {
    /// Something that was asked for up to `turn` is not there.
    fn owes(&self, turn: u64) -> bool {
        self.at.as_ref().is_some_and(|a| a.1 <= turn) || self.files.iter().any(|f| f.first <= turn)
    }
}
static LEFT: Mutex<Left> = Mutex::new(Left { runs: false, files: VecDeque::new(), at: None, asked: 0, wrong: Vec::new() });
static NEWS: Condvar = Condvar::new();

/// The bar does not leave without them, but it does not wait for a dead disk either.
const PATIENCE: Duration = Duration::from_secs(2);
/// Who asked for a change does wait: it is told when it is there, or that it is not.
const ANSWERS: Duration = Duration::from_secs(8);

fn left() -> MutexGuard<'static, Left> {
    LEFT.lock().unwrap_or_else(|e| e.into_inner())
}

/// Before anything of the bar is written.
pub fn start() {
    let runs = std::thread::Builder::new().name("disk".into()).spawn(run).is_ok();
    left().runs = runs;
    super::shutdown::on_exit(flush);
}

fn run() {
    let mut l = left();
    loop {
        let Some(File { path, text, turn, first }) = l.files.pop_front() else {
            l = NEWS.wait(l).unwrap_or_else(|e| e.into_inner());
            continue;
        };
        l.at = Some((path.clone(), first));
        drop(l);
        let done = crate::settings::write_if_changed(&path, &text());
        if let Err(e) = &done {
            eprintln!("nosbar: {e}");
            crate::settings::not_kept(&path);
        }
        l = left();
        l.wrong.retain(|w| w.0 != path);
        l.wrong.extend(done.err().map(|e| (path, turn, e)));
        l.at = None;
        NEWS.notify_all();
    }
}

/// `text` in the file `path`, whole or not at all; it is made there too.
pub fn write(path: PathBuf, text: impl FnOnce() -> String + Send + 'static) -> Result<(), String> {
    let mut l = left();
    l.asked += 1;
    if !l.runs {
        drop(l);
        return crate::settings::write_if_changed(&path, &text()).map(drop);
    }
    let turn = l.asked;
    let first = l.files.iter().find(|f| f.path == path).map_or(turn, |f| f.first);
    l.files.retain(|f| f.path != path);
    l.files.push_back(File { path, text: Box::new(text), turn, first });
    NEWS.notify_all();
    Ok(())
}

/// What is in that file is older than what was written there.
pub fn waits(path: &Path) -> bool {
    let l = left();
    l.at.as_ref().is_some_and(|a| a.0 == path) || l.files.iter().any(|f| f.path == path)
}

/// How many times something was to be written, up to now: who asks before a change and after it
/// knows whether it left something to write.
pub fn asked() -> u64 {
    left().asked
}

/// Until all that was asked for so far is in its file; an error, if something is not of what was
/// after `since` (`asked`). Never on the UI's thread: it takes as long as the disk does.
pub fn safe(since: u64) -> Result<(), String> {
    let l = left();
    let turn = l.asked;
    let (l, late) = NEWS.wait_timeout_while(l, ANSWERS, |l| l.owes(turn)).unwrap_or_else(|e| e.into_inner());
    if late.timed_out() {
        return Err("not written yet: the disk does not answer".into());
    }
    l.wrong.iter().find(|w| w.1 > since).map_or(Ok(()), |w| Err(w.2.clone()))
}

/// All of it is there, or it is not going to be.
pub fn flush() {
    let l = left();
    let _ = NEWS.wait_timeout_while(l, PATIENCE, |l| l.at.is_some() || !l.files.is_empty());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test: there is one thread for all of the process.
    #[test]
    fn the_last_of_each_file_gets_there() {
        let dir = std::env::temp_dir().join(format!("nosbar-disk-{}", std::process::id()));
        let (a, b) = (dir.join("a"), dir.join("b"));
        let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
        // Nobody to do it: now.
        write(a.clone(), || "0".into()).unwrap();
        assert_eq!((read(&a).as_str(), waits(&a)), ("0", false));
        std::thread::spawn(run);
        left().runs = true;
        for i in 1..=50 {
            write(a.clone(), move || i.to_string()).unwrap();
            write(b.clone(), move || (2 * i).to_string()).unwrap();
        }
        flush();
        assert!(!waits(&a) && !waits(&b));
        assert_eq!((read(&a).as_str(), read(&b).as_str()), ("50", "100"));
        // Who waited for it reads it at once, whatever the disk takes, and is told when it is not there.
        for i in 0..100 {
            let was = asked();
            write(a.clone(), move || { std::thread::sleep(Duration::from_micros(i * 37 % 900)); format!("{i} a") }).unwrap();
            assert!(asked() > was);
            safe(was).unwrap();
            assert_eq!(read(&a), format!("{i} a"));
        }
        let was = asked();
        write(a.join("under a file"), || "x".into()).unwrap();
        assert!(safe(was).is_err() && safe(asked()).is_ok());
        left().runs = false;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
