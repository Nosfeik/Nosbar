//! The microphone of a clip without the noise behind it: RNNoise's network
//! (its Rust port, with the weights inside) or the one picked in the settings
//! (`recorder::noise`), run once over the whole track.
//!
//! The recording stays as it is. What comes out is a copy in the `thumbs/` of
//! the clip, named after how it was made: other settings are another copy.
//! Made ahead and not while it plays, because the network takes a moment to
//! know the noise, and it would be heard after every cut.

use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use nnnoiseless::DenoiseState;

use super::super::noise::{self, Model, Net};
use super::super::project::Clip;
use super::decode::input;
use super::sound::{file, RATE};
use super::{child, probe};
use crate::services::recorder::library::THUMBS;

/// Changes when the same settings would sound different.
const MADE: u32 = 1;
/// What the network hears at a time: 10 ms.
const HOP: usize = DenoiseState::FRAME_SIZE;
/// Heard twice at the start, so that it knows the noise by then.
const LEAD: usize = RATE as usize;
/// The network also says how sure it is that somebody talks. Where nobody
/// does, what it leaves (keys, a hiss) is held down as well: from this many
/// hops before a voice to this many after it, it is let through.
const AHEAD: usize = 8;
const AFTER: u64 = 25;
const SURE: f32 = 0.5;
const SHUT: f32 = 0.1;

// ---------------------------------------------------------------- the network

const _: () = assert!(HOP == noise::HOP);

#[derive(Clone)]
enum Which {
    Inside(Box<DenoiseState<'static>>),
    Deep(Box<noise::Ear>),
}

/// One channel.
#[derive(Clone)]
struct Ear {
    net: Which,
    /// What went in and has not come out.
    old: VecDeque<[f32; HOP]>,
}

impl Ear {
    fn new(net: Option<Arc<Net>>) -> Ear {
        // RNNoise's window is two hops.
        let late = net.as_ref().map_or(1, |n| n.late());
        let net = net.map_or_else(|| Which::Inside(DenoiseState::new()), |n| Which::Deep(Box::new(noise::Ear::new(n))));
        Ear { net, old: vec![[0.0; HOP]; late].into() }
    }

    /// `x` as it was `old.len()` hops ago, as it came and clean, and how sure
    /// it is of a voice.
    fn hear(&mut self, x: &[f32; HOP]) -> (Side, f32) {
        let (clean, sure) = match &mut self.net {
            Which::Inside(net) => {
                // It was taught with 16-bit numbers.
                let loud = x.map(|v| v * 32768.0);
                let mut clean = [0.0; HOP];
                let sure = net.process_frame(&mut clean, &loud);
                (clean.map(|v| v / 32768.0), sure)
            }
            // It leaves nothing where nobody talks: there is nothing to hold.
            Which::Deep(net) => (net.hear(x), 1.0),
        };
        self.old.push_back(*x);
        let raw = self.old.pop_front().unwrap_or(*x);
        (Side { raw, clean }, sure)
    }
}

#[derive(Clone)]
struct Side {
    raw: [f32; HOP],
    clean: [f32; HOP],
}

/// Stereo, any amount at a time, on time.
struct Cleaner {
    left: Ear,
    /// None while both sides are the same, which is a microphone with one.
    right: Option<Ear>,
    much: f32,
    kept: Vec<f32>,
    /// Hops that wait for what comes after them, and the number of the first.
    waiting: VecDeque<[Side; 2]>,
    first: u64,
    /// The last hop with a voice.
    voice: Option<u64>,
    /// How open it is.
    open: f32,
    /// None: it is still listening to the beginning.
    skip: Option<usize>,
}

impl Cleaner {
    fn new(much: f32, net: Option<Arc<Net>>) -> Cleaner {
        Cleaner { left: Ear::new(net), right: None, much, kept: vec![], waiting: VecDeque::new(), first: 0, voice: None, open: SHUT, skip: None }
    }

