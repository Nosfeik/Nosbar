//! Notes: Markdown files in one folder (`notes.folder`, by default
//! `$XDG_DATA_HOME/nosbar/notes`), one per note, its name the title.
//! The list lives in memory and changes at once; a worker thread does the
//! files in order. While the page is open the folder is watched, so notes
//! written by another program (Obsidian) come in. What is typed here is
//! never lost to that: a file that changed on both sides leaves the other
//! version in a note of its own.
//!
//! Topic `notes`: `{"seq": n}` when the list changed.

use std::collections::HashMap;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::services::{guard, util};
use crate::settings::{self, tr};

/// Files over this are not notes.
const MAX_BYTES: u64 = 4 << 20;
/// Longest file name, with room for a number and the extension.
const NAME_BYTES: usize = 200;

pub type Id = u64;

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub id: Id,
    pub title: String,
    pub text: Arc<str>,
    /// Last change, ms since the epoch.
    pub modified: u64,
    pub pinned: bool,
}

struct Entry {
    note: Note,
    /// Size and time of the file as it was read or written last; None until
    /// it has one.
    stamp: Option<(u64, u64)>,
    /// Work queued on its file: the disk does not have the last word.
    busy: u32,
}

enum Op {
    Load,
    Write { id: Id, path: PathBuf, text: Arc<str>, base: Arc<str> },
    Rename { id: Id, from: PathBuf, to: PathBuf },
    Trash { path: PathBuf },
    Restore { id: Id, path: PathBuf },
    Pins { folder: PathBuf, titles: Vec<String> },
    #[cfg(test)]
    Sync(Sender<()>),
}

#[derive(Default)]
struct Store {
    folder: PathBuf,
    entries: Vec<Entry>,
    next: Id,
    seq: u64,
    /// The folder was read at least once.
    ready: bool,
    /// The last one deleted, to bring it back.
    deleted: Option<Note>,
    ops: Option<Sender<Op>>,
    /// Watching the folder until this is dropped.
    watch: Option<OwnedFd>,
}

fn lock() -> MutexGuard<'static, Store> {
    static S: OnceLock<Mutex<Store>> = OnceLock::new();
    S.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

fn data_home() -> PathBuf {
    // Unit tests stay out of the user's files.
    if cfg!(test) {
        return std::env::temp_dir().join(format!("nosbar-notes-{}-data", std::process::id()));
    }
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| util::home().join(".local/share"))
}

pub fn default_folder() -> PathBuf {
    data_home().join("nosbar/notes")
}

/// Where the notes are: the setting, or the default folder.
pub fn folder() -> PathBuf {
    if cfg!(test) {
        return lock().folder.clone();
    }
    let set = settings::with(|s| s.s("notes.folder"));
    crate::services::prefs::folder(&set).unwrap_or_else(default_folder)
}

fn now_ms(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// A title as a file name: no slashes, not hidden, not endless.
pub fn file_name(title: &str) -> String {
    let clean: String = title.chars().map(|c| if c == '/' || c.is_control() { '-' } else { c }).collect();
    let clean = clean.trim().trim_start_matches('.').trim();
    let mut end = clean.len().min(NAME_BYTES);
    while !clean.is_char_boundary(end) {
        end -= 1;
    }
    let clean = clean[..end].trim_end();
    if clean.is_empty() { tr("Sin título", "Untitled").to_owned() } else { clean.to_owned() }
}

impl Store {
    fn path(&self, title: &str) -> PathBuf {
        self.folder.join(format!("{title}.md"))
    }

    fn send(&mut self, op: Op) {
        let ops = self.ops.get_or_insert_with(|| {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || work(rx));
            tx
        });
        let _ = ops.send(op);
    }

    fn entry(&mut self, id: Id) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.note.id == id)
    }

    /// `title`, or with a number if another note has it.
    fn free(&self, title: &str, but: Option<Id>) -> String {
        let taken = |t: &str| self.entries.iter().any(|e| Some(e.note.id) != but && e.note.title.to_lowercase() == t.to_lowercase());
        std::iter::once(title.to_owned()).chain((2..).map(|n| format!("{title} {n}"))).find(|t| !taken(t)).expect("endless")
    }

    fn add(&mut self, title: String, text: &str, modified: u64, stamp: Option<(u64, u64)>) -> Id {
        self.next += 1;
        let note = Note { id: self.next, title, text: text.into(), modified, pinned: false };
        self.entries.push(Entry { note, stamp, busy: 0 });
        self.next
    }

    fn publish(&mut self) {
        self.seq += 1;
        crate::bus::publish("notes", &serde_json::json!({ "seq": self.seq }));
    }

    fn save_pins(&mut self) {
        let titles = self.entries.iter().filter(|e| e.note.pinned).map(|e| e.note.title.clone()).collect();
        let folder = self.folder.clone();
        self.send(Op::Pins { folder, titles });
    }
}

