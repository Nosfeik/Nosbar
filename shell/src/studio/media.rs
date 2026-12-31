//! What the timeline shows of the videos and the sounds: a strip of small
//! frames and the peaks of each track. Made once, on another thread, and
//! kept in the project's `thumbs/`.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

use crate::editor::frame;
use crate::services::recorder::library::THUMBS;
use crate::services::recorder::render::child;
use crate::services::recorder::render::pointer::{Pointers, STYLES};
use crate::services::{guard, util};

/// Peaks per second.
pub const PEAKS: u32 = 100;
/// The most frames in a strip.
const FRAMES: u64 = 160;

/// Small frames side by side, one every `step` ms.
pub struct Strip {
    pub pm: Pixmap,
    pub w: u32,
    pub step: f64,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    /// A sound track of a file.
    Wave(PathBuf, u32),
    /// Frames of a video this high.
    Strip(PathBuf, u32),
}

#[derive(Clone)]
enum Made {
    Wave(Arc<Vec<u8>>),
    Strip(Arc<Strip>),
}

struct Job {
    key: Key,
    dir: PathBuf,
    len: u64,
    size: (u32, u32),
}

#[derive(Default)]
struct Shelf {
    /// None: asked for, or it can't be made.
    made: HashMap<Key, Option<Made>>,
    wanted: Vec<Job>,
    working: bool,
}

static SHELF: Mutex<Option<Shelf>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<Shelf>> {
    SHELF.lock().unwrap_or_else(|e| e.into_inner())
}

fn get(job: Job) -> Option<Made> {
    let mut g = lock();
    let shelf = g.get_or_insert_default();
    if let Some(m) = shelf.made.get(&job.key) {
        return m.clone();
    }
    shelf.made.insert(job.key.clone(), None);
    if cfg!(test) {
        return None;
    }
    // First asked, first made.
    shelf.wanted.insert(0, job);
    if !shelf.working {
        shelf.working = true;
        std::thread::spawn(work);
    }
    None
}

fn work() {
    loop {
        let job = {
            let mut g = lock();
            let shelf = g.get_or_insert_default();
            match shelf.wanted.pop() {
                Some(j) => j,
                None => {
                    shelf.working = false;
                    return;
                }
            }
        };
        let made = match &job.key {
            Key::Wave(file, track) => wave_of(&job.dir, file, *track).map(|v| Made::Wave(Arc::new(v))),
            Key::Strip(file, high) => strip_of(&job.dir, file, *high, job.len, job.size).map(|s| Made::Strip(Arc::new(s))),
        };
        let mut g = lock();
        let shelf = g.get_or_insert_default();
        shelf.made.insert(job.key, made);
        drop(g);
        super::wake();
    }
}

/// The peaks of a track, if they are ready.
pub fn wave(dir: &Path, file: &Path, track: u32) -> Option<Arc<Vec<u8>>> {
    let key = Key::Wave(file.to_path_buf(), track);
    match get(Job { key, dir: dir.to_path_buf(), len: 0, size: (0, 0) }) {
        Some(Made::Wave(w)) => Some(w),
        _ => None,
    }
}

/// The frames of a `len` ms video of `size`, `high` pixels high.
pub fn strip(dir: &Path, file: &Path, len: u64, size: (u32, u32), high: u32) -> Option<Arc<Strip>> {
    let key = Key::Strip(file.to_path_buf(), high);
    match get(Job { key, dir: dir.to_path_buf(), len, size }) {
        Some(Made::Strip(s)) => Some(s),
        _ => None,
    }
}

/// Another project: nothing of the last one stays in memory.
pub fn forget() {
    if let Some(s) = lock().as_mut() {
        s.made.clear();
        s.wanted.clear();
    }
}

/// Where something made of `file` is kept: another one if the file changes.
fn kept(dir: &Path, file: &Path, what: &str) -> PathBuf {
    let stamp = std::fs::metadata(file).ok().map(|m| (m.len(), m.modified().ok()));
    let h = crate::editor::hash_of((file, stamp));
    dir.join(THUMBS).join(format!("{what}-{h:016x}"))
}

/// Samples a second of the small copy of a track.
pub const RATE: u32 = 8000;

