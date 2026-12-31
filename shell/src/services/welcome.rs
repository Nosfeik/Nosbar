//! What the first setup (`views/welcome.rs`) asks of the machine: whether it is
//! time for it, where there are pictures, a wallpaper that is only being looked
//! at, and what the bar would miss here.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::json;

use super::{drawn, gnome, util, wallpaper, wallpaper_wl};
use crate::settings::{self as cfg, tr, Settings, Val};

/// What remembers that it was done, or left.
pub const DONE: &str = "general.welcomed";

/// Nobody has chosen anything yet: where nosbar is the whole desktop, without a
/// file of settings (`file`: there is one).
pub fn first(full: bool, file: bool, s: &Settings) -> bool {
    full && !file && !s.b(DONE)
}

/// What somebody new starts with, and is nobody's default: a bar that is seen on
/// whatever wallpaper there is; the language of their system, if it is Spanish;
/// and its hours, if they go up to 12.
pub fn start(s: &mut Settings, spanish: bool, twelve: bool) {
    let mut put = |key: &str, v: &str| drop(s.set(key, Val::Str(v.into())));
    put("notch.outline", "auto");
    if spanish {
        put("general.language", "auto");
    }
    if twelve {
        put("bar.clock_hours", "12");
    }
}

/// There is a file of settings.
pub fn written() -> bool {
    cfg::live() && cfg::path().exists()
}

// ---------------------------------------------------------------- its turn

/// What each desktop opens by itself on a first login.
const GUESTS: &[&str] = &["gnome-initial-setup", "gnome-tour", "hyprland-welcome", "hyprland-update-screen", "hyprland-donate-screen", "hyprland-dialog"];

fn guest(program: &str) -> bool {
    Path::new(program).file_name().and_then(|n| n.to_str()).is_some_and(|n| GUESTS.contains(&n))
}

fn guests() -> bool {
    use std::os::unix::fs::MetadataExt;
    let me = unsafe { libc::getuid() };
    let all = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    let mine = all.filter(|e| e.file_name().as_encoded_bytes()[0].is_ascii_digit() && e.metadata().is_ok_and(|m| m.uid() == me));
    mine.filter_map(|e| std::fs::read(e.path().join("cmdline")).ok())
        .any(|c| guest(&String::from_utf8_lossy(c.split(|b| *b == 0).next().unwrap_or_default())))
}

/// The shell has nothing of its own in front (its welcome, a password). An
/// extension from before this says nothing: then it hasn't.
fn clear() -> bool {
    !crate::session::is_gnome() || gnome::call("libre", json!({})).map_or(true, |v| v != false)
}

/// Waits until nobody else is greeting. False: they never left, and the next
/// session asks again.
pub fn wait() -> bool {
    const EVERY: Duration = Duration::from_millis(1500);
    // Two in a row: between a welcome and the tour it opens there is nothing.
    let mut free = 0;
    for _ in 0..1200 {
        free = if clear() && !guests() { free + 1 } else { 0 };
        if free == 2 {
            return true;
        }
        std::thread::sleep(EVERY);
    }
    false
}

// ---------------------------------------------------------------- the pictures

/// As many folders as are offered.
const FOLDERS: usize = 3;

/// The folder of the user's pictures, in their language.
fn pictures() -> PathBuf {
    let text = std::fs::read_to_string(cfg::config_dir().join("user-dirs.dirs")).unwrap_or_default();
    pictures_said(&text, &util::home()).unwrap_or_else(|| util::home().join("Pictures"))
}
fn pictures_said(text: &str, home: &Path) -> Option<PathBuf> {
    let v = text.lines().find_map(|l| l.trim().strip_prefix("XDG_PICTURES_DIR="))?.trim().trim_matches('"');
    match v.strip_prefix("$HOME") {
        Some(rest) => Some(home.join(rest.trim_start_matches('/'))),
        None => v.starts_with('/').then(|| PathBuf::from(v)),
    }
}

/// How many there are in `dir`, up to `most`.
fn count(dir: &Path, most: usize) -> usize {
    let all = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    all.filter(|p| wallpaper::is_image(p) && p.is_file()).take(most).count()
}

