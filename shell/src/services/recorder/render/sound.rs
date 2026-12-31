//! The sound of a project: what the system and the microphone recorded in
//! each piece, at its speed and with its pitch, and the sounds added to it.
//! Mixed as it is read, so the length of the video does not matter.
//!
//! The microphone goes without its noise if its clip says so (`clean`), and
//! through a limiter: a loud voice is held down, not cut.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Stdio};
use std::sync::Arc;

use super::super::project::{Clip, Project};
use super::{child, clean};
use super::decode::input;
use super::probe::{self, Video};
use super::timeline::Timeline;

pub const RATE: u32 = 48_000;
/// Voices opened before their turn: starting ffmpeg takes a moment.
const EARLY: u64 = 4 * RATE as u64;
/// So a cut does not click.
const EDGE: u64 = RATE as u64 / 250;

/// The most the microphone gets to: under what `read` rounds off.
const TOP: f32 = 0.84;

/// One track of one file for a while.
struct Voice {
    start: u64,
    len: u64,
    file: PathBuf,
    track: u32,
    /// Where it starts: on the clock of the file (a recording), or from the
    /// beginning of its sound.
    from: f64,
    clock: bool,
    mono: bool,
    speed: f64,
    volume: f32,
    /// A voice: never over `TOP`.
    held: bool,
    /// Keeps `file` there, whoever deletes it.
    _open: Option<Arc<std::fs::File>>,
    /// It goes on from the voice before, or into the one after.
    joined: (bool, bool),
    running: Option<(Child, ChildStdout)>,
    ended: bool,
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.close();
    }
}

impl Voice {
    fn close(&mut self) {
        if let Some((mut c, _)) = self.running.take() {
            child::end(&mut c);
        }
    }

    fn filter(&self) -> String {
        let mut f = if self.clock { format!("asetpts=PTS-{:.6}/TB,", self.from) } else { String::new() };
        // Silence where the track has nothing, before it starts too.
        f += &format!("aresample={RATE}:async=1:first_pts=0");
        if self.mono {
            // As loud on both sides: ffmpeg would take 3 dB off.
            f += ",pan=stereo|c0=c0|c1=c0";
        }
        let mut s = self.speed;
        while s < 0.5 {
            f += ",atempo=0.5";
            s /= 0.5;
        }
        // In one go it would skip some of the sound over twice as fast.
        while s > 2.0 {
            f += ",atempo=2.0";
            s /= 2.0;
        }
        if (s - 1.0).abs() > 1e-6 {
            f += &format!(",atempo={s:.6}");
        }
        if self.held {
            // It looks 5 ms ahead, and is not late for it.
            f += &format!(",volume={:.4},alimiter=limit={TOP}:attack=5:release=80:level=0:latency=1", self.volume);
        }
        f
    }

    fn open(&mut self) {
        if self.running.is_some() || self.ended {
            return;
        }
        let mut cmd = child::command("ffmpeg");
        cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
        if self.clock {
            cmd.args(["-seek_timestamp", "1", "-copyts"]);
        }
        let secs = self.len as f64 / RATE as f64 * self.speed + 0.5;
        cmd.args(["-ss", &format!("{:.6}", self.from), "-t", &format!("{secs:.3}"), "-i"]).arg(input(&self.file));
        cmd.args(["-map", &format!("0:a:{}", self.track), "-vn", "-sn", "-dn", "-af", &self.filter()]);
        cmd.args(["-ac", "2", "-ar", &RATE.to_string(), "-f", "f32le", "pipe:1"]);
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        match child::spawn(cmd) {
            Ok(mut c) => match c.stdout.take() {
                Some(out) => self.running = Some((c, out)),
                None => self.ended = true,
            },
            Err(_) => self.ended = true,
        }
    }

    /// Add to `out` (stereo) what sounds from `at` samples of the video on.
    fn add(&mut self, at: u64, out: &mut [f32], bytes: &mut Vec<u8>) {
        let frames = out.len() as u64 / 2;
        let (a, b) = (self.start.max(at), (self.start + self.len).min(at + frames));
        if a >= b {
            return;
        }
        self.open();
        bytes.resize(((b - a) * 8) as usize, 0);
        let mut got = 0;
        while let Some((_, pipe)) = self.running.as_mut().filter(|_| got < bytes.len()) {
            match pipe.read(&mut bytes[got..]) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        if got < bytes.len() {
            // Shorter than the picture: silence from here on.
            self.close();
            self.ended = true;
        }
        let out = &mut out[((a - at) * 2) as usize..];
        let volume = if self.held { 1.0 } else { self.volume };
        for (i, (o, s)) in out.as_chunks_mut::<2>().0.iter_mut().zip(bytes[..got].as_chunks::<8>().0).enumerate() {
            let n = a + i as u64 - self.start;
            let edge = |far: u64, joined: bool| if joined || far >= EDGE { 1.0 } else { far as f32 / EDGE as f32 };
            let k = volume * edge(n, self.joined.0) * edge(self.len - 1 - n, self.joined.1);
            o[0] += f32::from_le_bytes([s[0], s[1], s[2], s[3]]) * k;
            o[1] += f32::from_le_bytes([s[4], s[5], s[6], s[7]]) * k;
        }
    }
}

fn samples(ms: f64) -> u64 {
    (ms * RATE as f64 / 1000.0).round().max(0.0) as u64
}

fn volume(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, 4.0) } else { 0.0 }
}

/// The way to a file we have open, for the programs we start.
fn held(f: &std::fs::File) -> PathBuf {
    use std::os::fd::AsRawFd;
    PathBuf::from(format!("/proc/{}/fd/{}", std::process::id(), f.as_raw_fd()))
}

