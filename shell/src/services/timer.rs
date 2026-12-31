//! Pomodoro, countdown and stopwatch.
//!
//! Topic `timer`: `{running, mode, fresh, left, total, until, since}`.
//! - `mode`: "focus", "break", "timer" or "watch".
//! - `left`: seconds left of `total`; the stopwatch counts up in it, with
//!   `total` 0.
//! - `fresh`: at its start, nothing counted yet.
//! - `until` / `since`: the Unix ms it ends or began while it runs (null
//!   otherwise), for whoever counts on their own.
//!
//! It is published once per second and only while something runs; the
//! thread sleeps until a command the rest of the time. Times are kept in
//! wall time, so a suspend doesn't stop them, and saved with every command,
//! so a restart doesn't either.

use crate::i18n::tr;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MINUTE: i64 = 60_000;
/// Found this late (the laptop slept over it), an end only stops the timer:
/// the break of a focus that ended an hour ago doesn't start now.
const LATE: i64 = 2 * MINUTE;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Focus,
    Break,
    Timer,
    Watch,
}
impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Focus => "focus",
            Self::Break => "break",
            Self::Timer => "timer",
            Self::Watch => "watch",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        [Self::Focus, Self::Break, Self::Timer, Self::Watch].into_iter().find(|m| m.name() == s)
    }
}

/// Minutes of each countdown (Ajustes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lengths {
    pub focus: i64,
    pub pause: i64,
    pub timer: i64,
}
impl Lengths {
    fn now() -> Self {
        super::prefs::get().timer
    }
    fn of(&self, mode: Mode) -> i64 {
        MINUTE
            * match mode {
                Mode::Focus => self.focus,
                Mode::Break => self.pause,
                Mode::Timer => self.timer,
                Mode::Watch => 0,
            }
    }
}

/// Everything in ms.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Clock {
    mode: Mode,
    /// Running: when it ends, or when the stopwatch began.
    at: Option<i64>,
    /// Paused: what was left, or counted.
    held: Option<i64>,
    /// The whole countdown, as it was started.
    total: i64,
}

impl Clock {
    /// Nothing counts for years: a file that says so (damaged, or from
    /// before the date was set) starts over.
    fn sane(self, now: i64) -> Self {
        const YEAR: u64 = 366 * 24 * 3_600_000;
        let near = |t: Option<i64>, of: i64| t.is_none_or(|t| t.abs_diff(of) < YEAR);
        if near(self.at, now) && near(self.held, 0) && near(Some(self.total), 0) { self } else { Self::default() }
    }
    fn fresh(&self) -> bool {
        self.at.is_none() && self.held.is_none()
    }
    fn total(&self, len: &Lengths) -> i64 {
        if self.fresh() { len.of(self.mode) } else { self.total }
    }
    fn left(&self, now: i64, len: &Lengths) -> i64 {
        match (self.at, self.held) {
            (Some(at), _) if self.mode == Mode::Watch => (now - at).max(0),
            (Some(at), _) => (at - now).max(0),
            (None, Some(held)) => held,
            (None, None) => len.of(self.mode),
        }
    }
    fn start(&mut self, now: i64, len: &Lengths) {
        if self.at.is_none() {
            let left = self.left(now, len);
            self.total = self.total(len);
            self.at = Some(if self.mode == Mode::Watch { now - left } else { now + left });
            self.held = None;
        }
    }
    fn pause(&mut self, now: i64, len: &Lengths) {
        if self.at.is_some() {
            self.held = Some(self.left(now, len));
            self.at = None;
        }
    }
    /// More or less time for a countdown already started.
    fn add(&mut self, ms: i64, now: i64, len: &Lengths) {
        if self.fresh() || self.mode == Mode::Watch {
            return;
        }
        let ms = ms.max(MINUTE / 60 - self.left(now, len));
        self.total = (self.total + ms).max(1000);
        self.at = self.at.map(|t| t + ms);
        self.held = self.held.map(|t| t + ms);
    }
    /// A countdown that got to its end: what comes next, and what ended.
    fn tick(&mut self, now: i64, len: &Lengths) -> Option<Mode> {
        let at = self.at.filter(|&t| self.mode != Mode::Watch && t <= now)?;
        let ended = self.mode;
        *self = Self { mode: if ended == Mode::Focus { Mode::Break } else if ended == Mode::Break { Mode::Focus } else { ended }, ..Self::default() };
        if ended == Mode::Focus && now - at < LATE {
            self.start(now, len);
        }
        Some(ended)
    }
    fn json(&self, now: i64, len: &Lengths) -> Value {
        let watch = self.mode == Mode::Watch;
        let left = self.left(now, len);
        json!({
            "running": self.at.is_some(),
            "mode": self.mode.name(),
            "fresh": self.fresh(),
            // A countdown shows its last second until it is over.
            "left": if watch { left / 1000 } else { (left + 999) / 1000 },
            "total": self.total(len) / 1000,
            "until": self.at.filter(|_| !watch),
            "since": self.at.filter(|_| watch),
        })
    }
}

