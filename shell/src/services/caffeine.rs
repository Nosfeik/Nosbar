//! Caffeine: the screen doesn't turn off, lock or sleep by itself while it
//! is on (`nosbar caffeine on|off|toggle`, topic `caffeine` `{on}`).
//!
//! GNOME: an inhibitor of gnome-session, held by a connection of its own;
//! gnome-session drops it when this process dies. Elsewhere: logind's idle
//! inhibitor, and the bar's own idle timers wait (`idle::awake`). It starts
//! off: it never outlives the bar unnoticed.

use super::guard;
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use zbus::blocking::Connection;
use zbus::zvariant::OwnedFd;

/// gnome-session's flags: suspending (4) and the session going idle (8).
const SUSPEND_AND_IDLE: u32 = 4 | 8;

enum Hold {
    Gnome(Connection, u32),
    /// Released on close.
    Logind { _fd: OwnedFd },
    /// Test mode: only the state.
    Nothing,
}

static HOLD: Mutex<Option<Hold>> = Mutex::new(None);
static ON: AtomicBool = AtomicBool::new(false);

pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// The `Awake`s there are where the idle timers are the bar's own.
static KEPT: AtomicUsize = AtomicUsize::new(0);

/// Something holds it now (`keep`), whatever the switch says.
pub fn kept() -> bool {
    KEPT.load(Ordering::Relaxed) > 0
}

/// logind's inhibitor says nothing to the bar's own timers: they ask `kept`.
fn count(more: bool) {
    if crate::session::is_gnome() {
        return;
    }
    if more {
        KEPT.fetch_add(1, Ordering::Relaxed);
    } else {
        KEPT.fetch_sub(1, Ordering::Relaxed);
    }
    super::idle::media_changed();
}

/// Awake for as long as it is there, whatever the switch says.
pub struct Awake(Hold);

/// For something that takes a while and must not be cut short: `why` is what
/// the desktop tells of it.
pub fn keep(why: &str) -> Option<Awake> {
    if cfg!(test) {
        return None;
    }
    let held = hold(why).map(Awake).map_err(|e| eprintln!("nosbar: awake: {e}")).ok();
    if held.is_some() {
        count(true);
    }
    held
}

impl Drop for Awake {
    fn drop(&mut self) {
        self.0.release();
        count(false);
    }
}

impl Hold {
    /// Closing the connection would do, but not before a suspend that comes
    /// right after.
    fn release(&self) {
        if let Hold::Gnome(c, cookie) = self {
            let manager = "org.gnome.SessionManager";
            let _ = c.call_method(Some(manager), "/org/gnome/SessionManager", Some(manager), "Uninhibit", cookie);
        }
    }
}

fn hold(why: &str) -> Result<Hold, String> {
    if crate::session::is_gnome() {
        if !guard::session_bus_allowed("dbus org.gnome.SessionManager Inhibit") {
            return Ok(Hold::Nothing);
        }
        let c = Connection::session().map_err(|e| e.to_string())?;
        let reply = c
            .call_method(
                Some("org.gnome.SessionManager"),
                "/org/gnome/SessionManager",
                Some("org.gnome.SessionManager"),
                "Inhibit",
                &("nosbar", 0u32, why, SUSPEND_AND_IDLE),
            )
            .map_err(|e| e.to_string())?;
        let cookie = reply.body().deserialize().map_err(|e| e.to_string())?;
        return Ok(Hold::Gnome(c, cookie));
    }
    if !guard::side_effects_allowed("dbus logind Inhibit idle") {
        return Ok(Hold::Nothing);
    }
    let c = Connection::system().map_err(|e| e.to_string())?;
    let reply = c
        .call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "Inhibit",
            &("idle", "nosbar", why, "block"),
        )
        .map_err(|e| e.to_string())?;
    Ok(Hold::Logind { _fd: reply.body().deserialize().map_err(|e| e.to_string())? })
}

pub fn set(on: bool) -> Result<(), String> {
    let mut held = HOLD.lock().unwrap_or_else(|e| e.into_inner());
    if on == held.is_some() {
        return Ok(());
    }
    if on {
        *held = Some(hold("Caffeine").map_err(|e| format!("caffeine: {e}"))?);
    } else if let Some(h) = held.take() {
        h.release();
    }
    ON.store(on, Ordering::Relaxed);
    drop(held);
    publish();
    super::idle::media_changed();
    Ok(())
}

fn publish() {
    crate::bus::publish("caffeine", &json!({"on": on()}));
}

pub fn command(args: &[&str]) -> Result<(), String> {
    match args {
        ["on"] => set(true),
        ["off"] => set(false),
        ["toggle"] => set(!on()),
        _ => Err("caffeine: expected on | off | toggle".into()),
    }
}

pub fn start() {
    publish();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A recording holds the bar's own timers, not only logind's.
    #[test]
    fn what_keeps_it_awake_counts() {
        let _s = crate::session::pretend(crate::session::Wm::Hyprland);
        assert!(!kept());
        count(true);
        count(true);
        count(false);
        assert!(kept());
        count(false);
        assert!(!kept());
        // GNOME has its own inhibitor and its own timers.
        let _g = crate::session::pretend(crate::session::Wm::Gnome);
        count(true);
        assert!(!kept());
    }
}
