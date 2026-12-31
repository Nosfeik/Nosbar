//! Where nobody speaks and nothing is done in a recording: what the editor
//! takes out of a video in one go (`studio/silences.rs`).
//!
//! The voice is the microphone (without its noise, if its clip says so), or
//! all the sound of a video that came with nothing else. How loud it has to
//! be is not asked: it is measured, between the noise of the room and the
//! voice of that recording. All times are of the recording, in ms.

use std::io::Read;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};

use super::super::project::Clip;
use super::track::Log;
use super::{child, clean, decode, plan, probe, sound};

/// How often it is listened to, samples a second: enough for a voice.
const RATE: usize = 16_000;
/// One level for each of these.
const HOP: f64 = 10.0;
/// Shorter than this it is a key or the mouse, not a voice.
const WORD: f64 = 60.0;
/// What is between two sounds of the same word.
const BREATH: f64 = 120.0;
/// The room and the voice are at least this far apart (dB); if not, there
/// is only one of them.
const APART: f32 = 9.0;
/// A voice is never quieter than this, however quiet the room is.
const FAINT: f32 = -52.0;
/// What a click does is seen for this long after it.
const DONE: f64 = 900.0;
/// The hand that shakes on the mouse does nothing: parts of the recording.
const STILL: f32 = 0.004;

/// When something is going on in a clip.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Life {
    pub len: f64,
    /// Somebody speaks; and the pointer does something.
    pub voice: Vec<(f64, f64)>,
    pub hand: Vec<(f64, f64)>,
}

/// What of a stretch without life is taken out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Least {
    /// Shorter ones stay.
    pub long: f64,
    /// Left at each side of what is said or done.
    pub air: f64,
    /// The pointer counts too.
    pub hand: bool,
}

