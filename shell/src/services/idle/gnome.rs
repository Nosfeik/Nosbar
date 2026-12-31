//! Ajustes → Pantalla on GNOME: its own idle times, not ours. GNOME turns
//! the screen off after `org.gnome.desktop.session idle-delay` and locks
//! `…screensaver lock-delay` after that, so Ajustes' two times (screen off,
//! lock) are sums of those. GNOME's value counts: nothing is applied at
//! start. The lock before suspending is GNOME's too.
//!
//! Topic `idle`: `{screen_off, lock}` in minutes, 0 = never.

use super::super::gnome;
use super::Config;
use serde_json::{json, Value};
use std::sync::Mutex;

/// "Never" for the lock alone: 46 days. `lock-enabled` stays on, or GNOME
/// would not lock before suspending either.
const NEVER: u32 = 4_000_000;

/// GNOME's keys, in seconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Keys {
    idle: u32,
    delay: u32,
    locks: bool,
}

impl Keys {
    fn read(v: &Value) -> Option<Keys> {
        let n = |k: &str| v[k].as_u64().and_then(|n| u32::try_from(n).ok());
        Some(Keys { idle: n("idle")?, delay: n("espera")?, locks: v["bloquea"].as_bool()? })
    }

    /// Seconds without input until it locks.
    fn lock(&self) -> Option<u32> {
        (self.locks && self.idle > 0 && self.delay < NEVER / 2).then(|| self.idle + self.delay)
    }

    fn topic(&self) -> Value {
        // Under a minute still isn't "never".
        let minutes = |s: u32| s.div_ceil(60);
        json!({"screen_off": minutes(self.idle), "lock": self.lock().map_or(0, minutes)})
    }

    /// The screen off after `minutes`; the lock stays when it was, or comes
    /// with the screen if that is later now.
    fn screen_off(self, minutes: u32) -> Keys {
        let idle = minutes * 60;
        let delay = match self.lock() {
            Some(lock) if idle > 0 => lock.saturating_sub(idle),
            _ => self.delay,
        };
        Keys { idle, delay, ..self }
    }

    /// Lock after `minutes`. GNOME never locks with the screen still on, so
    /// an earlier lock brings the screen with it.
    fn lock_after(self, minutes: u32) -> Keys {
        let lock = minutes * 60;
        if lock == 0 {
            Keys { delay: NEVER, ..self }
        } else if self.idle == 0 || lock < self.idle {
            Keys { idle: lock, delay: 0, locks: true }
        } else {
            Keys { delay: lock - self.idle, locks: true, ..self }
        }
    }
}

/// GNOME's keys as last read, or as last asked for: a second change right
/// after starts from the first, however long GNOME takes to answer.
static NOW: Mutex<Option<Keys>> = Mutex::new(None);

fn set_now(k: Keys) {
    *NOW.lock().unwrap_or_else(|e| e.into_inner()) = Some(k);
    crate::bus::publish("idle", &k.topic());
}

fn change(f: impl FnOnce(Keys) -> Keys) -> Result<(), String> {
    let now = NOW.lock().unwrap_or_else(|e| e.into_inner()).ok_or("idle: GNOME's times are not known yet")?;
    let new = f(now);
    if new != now {
        set_now(new);
        gnome::send("sesion.inactividad", json!({"idle": new.idle, "espera": new.delay, "bloquea": new.locks}));
    }
    Ok(())
}

pub fn start() {
    gnome::subscribe("sesion.inactividad", |v| {
        if let Some(k) = Keys::read(v) {
            set_now(k);
        }
    });
}

/// A changed `display.lock` or `display.screen_off` (`settings set`); the
/// first config is only what to compare with. Back to 0 is a reset, not
/// "never lock": GNOME keeps what it has (`idle lock 0` does say never).
pub fn configure(new: Config) {
    static LAST: Mutex<Option<Config>> = Mutex::new(None);
    let old = LAST.lock().unwrap_or_else(|e| e.into_inner()).replace(new);
    let Some(old) = old else { return };
    let changed = |old: u32, new: u32| new != 0 && new != old;
    let _ = change(|k| {
        let k = if changed(old.screen_off_after, new.screen_off_after) { k.screen_off(new.screen_off_after) } else { k };
        if changed(old.lock_after, new.lock_after) { k.lock_after(new.lock_after) } else { k }
    });
}

pub fn command(args: &[&str]) -> Result<(), String> {
    let usage = "idle: expected screen-off MINUTES | lock MINUTES (0 = never)";
    let (which, minutes) = match args {
        [w @ ("screen-off" | "lock"), m] => (*w, m.parse::<u32>().ok().filter(|m| *m <= 600).ok_or(usage)?),
        _ => return Err(usage.into()),
    };
    change(|k| if which == "lock" { k.lock_after(minutes) } else { k.screen_off(minutes) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(idle: u32, delay: u32) -> Keys {
        Keys { idle, delay, locks: true }
    }
    fn shown(k: Keys) -> (u64, u64) {
        let t = k.topic();
        (t["screen_off"].as_u64().unwrap(), t["lock"].as_u64().unwrap())
    }

    #[test]
    fn gnome_keys_as_two_times() {
        assert_eq!(shown(keys(900, 0)), (15, 15));
        assert_eq!(shown(keys(300, 300)), (5, 10));
        assert_eq!(shown(keys(0, 0)), (0, 0));
        assert_eq!(shown(Keys { locks: false, ..keys(300, 0) }), (5, 0));
        assert_eq!(shown(keys(30, 0)), (1, 1));
    }

    #[test]
    fn each_time_changes_alone_when_it_can() {
        // Screen sooner: the lock stays at 15.
        assert_eq!(shown(keys(900, 0).screen_off(5)), (5, 15));
        // Screen later than the lock: they go together.
        assert_eq!(shown(keys(300, 300).screen_off(20)), (20, 20));
        assert_eq!(shown(keys(300, 0).lock_after(10)), (5, 10));
        // GNOME can't lock with the screen on.
        assert_eq!(shown(keys(900, 0).lock_after(5)), (5, 5));
        assert_eq!(shown(keys(0, 0).lock_after(10)), (10, 10));
    }

    /// "Never" keeps `lock-enabled`, which also locks before suspending, and
    /// survives moving the other time.
    #[test]
    fn never_locks_alone() {
        let k = keys(300, 0).lock_after(0);
        assert!(k.locks);
        assert_eq!(shown(k), (5, 0));
        assert_eq!(shown(k.screen_off(10)), (10, 0));
        assert_eq!(shown(k.lock_after(5)), (5, 5));
        // GNOME counts it in milliseconds in 32 bits.
        assert!(k.delay.checked_mul(1000).is_some());
    }
}