/// The small copy of a track, mono: what is heard while the playhead is
/// dragged. It is there once its wave is.
pub fn small(dir: &Path, file: &Path, track: u32) -> PathBuf {
    kept(dir, file, &format!("sound{track}"))
}

fn wave_of(dir: &Path, file: &Path, track: u32) -> Option<Vec<u8>> {
    let at = kept(dir, file, &format!("wave{track}"));
    let copy = small(dir, file, track);
    if let Some(v) = std::fs::read(&at).ok().filter(|_| copy.exists()) {
        return Some(v);
    }
    let mut child = child::command("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(file)
        .args(["-map", &format!("0:a:{track}"), "-ac", "1", "-ar", &RATE.to_string(), "-f", "s16le", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let mut all = Vec::new();
    let read = out.read_to_end(&mut all);
    let _ = child.wait();
    read.ok()?;
    let v = peaks(&all, (RATE / PEAKS) as usize);
    if guard::may_write(&at) {
        let _ = crate::settings::write_atomic(&copy, &all);
        let _ = crate::settings::write_atomic(&at, &v);
    }
    Some(v)
}

/// The loudest of every `n` samples, 0 to 255 on a scale that shows quiet
/// voices.
fn peaks(pcm: &[u8], n: usize) -> Vec<u8> {
    pcm.chunks(n * 2)
        .map(|c| {
            let top = c.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b).unsigned_abs()).max().unwrap_or(0);
            ((f32::from(top) / 32768.0).sqrt() * 255.0) as u8
        })
        .collect()
}

fn strip_of(dir: &Path, file: &Path, high: u32, len: u64, (w, h): (u32, u32)) -> Option<Strip> {
    let high = high.max(16) & !1;
    let wide = ((high as f32 * w.max(1) as f32 / h.max(1) as f32).round() as u32).clamp(16, 4 * high) & !1;
    let step = (len as f64 / FRAMES as f64).max(250.0);
    let n = ((len as f64 / step).ceil() as u32).max(1);
    let at = kept(dir, file, &format!("strip{high}")).with_extension("png");
    if let Some(pm) = Pixmap::load_png(&at).ok().filter(|pm| pm.width() == wide * n && pm.height() == high) {
        return Some(Strip { pm, w: wide, step });
    }
    let mut cmd = child::command("ffmpeg");
    cmd.args(["-v", "error", "-nostdin"]);
    // Long ones: only the whole frames in it, which are quick to get to.
    if step >= 1000.0 {
        cmd.args(["-skip_frame", "nokey"]);
    }
    let mut child = cmd
        .arg("-i")
        .arg(file)
        .args(["-an", "-vf", &format!("fps={:.6}:round=near,scale={wide}:{high}:flags=area", 1000.0 / step), "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let mut pm = Pixmap::new(wide * n, high)?;
    let (row, all) = ((wide * 4) as usize, (wide * n * 4) as usize);
    let mut one = vec![0u8; row * high as usize];
    let mut got = 0;
    for i in 0..n as usize {
        // Short of frames at the end: the last one stays.
        if out.read_exact(&mut one).is_ok() {
            got += 1;
        } else if got == 0 {
            break;
        }
        for y in 0..high as usize {
            pm.data_mut()[y * all + i * row..][..row].copy_from_slice(&one[y * row..][..row]);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    if got == 0 {
        return None;
    }
    if guard::may_write(&at) && at.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) {
        let _ = pm.save_png(&at);
    }
    Some(Strip { pm, w: wide, step })
}

/// The desktop's wallpaper, asked for on another thread every little while:
/// what is known of it now.
pub fn wallpaper() -> Option<PathBuf> {
    struct Known {
        path: Option<PathBuf>,
        at: Option<std::time::Instant>,
        asking: bool,
    }
    static KNOWN: Mutex<Known> = Mutex::new(Known { path: None, at: None, asking: false });
    fn known() -> MutexGuard<'static, Known> {
        KNOWN.lock().unwrap_or_else(|e| e.into_inner())
    }
    if cfg!(test) {
        return None;
    }
    let mut g = known();
    if !g.asking && g.at.is_none_or(|t| t.elapsed().as_secs() >= 5) {
        g.asking = true;
        std::thread::spawn(|| {
            let path = ask_wallpaper();
            let mut g = known();
            let new = g.path != path;
            *g = Known { path, at: Some(std::time::Instant::now()), asking: false };
            drop(g);
            if new {
                super::wake();
            }
        });
    }
    g.path.clone()
}

/// The same, asked for here and now.
pub fn ask_wallpaper() -> Option<PathBuf> {
    // The bar's own first, as the video has it (`render::back`): on Hyprland GNOME says another.
    let path = crate::services::wallpaper::current().filter(|p| p.is_file()).or_else(|| {
        let dark = crate::services::appearance::read().as_deref() == Some("dark");
        let key = if dark { "picture-uri-dark" } else { "picture-uri" };
        let out = util::command("gsettings").args(["get", "org.gnome.desktop.background", key]).stdin(Stdio::null()).output().ok();
        let said = out.map(|o| String::from_utf8_lossy(&o.stdout).trim().trim_matches('\'').to_owned()).unwrap_or_default();
        util::file_uri_to_path(&said).map(PathBuf::from).filter(|p| p.is_file())
    });
    // GNOME's own are SVG or JPEG XL, which `frame` does not read.
    path.filter(|p| frame::load(p).is_ok())
}

/// The pointer of `style`, `size` pixels big as the video has it, in the
/// middle of `w` by `h`; smaller if it does not fit.
pub fn pointer(style: &str, size: f32, w: u32, h: u32) -> Option<Pixmap> {
    // The desktop's has to be asked for: once.
    static SYSTEM: OnceLock<Pointers> = OnceLock::new();
    let own;
    let from = if STYLES.contains(&style) {
        own = Pointers::new(style);
        &own
    } else {
        SYSTEM.get_or_init(|| Pointers::new(style))
    };
    let pix = &from.get("default", size, 0.0)?.pix;
    let wide = pix.width() as usize;
    // Without its shadow, or it is not in the middle.
    let seen = pix.pixels().iter().enumerate().filter(|(_, p)| p.alpha() > 110).map(|(i, _)| (i % wide, i / wide));
    let (x0, y0, x1, y1) = seen.fold((usize::MAX, usize::MAX, 0, 0), |b, (x, y)| (b.0.min(x), b.1.min(y), b.2.max(x + 1), b.3.max(y + 1)));
    if x1 == 0 {
        return None;
    }
    let (bw, bh) = ((x1 - x0) as f32, (y1 - y0) as f32);
    let k = Pointers::fit(size).min(w as f32 / bw).min(h as f32 / bh);
    let to = |from: usize, much: f32, room: u32| (room as f32 - much * k) / 2.0 - from as f32 * k;
    let paint = PixmapPaint { quality: FilterQuality::Bicubic, ..Default::default() };
    let mut out = Pixmap::new(w, h)?;
    out.draw_pixmap(0, 0, pix.as_ref(), &paint, Transform::from_row(k, 0.0, 0.0, k, to(x0, bw, w), to(y0, bh, h)), None);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_pointer_is_whole_and_in_the_middle() {
        for style in STYLES {
            for (size, w, h) in [(24.0, 20, 26), (32.0, 27, 35), (32.0, 12, 12)] {
                let pm = pointer(style, size, w, h).unwrap();
                let ink: Vec<_> = pm.pixels().iter().enumerate().filter(|(_, p)| p.alpha() > 128).map(|(i, _)| (i as u32 % w, i as u32 / w)).collect();
                assert!(ink.len() as u32 > w * h / 6, "{style} at {size}");
                let mid = |v: Vec<u32>, room: u32| (*v.iter().min().unwrap() + v.iter().max().unwrap() + 1).abs_diff(room);
                assert!(mid(ink.iter().map(|p| p.0).collect(), w) < 3 && mid(ink.iter().map(|p| p.1).collect(), h) < 3, "{style} at {size}");
            }
        }
    }

    #[test]
    fn a_peak_is_the_loudest_of_its_samples() {
        let pcm: Vec<u8> = [0i16, 0, 0, -32768, 8192, 100].iter().flat_map(|s| s.to_le_bytes()).collect();
        assert_eq!(peaks(&pcm, 2), [0, 255, 127]);
        assert!(peaks(&[], 80).is_empty());
    }
}