/// The topic as something going on in the closed notch (services/activity.rs).
pub fn activity(t: &Value) -> Option<Value> {
    if t["fresh"] != false {
        return None;
    }
    let (icon, tint) = match t["mode"].as_str()? {
        "focus" => (crate::ui::icons::POMODORO, "accent"),
        "break" => (crate::ui::icons::CAFFEINE, "green"),
        "timer" => ("\u{e2b2}", "accent"),
        _ => ("\u{e492}", "accent"),
    };
    let mut a = json!({ "icon": icon, "tint": tint, "run": ["notch", "clock"] });
    match (t["until"].as_i64(), t["since"].as_i64()) {
        (Some(at), _) => a["until"] = at.into(),
        (_, Some(at)) => a["since"] = at.into(),
        _ => {
            let s = t["left"].as_i64()?;
            a["text"] = format!("{}:{:02}", s / 60, s % 60).into();
        }
    }
    Some(a)
}

enum Cmd {
    Toggle,
    Start,
    Pause,
    Reset,
    Mode(Mode),
    Add(i64),
    /// The next part of the pomodoro.
    Skip,
    /// A countdown of these minutes, now.
    Count(i64),
    /// Other lengths in Ajustes.
    Lengths,
}

fn apply(c: &mut Clock, cmd: Cmd, now: i64, len: &Lengths) {
    match cmd {
        Cmd::Toggle if c.at.is_some() => c.pause(now, len),
        Cmd::Toggle | Cmd::Start => c.start(now, len),
        Cmd::Pause => c.pause(now, len),
        Cmd::Reset => *c = Clock { mode: c.mode, ..Clock::default() },
        Cmd::Mode(m) if m == c.mode => {}
        Cmd::Mode(mode) => *c = Clock { mode, ..Clock::default() },
        Cmd::Add(min) => c.add(min * MINUTE, now, len),
        Cmd::Skip => {
            let mode = if c.mode == Mode::Focus { Mode::Break } else { Mode::Focus };
            *c = Clock { mode, ..Clock::default() };
        }
        Cmd::Count(min) => {
            *c = Clock { mode: Mode::Timer, ..Clock::default() };
            c.start(now, &Lengths { timer: min, ..*len });
        }
        Cmd::Lengths => {}
    }
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}
fn file() -> PathBuf {
    super::util::cache_dir().join("timer.json")
}
fn save(c: &Clock) {
    if let Ok(text) = serde_json::to_string(c) {
        let _ = crate::settings::write_atomic(&file(), &text);
    }
}

fn sender() -> &'static Mutex<Option<Sender<Cmd>>> {
    static T: OnceLock<Mutex<Option<Sender<Cmd>>>> = OnceLock::new();
    T.get_or_init(|| Mutex::new(None))
}
fn send(cmd: Cmd) -> Result<(), String> {
    let tx = sender().lock().unwrap_or_else(|e| e.into_inner());
    tx.as_ref().and_then(|t| t.send(cmd).ok()).ok_or_else(|| "timer: not running".into())
}

