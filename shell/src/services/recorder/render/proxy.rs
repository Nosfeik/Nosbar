//! A small copy of a video where every frame stands alone (JPEG after JPEG
//! in one file, with an index), so any moment of it is a few ms away. Made
//! once in the background, next to the recording (`thumbs/`, safe to
//! delete), and usable up to where it has got. A long video keeps only its
//! key frames, one a second: they are all there in a moment, take little
//! room, and the frame that was asked for comes right after.

use std::fs::File;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufReader, BufWriter, Read, Write};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use super::child;
use super::decode;
use super::planes::Frame;
use super::probe::{Color, Video};

/// Its longest side, and the one of a copy to look at closely.
pub const SIDE: u32 = 960;
pub const SHARP: u32 = 1920;
/// Longer than this (ms), only key frames.
const LONG: u64 = 4 * 60_000;
/// Longer than this, key frames first: until the rest is made, they do.
const SOME: u64 = 40_000;

/// Frames a second it keeps, of all of them and of the key ones.
fn rate(v: &Video) -> f64 {
    (4000.0 / v.len.max(1) as f64 * 1000.0).clamp(15.0, 30.0).min(v.fps as f64)
}

fn key_rate(v: &Video) -> f64 {
    (3600.0 / v.len.max(1) as f64 * 1000.0).min(1.0)
}

/// Its size: even, at most `side` long, never bigger than the video.
fn small(v: &Video, side: u32) -> (u32, u32) {
    let s = (side as f64 / v.width as f64).min(side as f64 / v.height as f64).min(1.0);
    let even = |n: u32| (((n as f64 * s / 2.0).round() as u32) * 2).max(2);
    (even(v.width), even(v.height))
}

#[derive(Default)]
struct State {
    /// Offset and length of each frame; the same as the one before when
    /// nothing moved.
    index: Vec<(u64, u32)>,
    /// The key frames, where there is something else to come.
    keys: Vec<(u64, u32)>,
    child: Option<Child>,
    gone: bool,
}

pub struct Proxy {
    file: File,
    fps: f64,
    key_fps: f64,
    color: Color,
    state: Arc<Mutex<State>>,
    last: Option<((u64, u32), Arc<Frame>)>,
    /// Its name until it is whole.
    part: Option<PathBuf>,
}

impl Drop for Proxy {
    /// Half a copy is worth nothing the next time: stop making it.
    fn drop(&mut self) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.gone = true;
        if let Some(c) = &mut s.child {
            let _ = c.kill();
        }
        // Here, and not only where it is made: this may be the last thing
        // the process does. Once it is whole it has another name.
        if let Some(p) = &self.part {
            let _ = std::fs::remove_file(p);
        }
    }
}

fn pack(index: &[(u64, u32)]) -> Vec<u8> {
    index.iter().flat_map(|(at, len)| at.to_le_bytes().into_iter().chain(len.to_le_bytes())).collect()
}

fn unpack(bytes: &[u8], size: u64) -> Option<Vec<(u64, u32)>> {
    if bytes.is_empty() || !bytes.len().is_multiple_of(12) {
        return None;
    }
    let one = |b: &[u8]| (u64::from_le_bytes(b[..8].try_into().unwrap_or_default()), u32::from_le_bytes(b[8..].try_into().unwrap_or_default()));
    let index: Vec<_> = bytes.chunks_exact(12).map(one).collect();
    index.iter().all(|(at, len)| at.saturating_add(*len as u64) <= size).then_some(index)
}

/// The name says which video it is of: another file, another copy.
fn name(file: &Path, side: u32) -> Option<String> {
    let m = std::fs::metadata(file).ok()?;
    let mut h = DefaultHasher::new();
    (file, m.len(), m.mtime(), m.mtime_nsec(), side, 2u32).hash(&mut h);
    Some(format!("proxy-{:016x}", h.finish()))
}