    /// How late what comes out is, in samples.
    fn late(&self) -> usize {
        self.left.old.len() * HOP
    }

    fn hop(&mut self, x: &[f32], out: &mut Vec<f32>) {
        let side = |n: usize| -> [f32; HOP] { std::array::from_fn(|i| x[i * 2 + n]) };
        let (l, r) = (side(0), side(1));
        if self.right.is_none() && l != r {
            self.right = Some(self.left.clone());
        }
        let (l, mut sure) = self.left.hear(&l);
        let r = match &mut self.right {
            Some(e) => {
                let (r, s) = e.hear(&r);
                sure = sure.max(s);
                r
            }
            None => l.clone(),
        };
        if sure > SURE {
            self.voice = Some(self.first + self.waiting.len() as u64);
        }
        self.waiting.push_back([l, r]);
        if self.waiting.len() > AHEAD {
            self.give(out);
        }
    }

    /// The hop that waited the longest.
    fn give(&mut self, out: &mut Vec<f32>) {
        let Some([l, r]) = self.waiting.pop_front() else { return };
        let to = if self.voice.is_some_and(|v| v + AFTER >= self.first) { 1.0 } else { SHUT };
        self.first += 1;
        // Open in 20 ms, shut in 80.
        let step = (to - self.open) / HOP as f32 / if to > self.open { 2.0 } else { 8.0 };
        for i in 0..HOP {
            self.open += step;
            for s in [&l, &r] {
                out.push(s.raw[i] + (s.clean[i] * self.open - s.raw[i]) * self.much);
            }
        }
    }

    fn start(&mut self) {
        let all = std::mem::take(&mut self.kept);
        let mut lost = vec![];
        for x in all[..all.len().min(LEAD * 2)].as_chunks::<{ HOP * 2 }>().0 {
            self.hop(x, &mut lost);
        }
        self.kept = all;
        self.waiting.clear();
        (self.first, self.voice) = (0, None);
        self.skip = Some(self.late() * 2);
    }

    fn feed(&mut self, x: &[f32], out: &mut Vec<f32>) {
        self.kept.extend_from_slice(x);
        if self.skip.is_none() {
            if self.kept.len() < LEAD * 2 {
                return;
            }
            self.start();
        }
        self.run(out);
    }

    fn run(&mut self, out: &mut Vec<f32>) {
        let from = out.len();
        let all = std::mem::take(&mut self.kept);
        let (whole, rest) = all.as_chunks::<{ HOP * 2 }>();
        for x in whole {
            self.hop(x, out);
        }
        self.kept = rest.to_vec();
        let skip = self.skip.unwrap_or(0).min(out.len() - from);
        out.drain(from..from + skip);
        self.skip = self.skip.map(|s| s - skip);
    }

