//! The microphone's level while it records.
//!
//! What the recorder writes is what the sound card gives, untouched. A card
//! whose microphone is turned up too far cuts the voice off before any
//! program sees it, and nothing brings that back: the volume of a source like
//! that is the gain of the card itself, tens of dB of it. So whoever listens
//! here turns it down as soon as it cuts, as a call does, and leaves it as it
//! was at the end. What was right for a microphone is what it starts with the
//! next time. Without `recorder.mic.auto_level` nobody listens here and no
//! volume is changed. What it hears is also what `meter` shows.

use std::io::Read;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;

use serde_json::{json, Value};

use super::meter;
use crate::services::{prefs, util};

/// The sound server remembers a volume for each program that listens, up to 20
/// dB of it, and gives it to the next one with its name. Not to this one: the
/// sound is as loud as its source.
pub const AS_IT_IS: (&str, &str) = ("PULSE_PROP", "state.restore-props=false");

const RATE: usize = 48_000;
const CHANNELS: usize = 2;
/// Samples of what is judged at a time: 50 ms.
const BLOCK: usize = RATE / 20 * CHANNELS;
/// As loud as it gets, or almost.
const FULL: u16 = 32_200;
/// After it is turned down, what is still on its way with the old level.
const SETTLE: u32 = 3;
/// A card has steps: a volume is not exactly where it was put.
const NEAR: u32 = 1200;
/// Where the loudest of a voice is meant to be, of 1.
const GOOD: f32 = 0.5;

/// A volume of the sound server: 65536 is 100 %, and its cube is the gain.
const NORM: f64 = 65_536.0;

fn times(volume: u32, db: f32) -> u32 {
    (f64::from(volume) * 10f64.powf(f64::from(db) / 60.0)).round() as u32
}

fn db(gain: f32) -> f32 {
    20.0 * gain.max(1e-6).log10()
}

/// The loudest of a block, of 1, and how much of it is as loud as it gets.
pub(super) fn loudest(block: &[i16]) -> (f32, f32) {
    let (mut top, mut cut) = (0, 0usize);
    for s in block {
        let a = s.unsigned_abs();
        top = top.max(a);
        cut += usize::from(a >= FULL);
    }
    (f32::from(top) / NORM as f32 * 2.0, cut as f32 / block.len().max(1) as f32)
}
/// A block with more than this at the top is cut: one click of the desk is
/// not a voice that is.
pub(super) const CUT: f32 = 0.002;

/// Decides how loud the source is to be.
#[derive(Debug, PartialEq)]
struct Keeper {
    volume: u32,
    /// Where the source adds no gain of its own: below it is only quieter.
    floor: u32,
    wait: u32,
    /// The loudest since the last change.
    top: f32,
}

impl Keeper {
    fn new(volume: u32, floor: u32) -> Self {
        Keeper { volume, floor, wait: 0, top: 0.0 }
    }

    /// The volume it has to have, if it is another one.
    fn hear(&mut self, block: &[i16]) -> Option<u32> {
        if self.wait > 0 {
            self.wait -= 1;
            return None;
        }
        let (top, part) = loudest(block);
        self.top = self.top.max(top);
        let down = match part {
            p if p > 0.10 => -12.0,
            p if p > 0.02 => -6.0,
            p if p > CUT => -3.0,
            _ => return None,
        };
        let to = times(self.volume, down).max(self.floor);
        if to >= self.volume {
            return None;
        }
        (self.volume, self.wait, self.top) = (to, SETTLE, 0.0);
        Some(to)
    }

    /// For the next time: a voice that ended up quiet was turned down too much.
    fn learned(&self, from: u32) -> u32 {
        let up = if self.top > 0.0 { db(GOOD / self.top).clamp(0.0, 20.0) } else { 0.0 };
        times(self.volume, up).min(from)
    }
}

/// A source as the sound server says it.
#[derive(Clone, Debug, PartialEq)]
struct Source {
    name: String,
    volume: u32,
    floor: u32,
}

fn parse(list: &Value, name: &str) -> Option<Source> {
    let s = list.as_array()?.iter().find(|s| s["name"] == name)?;
    let sides: Vec<u32> = s["volume"].as_object()?.values().filter_map(|c| c["value"].as_u64()).map(|v| v as u32).collect();
    let volume = *sides.iter().max()?;
    let base = s["base_volume"]["value"].as_u64().filter(|v| *v > 0).unwrap_or(NORM as u64) as u32;
    // One side louder than the other is somebody's choice, and would be lost.
    let even = sides.iter().all(|v| v.abs_diff(volume) <= 300);
    Some(Source { name: name.into(), volume, floor: if even { base } else { volume } })
}

