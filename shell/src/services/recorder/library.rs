//! The recordings there are: one folder each (`NAME.nosrec`) inside the
//! recorder's folder, with its project, its videos and what the editor keeps
//! of them in `thumbs/`. Reading, writing, making and throwing them away; no
//! windows here.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::project::{Clip, Piece, Project, EXT, FILE, VERSION};
use super::render::{child, probe};
use crate::services::{guard, util};
use crate::settings::tr;

pub const THUMBS: &str = "thumbs";
const COVER: &str = "cover.png";
pub const SCREEN: &str = "screen.mkv";
/// What can be brought in as a clip, and as a sound.
pub const VIDEOS: [&str; 8] = ["mp4", "mkv", "webm", "mov", "avi", "m4v", "gif", "ts"];
pub const SOUNDS: [&str; 8] = ["mp3", "wav", "flac", "ogg", "opus", "m4a", "aac", "oga"];

/// A recording of the library.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub dir: PathBuf,
    pub name: String,
    /// How long its video is now, ms.
    pub len: u64,
    pub when: SystemTime,
    /// Its clips have a sound, a camera.
    pub sound: bool,
    pub camera: bool,
    /// The recordings of other folders that its video shows.
    pub uses: Vec<PathBuf>,
    /// What its folder takes, bytes.
    pub size: u64,
    /// When its video last went out, if it ever did.
    pub out: Option<SystemTime>,
    /// The folder it was put in, inside the recorder's; empty: none.
    pub group: String,
}

/// Where the recordings are: `recorder.folder`, or Nosbar in the videos.
pub fn folder() -> PathBuf {
    // The setting is the recorder's (`services/recorder/take`).
    let set = crate::settings::current().to_json()["recorder.folder"].as_str().map(str::to_owned).unwrap_or_default();
    crate::services::prefs::folder(&set).unwrap_or_else(|| crate::services::screenshot::record::video_dir().join("Nosbar"))
}

pub fn is_project(dir: &Path) -> bool {
    dir.extension().is_some_and(|e| e == EXT) && (dir.join(FILE).is_file() || dir.join(SCREEN).is_file())
}