/// The video file of a clip.
pub fn file(clip: &Clip) -> PathBuf {
    if clip.dir.is_empty() { PathBuf::from(&clip.file) } else { Path::new(&clip.dir).join(&clip.file) }
}

/// The finished sound of a project, from a moment on: stereo, 48 kHz.
pub struct Mixer {
    voices: Vec<Voice>,
    at: u64,
    end: u64,
    bytes: Vec<u8>,
}

impl Mixer {
    /// `at`: where on the timeline to start, ms. It waits for the clean copy
    /// of a microphone that has none yet.
    pub fn new(p: &Project, at: u64) -> Mixer {
        Mixer::with(p, at, &|c| clean::copy(c).unwrap_or_else(|e| {
            eprintln!("nosbar: recorder: noise: {e}");
            None
        }))
    }

    /// The same without waiting: with the copies there are.
    pub fn now(p: &Project, at: u64) -> Mixer {
        Mixer::with(p, at, &clean::ready)
    }

    fn with(p: &Project, at: u64, copy: &dyn Fn(&Clip) -> Option<PathBuf>) -> Mixer {
        let time = Timeline::new(p);
        let mut videos: Vec<Option<Option<Video>>> = vec![None; p.clips.len()];
        let mut copies: Vec<Option<Option<Arc<std::fs::File>>>> = vec![None; p.clips.len()];
        let at = at as f64;
        let mut voices = vec![];
        for (i, s) in time.spans.iter().enumerate() {
            if s.end <= at {
                continue;
            }
            let (clip, piece) = (&p.clips[s.clip], &p.timeline[s.piece]);
            for (track, vol, mic) in [(clip.system, volume(piece.system_volume), false), (clip.mic, volume(piece.mic_volume), true)] {
                let Some(track) = track.filter(|_| vol > 0.0) else { continue };
                let video = videos[s.clip].get_or_insert_with(|| probe::probe(&file(clip)).ok());
                // Where its first frame is, sound and picture start.
                let Some((video, info)) = video.as_ref().and_then(|v| Some((v, v.audio.get(track as usize)?))) else { continue };
                let skip = (at - s.start).max(0.0);
                let start = samples(s.start + skip);
                let same = |a: usize, b: usize| {
                    let (a, b) = (&time.spans[a], &time.spans[b]);
                    a.clip == b.clip && a.speed == b.speed && (a.clip_time(a.end) - b.from).abs() < 0.5
                };
                let mut open = || copies[s.clip].get_or_insert_with(|| copy(clip).and_then(|f| std::fs::File::open(f).ok()).map(Arc::new)).clone();
                let open = if mic { open() } else { None };
                // The copy is on the same clock, from 0 on.
                let (from, track, mono) = open.as_ref().map_or((file(clip), track, info.mono), |f| (held(f), 0, false));
                voices.push(Voice {
                    start,
                    len: samples(s.end).saturating_sub(start),
                    file: from,
                    track,
                    from: video.start + (s.from + skip * s.speed) / 1000.0,
                    clock: open.is_none(),
                    mono,
                    speed: s.speed,
                    volume: vol,
                    held: mic,
                    _open: open,
                    joined: (skip == 0.0 && i > 0 && same(i - 1, i), i + 1 < time.spans.len() && same(i, i + 1)),
                    running: None,
                    ended: false,
                });
            }
        }
        for s in &p.sounds {
            let vol = volume(s.volume);
            let len = if s.to > s.from { (s.to - s.from) as f64 } else { time.len };
            let end = (s.at as f64 + len).min(time.len);
            if vol <= 0.0 || s.file.is_empty() || end <= at || end <= s.at as f64 {
                continue;
            }
            let file = PathBuf::from(&s.file);
            let Some(info) = probe::audio(&file).into_iter().next() else { continue };
            let skip = (at - s.at as f64).max(0.0);
            let start = samples(s.at as f64 + skip);
            voices.push(Voice {
                start,
                len: samples(end).saturating_sub(start),
                file,
                track: 0,
                from: (s.from as f64 + skip) / 1000.0,
                clock: false,
                mono: info.mono,
                speed: 1.0,
                volume: vol,
                held: false,
                _open: None,
                joined: (false, false),
                running: None,
                ended: false,
            });
        }
        voices.sort_by_key(|v| v.start);
        Mixer { voices, at: samples(at), end: samples(time.len), bytes: vec![] }
    }

    /// There is something to hear.
    pub fn sounds(&self) -> bool {
        !self.voices.is_empty()
    }

    /// Fill `out` (left, right, left, …) with what comes next. How many
    /// numbers it wrote: 0 at the end of the video.
    pub fn read(&mut self, out: &mut [f32]) -> usize {
        let frames = (out.len() as u64 / 2).min(self.end.saturating_sub(self.at));
        let out = &mut out[..frames as usize * 2];
        out.fill(0.0);
        if frames == 0 {
            return 0;
        }
        let soon = self.at + frames + EARLY;
        for v in self.voices.iter_mut().take_while(|v| v.start < soon).take(6) {
            v.open();
        }
        for v in self.voices.iter_mut().take_while(|v| v.start < self.at + frames) {
            v.add(self.at, out, &mut self.bytes);
        }
        self.at += frames;
        let at = self.at;
        self.voices.retain(|v| v.start + v.len > at);
        // Several loud things at once: rounded off, not cut.
        for v in out.iter_mut() {
            let a = v.abs();
            if a > 0.85 {
                *v = v.signum() * (0.85 + 0.15 * ((a - 0.85) / 0.15).tanh());
            }
        }
        out.len()
    }
}
