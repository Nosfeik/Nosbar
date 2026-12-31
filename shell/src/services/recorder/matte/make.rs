//! The copy: a gray video as long as the webcam's, white where somebody is.

use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use super::net::{Net, Room};
use super::refine::{self, Planes, Said, REACH};
use super::Model;
use crate::services::recorder::render::raw::{input, probe, rate, Frame, Stream, Video, Want};
use crate::services::recorder::render::child;
use crate::settings::tr;

/// Changes when the same video would come out different.
const MADE: u32 = 1;
const NAME: &str = "person-";
/// As wide or as tall as it is made: what is seen of it is a bubble.
const SIDE: f64 = 640.0;

/// Where the matte of `camera` goes, made by `m`.
fn place(camera: &Path, dir: &Path, m: &Model) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let stamp = std::fs::metadata(camera).ok().map(|m| (m.len(), m.modified().ok()))?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    // By its name and not all of its path: a project can be moved.
    (MADE, m.id, camera.file_name(), stamp).hash(&mut h);
    Some(dir.join(format!("{NAME}{:016x}.mkv", h.finish())))
}

/// The matte, if there is one already.
pub fn ready(camera: &Path, dir: &Path, m: &Model) -> Option<PathBuf> {
    place(camera, dir, m).filter(|p| p.is_file())
}

/// The matte, made now if it has to be.
pub fn copy(camera: &Path, dir: &Path, m: &Model, progress: &dyn Fn(f32), stop: &AtomicBool) -> Result<PathBuf, String> {
    // One at a time: whoever comes second finds it made.
    static ONE: Mutex<()> = Mutex::new(());
    let at = place(camera, dir, m).ok_or_else(|| format!("{}: {}", camera.display(), tr("no está", "not found")))?;
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if at.is_file() {
        return Ok(at);
    }
    if !crate::services::guard::may_write(&at) {
        return Err(format!("{}: not in test mode", at.display()));
    }
    let net = m.load()?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    forget_halves(dir);
    let part = dir.join(format!(".{NAME}{}.part", std::process::id()));
    let done = make(camera, &net, &part, progress, stop).and_then(|()| std::fs::rename(&part, &at).map_err(|e| format!("{}: {e}", at.display())));
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done.map(|()| at)
}

/// What a process that did not end left half way.
fn forget_halves(dir: &Path) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        let whose = name.strip_prefix('.').and_then(|n| n.strip_prefix(NAME)).and_then(|n| n.strip_suffix(".part"));
        if whose.is_some_and(child::gone) {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

/// Its size: even, never bigger than the webcam's.
fn size(v: &Video) -> (u32, u32) {
    let s = (SIDE / v.width.max(v.height) as f64).min(1.0);
    let even = |n: u32| (((n as f64 * s / 2.0).round() as u32) * 2).max(16);
    (even(v.width), even(v.height))
}

fn threads() -> usize {
    (std::thread::available_parallelism().map_or(2, |n| n.get()) / 2).clamp(1, 8)
}

/// `f` of each of `n`, in order, on as many threads as `hands` there are.
fn all<S: Send, T: Send>(hands: &mut [S], n: usize, f: impl Fn(&mut S, usize) -> T + Sync) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let out: Mutex<Vec<Option<T>>> = Mutex::new((0..n).map(|_| None).collect());
    std::thread::scope(|s| {
        for hand in hands {
            let (next, out, f) = (&next, &out, &f);
            s.spawn(move || {
                // Behind what is being used meanwhile.
                // SAFETY: a plain call about this thread.
                unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) };
                loop {
                    let i = next.fetch_add(1, Relaxed);
                    if i >= n {
                        break;
                    }
                    let made = f(hand, i);
                    out.lock().unwrap_or_else(|e| e.into_inner())[i] = Some(made);
                }
            });
        }
    });
    out.into_inner().unwrap_or_else(|e| e.into_inner()).into_iter().flatten().collect()
}

fn planes(f: &Frame) -> Planes<'_> {
    Planes { w: f.w, h: f.h, y: f.plane(0).0, u: f.plane(1).0, v: f.plane(2).0, full: f.color.full, sd: f.color.sd }
}

