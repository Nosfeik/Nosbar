//! GTK3 does not know about dark and light, and an open app never reads the
//! user's css again. What it does load again is the theme, when its name
//! changes. So each mode is a small theme of ours, adw-gtk3 with the bar's
//! colors. What `gtk.css` says about those colors would cover the theme's:
//! there they get another name (`uncover`). The user's css must not point at
//! names of ours instead: under any other theme (`GTK_THEME`, an app without
//! dconf) they don't exist, and GTK3 paints the window with nothing.
//!
//! A palette of its own (`notch.palette`) has its two themes, so choosing it
//! is a new name too.
//!
//! The extension keeps `gtk-theme` next to `color-scheme`, whoever changes
//! it (`modulos/pantalla.js`). `desinstalar.sh` undoes all of it, here and on
//! Hyprland.

use super::HEAD;
use crate::services::{apps, gnome, guard, util};
use crate::settings as cfg;
use crate::theme::{Pair, Palette, Tones};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const LIGHT: &str = include_str!("gtk3-light.css");
const DARK: &str = include_str!("gtk3-dark.css");
const DEFINE: &str = "@define-color ";
const ASIDE: &str = "nosbar_was_";
/// adw-gtk3 writes in white on the accent of these, whatever
/// `accent_fg_color` says, and a palette's accent can be a light one.
const INK: &str = "button.suggested-action:not(.flat), button.suggested-action:not(.flat):hover, \
button.suggested-action:not(.flat):active, button.suggested-action:not(.flat):checked { color: @accent_fg_color; }\n";

/// The palette, and the accent in use if it is one of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Paint {
    pub palette: Palette,
    pub accent: Option<Pair>,
    /// Of the colors of a file, which can be others under the same name.
    pub turn: u64,
}
static FLIP: AtomicBool = AtomicBool::new(false);

/// For `gtk-theme`. `gnome/desinstalar.sh` knows them too.
fn name(palette: Palette, dark: bool) -> String {
    let mode = if dark { "dark" } else { "light" };
    match palette {
        Palette::Nosbar => format!("nosbar-{mode}"),
        // One place for all of the files', and another one for the next: an open
        // app only reads a theme again when its name is another.
        Palette::Own(_) => format!("nosbar-own-{}-{mode}", if FLIP.load(Ordering::Relaxed) { 'b' } else { 'a' }),
        other => format!("nosbar-{}-{mode}", other.as_str()),
    }
}

/// The colors of a mode: the theme has them, or the css without themes.
pub fn colors(paint: Paint, dark: bool) -> Cow<'static, str> {
    match paint.palette {
        // There is no glass in the windows of the apps: they are the ones of the first one.
        Palette::Glass => of_tones(&Palette::Nosbar.tones(), paint.accent, dark).into(),
        Palette::Nosbar => (if dark { DARK } else { LIGHT }).into(),
        other => of_tones(&other.tones(), paint.accent, dark).into(),
    }
}

/// The same names with the colors of a palette, and its text on the accent.
fn of_tones(t: &Tones, accent: Option<Pair>, dark: bool) -> String {
    let accent = accent.or(t.accents.first().map(|h| h.color)).unwrap_or(t.text);
    let css = names().fold(String::new(), |css, name| {
        let (dark_, light) = match name {
            "accent_color" | "accent_bg_color" => accent,
            "accent_fg_color" => t.accents.iter().find(|h| h.color == accent).map_or(t.on_accent, |h| h.on),
            n if n.ends_with("_fg_color") => t.text,
            n if n.starts_with("sidebar_") || n.starts_with("card_") => t.pane,
            // What floats is a step up in dark, and as the window in light.
            "dialog_bg_color" | "popover_bg_color" => (t.pane.0, t.bg.1),
            _ => t.bg,
        };
        css + &format!("{DEFINE}{name} #{:06x};\n", if dark { dark_ } else { light })
    });
    css + INK
}

/// The names both modes define.
fn names() -> impl Iterator<Item = &'static str> {
    LIGHT.lines().filter_map(|l| l.strip_prefix(DEFINE)?.split(' ').next())
}

