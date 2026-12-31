//! Night light on GNOME: gnome-settings-daemon tints the screen and its
//! settings rule. The extension tells how they are (`luz`) and writes what
//! changes here (`luz.poner`).
//!
//! `display.night_*` only mirror them while the bar runs on GNOME: what is in
//! settings.toml is for i3 and Hyprland, and is never pushed at startup. A
//! change is sent field by field against the last mirrored values, so what
//! the user didn't touch stays as GNOME has it.

use super::Config;
use crate::services::gnome;
use serde_json::{json, Map, Value};
use std::sync::Mutex;

/// The settings as they were last mirrored or sent (None: GNOME hasn't said).
static LAST: Mutex<Option<Config>> = Mutex::new(None);

pub(super) fn start() {
    gnome::subscribe("luz", |v| crate::bus::publish("nightlight", &topic(v)));
}

/// The `nightlight` topic; `gnome` has what Ajustes mirrors.
fn topic(v: &Value) -> Value {
    let minutes = |k: &str| (v[k].as_f64().unwrap_or(0.0) * 60.0).round().rem_euclid(1440.0) as i64;
    json!({
        "active": v["activa"],
        "available": v["hay"],
        "gnome": {
            "mode": v["modo"],
            "temp": v["temp"],
            "start": minutes("desde"),
            "end": minutes("hasta"),
        },
    })
}

pub fn mirrored(c: Config) {
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(c);
}

pub(super) fn configure(c: Config) {
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let Some(old) = last.replace(c) else {
        *last = None;
        return;
    };
    let change = changes(&old, &c);
    if !change.is_empty() {
        gnome::send("luz.poner", Value::Object(change));
    }
}

fn changes(old: &Config, new: &Config) -> Map<String, Value> {
    let mut out = Map::new();
    if old.mode != new.mode {
        out.insert("modo".into(), new.mode.as_str().into());
    }
    if old.temp != new.temp {
        out.insert("temp".into(), new.temp.into());
    }
    let hours = |m: u32| f64::from(m) / 60.0;
    if old.start != new.start {
        out.insert("desde".into(), hours(new.start).into());
    }
    if old.end != new.end {
        out.insert("hasta".into(), hours(new.end).into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::Mode;
    use super::*;

    #[test]
    fn only_what_changed_is_sent() {
        let gnome = Config { mode: Mode::Off, temp: 2700, start: 1200, end: 360 };
        assert!(changes(&gnome, &gnome).is_empty());
        let on = Config { mode: Mode::On, ..gnome };
        assert_eq!(Value::Object(changes(&gnome, &on)), json!({"modo": "on"}));
        let later = Config { start: 1230, temp: 3000, ..on };
        assert_eq!(Value::Object(changes(&on, &later)), json!({"desde": 20.5, "temp": 3000}));
    }

    #[test]
    fn hours_become_minutes() {
        let t = topic(&json!({"modo": "schedule", "temp": 2700, "desde": 20.0, "hasta": 6.25, "activa": true, "hay": true}));
        assert_eq!(t["gnome"], json!({"mode": "schedule", "temp": 2700, "start": 1200, "end": 375}));
        assert_eq!((t["active"].as_bool(), t["available"].as_bool()), (Some(true), Some(true)));
        // GNOME also takes 24.0 as midnight.
        assert_eq!(topic(&json!({"desde": 24.0}))["gnome"]["start"], 0);
    }
}
