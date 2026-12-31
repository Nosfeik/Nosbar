//! Session-specific workspace operations, and where a window command opens.
use super::workspace::{self, Plan, Request, Workspace};
use crate::session;

pub trait Wm: Sync {
    fn start(&self);
    fn workspaces(&self) -> Result<Vec<Workspace>, String>;
    fn switch(&self, req: Request) -> Result<Option<Plan>, String>;
}

struct I3;

impl Wm for I3 {
    fn start(&self) {
        super::i3::start();
    }

    fn workspaces(&self) -> Result<Vec<Workspace>, String> {
        Ok(workspace::workspaces(&super::i3::tree()?))
    }

    fn switch(&self, req: Request) -> Result<Option<Plan>, String> {
        workspace::switch_i3(self.workspaces()?, req)
    }
}

pub fn current() -> Result<&'static dyn Wm, String> {
    match session::wm() {
        session::Wm::I3 => Ok(&I3),
        session::Wm::Hyprland => Ok(&super::hyprland::Hyprland),
        session::Wm::Gnome => Ok(&super::gnome_wm::Gnome),
        _ => Err("unsupported Wayland compositor".into()),
    }
}

/// Where a window command (a shortcut, a script) should open its windows
/// when it doesn't name one (`--output`); asks the compositor, so never on
/// the UI thread. Hyprland, GNOME: the monitor under the pointer. sway: its
/// focused output; its IPC has no cursor position, and with
/// `focus_follows_mouse` (the default) the focus goes where the pointer
/// goes, even between two apps. With focus on click the pointer can be on
/// another output: only an invoker that knows can say so, with `--output`.
/// GNOME: the one under the pointer. None elsewhere.
pub(crate) fn command_output() -> Option<String> {
    match session::wm() {
        session::Wm::Hyprland => super::hyprland::pointer_monitor(),
        session::Wm::Gnome => super::gnome_wm::pointer_monitor(),
        session::Wm::Sway => {
            let out = super::util::command("swaymsg").args(["-t", "get_outputs", "-r"]).output().ok()?;
            let list: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).ok()?;
            focused_output(&list)
        }
        _ => None,
    }
}

/// The monitor the compositor said the user is on, for the UI thread: no
/// round trip. Hyprland and GNOME only.
pub(crate) fn focused_monitor() -> Option<String> {
    match session::wm() {
        session::Wm::Gnome => super::gnome_wm::focused_monitor(),
        _ => super::hyprland::focused_monitor(),
    }
}

/// The focused one of sway's `get_outputs`.
fn focused_output(list: &[serde_json::Value]) -> Option<String> {
    let o = list.iter().find(|o| o["focused"] == true && o["active"] != false)?;
    o["name"].as_str().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sway_opens_where_its_focus_is() {
        let list = [
            json!({"name": "eDP-1", "active": true, "focused": false}),
            json!({"name": "HDMI-A-1", "active": true, "focused": true}),
        ];
        assert_eq!(focused_output(&list).as_deref(), Some("HDMI-A-1"));
        // Nothing focused (all off, or an error reply): the engine decides.
        let off = [json!({"name": "eDP-1", "active": false, "focused": true})];
        assert_eq!(focused_output(&off), None);
        assert_eq!(focused_output(&[]), None);
    }
}