/// `gtk.css` with the theme's colors in sight. Only their names change, so
/// `gnome/desinstalar.sh` can give them back.
pub fn uncover(css: &str) -> String {
    names().fold(css.to_owned(), |css, name| css.replace(&format!("{DEFINE}{name} "), &format!("{DEFINE}{ASIDE}{name} ")))
}

/// The theme each one is built on: adw-gtk3 where it is, or GTK's own.
fn import(themes: &[PathBuf], dark: bool, gtk: &str) -> String {
    let adw = if dark { "adw-gtk3-dark" } else { "adw-gtk3" };
    let found = themes.iter().map(|t| t.join(adw).join(gtk).join("gtk.css")).find(|f| f.is_file());
    let url = match found {
        Some(file) => format!("file://{}", file.display()),
        None => {
            let own = match (gtk, dark) {
                ("gtk-3.0", false) => "Adwaita/gtk-contained.css",
                ("gtk-3.0", true) => "Adwaita/gtk-contained-dark.css",
                (_, false) => "Default/Default-light.css",
                (_, true) => "Default/Default-dark.css",
            };
            format!("resource:///org/gtk/libgtk/theme/{own}")
        }
    };
    format!("{HEAD}@import url(\"{url}\");\n")
}

/// No `gtk-dark.css`: `gtk-application-prefer-dark-theme` in `settings.ini`
/// would paint the light one dark.
fn gtk3(themes: &[PathBuf], paint: Paint, dark: bool) -> String {
    import(themes, dark, "gtk-3.0") + &colors(paint, dark)
}

fn write(to: &Path, themes: &[PathBuf], paint: Paint) -> Result<(), String> {
    for dark in [false, true] {
        let dir = to.join(name(paint.palette, dark));
        cfg::write_if_changed(&dir.join("gtk-3.0/gtk.css"), &gtk3(themes, paint, dark))?;
        // For what uses GTK4 without libadwaita. In dark it looks for its
        // own file and never for the other; adw-gtk3's is the same in both.
        for file in ["gtk.css", "gtk-dark.css"] {
            cfg::write_if_changed(&dir.join("gtk-4.0").join(file), &import(themes, dark, "gtk-4.0"))?;
        }
    }
    Ok(())
}