// ------------------------------------------------------------- from the UI

/// The page opened: read the folder and watch it.
pub fn open() {
    let folder = folder();
    let mut s = lock();
    if s.folder != folder {
        // Another folder: what was queued already has its path.
        s.folder = folder.clone();
        s.entries.clear();
        s.ready = false;
        s.deleted = None;
    }
    s.send(Op::Load);
    if s.watch.is_none() {
        s.watch = watch(&folder);
    }
}

pub fn close() {
    lock().watch = None;
}

/// The notes, in no order.
pub fn list() -> Vec<Note> {
    lock().entries.iter().map(|e| e.note.clone()).collect()
}

pub fn get(id: Id) -> Option<Note> {
    lock().entry(id).map(|e| e.note.clone())
}

/// A new note, without a file until something is written in it.
pub fn create(title: &str) -> Note {
    let mut s = lock();
    let title = s.free(&file_name(title), None);
    let id = s.add(title, "", now_ms(SystemTime::now()), None);
    let note = s.entries.last().expect("just added").note.clone();
    debug_assert_eq!(note.id, id);
    note
}

/// New text of a note. `base`: the text it had here before the changes.
/// False if there is no such note any more.
pub fn write(id: Id, text: &str, base: Arc<str>) -> bool {
    let mut s = lock();
    let Some(e) = s.entry(id) else { return false };
    e.note.text = text.into();
    e.note.modified = now_ms(SystemTime::now());
    e.busy += 1;
    let (text, title) = (e.note.text.clone(), e.note.title.clone());
    let path = s.path(&title);
    s.send(Op::Write { id, path, text, base });
    true
}

/// Returns the title it got.
pub fn rename(id: Id, title: &str) -> Option<String> {
    let mut s = lock();
    let new = s.free(&file_name(title), Some(id));
    let e = s.entry(id)?;
    if e.note.title == new {
        return Some(new);
    }
    let old = std::mem::replace(&mut e.note.title, new.clone());
    let (pinned, filed) = (e.note.pinned, e.stamp.is_some() || e.busy > 0);
    if filed {
        e.busy += 1;
        let (from, to) = (s.path(&old), s.path(&new));
        s.send(Op::Rename { id, from, to });
    }
    if pinned {
        s.save_pins();
    }
    Some(new)
}

pub fn pin(id: Id, on: bool) {
    let mut s = lock();
    if let Some(e) = s.entry(id) {
        e.note.pinned = on;
        s.save_pins();
    }
}

/// To the trash; `undelete` brings it back.
pub fn delete(id: Id) {
    let mut s = lock();
    let Some(i) = s.entries.iter().position(|e| e.note.id == id) else { return };
    let e = s.entries.remove(i);
    if e.stamp.is_some() || e.busy > 0 {
        let path = s.path(&e.note.title);
        s.send(Op::Trash { path });
    }
    if e.note.pinned {
        s.save_pins();
    }
    s.deleted = Some(e.note);
}

/// Drop a note that never got a file.
pub fn discard(id: Id) {
    lock().entries.retain(|e| e.note.id != id || e.stamp.is_some() || e.busy > 0);
}