/// Where there are wallpapers here: the user's (the folder the bar uses first),
/// the ones the bar draws, which are always there and the first thing whoever
/// has no pictures sees, and the ones that came with the system.
pub fn folders() -> Vec<PathBuf> {
    let photos = pictures();
    let mut users = vec![wallpaper::wallpapers_dir(), wallpaper::default_dir()];
    users.extend(["Wallpapers", "wallpapers", "Fondos", "Backgrounds"].map(|n| photos.join(n)));
    users.push(photos);
    let mut system = vec![PathBuf::from("/usr/share/hypr"), PathBuf::from("/usr/share/images/desktop-base")];
    let inside = |dir: &Path| std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect::<Vec<_>>();
    for dir in ["/usr/share/backgrounds", "/usr/share/wallpapers"].map(PathBuf::from) {
        // Fedora has its own two folders down.
        let first = inside(&dir);
        system.extend(first.iter().flat_map(|d| inside(d)));
        system.extend(first);
        system.push(dir);
    }
    // Of this desktop before another's, whose name is in its pictures.
    let own = if crate::session::is_hyprland() { "hypr" } else { "gnome" };
    system.sort();
    system.sort_by_key(|d| (!d.ends_with(own), std::cmp::Reverse(count(d, 100))));
    let ours = drawn::dir();
    let (mut out, theirs) = offered(users, system, FOLDERS - 1);
    out.retain(|d| *d != ours);
    out.push(ours);
    out.extend(theirs);
    out
}
/// The ones of the user and of the system with pictures, once each: `most` in
/// all, of both if there are.
fn offered(users: Vec<PathBuf>, system: Vec<PathBuf>, most: usize) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut good = |all: Vec<PathBuf>| -> Vec<PathBuf> {
        let mut new = |dir: &PathBuf| {
            let real = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.clone());
            let new = count(dir, 1) > 0 && !seen.contains(&real);
            seen.push(real);
            new
        };
        all.into_iter().filter(|d| new(d)).take(most).collect()
    };
    let (mut users, mut system) = (good(users), good(system));
    users.truncate(most.saturating_sub(system.len()).max(1));
    system.truncate(most - users.len());
    (users, system)
}

/// `dir` as `wallpaper.folder` has it: "" is the bar's own.
pub fn folder_setting(dir: &Path) -> String {
    if dir == wallpaper::default_dir() {
        return String::new();
    }
    match dir.strip_prefix(util::home()) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => dir.display().to_string(),
    }
}

/// What the background was before one was only looked at.
#[derive(Clone, Debug, PartialEq)]
pub enum Behind {
    /// GNOME's two, of its light and its dark theme.
    Gnome(String, String),
    Ours(PathBuf),
}

pub fn behind() -> Option<Behind> {
    if !cfg::live() {
        return None;
    }
    if crate::session::is_gnome() {
        let v = gnome::last("fondo")?;
        return Some(Behind::Gnome(v["claro"].as_str()?.to_owned(), v["oscuro"].as_str()?.to_owned()));
    }
    wallpaper_wl::shown().map(Behind::Ours)
}

/// `path` behind everything, without choosing it.
pub fn look_at(path: &Path) {
    if !cfg::live() {
    } else if crate::session::is_gnome() {
        gnome::send("fondo.poner", json!({"uri": util::path_to_file_uri(path)}));
    } else if crate::session::is_wayland() {
        wallpaper_wl::show(path.to_owned());
    }
}
pub fn put_back(was: Behind) {
    match was {
        Behind::Gnome(light, dark) => gnome::send("fondo.poner", json!({"uri": light, "oscuro": dark})),
        Behind::Ours(path) => wallpaper_wl::show(path),
    }
}