impl Proxy {
    pub fn open(file: &Path, video: &Video, dir: &Path, side: u32) -> Option<Proxy> {
        // Two frames are not worth it.
        if video.len < 200 {
            return None;
        }
        std::fs::create_dir_all(dir).ok()?;
        let base = dir.join(name(file, side)?);
        let (pics, idx) = (base.with_extension("mjpg"), base.with_extension("idx"));
        let color = Color { full: true, ..if video.plain { video.color } else { Color::default() } };
        let key_fps = key_rate(video);
        let long = video.len > LONG;
        let fps = if long { key_fps } else { rate(video) };
        let state = Arc::new(Mutex::new(State::default()));
        if let (Ok(f), Ok(bytes)) = (File::open(&pics), std::fs::read(&idx)) {
            let size = f.metadata().map_or(0, |m| m.len());
            if let Some(index) = unpack(&bytes, size) {
                state.lock().unwrap_or_else(|e| e.into_inner()).index = index;
                return Some(Proxy { file: f, fps, key_fps, color, state, last: None, part: None });
            }
        }
        forget_halves(dir);
        static N: AtomicU32 = AtomicU32::new(0);
        let part = base.with_extension(format!("part{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let out = File::options().read(true).write(true).create(true).truncate(true).open(&part).ok()?;
        let read = out.try_clone().ok()?;
        let half = part.clone();
        let (src, video, held) = (file.to_path_buf(), video.clone(), state.clone());
        let work = move || {
            let mut out = Pages { to: BufWriter::with_capacity(1 << 20, out), at: 0 };
            let done = if long {
                make(&src, &video, side, &mut out, &held, true, |s| &mut s.index)
            } else {
                (video.len < SOME || make(&src, &video, side, &mut out, &held, true, |s| &mut s.keys)) && make(&src, &video, side, &mut out, &held, false, |s| &mut s.index)
            };
            let index = {
                let mut s = held.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(mut c) = s.child.take() {
                    child::end(&mut c);
                }
                pack(&s.index)
            };
            if done && std::fs::rename(&part, &pics).is_ok() {
                let _ = std::fs::write(&idx, index);
            } else {
                let _ = std::fs::remove_file(&part);
            }
        };
        std::thread::Builder::new().name("rec-proxy".into()).spawn(work).ok()?;
        Some(Proxy { file: read, fps, key_fps, color, state, last: None, part: Some(half) })
    }

    /// The copy of the frame at `t` ms, if it is made already.
    pub fn at(&mut self, t: f64) -> Option<Arc<Frame>> {
        let k = |fps: f64| (t.max(0.0) * fps / 1000.0 + 0.02) as usize;
        let place = {
            let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            *s.index.get(k(self.fps)).or_else(|| s.keys.get(k(self.key_fps)))?
        };
        if let Some((p, f)) = &self.last {
            if *p == place {
                return Some(f.clone());
            }
        }
        let mut bytes = vec![0; place.1 as usize];
        self.file.read_exact_at(&mut bytes, place.0).ok()?;
        let f = Arc::new(jpeg(&bytes, self.color)?);
        self.last = Some((place, f.clone()));
        Some(f)
    }
}

/// The file of a copy while it is written.
struct Pages {
    to: BufWriter<File>,
    at: u64,
}

/// Run ffmpeg over the whole video, writing its frames to `out` as they come
/// and where they are to the list `to` says. False: it did not end well.
#[allow(clippy::too_many_arguments)]
fn make(src: &Path, video: &Video, side: u32, out: &mut Pages, held: &Mutex<State>, keys: bool, to: fn(&mut State) -> &mut Vec<(u64, u32)>) -> bool {
    let (w, h) = small(video, side);
    let matrix = if video.plain { "" } else { ":out_color_matrix=bt709" };
    let fps = if keys { key_rate(video) } else { rate(video) };
    let filter = format!("fps=fps={fps:.6}:start_time={:.6},scale={w}:{h}:flags=area:out_range=full{matrix},format=yuvj420p", video.start);
    // Behind what the editor is doing meanwhile.
    let mut cmd = child::command("nice");
    cmd.args(["-n", "10", "ffmpeg", "-hide_banner", "-loglevel", "error", "-nostdin"])
        .args(["-skip_frame", if keys { "nokey" } else { "default" }, "-copyts", "-i"])
        .arg(decode::input(src))
        .args(["-map", "0:v:0", "-an", "-sn", "-dn", "-vf", &filter, "-fps_mode", "passthrough"])
        .args(["-c:v", "mjpeg", "-q:v", "5", "-f", "image2pipe", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let Ok(mut child) = child::spawn(cmd) else { return false };
    let Some(pipe) = child.stdout.take() else {
        child::end(&mut child);
        return false;
    };
    decode::widen(&pipe);
    {
        let mut s = held.lock().unwrap_or_else(|e| e.into_inner());
        if s.gone {
            let _ = child.kill();
        }
        s.child = Some(child);
    }
    let mut pics = Pictures { from: BufReader::with_capacity(1 << 20, pipe), buf: vec![] };
    let mut before = vec![];
    // Written but not flushed: not to be read yet.
    let mut waiting: Vec<(u64, u32)> = vec![];
    while let Some(pic) = pics.next() {
        if pic != before {
            if out.to.write_all(&pic).is_err() {
                return false;
            }
            out.at += pic.len() as u64;
            before = pic;
        }
        waiting.push((out.at - before.len() as u64, before.len() as u32));
        if waiting.len() >= 15 {
            if out.to.flush().is_err() {
                return false;
            }
            to(&mut held.lock().unwrap_or_else(|e| e.into_inner())).append(&mut waiting);
        }
    }
    if out.to.flush().is_err() {
        return false;
    }
    let mut s = held.lock().unwrap_or_else(|e| e.into_inner());
    to(&mut s).append(&mut waiting);
    let child = s.child.take();
    let gone = s.gone;
    let some = !to(&mut s).is_empty();
    drop(s);
    child.is_some_and(|mut c| c.wait().is_ok_and(|st| st.success())) && !gone && some
}

/// JPEG after JPEG out of a pipe.
struct Pictures<R> {
    from: R,
    buf: Vec<u8>,
}

impl<R: Read> Pictures<R> {
    fn next(&mut self) -> Option<Vec<u8>> {
        // Up to its end mark (FF D9): inside the picture an FF is always
        // followed by something else.
        let mut seen = 0;
        loop {
            if let Some(i) = self.buf[seen..].windows(2).position(|w| w == [0xff, 0xd9]) {
                let rest = self.buf.split_off(seen + i + 2);
                return Some(std::mem::replace(&mut self.buf, rest));
            }
            seen = self.buf.len().saturating_sub(1);
            let old = self.buf.len();
            self.buf.resize(old + (1 << 16), 0);
            let n = self.from.read(&mut self.buf[old..]).unwrap_or(0);
            self.buf.truncate(old + n);
            if n == 0 {
                return None;
            }
        }
    }
}

/// A picture of the copy as planes.
fn jpeg(bytes: &[u8], color: Color) -> Option<Frame> {
    use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::YCbCr);
    let mut dec = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    let px = dec.decode().ok()?;
    let (w, h) = dec.dimensions()?;
    if px.len() < w * h * 3 {
        return None;
    }
    let mut f = Frame::flat(w as u32, h as u32, 0);
    f.color = color;
    let px = px.as_chunks::<3>().0;
    for (o, p) in f.plane_mut(0).0.iter_mut().zip(px) {
        *o = p[0];
    }
    for i in 1..3 {
        let (plane, cw, _) = f.plane_mut(i);
        for (y, row) in plane.chunks_exact_mut(cw).enumerate() {
            let from = &px[(y * 2).min(h - 1) * w..];
            for (o, p) in row.iter_mut().zip(from[..w].iter().step_by(2)) {
                *o = p[i];
            }
        }
    }
    Some(f)
}

/// Copies that whoever was making them did not live to finish.
fn forget_halves(dir: &Path) {
    for p in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        let half = p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("proxy-"));
        let whose = p.extension().and_then(|e| e.to_str()).and_then(|e| e.strip_prefix("part")).map(|e| e.split('-').next().unwrap_or(e));
        if half && whose.is_some_and(child::gone) {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Copies of imported videos that nobody opened in a while.
pub fn forget_old(dir: &Path) {
    let old = std::time::Duration::from_secs(14 * 24 * 3600);
    let stale = |p: &PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e > old));
    let ours = |p: &PathBuf| p.file_name().map(|n| n.to_string_lossy()).is_some_and(|n| n.starts_with("proxy-") || n.starts_with("person-"));
    for p in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        if ours(&p) && stale(&p) {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_told_apart_in_the_stream() {
        let mut p = Pictures { from: &[1, 2, 0xff, 0xd9, 0xff, 0, 3, 0xff, 0xd9, 9, 9][..], buf: vec![] };
        assert_eq!(p.next(), Some(vec![1, 2, 0xff, 0xd9]));
        assert_eq!(p.next(), Some(vec![0xff, 0, 3, 0xff, 0xd9]));
        // Cut short: not a picture.
        assert_eq!(p.next(), None);
    }

    #[test]
    fn the_index_is_kept_and_checked() {
        let index = vec![(0, 10), (0, 10), (10, 5)];
        assert_eq!(unpack(&pack(&index), 15), Some(index.clone()));
        assert_eq!(unpack(&pack(&index), 14), None, "the file is shorter than that");
        assert_eq!(unpack(&[1, 2, 3], 100), None);
        assert_eq!(unpack(&[], 100), None);
    }
}
