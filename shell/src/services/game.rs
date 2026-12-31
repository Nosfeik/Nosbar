//! Game mode (`nosbar game on|off|toggle`, topic `game` `{on}`): no
//! animations in the bar nor in GNOME, do not disturb and the performance
//! profile.
//!
//! What it changes is written to `$XDG_STATE_HOME/nosbar/game.json`
//! first, and turning it off puts exactly that back, also after the bar (or
//! the machine) restarts in between. Animations are never written anywhere:
//! the bar's follow `on()` and GNOME's are inhibited by the extension.

use super::{gnome, notifications, power, rog};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// The desktop as it was.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Before {
    dnd: bool,
    /// power-profiles-daemon's profile, or asusd's where there is none.
    ppd: Option<String>,
    rog: Option<u64>,
}

static ON: AtomicBool = AtomicBool::new(false);
/// One change at a time.
static CHANGING: Mutex<()> = Mutex::new(());

pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

fn file() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map_or_else(|| super::util::home().join(".local/state"), PathBuf::from)
        .join("nosbar/game.json")
}

fn topic(name: &str) -> Value {
    crate::bus::last(name).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null)
}

fn now() -> Before {
    let ppd = power::profile();
    let rog = topic("rog")["profile"].as_u64().filter(|_| ppd.is_none());
    Before { dnd: topic("notifications")["dnd"]["enabled"] == true, ppd, rog }
}

/// asusd's id for its performance profile.
const ROG_PERFORMANCE: u64 = 1;

impl Before {
    /// The same things as the game wants them.
    fn playing(&self) -> Before {
        Before {
            dnd: true,
            ppd: self.ppd.as_ref().map(|_| "performance".into()),
            rog: self.rog.map(|_| ROG_PERFORMANCE),
        }
    }
}

fn put(b: &Before) {
    let warn = |r: Result<(), String>| {
        if let Err(e) = r {
            eprintln!("nosbar: game: {e}");
        }
    };
    warn(notifications::command(&["dnd", if b.dnd { "on" } else { "off" }]));
    if let Some(p) = &b.ppd {
        warn(power::set_profile(p));
    }
    if let Some(id) = b.rog {
        warn(rog::command(&["profile", &id.to_string()]));
    }
}

fn animations(on: bool) {
    ON.store(on, Ordering::Relaxed);
    if gnome::serves("sesion.juego") {
        gnome::send("sesion.juego", json!({"on": on}));
    }
    crate::bus::publish("game", &json!({"on": on}));
}

fn set(on: bool) -> Result<(), String> {
    let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    if on == self::on() {
        return Ok(());
    }
    if on {
        let before = now();
        save(&before)?;
        animations(true);
        put(&before.playing());
    } else {
        let before = saved();
        if let Some(b) = &before {
            put(b);
        }
        animations(false);
        let _ = std::fs::remove_file(file());
    }
    Ok(())
}

fn save(b: &Before) -> Result<(), String> {
    let path = file();
    let text = serde_json::to_string(b).map_err(|e| e.to_string())?;
    path.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&path, text))
        .map_err(|e| format!("game: {}: {e}", path.display()))
}

fn saved() -> Option<Before> {
    serde_json::from_str(&std::fs::read_to_string(file()).ok()?).ok()
}

pub fn command(args: &[&str]) -> Result<(), String> {
    match args {
        ["on"] => set(true),
        ["off"] => set(false),
        ["toggle"] => set(!on()),
        _ => Err("game: expected on | off | toggle".into()),
    }
}

/// Still on from before a restart: the same again, and what it saved stays.
pub fn start() {
    let before = saved();
    animations(before.is_some());
    if let Some(b) = before {
        let _ = std::thread::Builder::new().name("game".into()).spawn(move || put(&b.playing()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_there_survives_the_file() {
        for b in [
            Before { dnd: true, ppd: Some("power-saver".into()), rog: None },
            Before { dnd: false, ppd: None, rog: Some(2) },
            Before::default(),
        ] {
            let text = serde_json::to_string(&b).unwrap();
            assert_eq!(serde_json::from_str::<Before>(&text).unwrap(), b);
            let p = b.playing();
            // Only what this machine has is touched.
            assert!(p.dnd && p.ppd.is_some() == b.ppd.is_some() && p.rog.is_some() == b.rog.is_some());
        }
        assert_eq!(Before { dnd: false, ppd: Some("balanced".into()), rog: None }.playing().ppd.as_deref(), Some("performance"));
    }
}
