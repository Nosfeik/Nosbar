//! Leaving Hyprland. Nobody there asks the apps first, as gnome-session does:
//! the compositor just goes, and what was not saved goes with it. So they are
//! closed as if with their own button, and who doesn't close (it asks whether
//! to save, a terminal has something running) or holds the machine (an update,
//! a copy) is named in a notice with a button to leave all the same. Asking
//! for the same again also leaves.

use std::collections::BTreeSet;
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use zbus::blocking::Connection;

use super::LOGIND;
use crate::services::hypr::apps;
use crate::services::{hyprland, util};
use crate::settings::tr;

/// For the windows to close.
const CLOSING: Duration = Duration::from_secs(4);
/// The same asked again within this is an answer to the notice.
const AGAIN: Duration = Duration::from_secs(45);

static TOLD: Mutex<Option<(String, Instant)>> = Mutex::new(None);

pub(super) fn leave(what: &str) -> Result<(), String> {
    let what = what.to_owned();
    std::thread::Builder::new()
        .name("goodbye".into())
        .spawn(move || {
            let r = if again(&what) { go(&what) } else { ask(&what) };
            if let Err(e) = r {
                eprintln!("nosbar: power: {what}: {e}");
            }
        })
        .map(drop)
        .map_err(|e| e.to_string())
}

fn again(what: &str) -> bool {
    let told = TOLD.lock().unwrap_or_else(|e| e.into_inner()).take();
    told.is_some_and(|(w, at)| w == what && at.elapsed() < AGAIN)
}

fn ask(what: &str) -> Result<(), String> {
    let mut left = if what == "logout" { Vec::new() } else { holders() };
    if left.is_empty() {
        left = close_windows();
    }
    if left.is_empty() {
        return go(what);
    }
    *TOLD.lock().unwrap_or_else(|e| e.into_inner()) = Some((what.into(), Instant::now()));
    if notice(what, &left)? && again(what) {
        go(what)?;
    }
    Ok(())
}

fn go(what: &str) -> Result<(), String> {
    match what {
        "logout" => {
            crate::services::hypr::portapapeles::forget();
            util::spawn("sh", &["-c", super::logout_line()])
        }
        // Who held it has been told of.
        _ => util::spawn("systemctl", &[what, "-i"]),
    }
}

/// True: its button was pressed.
fn notice(what: &str, left: &[String]) -> Result<bool, String> {
    let label = match what {
        "logout" => tr("Cerrar sesión", "Log out"),
        "reboot" => tr("Reiniciar", "Restart"),
        _ => tr("Apagar", "Shut down"),
    };
    let out = util::command("notify-send")
        .args(["-a", "nosbar", "-u", "critical", "-A", &format!("go={label}"), tr("Sigue abierto", "Still open"), &left.join("\n")])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("notify-send: {e}"))?;
    Ok(String::from_utf8_lossy(&out.stdout).trim() == "go")
}

/// Close every window; the apps of the ones that stay.
fn close_windows() -> Vec<String> {
    for w in apps::windows() {
        let to = hyprland::lua_string(&format!("address:{}", w.address));
        if let Err(e) = hyprland::command(&format!("dispatch hl.dsp.window.close({{ window = {to} }})")) {
            eprintln!("nosbar: power: {}: {e}", w.class);
        }
    }
    let end = Instant::now() + CLOSING;
    loop {
        let left = apps::windows();
        if left.is_empty() || Instant::now() > end {
            // What it asks has to be seen.
            if let Some(w) = left.first() {
                let _ = apps::focus(w);
            }
            let names: BTreeSet<String> = left.iter().map(|w| w.name()).collect();
            return names.into_iter().collect();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `(what, who, why, mode, uid, pid)` as logind lists them.
type Inhibitor = (String, String, String, String, u32, u32);

/// Who asked logind not to turn the machine off.
fn holders() -> Vec<String> {
    let ask = || -> zbus::Result<Vec<Inhibitor>> {
        Connection::system()?.call_method(Some(LOGIND.0), LOGIND.1, Some(LOGIND.2), "ListInhibitors", &())?.body().deserialize()
    };
    ask().map(|all| holding(&all)).unwrap_or_default()
}

fn holding(all: &[Inhibitor]) -> Vec<String> {
    all.iter()
        .filter(|(what, _, _, mode, ..)| mode.starts_with("block") && what.split(':').any(|w| w == "shutdown"))
        .map(|(_, who, why, ..)| if why.is_empty() { who.clone() } else { format!("{who}: {why}") })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_holds_the_machine() {
        let i = |what: &str, who: &str, why: &str, mode: &str| (what.into(), who.into(), why.into(), mode.into(), 1000, 1);
        let all = [
            i("sleep", "nosbar", "Lock", "delay"),
            i("shutdown", "UPower", "", "delay"),
            i("idle", "nosbar", "Caffeine", "block"),
            i("sleep:shutdown", "PackageKit", "Installing", "block"),
            i("shutdown", "pacman", "", "block-weak"),
        ];
        assert_eq!(holding(&all), ["PackageKit: Installing", "pacman"]);
    }

    #[test]
    fn the_second_time_is_an_answer() {
        *TOLD.lock().unwrap() = Some(("poweroff".into(), Instant::now()));
        assert!(!again("reboot") && !again("poweroff"), "another one starts over");
        *TOLD.lock().unwrap() = Some(("poweroff".into(), Instant::now()));
        assert!(again("poweroff") && !again("poweroff"));
    }
}