/// `NAME` of `…/NAME.nosrec`.
pub fn name(dir: &Path) -> String {
    dir.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn list(folder: &Path) -> Vec<Item> {
    dirs(folder).into_iter().filter_map(|(dir, group)| item(&dir, folder, group)).collect()
}

/// The recordings of `folder` and the ones of the folders in it, each with
/// the name of its own.
fn dirs(folder: &Path) -> Vec<(PathBuf, String)> {
    let inside = |d: &Path| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
    let mut out = Vec::new();
    for d in inside(folder) {
        let name = d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if is_project(&d) {
            out.push((d, String::new()));
        } else if !name.starts_with('.') && d.extension().is_none_or(|e| e != EXT) {
            out.extend(inside(&d).into_iter().filter(|d| is_project(d)).map(|d| (d, name.clone())));
        }
    }
    out
}

/// What everything in `dir` takes.
pub fn size(dir: &Path) -> u64 {
    let one = |e: std::fs::DirEntry| match e.metadata() {
        Ok(m) if m.is_dir() => size(&e.path()),
        Ok(m) if m.is_file() => m.len(),
        _ => 0,
    };
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(one).sum()
}

fn item(dir: &Path, folder: &Path, group: String) -> Option<Item> {
    // Without its file its length is asked of the video.
    let p = match std::fs::read(dir.join(FILE)) {
        Ok(b) => serde_json::from_slice(&b).ok(),
        Err(_) => read(dir).ok(),
    };
    let p: Project = p.unwrap_or_default();
    let len = p.timeline.iter().map(|x| x.to.saturating_sub(x.from) as f64 / f64::from(if x.speed > 0.0 { x.speed } else { 1.0 })).sum::<f64>();
    let first = p.clips.first().map(video).unwrap_or_else(|| dir.join(SCREEN));
    // When it was recorded, not when it was last touched here.
    let when = [first, dir.join(FILE)].iter().find_map(|f| std::fs::metadata(f).and_then(|m| m.modified()).ok())?;
    Some(Item {
        name: name(dir),
        len: len as u64,
        when,
        sound: p.clips.iter().any(|c| c.system.is_some() || c.mic.is_some()),
        camera: p.clips.iter().any(|c| c.camera),
        uses: uses(&p, dir),
        size: size(dir),
        out: last_out(dir, folder),
        group,
        dir: dir.to_path_buf(),
    })
}

/// The files a recording went out in.
const OUT: &str = "exports.json";

#[derive(serde::Serialize, serde::Deserialize)]
struct Out {
    file: String,
    /// Seconds since 1970.
    when: u64,
    bytes: u64,
}

fn outs(dir: &Path) -> Vec<Out> {
    std::fs::read(dir.join(OUT)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// The recording of `dir` was exported to `file`.
pub fn went_out(dir: &Path, file: &Path) {
    /// It says when, it is not a history.
    const KEPT: usize = 20;
    let at = dir.join(OUT);
    if !is_project(dir) || !guard::may_write(&at) {
        return;
    }
    let file = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
    let bytes = std::fs::metadata(&file).map_or(0, |m| m.len());
    let when = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let new = Out { file: file.to_string_lossy().into_owned(), when, bytes };
    let mut all = outs(dir);
    all.retain(|o| o.file != new.file);
    all.push(new);
    all.drain(..all.len().saturating_sub(KEPT));
    let done = serde_json::to_vec_pretty(&all).map_err(|e| e.to_string()).and_then(|t| crate::settings::write_atomic(&at, t));
    if let Err(e) = done {
        eprintln!("nosbar: recorder: {}: {e}", at.display());
    }
}

/// When it last went out. The ones from before it was written down left a file
/// with their name among the recordings.
fn last_out(dir: &Path, folder: &Path) -> Option<SystemTime> {
    let said = outs(dir).iter().map(|o| o.when).max().map(|s| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(s));
    said.or_else(|| {
        let of = |ext: &str| std::fs::metadata(folder.join(format!("{}.{ext}", name(dir)))).and_then(|m| m.modified()).ok();
        ["mp4", "mov", "webm", "gif"].into_iter().filter_map(of).max()
    })
}

fn uses(p: &Project, own: &Path) -> Vec<PathBuf> {
    let played = p.clips.iter().filter(|c| p.timeline.iter().any(|x| x.clip == c.id));
    let mut out: Vec<PathBuf> = played.map(|c| PathBuf::from(&c.dir)).filter(|d| !d.as_os_str().is_empty() && d != own).collect();
    out.sort();
    out.dedup();
    out
}

/// The video of a clip.
pub fn video(c: &Clip) -> PathBuf {
    if c.dir.is_empty() { PathBuf::from(&c.file) } else { Path::new(&c.dir).join(&c.file) }
}

// ---------------------------------------------------------------- the project file

/// The project of `dir`. One without its file, or with one that cannot be
/// read, starts again from its video.
pub fn read(dir: &Path) -> Result<Project, String> {
    let file = dir.join(FILE);
    let mut p = match std::fs::read(&file) {
        Ok(bytes) => match serde_json::from_slice::<Project>(&bytes) {
            Ok(p) => p,
            Err(e) => {
                // What was in it is not thrown away.
                eprintln!("nosbar: recorder: {}: {e}", file.display());
                if guard::may_write(&file) {
                    let _ = std::fs::rename(&file, dir.join(format!("{FILE}.broken")));
                }
                Project::default()
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Project::default(),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    if p.clips.is_empty() {
        let clip = scan(dir)?;
        p.timeline = vec![Piece { clip: clip.id, from: 0, to: clip.len, ..Piece::default() }];
        if p.zooms.is_empty() {
            p.zooms = super::render::marked(&clip, crate::services::prefs::get().recorder.zoom);
        }
        p.motion = crate::services::prefs::get().recorder.motion;
        p.fresh = true;
        p.clips = vec![clip];
    }
    p.version = VERSION;
    at_home(&mut p, dir);
    Ok(p)
}

/// The project of `dir` could not be read and nothing is written since:
/// what `read` gave is a new one.
pub fn was_broken(dir: &Path) -> bool {
    !dir.join(FILE).exists() && dir.join(format!("{FILE}.broken")).exists()
}

/// Its own recording is in `dir`, wherever the folder was when it was made.
/// Only its own: every recording has its video under the same name, and one
/// of another folder that is gone is not this one.
pub fn at_home(p: &mut Project, dir: &Path) {
    let here = dir.to_string_lossy().into_owned();
    if p.clips.iter().any(|c| c.dir == here && video(c).is_file()) {
        return;
    }
    // The first one is the one the project was made with.
    let lost = |c: &&Clip| !c.dir.is_empty() && c.dir != here && !video(c).is_file() && dir.join(&c.file).is_file();
    let Some(own) = p.clips.iter().filter(lost).min_by_key(|c| c.id).cloned() else { return };
    // If it was taken out of the project, that one is of somewhere else.
    if probe(&dir.join(&own.file)).is_ok_and(|v| v.len.abs_diff(own.len) > 100) {
        return;
    }
    moved(p, &own.dir, &here);
}

/// The clip of a folder that has its videos and no project.
fn scan(dir: &Path) -> Result<Clip, String> {
    let mut c = probe(&dir.join(SCREEN))?;
    c.dir = dir.to_string_lossy().into_owned();
    c.file = SCREEN.into();
    c.camera = dir.join("camera.mkv").is_file();
    c.cursor = dir.join("cursor.jsonl").is_file();
    Ok(c)
}

/// Which version of its file is there: `None` without one.
pub type Stamp = Option<(SystemTime, u64)>;

pub fn stamp(dir: &Path) -> Stamp {
    let m = std::fs::metadata(dir.join(FILE)).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// `ours` with what somebody else changed in the file since `base`. What was
/// changed on both sides stays as here.
pub fn merged(base: &Project, ours: &Project, theirs: &Project) -> Project {
    let of = |p: &Project| serde_json::to_value(p).ok();
    let (Some(base), Some(mut out), Some(theirs)) = (of(base), of(ours), of(theirs)) else { return ours.clone() };
    if let (Some(out), Some(theirs)) = (out.as_object_mut(), theirs.as_object()) {
        for (k, v) in theirs {
            if out.get(k) == base.get(k) {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    serde_json::from_value(out).unwrap_or_else(|_| ours.clone())
}

/// `f` when a file of a folder is written, until it is dropped.
pub struct Watch(std::sync::Arc<std::os::fd::OwnedFd>, i32);

impl Watch {
    /// The project file of `dir`.
    pub fn new(dir: &Path, f: impl Fn() + Send + 'static) -> Option<Self> {
        Self::of(&dir.join(FILE), f)
    }

    /// Any file, which may not be there yet.
    pub fn of(file: &Path, f: impl Fn() + Send + 'static) -> Option<Self> {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        use std::os::unix::ffi::{OsStrExt, OsStringExt};
        let name = std::ffi::CString::new(file.parent()?.as_os_str().as_bytes()).ok()?;
        let file = file.file_name()?.to_owned().into_vec();
        let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
        if fd < 0 {
            return None;
        }
        let fd = std::sync::Arc::new(unsafe { OwnedFd::from_raw_fd(fd) });
        let id = unsafe { libc::inotify_add_watch(fd.as_raw_fd(), name.as_ptr(), libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO) };
        if id < 0 {
            return None;
        }
        let its = fd.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                let n = unsafe { libc::read(its.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
                if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                let Some(events) = usize::try_from(n).ok().and_then(|n| buf.get(..n)).filter(|b| !b.is_empty()) else { return };
                match told(events, &file) {
                    // The watch is gone.
                    None => return,
                    Some(true) => f(),
                    Some(false) => {}
                }
            }
        });
        Some(Watch(fd, id))
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // It ends the thread, which reads that it is gone.
        use std::os::fd::AsRawFd;
        unsafe { libc::inotify_rm_watch(self.0.as_raw_fd(), self.1) };
    }
}

/// `file` is among these events; `None`: there will be no more.
fn told(mut events: &[u8], file: &[u8]) -> Option<bool> {
    let mut mine = false;
    while let Some(head) = events.get(..16) {
        let at = |i: usize| u32::from_ne_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
        let (mask, len) = (at(4), at(12) as usize);
        if mask & libc::IN_IGNORED != 0 {
            return None;
        }
        let name = events.get(16..16 + len).unwrap_or_default();
        mine |= name.split(|b| *b == 0).next() == Some(file);
        events = events.get(16 + len..).unwrap_or_default();
    }
    Some(mine)
}

pub fn write(dir: &Path, p: &Project) -> Result<(), String> {
    let file = dir.join(FILE);
    if !guard::may_write(&file) {
        return Ok(());
    }
    // Thrown away or called something else: it is not made again.
    if !dir.is_dir() {
        return Err(format!("{}: {}", dir.display(), tr("ya no está", "no longer there")));
    }
    let text = serde_json::to_vec_pretty(p).map_err(|e| e.to_string())?;
    crate::settings::write_atomic(&file, text)
}

// ---------------------------------------------------------------- media

/// How long a sound file is, ms.
pub fn sound_len(file: &Path) -> Result<u64, String> {
    let out = child::command("ffprobe")
        .args(["-v", "error", "-select_streams", "a:0", "-show_entries", "stream=index:format=duration", "-of", "default=nk=1:nw=1"])
        .arg(file)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("ffprobe: {e}"))?;
    let said = String::from_utf8_lossy(&out.stdout);
    // The index of the track, then the length.
    let all: Vec<&str> = said.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    match all.as_slice() {
        [_, len, ..] => len.parse::<f64>().map(|s| (s * 1000.0) as u64).map_err(|e| e.to_string()),
        _ => Err(format!("{}: no sound in it", file.display())),
    }
}

/// The picture of a recording in the library, made the first time.
pub fn cover(dir: &Path) -> Option<PathBuf> {
    let out = dir.join(THUMBS).join(COVER);
    let p: Project = std::fs::read(dir.join(FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let clip = p.timeline.first().and_then(|x| p.clips.iter().find(|c| c.id == x.clip).map(|c| (video(c), x.from, x.to)));
    let (video, from, to) = clip.unwrap_or_else(|| (dir.join(SCREEN), 0, 0));
    let new = |f: &Path| std::fs::metadata(f).and_then(|m| m.modified()).ok();
    if new(&out).is_some_and(|c| new(&video).is_none_or(|v| c >= v)) {
        return Some(out);
    }
    if !guard::may_write(&out) {
        return None;
    }
    std::fs::create_dir_all(out.parent()?).ok()?;
    // Past the first moment, that is often a window closing.
    let at = (from + 1000.min((to.saturating_sub(from)) / 3)) as f64 / 1000.0;
    let ok = child::command("ffmpeg")
        .args(["-v", "error", "-y", "-ss", &format!("{at:.3}"), "-i"])
        .arg(&video)
        .args(["-frames:v", "1", "-vf", "scale='min(640,iw)':-2"])
        .arg(&out)
        .stdin(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    (ok && out.is_file()).then_some(out)
}

// ---------------------------------------------------------------- the folder

/// A name a folder can have, None if nothing is left of it.
pub fn clean(name: &str) -> Option<String> {
    let s: String = name.chars().map(|c| if c == '/' || c.is_control() { ' ' } else { c }).collect();
    let s = s.trim().trim_start_matches('.').trim();
    let s: String = s.chars().take(120).collect();
    (!s.is_empty()).then_some(s)
}

/// `folder/NAME.nosrec`, or `NAME 2`, `NAME 3`… if it is taken.
pub fn free(folder: &Path, name: &str) -> PathBuf {
    let one = |n: &str| folder.join(format!("{n}.{EXT}"));
    std::iter::once(one(name)).chain((2..10_000).map(|i| one(&format!("{name} {i}")))).find(|p| !p.exists()).unwrap_or_else(|| one(name))
}

/// Give it another name. The projects of `root` that use its video follow it.
pub fn rename(root: &Path, dir: &Path, to: &str) -> Result<PathBuf, String> {
    let to = clean(to).ok_or("empty name")?;
    if to == name(dir) {
        return Ok(dir.to_path_buf());
    }
    let folder = dir.parent().ok_or("bad path")?;
    let new = free(folder, &to);
    if !guard::may_write(&new) {
        return Err("not in a test".into());
    }
    put(root, dir, &new)?;
    Ok(new)
}

/// Into the folder `group` of the ones there are in `root`, or out of any if it
/// is empty. One that is left with nothing goes away.
pub fn move_to(root: &Path, dir: &Path, group: &str) -> Result<PathBuf, String> {
    ours(dir)?;
    let folder = match group {
        "" => root.to_path_buf(),
        g => root.join(clean(g.trim_end_matches(&format!(".{EXT}"))).ok_or("empty name")?),
    };
    let from = dir.parent().ok_or("bad path")?;
    if from == folder {
        return Ok(dir.to_path_buf());
    }
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let new = free(&folder, &name(dir));
    put(root, dir, &new)?;
    if from != root {
        // Only an empty one is taken out.
        let _ = std::fs::remove_dir(from);
    }
    Ok(new)
}

/// The recording `dir` is `new` from now on, and whoever uses it knows.
fn put(root: &Path, dir: &Path, new: &Path) -> Result<(), String> {
    std::fs::rename(dir, new).map_err(|e| format!("{}: {e}", dir.display()))?;
    let (old, here) = (dir.to_string_lossy().into_owned(), new.to_string_lossy().into_owned());
    for (d, _) in dirs(root) {
        let Some(mut p) = std::fs::read(d.join(FILE)).ok().and_then(|b| serde_json::from_slice::<Project>(&b).ok()) else { continue };
        if moved(&mut p, &old, &here) {
            write(&d, &p)?;
        }
    }
    Ok(())
}

/// The recording `old` is `new` now: the clips of `p` that are its. False:
/// it has none.
pub fn moved(p: &mut Project, old: &str, new: &str) -> bool {
    let mut some = false;
    for c in p.clips.iter_mut().filter(|c| !c.dir.is_empty() && c.dir == old) {
        c.dir = new.to_owned();
        some = true;
    }
    some
}

/// What was moved between two versions of a project file: the same clip,
/// somewhere else.
pub fn moves(before: &Project, after: &Project) -> Vec<(String, String)> {
    let same = |a: &Clip, b: &Clip| (a.id, &a.file, a.len) == (b.id, &b.file, b.len) && a.dir != b.dir && !b.dir.is_empty();
    let of = |a: &Clip| after.clips.iter().find(|b| same(a, b)).map(|b| (a.dir.clone(), b.dir.clone()));
    before.clips.iter().filter(|a| !a.dir.is_empty()).filter_map(of).collect()
}

/// Only a folder of ours is thrown away.
fn ours(dir: &Path) -> Result<(), String> {
    if !is_project(dir) {
        return Err(format!("{}: not a recording", dir.display()));
    }
    if !guard::may_write(dir) {
        return Err("not in a test".into());
    }
    Ok(())
}

/// For good, where there is no trash to put it in.
pub fn erase(dir: &Path) -> Result<(), String> {
    ours(dir)?;
    std::fs::remove_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))
}

/// To the trash.
pub fn discard(dir: &Path) -> Result<(), String> {
    ours(dir)?;
    let out = util::command("gio").arg("trash").arg(dir).stdin(std::process::Stdio::null()).output().map_err(|e| format!("gio: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
}

/// The same recording once more, with its own videos: what is done to one is
/// not seen in the other.
pub fn duplicate(dir: &Path) -> Result<PathBuf, String> {
    ours(dir)?;
    let folder = dir.parent().ok_or("bad path")?;
    let new = free(folder, &name(dir));
    if !guard::may_write(&new) {
        return Err("not in a test".into());
    }
    let mut p = read(dir)?;
    // With another name until all of it is there.
    let half = folder.join(format!(".{}.{}.part", name(&new), std::process::id()));
    let made = copy(dir, &half).and_then(|()| {
        let (old, here) = (dir.to_string_lossy(), new.to_string_lossy());
        moved(&mut p, &old, &here);
        write(&half, &p)?;
        std::fs::rename(&half, &new).map_err(|e| format!("{}: {e}", new.display()))
    });
    if made.is_err() {
        let _ = std::fs::remove_dir_all(&half);
    }
    made.map(|()| new)
}

/// The files of a recording, but its project and what is made of them again.
/// Where the disk can share them (btrfs, XFS) they take no room.
fn copy(from: &Path, to: &Path) -> Result<(), String> {
    let said = |f: &Path, e: std::io::Error| format!("{}: {e}", f.display());
    std::fs::create_dir_all(to).map_err(|e| said(to, e))?;
    for f in std::fs::read_dir(from).map_err(|e| said(from, e))?.flatten() {
        let (path, name) = (f.path(), f.file_name());
        if !path.is_file() || name.to_string_lossy().starts_with(FILE) {
            continue;
        }
        let new = to.join(name);
        std::fs::copy(&path, &new).map_err(|e| said(&path, e))?;
        // When it was recorded is the same.
        if let Ok(when) = f.metadata().and_then(|m| m.modified()) {
            let _ = std::fs::File::options().write(true).open(&new).and_then(|f| f.set_modified(when));
        }
    }
    Ok(())
}

/// A project of its own for a video from somewhere else, which stays there;
/// `look`: how it starts.
pub fn import(file: &Path, folder: &Path, look: impl FnOnce(&mut Project)) -> Result<PathBuf, String> {
    let file = std::path::absolute(file).map_err(|e| e.to_string())?;
    let clip = probe(&file)?;
    let stem = file.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = free(folder, &clean(&stem).unwrap_or_else(|| "Video".into()));
    if !guard::may_write(&dir) {
        return Err("not in a test".into());
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let set = crate::services::prefs::get().recorder;
    let mut p = Project {
        version: VERSION,
        timeline: vec![Piece { clip: clip.id, from: 0, to: clip.len, ..Piece::default() }],
        clips: vec![clip],
        motion: set.motion,
        blur: set.zoom_blur.clamp(0.0, 1.0),
        ..Project::default()
    };
    look(&mut p);
    write(&dir, &p)?;
    Ok(dir)
}

/// The clips of `other` that can go in another project, in the order they
/// play there.
pub fn clips(dir: &Path) -> Result<Vec<Clip>, String> {
    let p = read(dir)?;
    let mut out: Vec<Clip> = Vec::new();
    for x in &p.timeline {
        if let Some(c) = p.clips.iter().find(|c| c.id == x.clip && c.still.is_none()).filter(|c| !out.iter().any(|o| o.id == c.id)) {
            out.push(c.clone());
        }
    }
    Ok(out)
}

/// Since when.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Since {
    #[default]
    Ever,
    Today,
    Week,
    Month,
}

impl Since {
    /// Midnight of today, of Monday, of the first.
    fn start(self, now: chrono::DateTime<chrono::Local>) -> Option<SystemTime> {
        use chrono::Datelike;
        let day = now.date_naive();
        let from = match self {
            Since::Ever => return None,
            Since::Today => day,
            Since::Week => day - chrono::Days::new(u64::from(day.weekday().num_days_from_monday())),
            Since::Month => day.with_day(1)?,
        };
        from.and_hms_opt(0, 0, 0)?.and_local_timezone(chrono::Local).earliest().map(Into::into)
    }
}

/// Which ones are seen.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Filter {
    pub since: Since,
    /// Exported ones, or the ones that never were.
    pub out: Option<bool>,
    /// The ones of a folder.
    pub group: Option<String>,
}

impl Filter {
    pub fn takes(&self, i: &Item, now: chrono::DateTime<chrono::Local>) -> bool {
        self.since.start(now).is_none_or(|t| i.when >= t) && self.out.is_none_or(|o| o == i.out.is_some()) && self.group.as_ref().is_none_or(|g| *g == i.group)
    }
}

/// The folders there are.
pub fn groups(items: &[Item]) -> Vec<String> {
    let mut v: Vec<String> = items.iter().map(|i| i.group.clone()).filter(|g| !g.is_empty()).collect();
    v.sort_by_key(|g| g.to_lowercase());
    v.dedup();
    v
}

/// How the library is sorted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    Newest,
    Oldest,
    Name,
    Longest,
}

/// The ones that have every word of `query`, sorted.
pub fn search<'a>(items: &'a [Item], query: &str, sort: Sort) -> Vec<&'a Item> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut v: Vec<&Item> = items
        .iter()
        .filter(|i| {
            let n = i.name.to_lowercase();
            words.iter().all(|w| n.contains(w.as_str()))
        })
        .collect();
    v.sort_by(|a, b| match sort {
        Sort::Newest => b.when.cmp(&a.when),
        Sort::Oldest => a.when.cmp(&b.when),
        Sort::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        Sort::Longest => b.len.cmp(&a.len),
    });
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nosbar-lib-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn recording(folder: &Path, name: &str) -> PathBuf {
        let dir = folder.join(format!("{name}.nosrec"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(SCREEN), b"x").unwrap();
        let clip = Clip { id: 1, dir: dir.to_string_lossy().into_owned(), file: SCREEN.into(), len: 4_000, mic: Some(0), ..Clip::default() };
        let p = Project { clips: vec![clip], timeline: vec![Piece { clip: 1, to: 4_000, speed: 2.0, ..Piece::default() }], ..Project::default() };
        write(&dir, &p).unwrap();
        dir
    }

    #[test]
    fn a_project_is_read_back_and_a_broken_one_is_kept() {
        let f = scratch("rw");
        let dir = recording(&f, "a");
        assert_eq!(read(&dir).unwrap().timeline[0].speed, 2.0);
        // Half a file.
        std::fs::write(dir.join(FILE), "{\"clips\": [").unwrap();
        // Its video is no video here: said, not made up.
        assert!(read(&dir).is_err());
        assert!(dir.join("project.json.broken").is_file() && was_broken(&dir));
        write(&dir, &Project::default()).unwrap();
        assert!(!was_broken(&dir));
        std::fs::remove_dir_all(&f).unwrap();
    }

    #[test]
    fn what_others_change_in_the_file_is_kept() {
        let base = Project { timeline: vec![Piece { clip: 1, to: 4_000, ..Piece::default() }], ..Project::default() };
        let (mut ours, mut theirs) = (base.clone(), base.clone());
        ours.timeline[0].to = 3_000;
        ours.frame.radius = 9.0;
        theirs.frame.radius = 1.0;
        theirs.captions.on = true;
        let m = merged(&base, &ours, &theirs);
        assert_eq!((m.timeline[0].to, m.frame.radius, m.captions.on), (3_000, 9.0, true));
        assert_eq!(merged(&base, &base, &theirs), theirs);
    }

    #[test]
    fn a_project_file_that_is_written_is_told() {
        let f = scratch("watch");
        let dir = recording(&f, "a");
        let (tell, told) = std::sync::mpsc::channel();
        let w = Watch::new(&dir, move || tell.send(()).unwrap_or(())).unwrap();
        std::fs::write(dir.join("other"), b"x").unwrap();
        assert!(told.recv_timeout(Duration::from_millis(60)).is_err());
        let before = stamp(&dir);
        write(&dir, &Project::default()).unwrap();
        assert!(told.recv_timeout(Duration::from_secs(5)).is_ok());
        assert_ne!(stamp(&dir), before);
        // The thread ends with it.
        drop(w);
        while told.try_recv().is_ok() {}
        assert_eq!(told.recv_timeout(Duration::from_secs(5)), Err(std::sync::mpsc::RecvTimeoutError::Disconnected));
        std::fs::remove_dir_all(&f).unwrap();
    }

    #[test]
    fn any_file_is_told_as_it_is_written_whole() {
        let f = scratch("watch_of");
        let (tell, told) = std::sync::mpsc::channel();
        let _w = Watch::of(&f.join("settings.toml"), move || tell.send(()).unwrap_or(())).unwrap();
        crate::settings::write_atomic(&f.join("another.toml"), "a").unwrap();
        assert!(told.recv_timeout(Duration::from_millis(60)).is_err());
        crate::settings::write_atomic(&f.join("settings.toml"), "a").unwrap();
        assert!(told.recv_timeout(Duration::from_secs(5)).is_ok());
        std::fs::remove_dir_all(&f).unwrap();
    }

    #[test]
    fn a_moved_folder_finds_its_video_and_the_others_follow_a_name() {
        let f = scratch("mv");
        let (a, b) = (recording(&f, "a"), recording(&f, "b"));
        let mut p = read(&b).unwrap();
        p.clips.push(Clip { id: 2, ..read(&a).unwrap().clips[0].clone() });
        write(&b, &p).unwrap();
        let new = rename(&f, &a, " De/mo ").unwrap();
        assert_eq!(new, f.join("De mo.nosrec"));
        assert_eq!(read(&b).unwrap().clips[1].dir, new.to_string_lossy());
        assert_eq!(read(&new).unwrap().clips[0].dir, new.to_string_lossy());
        // Moved by hand.
        let far = f.join("far.nosrec");
        std::fs::rename(&new, &far).unwrap();
        assert_eq!(read(&far).unwrap().clips[0].dir, far.to_string_lossy());
        // One of another folder that is gone is not its own video, which has
        // the same name.
        let mut p = read(&far).unwrap();
        p.clips.push(Clip { id: 2, dir: f.join("gone.nosrec").to_string_lossy().into_owned(), ..p.clips[0].clone() });
        write(&far, &p).unwrap();
        assert_eq!(read(&far).unwrap().clips, p.clips);
        let again = f.join("again.nosrec");
        std::fs::rename(&far, &again).unwrap();
        let q = read(&again).unwrap();
        assert_eq!((q.clips[0].dir.as_str(), &q.clips[1]), (again.to_string_lossy().as_ref(), &p.clips[1]));
        std::fs::rename(&again, &far).unwrap();
        // A name that is taken.
        assert_eq!(rename(&f, &far, "b").unwrap(), f.join("b 2.nosrec"));
        assert!(rename(&f, &b, " /. ").is_err());
        std::fs::remove_dir_all(&f).unwrap();
    }

    #[test]
    fn a_duplicate_has_its_own_videos() {
        let f = scratch("twice");
        let a = recording(&f, "a");
        std::fs::create_dir_all(a.join(THUMBS)).unwrap();
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        std::fs::File::options().write(true).open(a.join(SCREEN)).unwrap().set_modified(old).unwrap();
        let b = duplicate(&a).unwrap();
        assert_eq!((name(&b).as_str(), name(&duplicate(&a).unwrap()).as_str()), ("a 2", "a 3"));
        assert_eq!((read(&b).unwrap().clips[0].dir.as_str(), std::fs::read(b.join(SCREEN)).unwrap()), (b.to_str().unwrap(), b"x".to_vec()));
        assert!(!b.join(THUMBS).exists() && list(&f).iter().all(|i| i.when == old));
        // One goes, the other is whole; nothing half made is left.
        erase(&a).unwrap();
        assert!(video(&read(&b).unwrap().clips[0]).is_file());
        assert_eq!(std::fs::read_dir(&f).unwrap().count(), 2);
        assert!(duplicate(&f).is_err());
        std::fs::remove_dir_all(&f).unwrap();
    }

    #[test]
    fn who_uses_a_recording_is_known() {
        let f = scratch("uses");
        let (a, b) = (recording(&f, "a"), recording(&f, "b"));
        let mut p = read(&b).unwrap();
        p.clips.push(Clip { id: 2, ..read(&a).unwrap().clips[0].clone() });
        write(&b, &p).unwrap();
        let of = |n: &str| list(&f).into_iter().find(|i| i.name == n).unwrap().uses;
        assert!(of("b").is_empty(), "it is not on its timeline");
        p.timeline.push(Piece { clip: 2, to: 1_000, ..Piece::default() });
        write(&b, &p).unwrap();
        assert_eq!((of("a"), of("b")), (vec![], vec![a.clone()]));
        // Gone for good: only what is a recording.
        assert!(erase(&f).is_err() && erase(&a).is_ok() && !a.exists());
        std::fs::remove_dir_all(&f).unwrap();
    }

    #[test]
    fn the_list_is_searched_and_sorted() {
        let f = scratch("ls");
        recording(&f, "One");
        recording(&f, "two words");
        std::fs::create_dir_all(f.join("other")).unwrap();
        let mut all = list(&f);
        assert_eq!(all.len(), 2);
        assert!(all.iter().all(|i| i.len == 2_000 && i.sound && !i.camera));
        all.sort_by(|a, b| a.name.cmp(&b.name));
        all[0].when = SystemTime::UNIX_EPOCH;
        all[1].when = SystemTime::UNIX_EPOCH + Duration::from_secs(9);
        all[0].len = 9;
        let names = |q, s| search(&all, q, s).into_iter().map(|i| i.name.as_str()).collect::<Vec<_>>();
        assert_eq!(names("", Sort::Newest), ["two words", "One"]);
        assert_eq!(names("", Sort::Oldest), ["One", "two words"]);
        assert_eq!(names("", Sort::Name), ["One", "two words"]);
        assert_eq!(names("", Sort::Longest), ["two words", "One"]);
        assert_eq!(names("WORDS tw", Sort::Name), ["two words"]);
        assert!(names("three", Sort::Name).is_empty());
        std::fs::remove_dir_all(&f).unwrap();
    }

    #[test]
    fn one_goes_into_a_folder_and_the_others_still_find_it() {
        let f = scratch("group");
        let (a, b) = (recording(&f, "a"), recording(&f, "b"));
        let mut p = read(&b).unwrap();
        p.clips.push(Clip { id: 2, ..read(&a).unwrap().clips[0].clone() });
        write(&b, &p).unwrap();
        let of = |n: &str| list(&f).into_iter().find(|i| i.name == n).unwrap();
        let there = move_to(&f, &a, "Work/x").unwrap();
        assert_eq!((there.clone(), of("a").group), (f.join("Work x/a.nosrec"), "Work x".into()));
        assert_eq!(read(&b).unwrap().clips[1].dir, there.to_string_lossy());
        assert_eq!(read(&there).unwrap().clips[0].dir, there.to_string_lossy());
        // Its own name is taken there.
        let again = recording(&f, "a");
        assert_eq!(move_to(&f, &again, "Work x").unwrap(), f.join("Work x/a 2.nosrec"));
        assert_eq!(groups(&list(&f)), ["Work x"]);
        // One that is in a folder is renamed there, and followed too.
        let new = rename(&f, &there, "c").unwrap();
        assert_eq!((new.clone(), read(&b).unwrap().clips[1].dir.clone()), (f.join("Work x/c.nosrec"), new.to_string_lossy().into_owned()));
        // Out of it; the folder goes with the last one.
        assert_eq!(move_to(&f, &new, "").unwrap(), f.join("c.nosrec"));
        assert!(f.join("Work x").is_dir());
        move_to(&f, &f.join("Work x/a 2.nosrec"), "").unwrap();
        assert!(!f.join("Work x").exists() && list(&f).len() == 3);
        assert!(move_to(&f, &f, "z").is_err() && move_to(&f, &b, " . ").is_err());
        std::fs::remove_dir_all(&f).unwrap();
    }

    #[test]
    fn it_is_known_what_went_out_and_what_it_takes() {
        let f = scratch("outs");
        let (a, b) = (recording(&f, "a"), recording(&f, "b"));
        let of = |n: &str| list(&f).into_iter().find(|i| i.name == n).unwrap();
        assert_eq!((of("a").out, of("b").out), (None, None));
        let was = of("a").size;
        std::fs::create_dir_all(a.join(THUMBS)).unwrap();
        std::fs::write(a.join(THUMBS).join("x"), [0; 1000]).unwrap();
        assert_eq!(of("a").size, was + 1000);
        for _ in 0..3 {
            went_out(&a, &f.join("somewhere.gif"));
        }
        assert!(outs(&a).len() == 1 && of("a").out.is_some());
        // From before: a file with its name.
        std::fs::write(f.join("b.webm"), b"x").unwrap();
        assert!(of("b").out.is_some());
        went_out(&f, &b);
        assert!(!f.join(OUT).exists(), "not a recording");
        std::fs::remove_dir_all(&f).unwrap();
    }

    #[test]
    fn the_filters_are_of_the_calendar() {
        use chrono::TimeZone;
        let at = |d, h| chrono::Local.with_ymd_and_hms(2026, 12, d, h, 0, 0).unwrap();
        // A Saturday.
        let now = at(26, 12);
        let of = |d, h| Item { dir: PathBuf::new(), name: String::new(), len: 0, when: at(d, h).into(), sound: false, camera: false, uses: vec![], size: 0, out: None, group: "x".into() };
        let seen = |since, i: &Item| Filter { since, ..Filter::default() }.takes(i, now);
        for (i, today, week, month) in [(of(26, 0), true, true, true), (of(25, 23), false, true, true), (of(21, 0), false, true, true), (of(20, 23), false, false, true)] {
            assert_eq!((seen(Since::Today, &i), seen(Since::Week, &i), seen(Since::Month, &i), seen(Since::Ever, &i)), (today, week, month, true), "{:?}", i.when);
        }
        let i = of(1, 0);
        let by = |out, group: Option<&str>| Filter { out, group: group.map(Into::into), ..Filter::default() }.takes(&i, now);
        assert!(by(Some(false), Some("x")) && !by(Some(true), None) && !by(None, Some("")));
    }

    #[test]
    fn names_a_folder_can_have() {
        assert_eq!(clean(" ../x/y\n").as_deref(), Some("x y"));
        assert_eq!(clean(" . "), None);
        assert_eq!(clean("Demo de la app").as_deref(), Some("Demo de la app"));
    }
}