/// The folder picked in the desktop's own dialog, for when the setup is back.
static PICKED: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Asks for a folder, and opens the setup again with the answer.
pub fn browse(from: PathBuf) {
    if !cfg::live() {
        return;
    }
    std::thread::spawn(move || {
        match crate::editor::portal::ask(crate::editor::portal::Ask::Folder(from), tr("Carpeta de fondos", "Wallpapers folder"), "") {
            Ok(dir) => *PICKED.lock().unwrap_or_else(|e| e.into_inner()) = dir,
            Err(e) => eprintln!("nosbar: welcome: {e}"),
        }
        if let Err(e) = crate::ipc::dispatch(&["open", "welcome"].map(String::from)) {
            eprintln!("nosbar: welcome: {e}");
        }
    });
}
pub fn picked() -> Option<PathBuf> {
    PICKED.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// The wallpaper is one whose colors are known. GNOME's own are of a kind that
/// is not read here, and the dusk of a machine without pictures has none.
pub fn tells() -> bool {
    !cfg::live() || wallpaper::current().is_some_and(|p| wallpaper::is_image(&p))
}

// ---------------------------------------------------------------- what is missing

/// Something the bar uses and may not be here: a program (its name, or its path
/// when it is not in the PATH) or a font.
pub struct Need {
    pub name: &'static str,
    es: &'static str,
    en: &'static str,
    wants: Wants,
    /// In pacman, apt and dnf; "" where there is none.
    packages: [&'static str; 3],
}
#[derive(Clone, Copy, PartialEq)]
enum Wants {
    Font,
    Program,
    /// Only of the session of Hyprland: GNOME does it itself.
    Hyprland,
}

impl Need {
    pub fn what(&self) -> &'static str {
        tr(self.es, self.en)
    }
}

const fn need(name: &'static str, es: &'static str, en: &'static str, wants: Wants, packages: [&'static str; 3]) -> Need {
    Need { name, es, en, wants, packages }
}
const fn same(package: &'static str) -> [&'static str; 3] {
    [package; 3]
}

/// Only the icons have no package anywhere.
const ICONS: &str = "Phosphor-Bold";
const ICONS_FROM: &str = "https://raw.githubusercontent.com/phosphor-icons/web/v2.1.1/src/bold/Phosphor-Bold.ttf";

/// What only a machine with some hardware has a use for isn't here.
pub static NEEDS: &[Need] = {
    use Wants::*;
    &[
        need(ICONS, "Íconos", "Icons", Font, same("")),
        need("Roboto Condensed", "Letra", "Text", Font, ["ttf-roboto", "fonts-roboto-unhinted", "google-roboto-condensed-fonts"]),
        need("Noto Color Emoji", "Emojis", "Emoji", Font, ["noto-fonts-emoji", "fonts-noto-color-emoji", "google-noto-color-emoji-fonts"]),
        need("nmcli", "Wi-Fi y VPN", "Wi-Fi and VPN", Program, ["networkmanager", "network-manager", "NetworkManager"]),
        need("pactl", "Sonido por aplicación", "Sound per app", Program, ["libpulse", "pulseaudio-utils", "pulseaudio-utils"]),
        need("curl", "Clima y portadas", "Weather and covers", Program, same("curl")),
        need("xdg-open", "Abrir archivos y enlaces", "Opening files and links", Program, same("xdg-utils")),
        need("gpu-screen-recorder", "Grabar la pantalla", "Screen recording", Program, ["gpu-screen-recorder", "", ""]),
        need("ffmpeg", "Editor de grabaciones", "Recording editor", Program, ["ffmpeg", "ffmpeg", "ffmpeg-free"]),
        need("tesseract", "Leer texto de una captura", "Text from a screenshot", Program, ["tesseract tesseract-data-eng", "tesseract-ocr", "tesseract"]),
        need("grim", "Capturas", "Screenshots", Hyprland, same("grim")),
        need("slurp", "Capturar una región", "Capturing a region", Hyprland, same("slurp")),
        need("wl-copy", "Portapapeles", "Clipboard", Hyprland, same("wl-clipboard")),
        need("/usr/lib/xdg-desktop-portal-gtk", "Abrir y guardar archivos", "Open and save dialogs", Hyprland, same("xdg-desktop-portal-gtk")),
        need("/usr/lib/xdg-desktop-portal-hyprland", "Compartir la pantalla", "Screen sharing", Hyprland, same("xdg-desktop-portal-hyprland")),
    ]
};