/// The note `delete` took last.
pub fn undelete() -> Option<Note> {
    let mut s = lock();
    let mut note = s.deleted.take()?;
    note.title = s.free(&note.title, None);
    let path = s.path(&note.title);
    s.entries.push(Entry { note: note.clone(), stamp: None, busy: 1 });
    s.send(Op::Restore { id: note.id, path });
    if note.pinned {
        s.save_pins();
    }
    Some(note)
}

// ----------------------------------------------------------------- worker

fn work(ops: Receiver<Op>) {
    // Deleted files, by the path they had.
    let mut trashed: HashMap<PathBuf, PathBuf> = HashMap::new();
    for op in ops {
        match op {
            Op::Load => load(),
            Op::Write { id, path, text, base } => {
                let kept = keep_other(&path, &text, &base);
                let res = kept.and_then(|kept| save(&path, &text).map(|()| kept));
                finish(id, &path);
                super::unsaved::check(("Notas", "Notes"), &res.as_ref().map(|_| ()));
                if res == Ok(true) {
                    load();
                }
            }
            Op::Rename { id, from, to } => {
                if !guard::may_write(&to) {
                    continue;
                }
                // Not over something that appeared meanwhile.
                if to.exists() && !same_file(&from, &to) {
                    eprintln!("nosbar: notes: {} exists", to.display());
                } else if let Err(e) = std::fs::rename(&from, &to) {
                    eprintln!("nosbar: notes: {}: {e}", from.display());
                }
                finish(id, &to);
            }
            Op::Trash { path } => match trash(&path) {
                Ok(at) => {
                    trashed.insert(path, at);
                }
                Err(e) => eprintln!("nosbar: notes: {}: {e}", path.display()),
            },
            Op::Restore { id, path } => {
                let name = path.file_stem().unwrap_or_default().to_owned();
                // It may have come back with a number at the end.
                let from = trashed.iter().find(|(p, _)| **p == path || name.to_string_lossy().starts_with(&*p.file_stem().unwrap_or_default().to_string_lossy()));
                let from = from.map(|(p, at)| (p.clone(), at.clone()));
                let back = from.and_then(|(was, at)| {
                    trashed.remove(&was);
                    restore(&at, &path).ok()
                });
                if back.is_none() {
                    // Never had a file, or the trash was emptied.
                    let text = lock().entry(id).map(|e| e.note.text.clone());
                    if let Some(text) = text.filter(|t| !t.is_empty()) {
                        if let Err(e) = save(&path, &text) {
                            eprintln!("nosbar: notes: {e}");
                        }
                    }
                }
                finish(id, &path);
            }
            Op::Pins { folder, titles } => {
                if let Err(e) = write_pins(&folder, titles) {
                    eprintln!("nosbar: notes: {e}");
                }
            }
            #[cfg(test)]
            Op::Sync(done) => {
                let _ = done.send(());
            }
        }
    }
}

/// One operation less on `id`, whose file is `path` now.
fn finish(id: Id, path: &Path) {
    let stamp = stamp(path);
    if let Some(e) = lock().entry(id) {
        e.busy = e.busy.saturating_sub(1);
        e.stamp = stamp.or(e.stamp);
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => false,
    }
}

fn stamp(path: &Path) -> Option<(u64, u64)> {
    let m = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    Some((m.len(), m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos() as u64))
}

/// A link stays a link: what it points to changes.
fn save(path: &Path, text: &str) -> Result<(), String> {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    if !guard::may_write(&path) {
        return Ok(());
    }
    let mode = std::fs::metadata(&path).ok().map(|m| m.permissions());
    settings::write_atomic(&path, text)?;
    if let Some(mode) = mode {
        let _ = std::fs::set_permissions(&path, mode);
    }
    Ok(())
}