pub(super) fn pactl(args: &[&str]) -> Result<String, String> {
    let out = util::command("pactl").args(args).stdin(Stdio::null()).output().map_err(|e| format!("pactl: {e}"))?;
    let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_owned();
    if out.status.success() { Ok(text(&out.stdout)) } else { Err(format!("pactl: {}", text(&out.stderr))) }
}

fn source(name: &str) -> Result<Source, String> {
    let list = pactl(&["-f", "json", "list", "sources"])?;
    parse(&serde_json::from_str(&list).unwrap_or_default(), name).ok_or_else(|| format!("no source {name}"))
}

fn set(name: &str, volume: u32) -> Result<(), String> {
    if !crate::services::guard::sound_allowed(&format!("microphone {name} at {volume}")) {
        return Ok(());
    }
    pactl(&["set-source-volume", name, &volume.to_string()]).map(drop)
}

// ---------------------------------------------------------------- what is remembered

/// `{"known": {SOURCE: [from, to]}, "now": [SOURCE, from, to]}`: what each one
/// was turned down from and to, and the one that is not back yet.
fn file() -> PathBuf {
    crate::services::usage::state_dir().join("microphones.json")
}

fn memory() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

fn read(file: &Path) -> Value {
    std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}))
}

fn change(file: &Path, with: impl FnOnce(&mut Value)) {
    let _one = memory();
    let mut v = read(file);
    with(&mut v);
    if let Err(e) = crate::settings::write_atomic(file, v.to_string().as_bytes()) {
        eprintln!("nosbar: recorder: {}: {e}", file.display());
    }
}

/// What it starts with. Somebody who moved it since then knows better.
fn start_at(known: &Value, s: &Source) -> Option<u32> {
    let pair = &known["known"][&s.name];
    let (from, to) = (pair[0].as_u64()?, pair[1].as_u64()? as u32);
    (from.abs_diff(u64::from(s.volume)) <= 300 && to < s.volume).then_some(to.max(s.floor))
}

/// The microphone a bar that died left turned down.
pub fn rescue() {
    if cfg!(test) {
        return;
    }
    let left = read(&file())["now"].clone();
    let (Some(name), Some(from), Some(to)) = (left[0].as_str(), left[1].as_u64(), left[2].as_u64()) else { return };
    back(name, from as u32, to as u32);
    change(&file(), |v| v["now"] = Value::Null);
}

/// As it was, unless somebody moved it meanwhile.
fn back(name: &str, from: u32, to: u32) {
    match source(name) {
        Ok(s) if s.volume.abs_diff(to) <= NEAR => {
            if let Err(e) = set(name, from) {
                eprintln!("nosbar: recorder: {e}");
            }
        }
        Ok(_) => {}
        Err(e) => eprintln!("nosbar: recorder: {e}"),
    }
}

// ---------------------------------------------------------------- while it records

/// Looks after the microphone until it is dropped.
pub struct Level {
    stop: Arc<AtomicBool>,
    work: Option<JoinHandle<()>>,
}

impl Drop for Level {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(w) = self.work.take() {
            let _ = w.join();
        }
    }
}

/// `mic`: a source, or empty for the default one.
pub fn keep(mic: &str) -> Level {
    if cfg!(test) {
        return start(&prefs::Recorder::default(), |_| {});
    }
    let mic = mic.to_owned();
    start(&prefs::get().recorder, move |stop| {
        if !crate::services::guard::sound_allowed("listen to the microphone") {
            return;
        }
        if let Err(e) = watch(&mic, stop) {
            eprintln!("nosbar: recorder: microphone: {e}");
        }
    })
}

/// `watch` works next to the recording, unless the settings leave the volume
/// to its owner: neither the source nor what is remembered of it is looked at.
fn start(set: &prefs::Recorder, watch: impl FnOnce(&AtomicBool) + Send + 'static) -> Level {
    let stop = Arc::new(AtomicBool::new(false));
    if !set.auto_level {
        return Level { stop, work: None };
    }
    let seen = stop.clone();
    let work = std::thread::Builder::new().name("microphone level".into()).spawn(move || watch(&seen));
    Level { stop, work: work.ok() }
}

