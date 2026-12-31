//! What the timeline sounds like from a moment on, for the preview: the mix
//! of the export, played by pw-cat. The picture goes with this clock.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use super::{cut, media};
use crate::services::recorder::library;
use crate::services::recorder::project::Project;
use crate::services::recorder::render::child;
use crate::services::recorder::render::sound::{Mixer, RATE};
use crate::services::guard;

/// From the first bytes to the speakers.
const LATENCY: Duration = Duration::from_millis(60);

/// The sound from a moment on, until it is dropped.
pub struct Player {
    /// When the first of it is heard.
    heard: Arc<OnceLock<Instant>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn end(mut c: Child) {
    let _ = c.kill();
    let _ = c.wait();
}

impl Player {
    pub fn start(p: &Arc<Project>, t: f64) -> Player {
        let me = Player { heard: Default::default(), stop: Default::default() };
        if cfg!(test) || !guard::sound_allowed("play the preview") {
            let _ = me.heard.set(Instant::now());
            return me;
        }
        let (p, heard, stop) = (p.clone(), me.heard.clone(), me.stop.clone());
        std::thread::spawn(move || {
            if let Err(e) = play(&p, t, &heard, &stop) {
                eprintln!("nosbar: recorder: sound: {e}");
            }
            // The picture goes on without it.
            let _ = heard.set(Instant::now());
        });
        me
    }

    /// How long it has been playing; None while it gets ready.
    pub fn elapsed(&self) -> Option<Duration> {
        self.heard.get().map(|t| Instant::now().saturating_duration_since(*t))
    }

    /// It takes too long: the picture starts.
    pub fn give_up(&self) {
        let _ = self.heard.set(Instant::now());
    }
}

fn play(p: &Project, t: f64, heard: &OnceLock<Instant>, stop: &AtomicBool) -> Result<(), String> {
    let mut mix = Mixer::now(p, t.max(0.0) as u64);
    if !mix.sounds() {
        return Ok(());
    }
    let mut to = child::command("pw-cat")
        .args(["--playback", "--raw", "--rate", &RATE.to_string(), "--channels", "2", "--format", "f32", "--latency", "40ms", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("pw-cat: {e}"))?;
    let mut into = to.stdin.take().ok_or("no pipe")?;
    // Little at a time, and the pipe short: it stops at once.
    unsafe {
        use std::os::fd::AsRawFd;
        libc::fcntl(into.as_raw_fd(), libc::F_SETPIPE_SZ, 16 * 1024);
    }
    let mut some = [0f32; 1024];
    let mut bytes = Vec::with_capacity(some.len() * 4);
    while !stop.load(Ordering::Relaxed) {
        let n = mix.read(&mut some);
        bytes.clear();
        bytes.extend(some[..n].iter().flat_map(|v| v.to_le_bytes()));
        if n == 0 || into.write_all(&bytes).is_err() {
            break;
        }
        let _ = heard.set(Instant::now() + LATENCY);
    }
    drop(into);
    if stop.load(Ordering::Relaxed) {
        end(to);
    } else {
        // What is left in the pipe is still heard.
        let _ = to.wait();
    }
    Ok(())
}

// ---------------------------------------------------------------- scrubbing

/// What is heard of each moment the playhead is dragged over, ms.
const GRAIN: u64 = 50;
/// Still for this long: silence, and nothing left running.
const STILL: u32 = 8;

type Moment = (Arc<Project>, PathBuf, f64);

static DRAGGED: Mutex<(Option<Moment>, bool)> = Mutex::new((None, false));

fn dragged() -> MutexGuard<'static, (Option<Moment>, bool)> {
    DRAGGED.lock().unwrap_or_else(|e| e.into_inner())
}

/// The playhead is being dragged and is at `t`: a bit of what sounds there.
pub fn scrub(p: &Arc<Project>, dir: &Path, t: f64) {
    if cfg!(test) || !guard::sound_allowed("play the preview") {
        return;
    }
    let mut d = dragged();
    d.0 = Some((p.clone(), dir.to_path_buf(), t));
    if !std::mem::replace(&mut d.1, true) {
        drop(d);
        std::thread::spawn(|| {
            if let Err(e) = grains() {
                eprintln!("nosbar: recorder: sound: {e}");
                dragged().1 = false;
            }
        });
    }
}

/// `n` samples of the small copies at `t`, as loud as they are there.
fn grain(p: &Project, dir: &Path, t: f64, n: usize) -> Vec<i16> {
    use std::os::unix::fs::FileExt;
    let mut mixed = vec![0.0f32; n];
    let mut add = |file: &Path, track: u32, from: f64, volume: f32| {
        let mut b = vec![0u8; n * 2];
        let at = (from.max(0.0) / 1000.0 * f64::from(media::RATE)) as u64 * 2;
        let got = std::fs::File::open(media::small(dir, file, track)).and_then(|f| f.read_at(&mut b, at)).unwrap_or(0);
        for (m, s) in mixed.iter_mut().zip(b[..got & !1].as_chunks::<2>().0) {
            *m += f32::from(i16::from_le_bytes(*s)) * volume;
        }
    };
    if let Some((i, c)) = cut::at(p, t) {
        let piece = &p.timeline[i];
        if let Some(clip) = p.clips.iter().find(|c| c.id == piece.clip) {
            for (track, volume) in [(clip.system, piece.system_volume), (clip.mic, piece.mic_volume)] {
                if let Some(track) = track.filter(|_| volume > 0.0) {
                    add(&library::video(clip), track, c, volume);
                }
            }
        }
    }
    for s in &p.sounds {
        let (at, end) = (s.at as f64, (s.at + s.to.saturating_sub(s.from)) as f64);
        if (at..end).contains(&t) && s.volume > 0.0 {
            add(Path::new(&s.file), 0, s.from as f64 + t - at, s.volume);
        }
    }
    // Its ends do not click.
    let edge = (n / 8).max(1);
    let soft = |i: usize| (i.min(n - 1 - i) as f32 / edge as f32).min(1.0);
    mixed.iter().enumerate().map(|(i, v)| (v * soft(i)).clamp(-32768.0, 32767.0) as i16).collect()
}

fn grains() -> Result<(), String> {
    let mut to = child::command("pw-cat")
        .args(["--playback", "--raw", "--rate", &media::RATE.to_string(), "--channels", "1", "--format", "s16", "--latency", "30ms", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("pw-cat: {e}"))?;
    let Some(mut into) = to.stdin.take() else { return Err("no pipe".into()) };
    let n = (u64::from(media::RATE) * GRAIN / 1000) as usize;
    let (mut last, mut still) = (f64::NAN, 0);
    loop {
        let started = Instant::now();
        let now = {
            let mut d = dragged();
            let now = d.0.take().filter(|m| m.2 != last);
            if now.is_none() {
                still += 1;
                if still > STILL {
                    d.1 = false;
                    break;
                }
            }
            now
        };
        let sound = now.map_or_else(|| vec![0; n], |(p, dir, t)| {
            (last, still) = (t, 0);
            grain(&p, &dir, t, n)
        });
        let bytes: Vec<u8> = sound.iter().flat_map(|s| s.to_le_bytes()).collect();
        if into.write_all(&bytes).is_err() {
            dragged().1 = false;
            break;
        }
        std::thread::sleep(Duration::from_millis(GRAIN).saturating_sub(started.elapsed()));
    }
    drop(into);
    end(to);
    Ok(())
}
