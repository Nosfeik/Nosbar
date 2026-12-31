//! Every window alike (Ajustes → Ventanas): corners, shadow, title bar and
//! the air around them. Three roads, by who draws the window:
//!
//! - the extension rounds what the app does not and paints the bar of the
//!   ones without a GTK one (`modulos/marcos.js`), live; on Hyprland they are
//!   its own options (`hypr/aspecto.rs`), without title bars;
//! - GTK reads its style once, at start: `nosbar.css`, which `gtk.css`
//!   imports last. The dotfiles of the other sessions write `gtk.css` again,
//!   so the import is checked every time. Dark and light do change live in
//!   GTK3, with a theme for each (`theme.rs`);
//! - kitty goes without its bar when there are no titles, live too: an
//!   include with the desktop's name, so the other sessions never read it.

use crate::settings::{self as cfg, Settings};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

mod theme;

const GTK4: &str = include_str!("windows/gtk4.css");
const GTK4_RADIUS: &str = include_str!("windows/gtk4-radius.css");
const GTK4_UNTITLED: &str = include_str!("windows/gtk4-untitled.css");
const GTK3: &str = include_str!("windows/gtk3.css");
const GTK3_RADIUS: &str = include_str!("windows/gtk3-radius.css");
const GTK3_UNTITLED: &str = include_str!("windows/gtk3-untitled.css");

const HEAD: &str = "/* Written by nosbar: Ajustes > Ventanas. */\n";
const CSS: &str = "nosbar.css";
const IMPORT: &str = "@import url(\"nosbar.css\");";
/// `kitty.conf` includes it as `nosbar-${XDG_CURRENT_DESKTOP}.conf`.
fn kitty() -> &'static str {
    if crate::session::is_hyprland() { "nosbar-Hyprland.conf" } else { "nosbar-GNOME.conf" }
}

#[derive(Clone, Copy, PartialEq)]
struct Look {
    titles: bool,
    radius: u32,
    dark: bool,
    paint: theme::Paint,
}

/// At start, and when a setting of the page or the theme changes.
pub fn apply(s: &Settings) {
    if !super::gnome::offers("aspecto") {
        return;
    }
    let (titles, radius) = (s.window_titles(), s.window_radius());
    super::gnome::send("aspecto", serde_json::json!({
        "radio": radius,
        "margen": s.window_gap(),
        "titulos": titles,
    }));
    if crate::session::is_gnome() {
        super::gnome::send("vista.poner", serde_json::json!({"si": s.b("windows.overview")}));
    }
    if !cfg::live() {
        return;
    }
    let palette = s.palette();
    let accent = palette.hue(&s.s("notch.palette_accent")).map(|h| h.color);
    let turn = if matches!(palette, crate::theme::Palette::Own(_)) { crate::theme::store::turn() } else { 0 };
    let look = Look { titles, radius, dark: !crate::theme::is_light(), paint: theme::Paint { palette, accent, turn } };
    std::thread::spawn(move || {
        // One at a time: a slider being dragged asks for many.
        static LAST: Mutex<Option<Look>> = Mutex::new(None);
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if *last == Some(look) {
            return;
        }
        // First the themes: the css leaves the colors to them.
        let themed = theme::put(look.paint);
        let errors = write(&base(), look, themed.is_ok());
        for error in themed.err().into_iter().chain(errors) {
            eprintln!("nosbar: windows: {error}");
        }
        *last = Some(look);
    });
}

fn base() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| super::util::home().join(".config"))
}

fn gtk4(look: Look) -> String {
    let mut css = format!("{HEAD}{GTK4}");
    if look.radius > 0 {
        css += &GTK4_RADIUS.replace("@radius@", &look.radius.to_string());
    }
    if !look.titles {
        css += GTK4_UNTITLED;
    }
    css
}

/// `themed`: our GTK theme is in use and has the colors, live.
fn gtk3(look: Look, themed: bool) -> String {
    let mut css = format!("{HEAD}{GTK3}");
    if look.radius > 0 {
        css += GTK3_RADIUS;
    }
    if !look.titles {
        css += GTK3_UNTITLED;
    }
    if !themed {
        css += "\n";
        css += &theme::colors(look.paint, look.dark);
    }
    css
}

fn write(base: &Path, look: Look, themed: bool) -> Vec<String> {
    let mut errors = Vec::new();
    for (dir, css, uncover) in [("gtk-4.0", gtk4(look), false), ("gtk-3.0", gtk3(look, themed), themed)] {
        let dir = base.join(dir);
        let done = cfg::write_if_changed(&dir.join(CSS), &css).and_then(|_| import(&dir.join("gtk.css"), uncover));
        errors.extend(done.err());
    }
    // kitty watches its files. Only for who has the include (gnome/instalar.sh).
    let dir = base.join("kitty");
    if dir.is_dir() {
        let conf = format!("hide_window_decorations {}\n", if look.titles { "no" } else { "titlebar-only" });
        errors.extend(cfg::write_if_changed(&dir.join(kitty()), &conf).err());
    }
    errors
}