/// Before writing `text` over `path`: if the file is neither what we last
/// saw (`base`) nor `text`, someone else wrote it; it gets its own file.
fn keep_other(path: &Path, text: &str, base: &str) -> Result<bool, String> {
    let Ok(disk) = std::fs::read(path) else { return Ok(false) };
    if disk == base.as_bytes() || disk == text.as_bytes() || !guard::may_write(path) {
        return Ok(false);
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let name = |n: usize| {
        let n = if n > 1 { format!(" {n}") } else { String::new() };
        path.with_file_name(format!("{stem} ({}{n}).md", tr("conflicto", "conflict")))
    };
    let other = (1..).map(name).find(|p| !p.exists()).expect("endless");
    std::fs::copy(path, &other).map_err(|e| format!("{}: {e}", other.display()))?;
    Ok(true)
}

/// Bring the list up to date with the folder.
fn load() {
    let folder = lock().folder.clone();
    let mut found: Vec<(String, PathBuf, (u64, u64))> = Vec::new();
    for e in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
        let path = e.path();
        let name = e.file_name();
        let Some(title) = name.to_str().and_then(|n| n.strip_suffix(".md")).filter(|t| !t.starts_with('.') && !t.is_empty()) else { continue };
        if let Some(st) = stamp(&path).filter(|(len, _)| *len <= MAX_BYTES) {
            found.push((title.to_owned(), path, st));
        }
    }
    let known: HashMap<String, (Option<(u64, u64)>, bool)> =
        lock().entries.iter().map(|e| (e.note.title.clone(), (e.stamp, e.busy > 0))).collect();
    // Reading goes without the lock; a file that is not UTF-8 is not ours.
    let mut fresh: Vec<(usize, String)> = Vec::new();
    for (i, (title, path, st)) in found.iter().enumerate() {
        let same = known.get(title).is_some_and(|(s, busy)| *busy || *s == Some(*st));
        if !same {
            if let Ok(text) = std::fs::read_to_string(path) {
                fresh.push((i, text));
            }
        }
    }
    let pins = read_pins(&folder);
    let mut s = lock();
    if s.folder != folder {
        return;
    }
    let mut changed = !s.ready;
    s.ready = true;
    for (i, text) in fresh {
        let (title, _, st) = &found[i];
        let modified = st.1 / 1_000_000;
        match s.entries.iter_mut().find(|e| e.note.title == *title) {
            Some(e) if e.busy > 0 => continue,
            Some(e) => {
                e.stamp = Some(*st);
                e.note.modified = modified;
                if *e.note.text != *text {
                    e.note.text = text.into();
                }
            }
            None => {
                s.add(title.clone(), &text, modified, Some(*st));
            }
        }
        changed = true;
    }
    let on_disk: std::collections::HashSet<&str> = found.iter().map(|(t, ..)| t.as_str()).collect();
    let before = s.entries.len();
    s.entries.retain(|e| e.busy > 0 || e.stamp.is_none() || on_disk.contains(e.note.title.as_str()));
    changed |= s.entries.len() != before;
    for e in s.entries.iter_mut().filter(|e| e.busy == 0) {
        let pinned = pins.contains(&e.note.title);
        changed |= e.note.pinned != pinned;
        e.note.pinned = pinned;
    }
    if changed {
        s.publish();
    }
}

// Pinned titles live out of the folder: it may be shared with other programs.

fn pins_file() -> PathBuf {
    data_home().join("nosbar/notes-pinned.json")
}

fn all_pins() -> serde_json::Value {
    std::fs::read_to_string(pins_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| serde_json::json!({}))
}

fn read_pins(folder: &Path) -> Vec<String> {
    let all = all_pins();
    let list = all[folder.to_string_lossy().as_ref()].as_array().cloned().unwrap_or_default();
    list.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()
}

fn write_pins(folder: &Path, titles: Vec<String>) -> Result<(), String> {
    let file = pins_file();
    if !guard::may_write(&file) {
        return Ok(());
    }
    let mut all = all_pins();
    if !all.is_object() {
        all = serde_json::json!({});
    }
    all[folder.to_string_lossy().as_ref()] = titles.into();
    settings::write_atomic(&file, all.to_string())
}

// The home trash of the desktop (freedesktop.org Trash specification).

