//! `nosbar session autostart`: the apps of `~/.config/autostart`, as GNOME
//! starts them. Hyprland starts none.
//!
//! systemd already has a unit of each one (`systemd-xdg-autostart-generator`),
//! which looks at `OnlyShowIn` and `NotShowIn` with the desktop of its
//! environment when it starts, and ends with the session. Here they are only
//! told to start: the target that has them all does not take orders from a
//! person, and one of its lines must not run (`ours`).
//!
//! `session.lua` runs it once per session, with the environment already sent
//! to systemd.

use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use super::super::super::util;

const TRAY: &str = "org.kde.StatusNotifierWatcher";
/// An app that finds no tray when it starts goes without its icon.
const WAITS: Duration = Duration::from_secs(15);

pub fn main() -> ExitCode {
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else { return ExitCode::SUCCESS };
    let units = units(&Path::new(&runtime).join("systemd/generator.late/xdg-desktop-autostart.target.wants"));
    if units.is_empty() {
        return ExitCode::SUCCESS;
    }
    wait_for_tray();
    println!("nosbar: autostart: {}", units.join(" "));
    let done = util::command("systemctl").args(["--user", "start", "--no-block", "--"]).args(&units).status();
    match done {
        Ok(s) if s.success() => ExitCode::SUCCESS,
        Ok(s) => {
            eprintln!("nosbar: autostart: systemctl: {s}");
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("nosbar: autostart: systemctl: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The ones to start, by their names.
fn units(wanted: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(wanted)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !std::fs::read_to_string(e.path()).is_ok_and(|unit| ours(&unit)))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    out.sort();
    out
}

/// "Not on GNOME" is said by who does what GNOME already has: the icon of
/// the network (nm-applet). Here the bar has it.
fn ours(unit: &str) -> bool {
    // ExecCondition=/usr/lib/systemd/systemd-xdg-autostart-condition -- "ONLY" "NOT:NOT"
    let condition = unit.lines().find(|l| l.starts_with("ExecCondition=") && l.contains("autostart-condition"));
    condition.and_then(|l| l.split('"').nth(3)).is_some_and(|not| not.split(':').any(|d| d == "GNOME"))
}

fn wait_for_tray() {
    let end = Instant::now() + WAITS;
    let Ok(conn) = zbus::blocking::Connection::session() else { return };
    let Ok(bus) = zbus::blocking::fdo::DBusProxy::new(&conn) else { return };
    let Ok(name) = zbus::names::BusName::try_from(TRAY) else { return };
    while Instant::now() < end && bus.name_has_owner(name.clone()).is_ok_and(|there| !there) {
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_starts_on_gnome_starts_here() {
        let dir = std::env::temp_dir().join(format!("nosbar-autostart-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let condition = |only: &str, not: &str| format!("[Service]\nExecStart=:/usr/bin/x\nExecCondition=/usr/lib/systemd/systemd-xdg-autostart-condition -- \"{only}\" \"{not}\"\n");
        for (name, unit) in [
            ("app-spotifast@autostart.service", "[Service]\nExecStart=:/opt/spotifast --start-hidden\n".to_owned()),
            (r"app-nm\x2dapplet@autostart.service", condition("", "KDE:GNOME")),
            // systemd says no to these two by itself, or yes one day.
            ("app-mail@autostart.service", condition("GNOME", "")),
            ("app-other@autostart.service", condition("", "Hyprland")),
        ] {
            std::fs::write(dir.join(name), unit).unwrap();
        }
        assert_eq!(units(&dir), ["app-mail@autostart.service", "app-other@autostart.service", "app-spotifast@autostart.service"]);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(units(&dir).is_empty());
    }
}