impl Need {
    /// The last part of a path.
    pub fn label(&self) -> &'static str {
        self.name.rsplit('/').next().unwrap_or(self.name)
    }
}

fn in_path(name: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let runs = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    let path = std::env::var_os("PATH").unwrap_or_default();
    // Outside the PATH each distribution has its own place.
    let places = ["/usr/lib", "/usr/libexec"].map(PathBuf::from);
    match name.rsplit_once('/') {
        Some((_, file)) => places.iter().any(|d| runs(&d.join(file))),
        None => std::env::split_paths(&path).any(|d| runs(&d.join(name))),
    }
}

/// `None`: there is nobody to ask, so nothing is said of it.
fn has_font(family: &str) -> Option<bool> {
    let out = util::command("fc-list").args([&format!(":family={family}"), "file"]).stdin(std::process::Stdio::null()).output().ok()?;
    out.status.success().then_some(!out.stdout.trim_ascii().is_empty())
}

fn lacking(hyprland: bool, program: impl Fn(&str) -> bool, font: impl Fn(&str) -> Option<bool>) -> Vec<&'static Need> {
    let there = |n: &Need| match n.wants {
        Wants::Font => font(n.name).unwrap_or(true),
        Wants::Program => program(n.name),
        Wants::Hyprland => !hyprland || program(n.name),
    };
    NEEDS.iter().filter(|n| !there(n)).collect()
}

/// What to type to have them: the packages with whoever installs them here, and
/// what comes in no package.
fn typed(needs: &[&Need], manager: Option<usize>) -> Vec<String> {
    const INSTALL: [&str; 3] = ["sudo pacman -S", "sudo apt install", "sudo dnf install"];
    let packages: Vec<&str> = needs.iter().filter_map(|n| Some(n.packages[manager?])).filter(|p| !p.is_empty()).collect();
    let mut out: Vec<String> = manager.filter(|_| !packages.is_empty()).map(|m| format!("{} {}", INSTALL[m], packages.join(" "))).into_iter().collect();
    if needs.iter().any(|n| n.name == ICONS) {
        out.push(format!("curl --create-dirs -Lo ~/.local/share/fonts/{ICONS}.ttf {ICONS_FROM}"));
    }
    out
}

/// What is missing, and what to type.
#[derive(Clone, Default)]
pub struct Missing {
    pub needs: Vec<&'static Need>,
    pub typed: Vec<String>,
}
impl Missing {
    pub fn of(needs: Vec<&'static Need>, manager: Option<usize>) -> Self {
        Self { typed: typed(&needs, manager), needs }
    }
}

static MISSING: Mutex<Option<Missing>> = Mutex::new(None);

