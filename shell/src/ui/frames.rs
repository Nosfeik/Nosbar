//! What each frame costs and when it was seen, asked of a bar that runs:
//! `nosbar probe on|off|mark NAME|dump`. `scripts/dev/fluidez` walks the shell
//! with it and makes the tables.
//!
//! Off (how it starts) every hook is the read of one flag. On, they push small
//! records into memory; nothing is formatted until `dump`.
//!
//! `dump` is one line of JSON: `events` in the order they happened, each an
//! array that starts with its kind. Times are milliseconds since `on`, costs
//! microseconds, windows and words indexes of `names`; `clock` is when `on` was
//! in CLOCK_MONOTONIC:
//!
//! * `["M", t, name]` a mark, `["C", t, words]` a command, `["N", t, what]` news
//!   (a topic, a key, the pointer).
//! * `["T", t, us, [windows]]` a turn of the loop that ended: how long it kept
//!   the thread, and what is still moving after it.
//! * `["S", t, window, step, us]` a step of a turn, of 0.1 ms or more.
//! * `["D", t, window, kind, view, layout, paint, upload, asked, changed, w, h]`
//!   a frame drawn: what it cost, the pixels painted and the ones that came out
//!   different. Kinds: `view` (painted as usual), `same` (viewed, and nothing to
//!   paint), `anim` (a transition of pictures), `panel` (the box of a popup),
//!   `recolor` (a change of theme or accent on its way).
//! * `["K", t, window, seq]` handed to the compositor, `["P", t, seq, us]` shown
//!   by the screen, with its refresh, `["X", t, seq]` never shown.

use std::fmt::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

static ON: AtomicBool = AtomicBool::new(false);
static SEQ: AtomicU64 = AtomicU64::new(0);
static LOG: Mutex<Option<Log>> = Mutex::new(None);

/// Two minutes of everything moving, and then some. What comes after is lost
/// (`dropped`).
const MOST: usize = 1_500_000;
/// Steps shorter than this are not kept.
const SHORT: Duration = Duration::from_micros(100);

type Name = u16;

enum Event {
    Mark(Name),
    Command(Name),
    News(Name),
    Turn(u32, Vec<Name>),
    Step(Name, Name, u32),
    Drawn(Name, Drawn),
    Commit(Name, u64),
    Shown(u64, u32),
    Lost(u64),
}

/// A frame drawn, in microseconds and pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Drawn {
    pub kind: &'static str,
    pub view: u32,
    pub layout: u32,
    pub paint: u32,
    pub upload: u32,
    pub asked: u64,
    pub changed: u64,
    pub size: (u32, u32),
}

struct Log {
    start: Instant,
    /// `start` in the clock the compositor tells the time of a frame with.
    clock: Duration,
    names: Vec<String>,
    events: Vec<(f64, Event)>,
    dropped: usize,
}

impl Log {
    fn new() -> Self {
        Self { start: Instant::now(), clock: monotonic(), names: Vec::new(), events: Vec::with_capacity(1 << 16), dropped: 0 }
    }

    fn name(&mut self, s: &str) -> Name {
        let i = self.names.iter().position(|n| n == s).unwrap_or_else(|| {
            self.names.push(s.to_owned());
            self.names.len() - 1
        });
        i.min(usize::from(Name::MAX)) as Name
    }

    /// Milliseconds since it started (before it: negative).
    fn at(&self, t: Instant) -> f64 {
        match t.checked_duration_since(self.start) {
            Some(d) => d.as_secs_f64() * 1e3,
            None => -(self.start - t).as_secs_f64() * 1e3,
        }
    }

    fn push(&mut self, t: f64, e: Event) {
        if self.events.len() < MOST {
            self.events.push((t, e));
        } else {
            self.dropped += 1;
        }
    }