/// Ajustes changed the lengths.
pub fn reconfigure() {
    let _ = send(Cmd::Lengths);
}

pub fn start() {
    let (tx, rx) = mpsc::channel();
    *sender().lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    std::thread::spawn(move || {
        let saved = std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str::<Clock>(&t).ok());
        let mut c = saved.unwrap_or_default().sane(now());
        loop {
            let len = Lengths::now();
            let t = now();
            if let Some(ended) = c.tick(t, &len) {
                save(&c);
                ring(ended);
            }
            let v = c.json(t, &len);
            super::activity::set("timer", activity(&v));
            crate::bus::publish("timer", &v);
            let got = if c.at.is_some() {
                // At the next change of its seconds.
                let ms = c.left(t, &len) % 1000;
                let ms = if c.mode == Mode::Watch { 1000 - ms } else if ms == 0 { 1000 } else { ms };
                rx.recv_timeout(Duration::from_millis(ms as u64 + 2))
            } else {
                rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            match got {
                Ok(cmd) => {
                    apply(&mut c, cmd, now(), &Lengths::now());
                    save(&c);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    });
}

/// The end of a countdown: shown even with do not disturb, which is how one
/// works with a pomodoro, and with a quiet sound.
fn ring(ended: Mode) {
    let text = match ended {
        Mode::Focus => tr("Hora de descansar", "Time for a break"),
        Mode::Break => tr("Se acabó el descanso", "Break is over"),
        _ => tr("Se acabó el tiempo", "Time's up"),
    };
    super::notifications::post_urgent(tr("Temporizador", "Timer"), text, "", Some("alarm-symbolic"));
    let sound = "/usr/share/sounds/freedesktop/stereo/complete.oga";
    if super::guard::side_effects_allowed("timer sound") {
        let _ = super::util::spawn("pw-play", &["--volume", "0.4", sound]);
    }
}

/// `timer toggle|start|pause|reset|skip`, `timer mode focus|break|timer|watch`,
/// `timer add MIN` and `timer MIN` (a countdown right now).
pub fn command(args: &[&str]) -> Result<(), String> {
    const USAGE: &str = "usage: timer toggle|start|pause|reset|skip | timer mode focus|break|timer|watch | timer add MIN | timer MIN";
    let cmd = match args {
        ["toggle"] => Cmd::Toggle,
        ["start"] => Cmd::Start,
        ["pause"] => Cmd::Pause,
        ["reset"] => Cmd::Reset,
        ["skip"] => Cmd::Skip,
        ["mode", m] => Cmd::Mode(Mode::parse(m).ok_or(USAGE)?),
        ["add", n] => Cmd::Add(n.parse().ok().filter(|n| (-24 * 60..=24 * 60).contains(n)).ok_or(USAGE)?),
        [n] => Cmd::Count(n.parse().ok().filter(|n| (1..=24 * 60).contains(n)).ok_or(USAGE)?),
        _ => return Err(USAGE.into()),
    };
    send(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEN: Lengths = Lengths { focus: 25, pause: 5, timer: 10 };

    #[test]
    fn counts_down_pauses_and_goes_on() {
        let mut c = Clock::default();
        assert_eq!(c.json(0, &LEN)["left"], 25 * 60);
        assert_eq!(c.json(0, &LEN)["fresh"], true);
        apply(&mut c, Cmd::Toggle, 1000, &LEN);
        assert_eq!(c.json(1000, &LEN)["left"], 1500);
        assert_eq!(c.json(1001, &LEN)["left"], 1500);
        assert_eq!(c.json(2000, &LEN)["left"], 1499);
        assert_eq!(c.json(2000, &LEN)["until"], 1000 + 25 * MINUTE);
        apply(&mut c, Cmd::Toggle, 61_000, &LEN);
        assert_eq!(c.json(500_000, &LEN)["left"], 24 * 60);
        // Paused, another length in Ajustes doesn't change it.
        assert_eq!(c.json(500_000, &Lengths { focus: 50, ..LEN })["total"], 1500);
        apply(&mut c, Cmd::Toggle, 600_000, &LEN);
        assert_eq!(c.tick(600_000 + 24 * MINUTE - 1, &LEN), None);
        apply(&mut c, Cmd::Add(1), 600_000, &LEN);
        assert_eq!(c.json(600_000, &LEN)["left"], 25 * 60);
        assert_eq!(c.json(600_000, &LEN)["total"], 26 * 60);
        apply(&mut c, Cmd::Reset, 600_000, &LEN);
        assert!(c.fresh() && c.mode == Mode::Focus);
    }

    #[test]
    fn a_focus_goes_into_its_break_and_the_break_waits() {
        let mut c = Clock::default();
        c.start(0, &LEN);
        assert_eq!(c.tick(25 * MINUTE + 3, &LEN), Some(Mode::Focus));
        assert_eq!((c.mode, c.at), (Mode::Break, Some(30 * MINUTE + 3)));
        assert_eq!(c.tick(31 * MINUTE, &LEN), Some(Mode::Break));
        assert_eq!(c, Clock::default());
        // The laptop slept over it.
        c.start(0, &LEN);
        assert_eq!(c.tick(90 * MINUTE, &LEN), Some(Mode::Focus));
        assert_eq!((c.mode, c.fresh()), (Mode::Break, true));
    }

    #[test]
    fn it_is_an_activity_once_started() {
        let mut c = Clock::default();
        assert_eq!(activity(&c.json(0, &LEN)), None);
        c.start(0, &LEN);
        assert_eq!(activity(&c.json(0, &LEN)).unwrap()["until"], 25 * MINUTE);
        c.pause(5000, &LEN);
        assert_eq!(activity(&c.json(9000, &LEN)).unwrap()["text"], "24:55");
    }

    #[test]
    fn a_stopwatch_counts_up_and_never_ends() {
        let mut c = Clock::default();
        apply(&mut c, Cmd::Mode(Mode::Watch), 0, &LEN);
        assert_eq!(c.json(5, &LEN)["left"], 0);
        c.start(1000, &LEN);
        assert_eq!(c.json(4999, &LEN)["left"], 3);
        assert_eq!(c.tick(i64::MAX, &LEN), None);
        c.pause(4999, &LEN);
        c.start(10_000, &LEN);
        assert_eq!(c.json(11_001, &LEN)["left"], 5);
    }

    #[test]
    fn less_time_than_left_ends_it() {
        let mut c = Clock::default();
        apply(&mut c, Cmd::Count(2), 0, &LEN);
        assert_eq!(c.json(0, &LEN)["total"], 120);
        apply(&mut c, Cmd::Add(-5), 60_000, &LEN);
        assert_eq!(c.json(60_000, &LEN)["left"], 1);
        assert_eq!(c.tick(61_000, &LEN), Some(Mode::Timer));
    }

    /// What the file says after a crash, by hand or from another year.
    #[test]
    fn any_saved_timer_goes_on() {
        let mut r = crate::garbage::Rng::new(8);
        let sample = serde_json::to_value(Clock::default()).unwrap();
        for _ in 0..500 {
            let mut v = sample.clone();
            crate::garbage::mangle(&mut v, &mut r, 3);
            if let Ok(c) = serde_json::from_value::<Clock>(v) {
                for now in [0, 1_800_000_000_000] {
                    let mut c = c.clone().sane(now);
                    c.json(now, &LEN);
                    c.add(MINUTE, now, &LEN);
                    c.tick(now, &LEN);
                    c.pause(now, &LEN);
                    c.start(now, &LEN);
                }
            }
        }
    }
}