/// `v` in order and without two that touch, `gap` apart at the most.
fn joined(mut v: Vec<(f64, f64)>, gap: f64) -> Vec<(f64, f64)> {
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = vec![];
    for (a, b) in v {
        match out.last_mut() {
            Some(l) if a - l.1 <= gap => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

impl Life {
    /// The stretches to take out, already without the air around them.
    pub fn gaps(&self, least: Least) -> Vec<(f64, f64)> {
        let mut busy = self.voice.clone();
        if least.hand {
            busy.extend(&self.hand);
        }
        let mut out = vec![];
        let mut from = 0.0;
        // Nothing to be left at the two ends of the recording.
        let mut air = 0.0;
        for (a, b) in joined(busy, 0.0).into_iter().chain([(self.len, self.len)]) {
            let (lo, hi) = (from + air, if a >= self.len { self.len } else { a - least.air });
            if a - from >= least.long && hi - lo >= HOP {
                out.push((lo, hi));
            }
            (from, air) = (b.max(from), least.air);
        }
        out
    }
}

/// How loud each `HOP` is, dB under the loudest there can be.
fn levels(pcm: &[f32]) -> Vec<f32> {
    let n = (RATE as f64 * HOP / 1000.0) as usize;
    pcm.chunks(n).map(|c| (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).max(1e-10).log10() * 10.0).collect()
}

/// Where the levels are those of a voice.
fn spoken(levels: &[f32]) -> Vec<(f64, f64)> {
    if levels.is_empty() {
        return vec![];
    }
    let mut sorted = levels.to_vec();
    sorted.sort_by(f32::total_cmp);
    // The room is what there is most of the time nobody speaks; the voice,
    // what gets as loud as that for half a second in all.
    let room = sorted[sorted.len() / 10].max(-75.0);
    let voice = sorted[sorted.len() - (sorted.len() / 20).clamp(1, 50)];
    if voice - room < APART {
        return vec![];
    }
    let over = (room + ((voice - room) * 0.35).max(6.0)).max(FAINT).min(voice - 3.0);
    let loud = levels.iter().enumerate().filter(|(_, l)| **l > over).map(|(i, _)| (i as f64 * HOP, (i + 1) as f64 * HOP));
    joined(loud.collect(), BREATH).into_iter().filter(|(a, b)| b - a >= WORD).collect()
}

/// When the pointer does something: it moves, presses, or is hidden because
/// something is being written.
fn handled(log: &Log, len: f64) -> Vec<(f64, f64)> {
    let mut out = vec![];
    let mut was: Option<(f64, [f32; 2])> = None;
    for &(t, p) in &log.moves {
        match was {
            None => was = Some((t, p)),
            Some((at, q)) if (p[0] - q[0]).abs().max((p[1] - q[1]).abs()) > STILL => {
                // Only changes are logged: a long time since the last one was
                // a rest, not a slow move.
                out.push(((t - 100.0).max(at), t + 100.0));
                was = Some((t, p));
            }
            _ => {}
        }
    }
    out.extend(log.clicks.iter().filter(|c| !log.is_own(c)).map(|c| (c.down - 100.0, c.up + DONE)));
    out.extend(log.shapes.iter().enumerate().filter(|(_, s)| s.1 == "none").map(|(i, s)| (s.0, log.shapes.get(i + 1).map_or(len, |n| n.0))));
    out.retain(|(a, b)| *a < len && b > a);
    joined(out.into_iter().map(|(a, b)| (a.max(0.0), b.min(len))).collect(), 0.0)
}

/// The track that has the voice.
fn track(clip: &Clip) -> Option<u32> {
    clip.mic.or(clip.system)
}

/// There is something to go by. A picture that is held says nothing because
/// it was put there to be looked at.
pub fn heard(clip: &Clip) -> bool {
    clip.still.is_none() && (track(clip).is_some() || clip.cursor)
}

/// Listen to all of `clip`. `len`: how long its file is.
pub fn listen(clip: &Clip, len: u64, progress: &dyn Fn(f32), stop: &AtomicBool) -> Result<Life, String> {
    let log = plan::log(clip);
    let hand = handled(&log, len as f64);
    let Some(track) = track(clip) else { return Ok(Life { len: len as f64, voice: vec![], hand }) };
    // As it will be heard: without its noise there are more silences.
    let copy = if clip.mic.is_some() { clean::copy(clip)? } else { None };
    let file = sound::file(clip);
    let start = probe::probe(&file)?.start;
    let (file, track, start) = copy.map_or((file, track, start), |f| (f, 0, 0.0));
    let mut cmd = child::command("ffmpeg");
    // On the clock of the picture; what is under a voice does not count.
    let filter = format!("asetpts=PTS-{start:.6}/TB,aresample={RATE}:async=1:first_pts=0,highpass=f=110");
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-copyts", "-i"]).arg(decode::input(&file));
    cmd.args(["-map", &format!("0:a:{track}"), "-vn", "-sn", "-dn", "-af", &filter, "-ac", "1", "-ar", &RATE.to_string(), "-f", "f32le", "pipe:1"]);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut c = child::spawn(cmd).map_err(|e| format!("ffmpeg: {e}"))?;
    let mut out = c.stdout.take().ok_or("ffmpeg: no output")?;
    let mut all: Vec<f32> = vec![];
    // Ten seconds at a time: a long recording is never whole in memory.
    let mut bytes = vec![0u8; RATE * 4 * 10];
    let mut secs = 0.0;
    loop {
        let mut got = 0;
        while got < bytes.len() {
            match out.read(&mut bytes[got..]) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        if got == 0 || stop.load(Ordering::Relaxed) {
            break;
        }
        let pcm: Vec<f32> = bytes[..got].as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
        all.extend(levels(&pcm));
        secs += got as f64 / 4.0 / RATE as f64;
        progress((secs * 1000.0 / len.max(1) as f64).min(1.0) as f32);
    }
    child::end(&mut c);
    if stop.load(Ordering::Relaxed) {
        return Err(String::new());
    }
    let voice = spoken(&all).into_iter().map(|(a, b)| (a, b.min(len as f64))).filter(|(a, b)| b > a).collect();
    Ok(Life { len: len as f64, voice, hand })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::recorder::render::track::Click;

    /// A room at `room` dB with somebody at `voice` dB in `said` (s).
    fn talk(secs: usize, room: f32, voice: f32, said: &[(f64, f64)]) -> Vec<f32> {
        (0..secs * 100)
            .map(|i| {
                let t = i as f64 / 100.0;
                // Neither is ever just as loud.
                let shake = ((i * 7919) % 13) as f32 / 13.0 * 5.0;
                if said.iter().any(|s| (s.0..s.1).contains(&t)) { voice - shake } else { room - shake }
            })
            .collect()
    }

    #[test]
    fn a_voice_is_told_from_its_room_however_loud_they_are() {
        for (room, voice) in [(-70.0, -20.0), (-45.0, -28.0), (-90.0, -38.0), (-38.0, -14.0)] {
            let v = spoken(&talk(20, room, voice, &[(2.0, 5.0), (9.0, 12.5)]));
            assert_eq!(v, [(2_000.0, 5_000.0), (9_000.0, 12_500.0)], "{room} {voice}");
        }
        // Only a room, only a voice, and nothing at all.
        assert!(spoken(&talk(20, -40.0, 0.0, &[])).is_empty());
        assert!(spoken(&[]).is_empty());
        // Somebody that only says one thing in ten minutes.
        assert_eq!(spoken(&talk(600, -60.0, -25.0, &[(300.0, 301.0)])), [(300_000.0, 301_000.0)]);
        // A key is not a word.
        assert_eq!(spoken(&talk(20, -60.0, -20.0, &[(2.0, 5.0), (8.0, 8.03)])), [(2_000.0, 5_000.0)]);
    }

    const LEAST: Least = Least { long: 1000.0, air: 200.0, hand: true };

    #[test]
    fn what_is_left_has_air_around_it() {
        let life = Life { len: 20_000.0, voice: vec![(2_000.0, 5_000.0), (5_600.0, 7_000.0), (10_000.0, 12_000.0)], hand: vec![(14_000.0, 15_000.0)] };
        // The start and the end go whole, up to the first and from the last.
        assert_eq!(life.gaps(LEAST), [(0.0, 1_800.0), (7_200.0, 9_800.0), (12_200.0, 13_800.0), (15_200.0, 20_000.0)]);
        // The pointer by itself is no reason to stay, if it is asked so.
        assert_eq!(life.gaps(Least { hand: false, ..LEAST }), [(0.0, 1_800.0), (7_200.0, 9_800.0), (12_200.0, 20_000.0)]);
        // Shorter ones too.
        assert_eq!(life.gaps(Least { long: 500.0, ..LEAST })[1], (5_200.0, 5_400.0));
        // Nothing is left of one that is all air.
        assert_eq!(life.gaps(Least { long: 500.0, air: 300.0, hand: true })[1], (7_300.0, 9_700.0));
        // Nobody and nothing: all of it.
        assert_eq!(Life { len: 5_000.0, ..Default::default() }.gaps(LEAST), [(0.0, 5_000.0)]);
    }

    #[test]
    fn the_hand_counts_when_it_does_something() {
        let mut log = Log::default();
        // A mouse that shakes, and one that moves for a second after a rest.
        log.moves = (0..100).map(|i| (i as f64 * 10.0, [0.5 + 0.001 * (i % 3) as f32, 0.5])).collect();
        log.moves.extend((0..100).map(|i| (5_000.0 + i as f64 * 10.0, [0.5 + 0.006 * i as f32, 0.5])));
        let v = handled(&log, 60_000.0);
        assert_eq!((v.len(), v[0].1), (1, 6_090.0));
        assert!((v[0].0 - 4_910.0).abs() < 11.0, "{v:?}");
        // What a click did is seen; writing goes on until the pointer is back.
        log.clicks = vec![Click { down: 20_000.0, up: 20_100.0, x: 0.2, y: 0.2 }];
        log.shapes = vec![(30_000.0, "none".into()), (41_000.0, "text".into()), (59_000.0, "none".into())];
        assert_eq!(handled(&log, 60_000.0)[1..], [(19_900.0, 21_000.0), (30_000.0, 41_000.0), (59_000.0, 60_000.0)]);
        assert!(handled(&Log::default(), 60_000.0).is_empty());
    }
}