    fn json(&self) -> String {
        let mut out = String::with_capacity(self.events.len() * 48 + 1024);
        let _ = write!(out, r#"{{"v":1,"ms":{:.3},"clock":{:.3},"dropped":{},"names":{},"events":["#, self.at(Instant::now()), self.clock.as_secs_f64() * 1e3, self.dropped, serde_json::json!(self.names));
        for (i, (t, e)) in self.events.iter().enumerate() {
            out.push_str(if i == 0 { "" } else { "," });
            let _ = match e {
                Event::Mark(n) => write!(out, r#"["M",{t:.3},{n}]"#),
                Event::Command(n) => write!(out, r#"["C",{t:.3},{n}]"#),
                Event::News(n) => write!(out, r#"["N",{t:.3},{n}]"#),
                Event::Turn(us, moving) => write!(out, r#"["T",{t:.3},{us},{moving:?}]"#),
                Event::Step(w, step, us) => write!(out, r#"["S",{t:.3},{w},{step},{us}]"#),
                Event::Drawn(w, d) => write!(
                    out,
                    r#"["D",{t:.3},{w},"{}",{},{},{},{},{},{},{},{}]"#,
                    d.kind, d.view, d.layout, d.paint, d.upload, d.asked, d.changed, d.size.0, d.size.1
                ),
                Event::Commit(w, seq) => write!(out, r#"["K",{t:.3},{w},{seq}]"#),
                Event::Shown(seq, us) => write!(out, r#"["P",{t:.3},{seq},{us}]"#),
                Event::Lost(seq) => write!(out, r#"["X",{t:.3},{seq}]"#),
            };
        }
        out.push_str("]}");
        out
    }
}

/// CLOCK_MONOTONIC, which is also what `Instant` reads.
fn monotonic() -> Duration {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: a valid timespec to fill.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}

pub(crate) fn us(d: Duration) -> u32 {
    d.as_micros().min(u128::from(u32::MAX)) as u32
}

pub(crate) fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

fn log() -> MutexGuard<'static, Option<Log>> {
    LOG.lock().unwrap_or_else(|e| e.into_inner())
}

fn push(t: Instant, e: impl FnOnce(&mut Log) -> Event) {
    if let (true, Some(l)) = (on(), log().as_mut()) {
        let (t, e) = (l.at(t), e(l));
        l.push(t, e);
    }
}

/// The number of the frame about to be handed over.
pub(crate) fn next() -> u64 {
    SEQ.fetch_add(1, Ordering::Relaxed) + 1
}

/// The last frame that got a number is of `window` (this thread's: the UI's).
pub(crate) fn committed(window: &str) {
    super::moved();
    if on() {
        let seq = SEQ.load(Ordering::Relaxed);
        push(Instant::now(), |l| Event::Commit(l.name(window), seq));
    }
}

/// The compositor says when frame `seq` was seen, by its clock.
pub(crate) fn shown(seq: u64, at: Duration, refresh: u32) {
    if let (true, Some(l)) = (on(), log().as_mut()) {
        let t = (at.as_secs_f64() - l.clock.as_secs_f64()) * 1e3;
        l.push(t, Event::Shown(seq, refresh / 1000));
    }
}

pub(crate) fn lost(seq: u64) {
    push(Instant::now(), |_| Event::Lost(seq));
}

pub(crate) fn drawn(window: &str, d: Drawn) {
    push(Instant::now(), |l| Event::Drawn(l.name(window), d));
}

/// A step that started at `since` (`x11::step_time`).
pub(crate) fn step(step: &str, window: &str, since: Instant) {
    let took = since.elapsed();
    if took >= SHORT {
        push(Instant::now(), |l| Event::Step(l.name(window), l.name(step), us(took)));
    }
}

/// A turn that did something: the thread was busy since `since`, and what
/// moves asks for more frames.
pub(crate) fn turn<'a>(since: Instant, moving: impl Iterator<Item = &'a str>) {
    push(Instant::now(), |l| Event::Turn(us(since.elapsed()), moving.map(|w| l.name(w)).collect()));
}

pub(crate) fn news(what: std::fmt::Arguments) {
    push(Instant::now(), |l| Event::News(l.name(&what.to_string())));
}

/// A command came to the socket.
pub fn asked(args: &[String]) {
    if on() && args.first().is_none_or(|a| a != "probe") {
        push(Instant::now(), |l| Event::Command(l.name(&args.join(" "))));
    }
}

/// `nosbar probe …`: the answer, or "ok".
const USAGE: &str = "usage: probe on|off|mark NAME|dump|note|osd volume|brightness|keyboard|muted|profile|touchpad|touchpad-off|airplane|caps|caps-off [LEVEL]";

/// What each key would show.
fn osd_of(kind: &str, level: Option<u32>) -> Option<(&'static str, serde_json::Value)> {
    use serde_json::json;
    Some(match kind {
        "volume" => ("osd", json!({"kind": "volume", "level": level?, "muted": false})),
        "muted" => ("osd", json!({"kind": "volume", "level": level.unwrap_or(30), "muted": true})),
        "brightness" => ("osd", json!({"kind": "brightness", "level": level?})),
        "keyboard" => ("osd", json!({"kind": "keyboard", "level": level.unwrap_or(66)})),
        "profile" => ("osd", json!({"kind": "profile"})),
        "touchpad" => ("osd", json!({"kind": "other", "icon": "touchpad-enabled-symbolic", "label": ""})),
        "touchpad-off" => ("osd", json!({"kind": "other", "icon": "touchpad-disabled-symbolic", "label": "", "muted": true})),
        "airplane" => ("osd", json!({"kind": "other", "icon": "airplane-mode-symbolic", "label": "Airplane mode on"})),
        "caps" | "caps-off" => ("lock_osd", json!({"caps": kind == "caps", "kind": "caps", "on": kind == "caps"})),
        _ => return None,
    })
}

pub fn command(args: &[&str]) -> Result<String, String> {
    let ok = || Ok("ok".to_owned());
    match args {
        ["on"] => {
            *log() = Some(Log::new());
            ON.store(true, Ordering::Relaxed);
            ok()
        }
        // What it has can still be read.
        ["off"] => {
            ON.store(false, Ordering::Relaxed);
            ok()
        }
        ["mark", name] if on() => {
            push(Instant::now(), |l| Event::Mark(l.name(name)));
            ok()
        }
        ["mark", _] => Err("probe: it is off (probe on)".into()),
        ["dump"] => log().as_ref().map(Log::json).ok_or_else(|| "probe: it was never on".into()),
        // One with buttons that do nothing, not by D-Bus: nobody else hears of it. Says its id.
        ["note"] => Ok(crate::services::notifications::post_local("nosbar", "Probe", "nosbar probe", None, &[("One", "/dev/null"), ("Two", "/dev/null")]).to_string()),
        // What a key of the volume or of the brightness shows, without moving either.
        ["osd", kind @ ("volume" | "brightness")] => {
            crate::bus::publish("osd", &serde_json::json!({"kind": kind, "seq": 1_000_000 + next()}));
            ok()
        }
        // The others, and a level of nobody.
        ["osd", kind, level @ ..] => {
            let level = level.first().and_then(|l| l.parse::<u32>().ok());
            let (topic, mut v) = osd_of(kind, level).ok_or(USAGE)?;
            v["seq"] = (1_000_000 + next()).into();
            crate::bus::publish(topic, &v);
            ok()
        }
        _ => Err(USAGE.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test: the log is of the whole process.
    #[test]
    fn it_keeps_what_happens_only_while_it_is_on() {
        committed("bar");
        assert!(!on() && command(&["mark", "a"]).is_err());
        assert_eq!(command(&["on"]).unwrap(), "ok");
        command(&["mark", "launcher"]).unwrap();
        asked(&["notch".into(), "launcher".into()]);
        asked(&["probe".into(), "dump".into()]);
        let since = Instant::now() - Duration::from_millis(5);
        step("layout", "notch", since);
        step("short", "notch", Instant::now());
        let d = Drawn { kind: "view", view: 10, layout: 20, paint: 30, upload: 40, asked: 400, changed: 0, size: (20, 30) };
        drawn("notch", d);
        let seq = next();
        committed("notch");
        shown(seq, monotonic(), 4_166_667);
        turn(since, ["notch", "bar"].into_iter());
        command(&["off"]).unwrap();
        drawn("notch", d);
        let v: serde_json::Value = serde_json::from_str(&command(&["dump"]).unwrap()).unwrap();
        let events = v["events"].as_array().unwrap();
        let name = |i: &serde_json::Value| v["names"][i.as_u64().unwrap() as usize].as_str().unwrap().to_owned();
        // Others of the suite may draw at the same time.
        let of = |k: &str| events.iter().filter(|e| e[0] == k).cloned().collect::<Vec<_>>();
        assert_eq!(name(&of("M")[0][2]), "launcher");
        assert!(of("C").iter().any(|e| name(&e[2]) == "notch launcher") && !of("C").iter().any(|e| name(&e[2]).starts_with("probe")));
        assert!(of("S").iter().any(|e| name(&e[3]) == "layout" && e[4].as_u64().unwrap() >= 5000));
        assert!(!of("S").iter().any(|e| name(&e[3]) == "short"));
        let mine: Vec<_> = of("D").into_iter().filter(|e| name(&e[2]) == "notch" && e[4] == 10).collect();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].as_array().unwrap()[3..].to_vec(), serde_json::json!(["view", 10, 20, 30, 40, 400, 0, 20, 30]).as_array().unwrap().clone());
        assert!(of("K").iter().any(|e| e[3] == seq));
        let p = of("P").into_iter().find(|e| e[2] == seq).unwrap();
        assert!(p[3] == 4166 && p[1].as_f64().unwrap() >= 0.0 && p[1].as_f64().unwrap() < 5000.0);
        let t = &of("T")[0];
        assert_eq!(t[3].as_array().unwrap().iter().map(name).collect::<Vec<_>>(), ["notch", "bar"]);
    }
}