/// The import goes last: what comes after wins, and other programs leave
/// their colors in `gtk.css` itself. With `uncover` they stop counting.
fn import(path: &Path, uncover: bool) -> Result<(), String> {
    let old = match std::fs::read_to_string(path) {
        Ok(old) => old,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let new = if uncover { theme::uncover(&old) } else { old.clone() };
    let new = with_import(&new).unwrap_or(new);
    if new == old {
        return Ok(());
    }
    // Through a link, as the dotfiles leave it.
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    cfg::write_atomic(&real, new)
}

fn with_import(old: &str) -> Option<String> {
    if old.lines().rfind(|l| !l.trim().is_empty()) == Some(IMPORT) {
        return None;
    }
    let mut new: String = old.lines().filter(|l| *l != IMPORT).flat_map(|l| [l, "\n"]).collect();
    new.push_str(IMPORT);
    new.push('\n');
    Some(new)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: Look = Look { titles: true, radius: 0, dark: false, paint: theme::Paint { palette: crate::theme::Palette::Nosbar, accent: None, turn: 0 } };

    /// Ardia moves its window buttons with its layout: the extension looks for
    /// them in a row of pixels (botones.js), here with rows of the real app.
    #[test]
    fn the_buttons_of_ardia_are_found() {
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../scripts/dev/gnome/botones.js");
        // Comes with GNOME; elsewhere there is no extension to test.
        let Ok(out) = crate::services::util::command("gjs").args(["-m", script]).output() else { return };
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert!(String::from_utf8_lossy(&out.stdout).ends_with(" bien\n"));
    }

    #[test]
    fn each_piece_only_when_asked() {
        // With 0 px and titles it is only the bar with the capsule.
        assert_eq!(gtk4(PLAIN), format!("{HEAD}{GTK4}"));
        assert!(!gtk3(PLAIN, true).contains("opacity: 0;"));
        let all = Look { titles: false, radius: 14, dark: true, ..PLAIN };
        assert!(gtk4(all).contains("--window-radius: 14px;") && gtk4(all).contains("opacity: 0;"));
        assert!(!gtk4(all).contains('@'));
        // No color of a mode, unless there are no themes.
        assert_eq!(gtk3(all, true), gtk3(Look { dark: false, ..all }, true));
        assert!(!gtk3(all, true).contains('#') && !gtk3(all, true).contains("@define-color"));
        assert!(gtk3(all, false).contains("window_bg_color #171717"));
        assert!(gtk3(PLAIN, false).contains("window_bg_color #fdfdfd"));
    }

    #[test]
    fn the_import_goes_last_and_once() {
        let new = with_import("@import url(\"titlebar.css\");\n@define-color a #fff;").unwrap();
        assert_eq!(new, "@import url(\"titlebar.css\");\n@define-color a #fff;\n@import url(\"nosbar.css\");\n");
        assert_eq!(with_import(&new), None);
        // Something was added after it.
        let again = with_import(&format!("{new}@define-color b #000;\n")).unwrap();
        assert_eq!(again.matches(IMPORT).count(), 1);
        assert!(again.trim_end().ends_with(IMPORT));
        assert_eq!(with_import("").unwrap(), format!("{IMPORT}\n"));
    }

    #[test]
    fn writes_what_changed() {
        let base = std::env::temp_dir().join(format!("nosbar-windows-{}", std::process::id()));
        std::fs::create_dir_all(base.join("kitty")).unwrap();
        for dir in ["gtk-3.0", "gtk-4.0"] {
            std::fs::create_dir_all(base.join(dir)).unwrap();
            std::fs::write(base.join(dir).join("gtk.css"), "@define-color window_bg_color #000;\n").unwrap();
        }
        assert!(write(&base, Look { titles: false, ..PLAIN }, true).is_empty());
        let read = |p: &str| std::fs::read_to_string(base.join(p)).unwrap();
        assert_eq!(read("kitty/nosbar-GNOME.conf"), "hide_window_decorations titlebar-only\n");
        assert_eq!(read("gtk-4.0/gtk.css"), format!("@define-color window_bg_color #000;\n{IMPORT}\n"));
        assert_eq!(read("gtk-3.0/gtk.css"), format!("@define-color nosbar_was_window_bg_color #000;\n{IMPORT}\n"));
        assert!(read("gtk-3.0/nosbar.css").contains("opacity: 0;"));
        std::fs::remove_dir_all(&base).unwrap();
    }
}