/// Looks, for `missing` to know, and has our wallpapers drawn.
pub fn check() {
    if cfg::live() {
        std::thread::spawn(|| {
            drawn::ready();
            wallpaper::refresh();
        });
        std::thread::spawn(|| {
            let needs = lacking(crate::session::is_hyprland(), in_path, has_font);
            let manager = ["pacman", "apt", "dnf"].iter().position(|m| in_path(m));
            *MISSING.lock().unwrap_or_else(|e| e.into_inner()) = Some(Missing::of(needs, manager));
        });
    }
}
pub fn missing() -> Missing {
    MISSING.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_asks_only_who_has_chosen_nothing() {
        let mut s = Settings::builtin();
        assert!(first(true, false, &s));
        // Someone with settings, whatever they are, and a bar that isn't the desktop.
        assert!(!first(true, true, &s) && !first(false, false, &s));
        s.set_cli(DONE, "on").unwrap();
        assert!(!first(true, false, &s) && !first(true, true, &s));
        // It is written, or the next start would ask again.
        assert!(s.to_toml().contains("welcomed = true"));
        // Their bar is seen on any wallpaper; everybody else's is as it was.
        assert_eq!(s.s("notch.outline"), "off");
        let of = |spanish: bool, twelve: bool| {
            let mut s = Settings::builtin();
            start(&mut s, spanish, twelve);
            [s.s("notch.outline"), s.s("general.language"), s.s("bar.clock_hours")]
        };
        assert_eq!(of(false, false), ["auto", "en", "auto"]);
        assert_eq!(of(true, true), ["auto", "auto", "12"]);
    }

    #[test]
    fn it_waits_for_who_else_greets() {
        assert!(guest("/usr/bin/gnome-tour") && guest("/usr/lib/gnome-initial-setup") && guest("hyprland-welcome"));
        assert!(!guest("/usr/bin/gnome-shell") && !guest(""));
    }

    #[test]
    fn folders_with_pictures_once_each() {
        let base = std::env::temp_dir().join(format!("nosbar-welcome-{}", std::process::id()));
        for d in ["a", "b", "c", "d", "none"] {
            std::fs::create_dir_all(base.join(d)).unwrap();
            if d != "none" {
                std::fs::write(base.join(d).join("x.JPG"), "").unwrap();
            }
        }
        // Not a wallpaper: what Hyprland shows when a lock screen dies.
        std::fs::write(base.join("none/lockdead.png"), "").unwrap();
        let at = |d: &str| base.join(d);
        let users = || vec![at("none"), at("a"), at("a/../a"), at("missing"), at("b")];
        assert_eq!(offered(users(), vec![at("c"), at("d")], 3), (vec![at("a")], vec![at("c"), at("d")]));
        assert_eq!(offered(users(), vec![at("c"), at("d")], 2), (vec![at("a")], vec![at("c")]));
        // One of theirs, and nothing of the system; or the same one twice.
        assert_eq!(offered(users(), vec![at("none"), at("b")], 2), (vec![at("a"), at("b")], vec![]));
        assert_eq!(offered(vec![at("none")], vec![at("d"), at("c")], 2), (vec![], vec![at("d"), at("c")]));
        assert_eq!(offered(vec![], vec![at("none")], 2), (vec![], vec![]));
        // Ours are always there, and nobody's cat.
        let all = folders();
        assert!(all.len() <= FOLDERS && all.contains(&drawn::dir()), "{all:?}");
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn the_pictures_folder_has_its_own_name() {
        let home = Path::new("/home/ana");
        let said = |t| pictures_said(t, home);
        assert_eq!(said("# x\nXDG_PICTURES_DIR=\"$HOME/Imágenes\"\n"), Some("/home/ana/Imágenes".into()));
        assert_eq!(said("XDG_PICTURES_DIR=\"/srv/fotos\""), Some("/srv/fotos".into()));
        assert_eq!(said("XDG_MUSIC_DIR=\"$HOME/Music\""), None);
        assert_eq!(folder_setting(&wallpaper::default_dir()), "");
        assert_eq!(folder_setting(&util::home().join("Pictures/x")), "~/Pictures/x");
        assert_eq!(folder_setting(Path::new("/usr/share/hypr")), "/usr/share/hypr");
    }

    #[test]
    fn what_is_missing_says_how_to_get_it() {
        let all = lacking(true, |_| false, |_| Some(false));
        assert_eq!(all.len(), NEEDS.len());
        assert!(lacking(true, |_| true, |_| Some(true)).is_empty());
        // Nobody to ask about the fonts, and GNOME takes its own captures.
        let gnome = lacking(false, |p| p != "grim" && p != "ffmpeg", |_| None);
        assert_eq!(gnome.iter().map(|n| n.name).collect::<Vec<_>>(), ["ffmpeg"]);
        assert_eq!(Missing::of(gnome, Some(1)).typed, ["sudo apt install ffmpeg"]);
        let all = Missing::of(all, Some(0)).typed;
        assert!(all.len() == 2 && all[0].starts_with("sudo pacman -S ttf-roboto noto-fonts-emoji networkmanager ") && all[1].starts_with("curl "), "{all:?}");
        // A distribution with another manager: only what is the same everywhere.
        assert_eq!(Missing::of(lacking(true, |_| false, |_| Some(false)), None).typed.len(), 1);
        assert!(Missing::default().typed.is_empty());
    }
}