    /// What is left: as many samples come out as went in.
    fn end(&mut self, out: &mut Vec<f32>) {
        if self.skip.is_none() {
            self.start();
        }
        let short = self.kept.len();
        let fill = (HOP * 2 - short % (HOP * 2)) % (HOP * 2);
        self.kept.resize(short + fill + (self.late() + AHEAD * HOP) * 2, 0.0);
        self.run(out);
        out.truncate(out.len() - fill);
    }
}

// ---------------------------------------------------------------- the copy

/// In steps, so that a knob does not ask for a hundred of them.
fn much(clip: &Clip) -> f32 {
    let s = clip.voice.strength;
    if clip.voice.clean && s.is_finite() { (s.clamp(0.0, 1.0) * 20.0).round() / 20.0 } else { 0.0 }
}

/// A copy: where it goes, of which track, and what makes it (None: the
/// network inside).
#[derive(Debug, PartialEq)]
struct Place {
    at: PathBuf,
    track: u32,
    with: Option<&'static Model>,
}

/// Where the clean microphone of `clip` goes, if it is wanted. Without the
/// model of the settings it is the one inside, unless that one made its copy
/// while it was here.
fn place(clip: &Clip, what: &str) -> Option<Place> {
    let better = noise::chosen().and_then(|m| made(clip, what, Some(m)).filter(|p| m.works() || p.at.is_file()));
    better.or_else(|| made(clip, what, None))
}

fn made(clip: &Clip, what: &str, with: Option<&'static Model>) -> Option<Place> {
    let track = clip.mic?;
    let much = much(clip);
    if much <= 0.0 || clip.dir.is_empty() {
        return None;
    }
    let from = file(clip);
    let stamp = std::fs::metadata(&from).ok().map(|m| (m.len(), m.modified().ok()))?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (MADE, from.file_name(), stamp, (much * 100.0) as u32).hash(&mut h);
    let mut name = format!("{what}{track}");
    if let Some(m) = with {
        m.id.hash(&mut h);
        name = format!("{name}-{}", m.id);
    }
    Some(Place { at: Path::new(&clip.dir).join(THUMBS).join(format!("{name}-{:016x}.mka", h.finish())), track, with })
}

/// The copy, if there is one already: while the one of a better network is
/// on its way, the one of before.
pub fn ready(clip: &Clip) -> Option<PathBuf> {
    [place(clip, HEARD), made(clip, HEARD, None)].into_iter().flatten().map(|p| p.at).find(|p| p.is_file())
}

/// Who a copy is for: each one keeps its own.
const HEARD: &str = "voice";
const READ: &str = "words";
/// More than this and Whisper loses ends of words. Measured with `base`: under
/// a hiss, 69 of 142 words wrong as it came and 15 like this; with a fan or
/// keys, 9 and 11 of 355. The downloaded ones, over the same 14 sounds: 21 and
/// 22 words of 497 instead of 26.
const READ_MOST: f32 = 0.6;

/// The copy that captions are made from.
pub fn for_words(clip: &Clip) -> Result<Option<PathBuf>, String> {
    let mut clip = clip.clone();
    clip.voice.strength = clip.voice.strength.min(READ_MOST);
    keep(&clip, READ)
}

/// The copy, made now if it has to be. None: the microphone goes as it is.
pub fn copy(clip: &Clip) -> Result<Option<PathBuf>, String> {
    keep(clip, HEARD)
}

fn keep(clip: &Clip, what: &str) -> Result<Option<PathBuf>, String> {
    // One at a time: whoever comes second finds it made.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut to) = place(clip, what) else { return Ok(None) };
    // A model that is not what it should be leaves it to the one inside.
    let net = to.with.filter(|_| !to.at.is_file()).map(|m| (m, m.load()));
    let net = match net {
        Some((m, Err(e))) => {
            eprintln!("nosbar: recorder: {}: {e}", m.name);
            let Some(inside) = made(clip, what, None) else { return Ok(None) };
            to = inside;
            None
        }
        other => other.and_then(|(_, net)| net.ok()),
    };
    let (at, track) = (to.at, to.track);
    if at.is_file() {
        return Ok(Some(at));
    }
    if !crate::services::guard::may_write(&at) {
        return Err(format!("{}: not in test mode", at.display()));
    }
    let dir = at.parent().ok_or("no folder")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let part = dir.join(format!(".{what}{track}-{}.part", std::process::id()));
    let done = make(clip, track, net, &part).and_then(|()| std::fs::rename(&part, &at).map_err(|e| format!("{}: {e}", at.display())));
    if let Err(e) = done {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    // The ones of other settings. Who is playing one has it open.
    let ours = format!("{what}{track}-");
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if f.path() != at && f.file_name().to_string_lossy().starts_with(&ours) {
            let _ = std::fs::remove_file(f.path());
        }
    }
    Ok(Some(at))
}

fn make(clip: &Clip, track: u32, net: Option<Arc<Net>>, out: &Path) -> Result<(), String> {
    let from = file(clip);
    let mono = probe::probe(&from)?.audio.get(track as usize).ok_or("no microphone in it")?.mono;
    // Its first sample is at 0 on the clock of the file.
    let mut filter = format!("aresample={RATE}:async=1:first_pts=0");
    if mono {
        filter += ",pan=stereo|c0=c0|c1=c0";
    }
    let rate = RATE.to_string();
    let mut dec = child::command("ffmpeg");
    dec.args(["-v", "error", "-nostdin", "-copyts", "-i"]).arg(input(&from));
    dec.args(["-map", &format!("0:a:{track}"), "-vn", "-sn", "-dn", "-af", &filter, "-ac", "2", "-ar", &rate, "-f", "f32le", "pipe:1"]);
    dec.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut enc = child::command("ffmpeg");
    enc.args(["-v", "error", "-y", "-f", "f32le", "-ar", &rate, "-ac", "2", "-i", "pipe:0"]);
    enc.args(["-c:a", "flac", "-sample_fmt", "s16", "-compression_level", "3", "-f", "matroska"]).arg(input(out));
    enc.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
    let start = |c| child::spawn(c).map_err(|e| format!("ffmpeg: {e}"));
    let (mut dec, mut enc) = (start(dec)?, start(enc)?);
    let through = pass(&mut dec, &mut enc, Cleaner::new(much(clip), net));
    if through.is_err() {
        child::end(&mut dec);
        child::end(&mut enc);
        return through;
    }
    let well = |c: &mut Child| c.wait().is_ok_and(|s| s.success());
    if well(&mut dec) & well(&mut enc) { Ok(()) } else { Err(format!("ffmpeg: {}", from.display())) }
}

fn pass(dec: &mut Child, enc: &mut Child, mut cleaner: Cleaner) -> Result<(), String> {
    let (mut from, mut to) = (dec.stdout.take().ok_or("no pipe")?, enc.stdin.take().ok_or("no pipe")?);
    let mut bytes = vec![0u8; 1 << 16];
    let (mut some, mut clean, mut left) = (vec![], vec![], 0);
    loop {
        let n = match from.read(&mut bytes[left..]) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("ffmpeg: {e}")),
        };
        let have = left + n;
        let whole = have / 8 * 8;
        some.clear();
        some.extend(bytes[..whole].as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)));
        bytes.copy_within(whole..have, 0);
        left = have - whole;
        clean.clear();
        if n == 0 {
            cleaner.end(&mut clean);
        } else {
            cleaner.feed(&some, &mut clean);
        }
        let out: Vec<u8> = clean.iter().flat_map(|v| v.to_le_bytes()).collect();
        to.write_all(&out).map_err(|e| format!("ffmpeg: {e}"))?;
        if n == 0 {
            return Ok(());
        }
    }
}