fn trash(path: &Path) -> Result<PathBuf, String> {
    if !guard::may_write(path) {
        return Err("test mode".into());
    }
    let root = data_home().join("Trash");
    let (files, info) = (root.join("files"), root.join("info"));
    for d in [&files, &info] {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let names = std::iter::once(format!("{stem}.md")).chain((2..).map(|n| format!("{stem}.{n}.md")));
    // The info file goes first and reserves the name.
    for name in names.take(10_000) {
        let note = info.join(format!("{name}.trashinfo"));
        let Ok(mut f) = std::fs::OpenOptions::new().write(true).create_new(true).open(&note) else { continue };
        let when = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S");
        let _ = std::io::Write::write_all(&mut f, format!("[Trash Info]\nPath={}\nDeletionDate={when}\n", percent(path)).as_bytes());
        let to = files.join(&name);
        let moved = std::fs::rename(path, &to)
            // Another filesystem.
            .or_else(|_| std::fs::copy(path, &to).and_then(|_| std::fs::remove_file(path)));
        return moved.map(|()| to).map_err(|e| {
            let _ = std::fs::remove_file(&note);
            e.to_string()
        });
    }
    Err("trash: no free name".into())
}

fn restore(from: &Path, to: &Path) -> Result<(), String> {
    if to.exists() || !guard::may_write(to) {
        return Err("exists".into());
    }
    std::fs::rename(from, to)
        .or_else(|_| std::fs::copy(from, to).and_then(|_| std::fs::remove_file(from)))
        .map_err(|e| e.to_string())?;
    if let (Some(root), Some(name)) = (from.parent().and_then(Path::parent), from.file_name()) {
        let _ = std::fs::remove_file(root.join("info").join(format!("{}.trashinfo", name.to_string_lossy())));
    }
    Ok(())
}

fn percent(path: &Path) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"/-_.~".contains(&b);
    path.as_os_str().as_bytes().iter().map(|&b| if plain(b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

// ------------------------------------------------------------------ watch

/// Tell the worker when the folder changes, until the result is dropped.
fn watch(folder: &Path) -> Option<OwnedFd> {
    // Our own folder may not be there yet; one the user chose is their call.
    if folder == default_folder() && guard::may_write(folder) {
        let _ = std::fs::create_dir_all(folder);
    }
    let path = std::ffi::CString::new(folder.as_os_str().as_bytes()).ok()?;
    let mask = libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_MOVED_FROM | libc::IN_DELETE;
    // SAFETY: plain syscalls; every descriptor is owned as soon as it exists.
    let (ino, stop, keep) = unsafe {
        let ino = libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK);
        if ino < 0 {
            return None;
        }
        let ino = OwnedFd::from_raw_fd(ino);
        let mut fds = [0; 2];
        if libc::inotify_add_watch(ino.as_raw_fd(), path.as_ptr(), mask) < 0 || libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
            return None;
        }
        (ino, OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1]))
    };
    std::thread::spawn(move || {
        let mut fds = [ino.as_raw_fd(), stop.as_raw_fd()].map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
        let mut buf = [0u8; 4096];
        loop {
            // SAFETY: two valid pollfds and a buffer of its size.
            unsafe {
                if libc::poll(fds.as_mut_ptr(), 2, -1) < 0 && *libc::__errno_location() != libc::EINTR {
                    return;
                }
                if fds[1].revents != 0 {
                    return;
                }
                // A program that saves makes several events: one reading.
                std::thread::sleep(Duration::from_millis(60));
                while libc::read(ino.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) > 0 {}
            }
            lock().send(Op::Load);
        }
    });
    Some(keep)
}

// ----------------------------------------------------------------- search

/// A character without case or accents, one for one.
pub fn fold(c: char) -> char {
    let c = c.to_lowercase().next().unwrap_or(c);
    match c {
        'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' => 'a',
        'é' | 'è' | 'ë' | 'ê' => 'e',
        'í' | 'ì' | 'ï' | 'î' => 'i',
        'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
        'ú' | 'ù' | 'ü' | 'û' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        c => c,
    }
}

