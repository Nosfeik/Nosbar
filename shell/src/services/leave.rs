//! Lock, sleep, log out, restart and shut down: `nosbar power lock`,
//! `suspend`, `hibernate`, `logout`, `reboot`, `poweroff`.
//!
//! GNOME: its own lock (`org.gnome.ScreenSaver`; there is no session lock
//! for clients in Mutter) and gnome-session, which lets the apps save and
//! object. gnome-session always asks before restarting or shutting down;
//! asking twice is no good, so the extension is told first
//! (`sesion.confirmado`) and answers for GNOME's dialog, unless an app
//! really holds the session. Hibernating is logind's. Hyprland has nobody to
//! ask the apps: `goodbye` does. Elsewhere, what the menus always ran.
//!
//! Topic `leave`: `{suspend, hibernate}`, what logind says can be done.
//! Topic `locked`: the lock screen is up (`bloqueada`, from the extension or
//! `hypr/sesion.rs`): nothing opens under it.

mod goodbye;

use super::{gnome, guard, idle, util};
use crate::session::{self, Wm};
use serde_json::json;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::thread;
use std::time::Duration;
use zbus::blocking::Connection;

const LOGIND: (&str, &str, &str) = ("org.freedesktop.login1", "/org/freedesktop/login1", "org.freedesktop.login1.Manager");
const GNOME_SESSION: (&str, &str, &str) = ("org.gnome.SessionManager", "/org/gnome/SessionManager", "org.gnome.SessionManager");
const SCREENSAVER: (&str, &str, &str) = ("org.gnome.ScreenSaver", "/org/gnome/ScreenSaver", "org.gnome.ScreenSaver");

/// gnome-session answers once the user decided; an error comes at once.
const ERRORS_WITHIN: Duration = Duration::from_secs(2);

pub fn command(what: &str) -> Result<(), String> {
    match what {
        "check" => {
            publish();
            Ok(())
        }
        "lock" if session::is_gnome() => lock(),
        "lock" => {
            idle::lock();
            Ok(())
        }
        "suspend" | "hibernate" => {
            // Going to sleep on purpose: caffeine would hold it.
            super::caffeine::set(false)?;
            sleep(what)
        }
        "logout" | "reboot" | "poweroff" if session::is_hyprland() => goodbye::leave(what),
        "logout" if !session::is_gnome() => util::spawn("sh", &["-c", logout_line()]),
        "reboot" | "poweroff" if !session::is_gnome() => util::spawn("systemctl", &[what]),
        "logout" | "reboot" | "poweroff" => {
            if let Err(e) = gnome::call("sesion.confirmado", json!({"que": what})) {
                eprintln!("nosbar: power: GNOME will ask again: {e}");
            }
            match what {
                // 1: without its dialog.
                "logout" => on_session(GNOME_SESSION, "Logout", 1u32),
                "reboot" => on_session(GNOME_SESSION, "Reboot", ()),
                _ => on_session(GNOME_SESSION, "Shutdown", ()),
            }
        }
        _ => Err("power: expected lock, suspend, hibernate, logout, reboot or poweroff".into()),
    }
}

/// GNOME's lock screen. Also `nosbar lock` there.
pub fn lock() -> Result<(), String> {
    // A test session's lock screen asks the machine's PAM: what a test types
    // there counts as wrong passwords, and locks the user out for minutes.
    if !guard::side_effects_allowed("dbus org.gnome.ScreenSaver Lock") {
        return Ok(());
    }
    on_session(SCREENSAVER, "Lock", ())
}

fn sleep(what: &str) -> Result<(), String> {
    if !session::is_gnome() {
        return util::spawn("systemctl", &[what]);
    }
    if what == "suspend" {
        return on_session(GNOME_SESSION, "Suspend", ());
    }
    if !guard::side_effects_allowed("dbus logind Hibernate") {
        return Ok(());
    }
    let c = Connection::system().map_err(|e| e.to_string())?;
    c.call_method(Some(LOGIND.0), LOGIND.1, Some(LOGIND.2), "Hibernate", &true).map(|_| ()).map_err(|e| e.to_string())
}

fn on_session<B>(to: (&'static str, &'static str, &'static str), method: &'static str, body: B) -> Result<(), String>
where
    B: serde::Serialize + zbus::zvariant::DynamicType + Send + 'static,
{
    if !guard::session_bus_allowed(&format!("dbus {} {method}", to.0)) {
        return Ok(());
    }
    let (tx, rx) = channel();
    thread::spawn(move || {
        let r = Connection::session()
            .and_then(|c| c.call_method(Some(to.0), to.1, Some(to.2), method, &body).map(|_| ()))
            .map_err(|e| format!("{method}: {e}"));
        let _ = tx.send(r);
    });
    match rx.recv_timeout(ERRORS_WITHIN) {
        Ok(r) => r,
        Err(RecvTimeoutError::Timeout) => Ok(()),
        Err(RecvTimeoutError::Disconnected) => Err(format!("{method}: no answer")),
    }
}

/// Hyprland's exit there, i3's elsewhere.
pub fn logout_line() -> &'static str {
    if session::wm() == Wm::Hyprland {
        "hyprctl dispatch 'hl.dsp.exit()'"
    } else {
        "i3-msg exit"
    }
}

/// The shell line of `what` for the older menus: GNOME's goes through this
/// same process.
pub fn line(what: &str) -> String {
    if session::is_gnome() {
        return format!("{} power {what}", idle::shell_quote(&idle::self_exe()));
    }
    match what {
        "logout" => logout_line().into(),
        _ => format!("systemctl {what}"),
    }
}

/// "yes", "challenge" (asks for the password), "inhibited"… ; "no" or "na".
fn possible(answer: &str) -> bool {
    !matches!(answer, "" | "no" | "na")
}

fn publish() {
    let ask = |method: &str| {
        let c = Connection::system().ok()?;
        let reply = c.call_method(Some(LOGIND.0), LOGIND.1, Some(LOGIND.2), method, &()).ok()?;
        reply.body().deserialize::<String>().ok()
    };
    let can = |method: &str| possible(&ask(method).unwrap_or_default());
    crate::bus::publish("leave", &json!({"suspend": can("CanSuspend"), "hibernate": can("CanHibernate")}));
}

pub fn start() {
    let _ = thread::Builder::new().name("leave".into()).spawn(publish);
    if gnome::bridged() {
        gnome::subscribe("bloqueada", |on| crate::bus::publish("locked", on));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logind_answers() {
        for yes in ["yes", "challenge", "inhibited", "inhibitor-blocked", "challenge-inhibitor-blocked"] {
            assert!(possible(yes), "{yes}");
        }
        for no in ["no", "na", ""] {
            assert!(!possible(no), "{no}");
        }
    }

    #[test]
    fn unknown_actions_do_nothing() {
        assert!(command("halt").is_err());
    }
}