// ---------------------------------------------------------------- ahead of time

/// Copies made by `want` so far: what plays without one starts again.
static DONE: AtomicU64 = AtomicU64::new(0);

pub fn done() -> u64 {
    DONE.load(Ordering::Relaxed)
}

/// Have the copies of these ready, on another thread: only the last ones
/// asked for.
pub fn want(clips: &[Clip]) {
    static NEXT: Mutex<(Vec<Clip>, bool)> = Mutex::new((vec![], false));
    fn next() -> MutexGuard<'static, (Vec<Clip>, bool)> {
        NEXT.lock().unwrap_or_else(|e| e.into_inner())
    }
    let missing: Vec<Clip> = clips.iter().filter(|c| place(c, HEARD).is_some_and(|p| !p.at.is_file())).cloned().collect();
    let mut n = next();
    n.0 = missing;
    if n.0.is_empty() || n.1 {
        return;
    }
    n.1 = true;
    drop(n);
    let work = || loop {
        let clip = {
            let mut n = next();
            match n.0.pop() {
                Some(c) => c,
                None => {
                    n.1 = false;
                    return;
                }
            }
        };
        match copy(&clip) {
            Ok(_) => _ = DONE.fetch_add(1, Ordering::Relaxed),
            Err(e) => eprintln!("nosbar: recorder: noise: {e}"),
        }
    };
    if std::thread::Builder::new().name("clean voice".into()).spawn(work).is_err() {
        next().1 = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// In pieces of any size, as many samples out as in, each in its place.
    #[test]
    fn what_goes_in_comes_out_on_time() {
        for secs in [0.0, 0.004, 0.5, 2.3] {
            let n = (secs * RATE as f32) as usize;
            let x: Vec<f32> = (0..n * 2).map(|i| (i as f32 * 0.013).sin() * 0.3).collect();
            let (mut c, mut out) = (Cleaner::new(0.0, None), vec![]);
            for part in x.chunks(1234) {
                c.feed(part, &mut out);
            }
            c.end(&mut out);
            assert_eq!(out.len(), x.len(), "{secs} s");
            assert!(out.iter().zip(&x).all(|(a, b)| (a - b).abs() < 1e-6), "{secs} s");
        }
    }

    /// Another model is another copy. One that is not here leaves it to the
    /// one inside, unless it made its copy while it was.
    #[test]
    fn a_copy_for_each_model() {
        use noise::{testing, MODELS};
        let dir = std::env::temp_dir().join(format!("nosbar-models-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(THUMBS)).unwrap();
        std::fs::write(dir.join("screen.mkv"), "x").unwrap();
        let voice = super::super::super::project::Voice { clean: true, strength: 0.9 };
        let clip = Clip { dir: dir.to_string_lossy().into(), file: "screen.mkv".into(), mic: Some(1), voice, ..Clip::default() };
        let now = |m| {
            testing::CHOSEN.set(m);
            place(&clip, HEARD).unwrap()
        };
        let better = &MODELS[0];
        let inside = now(None);
        assert_eq!((now(Some(better)), inside.with), (now(None), None), "it is not here");
        let file = testing::fake(better, &dir.join("models"));
        let one = now(Some(better));
        assert!(one.with == Some(better) && one.at != inside.at);
        assert_ne!(one.at.file_name(), made(&clip, HEARD, Some(&MODELS[1])).unwrap().at.file_name());
        assert_ne!(one.at, place(&clip, READ).unwrap().at);
        // The copy of before is heard until there is a new one.
        std::fs::write(&inside.at, "old").unwrap();
        assert_eq!(ready(&clip), Some(inside.at.clone()));
        std::fs::write(&one.at, "new").unwrap();
        assert_eq!(ready(&clip), Some(one.at.clone()));
        std::fs::remove_file(file).unwrap();
        assert_eq!(now(Some(better)), one, "its copy stays");
        std::fs::remove_file(&one.at).unwrap();
        assert_eq!(now(Some(better)), inside);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_copy_for_each_way_of_making_it() {
        let dir = std::env::temp_dir().join(format!("nosbar-place-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("screen.mkv"), "x").unwrap();
        let voice = |clean, strength| super::super::super::project::Voice { clean, strength };
        let clip = |v| Clip { dir: dir.to_string_lossy().into(), file: "screen.mkv".into(), mic: Some(1), voice: v, ..Clip::default() };
        let at = |v| place(&clip(v), HEARD).map(|p| p.at);
        assert!(at(voice(true, 0.9)).unwrap().starts_with(dir.join(THUMBS)));
        assert_eq!(at(voice(true, 0.9)), at(voice(true, 0.91)));
        assert_ne!(at(voice(true, 0.9)), at(voice(true, 0.8)));
        assert_eq!((at(voice(false, 0.9)), at(voice(true, 0.0)), at(voice(true, f32::NAN))), (None, None, None));
        assert_eq!(place(&Clip { mic: None, ..clip(voice(true, 1.0)) }, HEARD), None);
        assert_eq!((ready(&clip(voice(true, 1.0))), copy(&clip(voice(false, 1.0)))), (None, Ok(None)));
        // What is no recording says so and leaves nothing.
        assert!(copy(&clip(voice(true, 1.0))).is_err());
        assert_eq!(std::fs::read_dir(dir.join(THUMBS)).unwrap().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