/// The words of a query, folded.
pub fn words(query: &str) -> Vec<Vec<char>> {
    query.split_whitespace().map(|w| w.chars().map(fold).collect()).collect()
}

/// Bytes of the first place `word` (folded) is in `text`.
pub fn find(text: &str, word: &[char]) -> Option<std::ops::Range<usize>> {
    let first = *word.first()?;
    text.char_indices().filter(|(_, c)| fold(*c) == first).find_map(|(i, _)| {
        let mut rest = text[i..].char_indices();
        let mut end = i;
        for w in word {
            let (at, c) = rest.next()?;
            if fold(c) != *w {
                return None;
            }
            end = i + at + c.len_utf8();
        }
        Some(i..end)
    })
}

/// A folder for one test at a time, with the store pointed at it.
#[cfg(test)]
pub struct TestDir(PathBuf, #[allow(dead_code)] MutexGuard<'static, ()>);

#[cfg(test)]
impl TestDir {
    pub fn new(name: &str) -> Self {
        static ONE: Mutex<()> = Mutex::new(());
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let d = std::env::temp_dir().join(format!("nosbar-notes-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let mut s = lock();
        let ops = s.ops.take();
        *s = Store { folder: d.clone(), ops, next: s.next, seq: s.seq, ..Default::default() };
        Self(d, one)
    }
    pub fn put(&self, name: &str, text: &str) {
        std::fs::write(self.0.join(name), text).unwrap();
    }
    pub fn get(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.0.join(name)).ok()
    }
    pub fn names(&self) -> Vec<String> {
        let mut l: Vec<_> = std::fs::read_dir(&self.0).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        l.sort();
        l
    }
    /// Wait for the worker.
    pub fn sync(&self) {
        let (tx, rx) = std::sync::mpsc::channel();
        lock().send(Op::Sync(tx));
        rx.recv().unwrap();
    }
    pub fn load(&self) -> Vec<Note> {
        lock().send(Op::Load);
        self.sync();
        let mut l = list();
        l.sort_by(|a, b| a.title.cmp(&b.title));
        l
    }
}

#[cfg(test)]
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
        let _ = std::fs::remove_dir_all(data_home());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_are_files_and_changes_outside_come_in() {
        let d = TestDir::new("files");
        d.put("Uno.md", "a");
        d.put("Año ñandú.md", "b");
        d.put(".oculta.md", "x");
        d.put("otra.txt", "x");
        std::fs::write(d.0.join("rara.md"), [0xff, 0xfe, 0x00]).unwrap();
        let l = d.load();
        assert_eq!(l.iter().map(|n| n.title.as_str()).collect::<Vec<_>>(), ["Año ñandú", "Uno"]);
        let uno = l[1].clone();
        // Changed and deleted by someone else; the id stays.
        d.put("Uno.md", "más largo");
        std::fs::remove_file(d.0.join("Año ñandú.md")).unwrap();
        let l = d.load();
        assert_eq!((l.len(), l[0].id, &*l[0].text), (1, uno.id, "más largo"));
        // Written from here.
        write(uno.id, "nuevo", l[0].text.clone());
        d.sync();
        assert_eq!(d.get("Uno.md").unwrap(), "nuevo");
        assert_eq!(d.load().len(), 1);
    }

    #[test]
    fn a_note_changed_on_both_sides_loses_nothing() {
        let d = TestDir::new("conflict");
        d.put("Uno.md", "base");
        let n = d.load().remove(0);
        d.put("Uno.md", "de obsidian");
        write(n.id, "escrito aquí", n.text.clone());
        d.sync();
        assert_eq!(d.get("Uno.md").unwrap(), "escrito aquí");
        let l = d.load();
        assert_eq!(l.len(), 2);
        let other = l.iter().find(|o| o.id != n.id).unwrap();
        assert_eq!(&*other.text, "de obsidian");
        assert!(other.title.starts_with("Uno ("), "{}", other.title);
        // Deleted outside while it was open: it comes back.
        std::fs::remove_file(d.0.join("Uno.md")).unwrap();
        write(n.id, "sigue", "escrito aquí".into());
        d.sync();
        assert_eq!(d.get("Uno.md").unwrap(), "sigue");
    }

    #[test]
    fn creating_and_renaming() {
        let d = TestDir::new("names");
        d.put("Idea.md", "1");
        d.load();
        let n = create("idea");
        assert_eq!(n.title, "idea 2");
        // Nothing on disk until something is written.
        assert_eq!(d.load().len(), 2);
        assert!(d.get("idea 2.md").is_none());
        assert_eq!(rename(n.id, " a/b ").unwrap(), "a-b");
        write(n.id, "x", "".into());
        assert_eq!(rename(n.id, "../c").unwrap(), "-c");
        assert_eq!(rename(n.id, "final").unwrap(), "final");
        d.sync();
        assert_eq!((d.get("final.md").as_deref(), d.get("a-b.md"), d.get("-c.md")), (Some("x"), None, None));
        // Only the case.
        assert_eq!(rename(n.id, "Final").unwrap(), "Final");
        d.sync();
        assert_eq!(d.get("Final.md").as_deref(), Some("x"));
        assert_eq!(d.load().iter().filter(|m| m.id == n.id).count(), 1);
        assert_eq!(file_name("  "), file_name("..."));
        assert!(file_name(&"ñ".repeat(500)).len() <= NAME_BYTES);
    }

    #[test]
    fn a_link_is_written_through() {
        let d = TestDir::new("link");
        std::fs::create_dir(d.0.join("real")).unwrap();
        d.put("real/nota.md", "a");
        std::os::unix::fs::symlink("real/nota.md", d.0.join("Nota.md")).unwrap();
        let n = d.load().remove(0);
        write(n.id, "b", n.text.clone());
        d.sync();
        assert_eq!(d.get("real/nota.md").unwrap(), "b");
        assert!(d.0.join("Nota.md").symlink_metadata().unwrap().is_symlink());
    }

    #[test]
    fn trash_and_back() {
        let d = TestDir::new("trash");
        d.put("Uno dos.md", "a");
        let n = d.load().remove(0);
        pin(n.id, true);
        delete(n.id);
        d.sync();
        assert!(d.get("Uno dos.md").is_none() && list().is_empty());
        let info = std::fs::read_to_string(data_home().join("Trash/info/Uno dos.md.trashinfo")).unwrap();
        assert!(info.starts_with("[Trash Info]\nPath=/") && info.contains("/Uno%20dos.md\nDeletionDate="), "{info}");
        assert_eq!(undelete().unwrap().id, n.id);
        d.sync();
        assert_eq!(d.get("Uno dos.md").as_deref(), Some("a"));
        assert!(!data_home().join("Trash/info/Uno dos.md.trashinfo").exists());
        assert!(undelete().is_none());
        // Its name was taken meanwhile: both stay.
        delete(n.id);
        create("Uno dos");
        write(list()[0].id, "otra", "".into());
        assert_eq!(undelete().unwrap().title, "Uno dos 2");
        d.sync();
        assert_eq!((d.get("Uno dos.md").as_deref(), d.get("Uno dos 2.md").as_deref()), (Some("otra"), Some("a")));
        // The pin follows it.
        assert!(d.load().iter().any(|m| m.id == n.id && m.pinned));
        assert_eq!(percent(Path::new("/a b/ñ.md")), "/a%20b/%C3%B1.md");
    }

    #[test]
    fn search_ignores_case_and_accents() {
        let f = |t: &str, q: &str| find(t, &words(q)[0]).map(|r| t[r].to_owned());
        assert_eq!(f("Mañana café CON leche", "CAFE").as_deref(), Some("café"));
        assert_eq!(f("Mañana café", "manana").as_deref(), Some("Mañana"));
        assert_eq!(f("aab", "ab").as_deref(), Some("ab"));
        assert_eq!(f("abc", "abcd"), None);
        assert_eq!(words("  "), Vec::<Vec<char>>::new());
    }
}