fn watch(mic: &str, stop: &AtomicBool) -> Result<(), String> {
    rescue();
    let name = if mic.is_empty() { pactl(&["get-default-source"])? } else { mic.to_owned() };
    let s = source(&name)?;
    let mut keeper = Keeper::new(s.volume, s.floor);
    // Where it goes back to, and where it was put.
    let (mut from, mut ours) = (s.volume, s.volume);
    let put = |from: u32, to: u32| -> Result<(), String> {
        change(&file(), |v| v["now"] = json!([name, from, to]));
        set(&name, to)
    };
    if let Some(to) = start_at(&read(&file()), &s) {
        put(from, to)?;
        (keeper.volume, keeper.wait, ours) = (to, SETTLE, to);
    }
    // One pair of ears is enough for both.
    let _shown = meter::Heard::new();
    let heard = listen(&name, stop, |block| {
        meter::feed(block);
        let Some(to) = keeper.hear(block) else { return Ok(()) };
        let now = source(&name)?.volume;
        if now.abs_diff(ours) > NEAR {
            // Moved by hand meanwhile: that is what it is now.
            (from, ours, keeper) = (now, now, Keeper::new(now, s.floor));
            return Ok(());
        }
        put(from, to)?;
        ours = to;
        Ok(())
    });
    if ours != from {
        back(&name, from, ours);
        let to = keeper.learned(from);
        change(&file(), |v| {
            v["now"] = Value::Null;
            v["known"][&name] = json!([from, to]);
        });
    }
    heard
}

/// What the source gives, block by block, as the recorder gets it. Empty:
/// the default one, whichever it is meanwhile.
pub(super) fn listen(name: &str, stop: &AtomicBool, mut each: impl FnMut(&[i16]) -> Result<(), String>) -> Result<(), String> {
    let mut cmd = crate::services::recorder::render::child::command("parec");
    cmd.args(["--raw", "--format=s16le", &format!("--rate={RATE}"), &format!("--channels={CHANNELS}"), "--latency-msec=40"])
        .arg(format!("--client-name={LISTENER}"));
    if !name.is_empty() {
        cmd.args(["--device", name]);
    }
    let mut child = cmd
        .env(AS_IT_IS.0, AS_IT_IS.1)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("parec: {e}"))?;
    let mut out = child.stdout.take().ok_or("parec: no output")?;
    let mut bytes = vec![0u8; BLOCK * 2];
    let mut block = vec![0i16; BLOCK];
    let mut done = Ok(());
    while !stop.load(Ordering::Relaxed) && done.is_ok() {
        // A source may give nothing for a while: it is let go all the same.
        let mut fd = libc::pollfd { fd: out.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid pollfd.
        if unsafe { libc::poll(&mut fd, 1, 50) } == 0 {
            continue;
        }
        if out.read_exact(&mut bytes).is_err() {
            done = Err("parec: it ended".into());
            break;
        }
        for (s, b) in block.iter_mut().zip(bytes.as_chunks::<2>().0) {
            *s = i16::from_le_bytes(*b);
        }
        done = each(&block);
    }
    let _ = child.kill();
    let _ = child.wait();
    done
}
/// Its name on the sound server.
pub const LISTENER: &str = "nosbar";

#[cfg(test)]
mod tests {
    use super::*;

    /// A card: its gain is the volume's, over the one that adds none, and
    /// what does not fit is cut.
    fn card(volume: u32, floor: u32, voice: f32, from: usize) -> Vec<i16> {
        let gain = (f64::from(volume) / f64::from(floor)).powi(3) as f32;
        (0..BLOCK).map(|i| ((((i + from) as f32 * 0.03).sin() * voice * gain).clamp(-1.0, 1.0) * 32767.0) as i16).collect()
    }