/// Write both and have the extension use the one of now. Not on the UI
/// thread. After an error the css must carry the colors itself.
pub fn put(paint: Paint) -> Result<(), String> {
    let mut themes: Vec<PathBuf> = apps::data_dirs().iter().map(|d| d.join("themes")).collect();
    // The package's first: a copy in the home can be an old one.
    let home = themes.remove(0);
    themes.extend([home.clone(), util::home().join(".themes")]);
    if !guard::may_write(&home) || !guard::session_bus_allowed("set gtk-theme") {
        return Err("no GTK themes in test mode".into());
    }
    if matches!(paint.palette, Palette::Own(_)) {
        FLIP.fetch_xor(true, Ordering::Relaxed);
    }
    write(&home, &themes, paint)?;
    let name = |dark| name(paint.palette, dark);
    gnome::call("tema.gtk", serde_json::json!({"claro": name(false), "oscuro": name(true)})).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_theme_for_each_mode() {
        let nosbar = |dark| name(Palette::Nosbar, dark);
        assert_eq!((nosbar(false), nosbar(true)), ("nosbar-light".into(), "nosbar-dark".into()));
        // Qt and others tell by the end of the name.
        assert!(Palette::ALL.iter().all(|p| name(*p, true).ends_with("-dark")));
        assert!(gtk3(&[], Paint::default(), false).contains("@define-color window_bg_color #fdfdfd;"));
        assert!(gtk3(&[], Paint::default(), true).contains("@define-color window_bg_color #171717;"));
        // One that only a mode had would stay covered in the other.
        assert_eq!(names().count(), DARK.matches(DEFINE).count());
        assert!(names().all(|n| DARK.contains(&format!("{DEFINE}{n} "))));
    }

    /// Who takes the themes away again, on each desktop.
    const UNINSTALL: [&str; 2] = [include_str!("../../../../gnome/desinstalar.sh"), include_str!("../../../../hyprland/desinstalar.sh")];

    /// Another palette has other themes, with every color: open apps change
    /// by the name.
    #[test]
    fn a_palette_has_its_own() {
        let paint = Paint { palette: Palette::Midnight, accent: None, turn: 0 };
        assert_eq!((name(paint.palette, false), name(paint.palette, true)), ("nosbar-midnight-light".into(), "nosbar-midnight-dark".into()));
        for (dark, bg, accent) in [(true, "#16181d", "#46aec5"), (false, "#fbfcfd", "#006488")] {
            let css = colors(paint, dark);
            assert_eq!(css.matches(DEFINE).count(), names().count());
            assert!(css.ends_with("{ color: @accent_fg_color; }\n"));
            assert!(css.contains(&format!("{DEFINE}window_bg_color {bg};")) && css.contains(&format!("{DEFINE}accent_bg_color {accent};")), "{css}");
        }
        let purple = Paint { accent: Some((0xb38bd2, 0x7f42a6)), ..paint };
        assert!(colors(purple, true).contains("accent_bg_color #b38bd2;"));
        for uninstall in UNINSTALL {
            for p in Palette::ALL.iter().filter(|p| **p != Palette::Nosbar) {
                assert!(uninstall.contains(&format!("nosbar-{}-", p.as_str())), "{p:?} stays behind");
            }
            assert!(uninstall.contains("nosbar-own-{a,b}-{light,dark}"), "the ones of a file stay behind");
        }
    }

    #[test]
    fn what_covers_the_theme_gets_another_name() {
        let old = "@define-color window_bg_color rgba(0, 0, 0, 1);\n  @define-color view_fg_color #fff;\n\
            @define-color sidebar_border_color @window_bg_color;\n@define-color mine #123456;\n.a { color: @view_fg_color; }\n";
        let new = uncover(old);
        assert_eq!(new, "@define-color nosbar_was_window_bg_color rgba(0, 0, 0, 1);\n  @define-color nosbar_was_view_fg_color #fff;\n\
            @define-color sidebar_border_color @window_bg_color;\n@define-color mine #123456;\n.a { color: @view_fg_color; }\n");
        assert_eq!(uncover(&new), new);
        // As desinstalar.sh does.
        assert_eq!(new.replace(&format!("{DEFINE}{ASIDE}"), DEFINE), old);
        assert!(UNINSTALL.iter().all(|u| u.contains(&format!("s/{DEFINE}{ASIDE}/{DEFINE}/"))));
    }

    #[test]
    fn over_adw_gtk3_or_what_gtk_has() {
        let base = std::env::temp_dir().join(format!("nosbar-gtk-theme-{}", std::process::id()));
        let (package, to) = (base.join("package"), base.join("home"));
        std::fs::create_dir_all(package.join("adw-gtk3-dark/gtk-3.0")).unwrap();
        std::fs::write(package.join("adw-gtk3-dark/gtk-3.0/gtk.css"), "").unwrap();
        write(&to, std::slice::from_ref(&package), Paint::default()).unwrap();
        let read = |p: &str| std::fs::read_to_string(to.join(p)).unwrap();
        let adw = format!("@import url(\"file://{}/adw-gtk3-dark/gtk-3.0/gtk.css\");", package.display());
        assert_eq!(read("nosbar-dark/gtk-3.0/gtk.css").lines().nth(1), Some(&*adw));
        // An import only counts before anything else.
        assert!(read("nosbar-light/gtk-3.0/gtk.css").starts_with(&format!(
            "{HEAD}@import url(\"resource:///org/gtk/libgtk/theme/Adwaita/gtk-contained.css\");\n"
        )));
        assert!(read("nosbar-dark/gtk-4.0/gtk.css").contains("Default/Default-dark.css"));
        assert_eq!(read("nosbar-dark/gtk-4.0/gtk.css"), read("nosbar-dark/gtk-4.0/gtk-dark.css"));
        assert!(read("nosbar-light/gtk-4.0/gtk.css").contains("Default/Default-light.css"));
        assert!(!to.join("nosbar-light/gtk-3.0/gtk-dark.css").exists());
        std::fs::remove_dir_all(&base).unwrap();
    }
}