fn make(camera: &Path, net: &Net, out: &Path, progress: &dyn Fn(f32), stop: &AtomicBool) -> Result<(), String> {
    let video = probe(camera)?;
    let (w, h) = size(&video);
    let fps = video.fps as f64;
    let count = ((video.len as f64 * fps / 1000.0).ceil() as u64).max(1);
    let hands = threads();
    let batch = hands * 4;
    let want = Want { file: camera.to_path_buf(), video, from: 0.0, fps, size: Some((w, h)), ahead: batch, looped: false };
    let mut from = Stream::open(want, 0, &Arc::default());
    let mut cmd = child::command("ffmpeg");
    cmd.args(["-v", "error", "-nostdin", "-y", "-f", "rawvideo", "-pix_fmt", "yuvj420p", "-s", &format!("{w}x{h}"), "-r", &rate(fps), "-i", "pipe:0"]);
    cmd.args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "12", "-g", "30", "-pix_fmt", "yuvj420p", "-color_range", "pc", "-threads", "2", "-f", "matroska"]);
    cmd.arg(input(out)).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut enc = child::spawn(cmd).map_err(|e| format!("ffmpeg: {e}"))?;
    let mut to = enc.stdin.take().ok_or("no pipe")?;
    let mut rooms: Vec<Room> = (0..hands).map(|_| Room::default()).collect();
    let no_color = vec![128u8; Frame::bytes(w, h) - (w * h) as usize];
    // The pictures that are still looked at, from number `first`.
    let mut kept: VecDeque<(Arc<Frame>, Said)> = VecDeque::new();
    let (mut first, mut read, mut written, mut ended) = (0, 0, 0, false);
    let mut go = || -> Result<(), String> {
        while written < count && !(ended && written == read) {
            if stop.load(Relaxed) {
                return Err(crate::services::recorder::voice::fetch::stopped());
            }
            let mut new = vec![];
            while new.len() < batch && !ended {
                match (read < count).then(|| from.each()).flatten() {
                    Some(f) => new.push(f),
                    None => ended = true,
                }
                read += u64::from(!ended);
            }
            let said = all(&mut rooms, new.len(), |room, i| refine::say(net, room, planes(&new[i])));
            kept.extend(new.into_iter().zip(said));
            // All but the last ones, that still wait for what comes after.
            let whole = if ended { read } else { read.saturating_sub(REACH as u64) };
            let all_said: Vec<&Said> = kept.iter().map(|k| &k.1).collect();
            let mattes = all(&mut rooms, (whole - written) as usize, |_, i| {
                let at = (written - first) as usize + i;
                let near = at.saturating_sub(REACH)..(at + REACH + 1).min(kept.len());
                refine::matte(&all_said[near.clone()], at - near.start, (net.w, net.h), planes(&kept[at].0))
            });
            for m in &mattes {
                to.write_all(m).and_then(|()| to.write_all(&no_color)).map_err(|e| format!("ffmpeg: {e}"))?;
            }
            written = whole;
            while first + (REACH as u64) < written {
                kept.pop_front();
                first += 1;
            }
            progress((written as f32 / count as f32).min(1.0));
        }
        if written == 0 { Err(format!("ffmpeg: {}", camera.display())) } else { Ok(()) }
    };
    let went = go();
    drop(to);
    if went.is_err() {
        child::end(&mut enc);
        return went;
    }
    if enc.wait().is_ok_and(|s| s.success()) { Ok(()) } else { Err(format!("ffmpeg: {}", out.display())) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_order_whoever_does_it() {
        let mut hands = [0usize; 3];
        assert_eq!(all(&mut hands, 100, |h, i| { *h += 1; i * 2 }), (0..100).map(|i| i * 2).collect::<Vec<_>>());
        assert_eq!(hands.iter().sum::<usize>(), 100);
        assert!(all(&mut hands, 0, |_, i| i).is_empty());
    }

    #[test]
    fn a_matte_for_each_camera_and_model() {
        let dir = std::env::temp_dir().join(format!("nosbar-matte-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (cam, other) = (dir.join("camera.mkv"), Model { id: "other", ..super::super::MODEL });
        std::fs::write(&cam, "x").unwrap();
        let at = place(&cam, &dir, &super::super::MODEL).unwrap();
        assert!(at.starts_with(&dir) && place(&cam, &dir, &super::super::MODEL) == Some(at.clone()));
        assert_ne!(place(&cam, &dir, &other), Some(at.clone()));
        assert_eq!((ready(&cam, &dir, &super::super::MODEL), place(&dir.join("none.mkv"), &dir, &other)), (None, None));
        std::fs::write(&at, "x").unwrap();
        assert_eq!(ready(&cam, &dir, &super::super::MODEL), Some(at));
        std::fs::write(&cam, "xy").unwrap();
        assert_eq!(ready(&cam, &dir, &super::super::MODEL), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