    #[test]
    fn a_microphone_that_is_cut_is_turned_down_at_once() {
        // The one of the recording that was all noise: 0.87 of a card with
        // 60 dB of gain, and a voice 30 dB too loud for that.
        let (floor, from) = (times(NORM as u32, -60.0), (0.87 * NORM) as u32);
        let gain = |v: u32| (f64::from(v) / f64::from(floor)).powi(3) as f32;
        let voice = 31.6 / gain(from);
        let mut k = Keeper::new(from, floor);
        let changes: Vec<usize> = (0..200).filter(|i| k.hear(&card(k.volume, floor, voice, i * BLOCK)).is_some()).collect();
        // Within a second it fits, and it is not turned down more than needed.
        assert!(changes.last().is_some_and(|i| *i < 20), "{changes:?}");
        let peak = voice * gain(k.volume);
        assert!((0.2..=1.0).contains(&peak), "{peak}");
        // The next time it starts where the voice has room.
        let next = voice * gain(k.learned(from));
        assert!((0.45..=1.0).contains(&next), "{next}");
    }

    #[test]
    fn one_that_is_well_is_left_alone() {
        let mut k = Keeper::new(40_000, 6_554);
        let quiet = card(40_000, 40_000, 0.7, 0);
        assert!((0..100).all(|_| k.hear(&quiet).is_none()));
        // A knock on the desk: a few samples.
        let mut knock = quiet.clone();
        knock[..6].fill(i16::MAX);
        assert_eq!(k.hear(&knock), None);
        assert_eq!((k.volume, k.learned(40_000)), (40_000, 40_000));
        // Without gain of its own there is nothing to take away.
        let mut k = Keeper::new(NORM as u32, NORM as u32);
        assert_eq!(k.hear(&vec![i16::MAX; BLOCK]), None);
        // And what a program added over it, only until there is none.
        let mut k = Keeper::new(70_000, NORM as u32);
        assert_eq!(k.hear(&vec![i16::MIN; BLOCK]), Some(NORM as u32));
    }

    #[test]
    fn what_the_server_says_of_it() {
        let list = json!([
            {"name": "a.monitor", "volume": {"front-left": {"value": 65536}}},
            {"name": "mic", "volume": {"front-left": {"value": 57000}, "front-right": {"value": 57016}}, "base_volume": {"value": 6554, "db": "-60.00 dB"}},
        ]);
        assert_eq!(parse(&list, "mic"), Some(Source { name: "mic".into(), volume: 57_016, floor: 6554 }));
        assert_eq!(parse(&list, "a.monitor").unwrap().floor, 65_536);
        assert_eq!(parse(&list, "other"), None);
        let list = json!([{"name": "mic", "volume": {"front-left": {"value": 20000}, "front-right": {"value": 57016}}, "base_volume": {"value": 6554}}]);
        assert_eq!(parse(&list, "mic").unwrap().floor, 57_016);
    }

    #[test]
    fn without_the_setting_nobody_touches_it() {
        let runs = |set: &prefs::Recorder| {
            let ran = Arc::new(AtomicBool::new(false));
            let says = ran.clone();
            drop(start(set, move |stop| {
                while !stop.load(Ordering::Relaxed) {
                    std::thread::yield_now();
                }
                says.store(true, Ordering::Relaxed);
            }));
            ran.load(Ordering::Relaxed)
        };
        let mut s = crate::settings::Settings::builtin();
        assert!(runs(&prefs::Prefs::from_settings(&s).recorder), "until the recording ends");
        s.set_cli("recorder.mic.auto_level", "off").unwrap();
        assert!(!runs(&prefs::Prefs::from_settings(&s).recorder));
    }

    #[test]
    fn it_starts_where_it_was_well() {
        let mic = |volume| Source { name: "mic".into(), volume, floor: 6554 };
        let known = json!({"known": {"mic": [57016, 21000]}});
        assert_eq!(start_at(&known, &mic(57_016)), Some(21_000));
        // Moved by hand since then: it is not touched until it cuts.
        assert_eq!((start_at(&known, &mic(40_000)), start_at(&known, &mic(20_000))), (None, None));
        assert_eq!(start_at(&json!({}), &mic(57_016)), None);
    }

    #[test]
    fn what_is_remembered_is_on_disk() {
        let f = std::env::temp_dir().join(format!("nosbar-mics-{}.json", std::process::id()));
        change(&f, |v| v["now"] = json!(["mic", 57_016, 21_000]));
        change(&f, |v| v["known"]["mic"] = json!([57_016, 21_000]));
        assert_eq!(read(&f), json!({"now": ["mic", 57_016, 21_000], "known": {"mic": [57_016, 21_000]}}));
        std::fs::write(&f, "[]").unwrap();
        assert_eq!(read(&f), json!({}));
        std::fs::remove_file(&f).unwrap();
    }
}
