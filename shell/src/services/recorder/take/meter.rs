//! How loud the microphone is, for what shows it: the capture bar before a
//! take, its controls during it, and its page of Ajustes. The microphone is
//! open only while one of them is on screen (`show`); a take that listens on
//! its own (`level`) is heard instead of opening it twice.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{json, Value};

use super::{level, plugged};

/// `{"level": 0..=100, "cut": bool}`; null while nobody shows it.
pub const TOPIC: &str = "mic_level";

/// Where the line starts, dB: under it there is only the room.
const FLOOR: f32 = -54.0;
/// It falls this much per block at the most (50 ms), of 1.
const FALL: f32 = 0.07;
/// Blocks a cut is seen for.
const SEEN: u32 = 20;

/// Quick to go up, slow to come down.
#[derive(Default)]
struct Needle {
    at: f32,
    cut: u32,
}

impl Needle {
    fn hear(&mut self, block: &[i16]) -> Value {
        let (top, part) = level::loudest(block);
        let now = (1.0 - 20.0 * top.max(1e-6).log10() / FLOOR).clamp(0.0, 1.0);
        self.at = now.max(self.at - FALL);
        self.cut = if part > level::CUT { SEEN } else { self.cut.saturating_sub(1) };
        json!({"level": (self.at * 100.0).round() as u32, "cut": self.cut > 0})
    }
}

#[derive(Default)]
struct Ears {
    /// The microphone that is on screen; empty: the default one.
    want: Option<String>,
    /// Listening on our own, to which, and what ends it.
    own: Option<(String, Arc<AtomicBool>)>,
    /// How many takes listen.
    others: u32,
    needle: Needle,
}

fn ears() -> MutexGuard<'static, Ears> {
    static NOW: Mutex<Ears> = Mutex::new(Ears { want: None, own: None, others: 0, needle: Needle { at: 0.0, cut: 0 } });
    NOW.lock().unwrap_or_else(|e| e.into_inner())
}

/// What is on screen shows this microphone, or none.
pub fn show(mic: Option<String>) {
    let mut e = ears();
    if e.want != mic {
        e.want = mic;
        settle(&mut e);
    }
}

fn settle(e: &mut Ears) {
    let need = if e.others > 0 { None } else { e.want.clone() };
    if e.own.as_ref().map(|o| &o.0) != need.as_ref() {
        if let Some((_, stop)) = e.own.take() {
            stop.store(true, Ordering::Relaxed);
        }
        e.needle = Needle::default();
        e.own = need.map(|mic| {
            let stop = Arc::new(AtomicBool::new(false));
            open(mic.clone(), stop.clone());
            (mic, stop)
        });
    }
    if e.want.is_none() {
        crate::bus::publish(TOPIC, &Value::Null);
    }
}

fn open(mic: String, stop: Arc<AtomicBool>) {
    if cfg!(test) || !crate::services::guard::sound_allowed("listen to the microphone") {
        return;
    }
    let work = move || {
        // What a take would hear: without any, not what the speakers play.
        let Some(mic) = plugged::mic(&mic) else { return };
        let heard = level::listen(&mic, &stop, |block| {
            if !stop.load(Ordering::Relaxed) {
                feed(block);
            }
            Ok(())
        });
        if let Err(e) = heard {
            eprintln!("nosbar: recorder: microphone: {e}");
        }
    };
    let _ = std::thread::Builder::new().name("microphone meter".into()).spawn(work);
}

/// What was heard, if somebody looks.
pub(super) fn feed(block: &[i16]) {
    let mut e = ears();
    if e.want.is_some() {
        // Under the lock: nothing comes after the null of who stopped looking.
        crate::bus::publish(TOPIC, &e.needle.hear(block));
    }
}

/// A take is listening, for as long as this is there.
pub(super) struct Heard(());

impl Heard {
    pub fn new() -> Self {
        let mut e = ears();
        e.others += 1;
        settle(&mut e);
        Heard(())
    }
}

impl Drop for Heard {
    fn drop(&mut self) {
        let mut e = ears();
        e.others -= 1;
        settle(&mut e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(top: f32) -> Vec<i16> {
        (0..4800).map(|i| ((i as f32 * 0.03).sin() * top * 32767.0) as i16).collect()
    }

    #[test]
    fn goes_up_at_once_and_comes_down_slowly() {
        let mut n = Needle::default();
        assert_eq!(n.hear(&vec![0; 4800]), json!({"level": 0, "cut": false}));
        let voice = n.hear(&tone(0.25))["level"].as_u64().unwrap();
        assert!((70..90).contains(&voice), "{voice}");
        let after = n.hear(&vec![0; 4800])["level"].as_u64().unwrap();
        assert_eq!(voice - after, 7);
        (0..20).for_each(|_| drop(n.hear(&vec![0; 4800])));
        assert_eq!(n.hear(&vec![0; 4800])["level"], 0);
    }

    #[test]
    fn a_cut_is_seen_for_a_second() {
        let mut n = Needle::default();
        assert_eq!(n.hear(&tone(3.0)), json!({"level": 100, "cut": true}));
        let left = (0..100).take_while(|_| n.hear(&tone(0.1))["cut"] == true).count();
        assert_eq!(left as u32, SEEN - 1);
        // Loud is not cut.
        assert_eq!(n.hear(&tone(0.9))["cut"], false);
    }

    /// Opened by who shows it, never twice, and let go with it.
    #[test]
    fn one_pair_of_ears() {
        let own = || ears().own.as_ref().map(|o| o.0.clone());
        let stop = || ears().own.as_ref().map(|o| o.1.clone()).unwrap();
        show(Some("a".into()));
        let first = stop();
        assert_eq!(own().as_deref(), Some("a"));
        show(Some("b".into()));
        assert!(first.load(Ordering::Relaxed) && own().as_deref() == Some("b"));
        let second = stop();
        {
            let _take = Heard::new();
            assert!(second.load(Ordering::Relaxed) && own().is_none(), "the take is heard instead");
            feed(&tone(0.5));
            assert!(crate::bus::last(TOPIC).unwrap().contains("level"));
        }
        assert_eq!(own().as_deref(), Some("b"), "and back when it ends");
        show(None);
        assert_eq!((own(), crate::bus::last(TOPIC).as_deref()), (None, Some("null")));
        feed(&tone(0.5));
        assert_eq!(crate::bus::last(TOPIC).as_deref(), Some("null"));
    }
}
