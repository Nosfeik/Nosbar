//! Tiling on GNOME (`nosbar tiling on|off|toggle`, `windows.tiling`): the
//! extension does it (gnome/nosbar@nosfeik/modulos/mosaico.js), this only
//! tells it when. Hyprland tiles by itself, and there it is how
//! (`nosbar tiling dwindle|master|scrolling|next`, `windows.layout`). The
//! other sessions do it their way.

use super::gnome;
use crate::settings as cfg;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

const KEY: &str = "windows.tiling";

/// The last one asked for: the settings live on the UI thread, and the
/// commands do not come from it.
static ON: AtomicBool = AtomicBool::new(false);

/// Whether this session has it.
pub fn available() -> bool {
    crate::session::is_gnome()
}

pub fn on() -> bool {
    cfg::with(|s| s.b(KEY))
}

/// At start, and when it changes.
pub fn apply(on: bool) {
    ON.store(on, Relaxed);
    if gnome::connected() {
        gnome::send("mosaico.poner", json!({"si": on}));
    }
}

/// The ways of `windows.layout`, in the order Super+Y goes round them.
const LAYOUTS: [&str; 3] = ["dwindle", "master", "scrolling"];

fn layout(args: &[&str]) -> Result<&'static str, String> {
    let at = |name: &str| LAYOUTS.iter().position(|l| *l == name);
    let to = match args {
        ["next"] => at(&super::hypr::config::look().layout).map(|now| (now + 1) % LAYOUTS.len()),
        [name] => at(name),
        _ => None,
    };
    to.map(|i| LAYOUTS[i]).ok_or_else(|| "tiling: expected dwindle | master | scrolling | next".into())
}

pub fn command(args: &[&str]) -> Result<(), String> {
    if crate::session::is_hyprland() {
        return crate::ipc::dispatch(&["settings", "set", "windows.layout", layout(args)?].map(str::to_owned));
    }
    let on = match args {
        ["on"] => true,
        ["off"] => false,
        ["toggle"] => !ON.load(Relaxed),
        _ => return Err("tiling: expected on | off | toggle".into()),
    };
    if !available() {
        return Err("tiling: only on GNOME".into());
    }
    // Twice in a row goes back, even before the UI thread saves the first.
    ON.store(on, Relaxed);
    crate::ipc::dispatch(&["settings", "set", KEY, if on { "on" } else { "off" }].map(str::to_owned))
}
