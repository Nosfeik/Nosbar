//! Which display server and window manager this process runs under.
//!
//! `NOSBAR_BACKEND=x11|wayland` forces the backend (tests, debugging).
//! Otherwise an explicit `XDG_SESSION_TYPE` (set by logind/the display
//! manager) decides, and only without one does a Wayland connection in the
//! environment (`WAYLAND_DISPLAY`, or one handed over as `WAYLAND_SOCKET`):
//! an i3 session can inherit a `WAYLAND_DISPLAY` that points at another,
//! still running compositor.
//! Everything that differs between X11 and Wayland branches on this module,
//! so the choice is made in exactly one place.

use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    X11,
    Wayland,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wm {
    I3,
    Hyprland,
    Sway,
    /// GNOME Shell with the helper extension (gnome/nosbar@nosfeik).
    Gnome,
    /// A Wayland compositor without a workspace backend of its own yet.
    Other,
}

fn is_set(var: &str) -> bool {
    std::env::var_os(var).is_some_and(|v| !v.is_empty())
}

fn detect_backend(forced: Option<&str>, session_type: Option<&str>, wayland: bool) -> Backend {
    match forced.map(str::trim) {
        Some("x11") => return Backend::X11,
        Some("wayland") => return Backend::Wayland,
        _ => {}
    }
    match session_type.map(str::trim) {
        Some("x11") => Backend::X11,
        Some("wayland") => Backend::Wayland,
        // "tty" (a compositor started from a console), "unspecified", unset.
        _ if wayland => Backend::Wayland,
        _ => Backend::X11,
    }
}

fn detect_wm(backend: Backend, hyprland: bool, sway: bool, gnome: bool) -> Wm {
    match backend {
        // i3 is the only window manager supported on X11.
        Backend::X11 => Wm::I3,
        Backend::Wayland if hyprland => Wm::Hyprland,
        Backend::Wayland if sway => Wm::Sway,
        Backend::Wayland if gnome => Wm::Gnome,
        Backend::Wayland => Wm::Other,
    }
}

pub fn backend() -> Backend {
    #[cfg(test)]
    if let Some(wm) = PRETENDED.get() {
        return if wm == Wm::I3 { Backend::X11 } else { Backend::Wayland };
    }
    static BACKEND: OnceLock<Backend> = OnceLock::new();
    *BACKEND.get_or_init(|| {
        detect_backend(
            std::env::var("NOSBAR_BACKEND").ok().as_deref(),
            std::env::var("XDG_SESSION_TYPE").ok().as_deref(),
            // As at start: connecting through `WAYLAND_SOCKET` removes it.
            is_set("WAYLAND_DISPLAY") || crate::lock::handed(),
        )
    })
}

pub fn wm() -> Wm {
    #[cfg(test)]
    if let Some(wm) = PRETENDED.get() {
        return wm;
    }
    static WM: OnceLock<Wm> = OnceLock::new();
    *WM.get_or_init(|| {
        let gnome = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.split(':').any(|d| d.eq_ignore_ascii_case("GNOME")));
        detect_wm(backend(), is_set("HYPRLAND_INSTANCE_SIGNATURE"), is_set("SWAYSOCK"), gnome)
    })
}

pub fn is_wayland() -> bool {
    backend() == Backend::Wayland
}

pub fn is_gnome() -> bool {
    wm() == Wm::Gnome
}

pub fn is_hyprland() -> bool {
    wm() == Wm::Hyprland
}

/// nosbar is the whole desktop here: the notch with its menus, the dock, the
/// capture bar, the recorder... `is_gnome` is only for what really is
/// Mutter's or gsd's, and `gnome::serves` for whether someone answers a
/// method (docs/HYPRLAND.md).
pub fn full() -> bool {
    full_on(wm())
}

fn full_on(wm: Wm) -> bool {
    matches!(wm, Wm::Gnome | Wm::Hyprland)
}

#[cfg(test)]
thread_local! {
    static PRETENDED: std::cell::Cell<Option<Wm>> = const { std::cell::Cell::new(None) };
}

/// For the tests: this thread is in a session of `wm` until it is dropped.
#[cfg(test)]
pub struct Pretend(Option<Wm>);

#[cfg(test)]
pub fn pretend(wm: Wm) -> Pretend {
    Pretend(PRETENDED.replace(Some(wm)))
}

#[cfg(test)]
impl Drop for Pretend {
    fn drop(&mut self) {
        PRETENDED.set(self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_follows_wayland_display_unless_forced() {
        assert_eq!(detect_backend(None, None, false), Backend::X11);
        assert_eq!(detect_backend(None, None, true), Backend::Wayland);
        assert_eq!(detect_backend(Some("x11"), None, true), Backend::X11);
        assert_eq!(detect_backend(Some("wayland"), None, false), Backend::Wayland);
        assert_eq!(detect_backend(Some("nonsense"), None, true), Backend::Wayland);
    }

    #[test]
    fn an_explicit_session_type_beats_an_inherited_wayland_display() {
        // i3 with a WAYLAND_DISPLAY left over from another compositor.
        assert_eq!(detect_backend(None, Some("x11"), true), Backend::X11);
        assert_eq!(detect_backend(None, Some("wayland"), false), Backend::Wayland);
        assert_eq!(detect_backend(None, Some("tty"), true), Backend::Wayland);
        assert_eq!(detect_backend(None, Some("tty"), false), Backend::X11);
        assert_eq!(detect_backend(None, Some(""), true), Backend::Wayland);
        // NOSBAR_BACKEND still wins over both.
        assert_eq!(detect_backend(Some("wayland"), Some("x11"), false), Backend::Wayland);
        assert_eq!(detect_backend(Some("x11"), Some("wayland"), true), Backend::X11);
    }

    #[test]
    fn a_full_desktop_is_gnome_or_hyprland() {
        let all = [Wm::I3, Wm::Hyprland, Wm::Sway, Wm::Gnome, Wm::Other];
        assert_eq!(all.map(full_on), [false, true, false, true, false]);
        let (before, was) = (wm(), backend());
        {
            let _hypr = pretend(Wm::Hyprland);
            assert!(full() && is_hyprland() && is_wayland() && !is_gnome());
            let _gnome = pretend(Wm::Gnome);
            assert!(full() && is_gnome());
        }
        assert_eq!((wm(), backend()), (before, was));
    }

    #[test]
    fn wm_depends_on_backend() {
        assert_eq!(detect_wm(Backend::X11, true, true, true), Wm::I3);
        assert_eq!(detect_wm(Backend::Wayland, true, false, false), Wm::Hyprland);
        assert_eq!(detect_wm(Backend::Wayland, false, true, false), Wm::Sway);
        assert_eq!(detect_wm(Backend::Wayland, false, false, false), Wm::Other);
        assert_eq!(detect_wm(Backend::Wayland, false, false, true), Wm::Gnome);
        assert_eq!(detect_wm(Backend::Wayland, true, false, true), Wm::Hyprland);
    }
}
