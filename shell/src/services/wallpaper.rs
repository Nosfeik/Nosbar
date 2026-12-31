//! Wallpaper picker. Images live in ~/.config/wallpapers (Ajustes →
//! Wallpaper → Carpeta changes it); the selected one is ~/.config/wallpaper
//! (a symlink, read by feh from the i3 autostart; on Wayland the bar draws
//! it itself, see `wallpaper_wl`). Thumbnails are decoded and
//! scaled here, once, and cached on disk so eww never has to load full-size
//! images.
//!
//! Ajustes can also rotate the wallpaper every N minutes (the next image of
//! the folder, in name order) and take the accent color from it
//! (`dominant.rs`, published as `wallpaper_accent`). Both run on the
//! `wallpaper` thread started by `start`, which sleeps until the next change.
//!
//! GNOME paints its own background: there the current wallpaper is the one in
//! its settings (`fondo`, from the helper extension), choosing one changes
//! them (`fondo.poner`), and whoever changed it the same thing follows.
//! `~/.config/wallpaper` keeps pointing at the last one chosen here. How the
//! new one comes in (`fondo.entrada`) is also the extension's. On Hyprland,
//! and wherever the bar draws it, both are `wallpaper_wl`'s.

use super::util;
use serde_json::{json, Value};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const COLUMNS: usize = 3;
const THUMB: (u32, u32) = (384, 216);
/// Background of the launcher search box (Aylur's `assets/wallpaper.png`).
const LAUNCHER_WIDTH: u32 = 640;
const EXTENSIONS: &[&str] = &["jpg", "jpeg", "png"];

static BACKGROUND_SEQ: AtomicU64 = AtomicU64::new(0);
static LIST: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
// At most one decoder/writer, plus one coalesced rescan. In particular two
// opens cannot write/rename the same thumbnail .tmp file concurrently.
static REFRESH: Mutex<(bool, bool)> = Mutex::new((false, false));
/// Images decoded at the same time: each one is tens of MB for a moment.
const DECODERS: usize = 4;
/// The images a picker has on screen without a thumbnail.
static FIRST: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| util::home().join(".config"))
}

pub fn default_dir() -> PathBuf {
    config_dir().join("wallpapers")
}

/// Ajustes → Wallpaper → Carpeta, or ~/.config/wallpapers.
pub fn wallpapers_dir() -> PathBuf {
    super::prefs::folder(&super::prefs::get().wall_folder).unwrap_or_else(default_dir)
}

fn current_link() -> PathBuf {
    config_dir().join("wallpaper")
}

fn thumbs_dir() -> PathBuf {
    util::cache_dir().join("wallpapers")
}

pub(crate) fn is_image(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.contains(&e.to_lowercase().as_str()))
        // Beside its wallpapers Hyprland keeps what it shows when a lock screen
        // dies, and it is the first by name.
        && !p.file_stem().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("lockdead"))
}

fn scan() -> Vec<PathBuf> {
    let mut list: Vec<PathBuf> = std::fs::read_dir(wallpapers_dir())
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && is_image(p))
                .collect()
        })
        .unwrap_or_default();
    list.sort();
    list
}

/// Cache key: path + size + mtime, so edited files get a new thumbnail.
fn thumb_path(p: &Path) -> PathBuf {
    thumb_path_in(&thumbs_dir(), p)
}

/// `thumb_path` under another cache folder (avatar picker).
pub(crate) fn thumb_path_in(dir: &Path, p: &Path) -> PathBuf {
    let mut h = DefaultHasher::new();
    p.hash(&mut h);
    if let Ok(m) = std::fs::metadata(p) {
        m.len().hash(&mut h);
        m.modified().ok().hash(&mut h);
    }
    dir.join(format!("{:016x}.png", h.finish()))
}

pub(crate) fn current() -> Option<PathBuf> {
    if crate::session::is_gnome() {
        return gnome_current();
    }
    std::fs::canonicalize(current_link()).ok()
}
/// The current wallpaper and its thumbnail, made here if it is missing.
/// Service threads only.
pub(crate) fn current_with_thumb() -> Option<(PathBuf, PathBuf)> {
    let path = current()?;
    let thumb = thumb_path(&path);
    if !thumb.exists() {
        save_png(&open(&path).ok()?.resize_to_fill(THUMB.0, THUMB.1, image::imageops::FilterType::Triangle), &thumb).ok()?;
        trim();
    }
    Some((path, thumb))
}

/// The background of GNOME's theme in use (it keeps one for each).
fn gnome_current() -> Option<PathBuf> {
    let v = super::gnome::last("fondo")?;
    let dark = super::appearance::gnome_dark().unwrap_or(false);
    let path = util::file_uri_to_path(v[if dark { "oscuro" } else { "claro" }].as_str()?)?;
    std::fs::canonicalize(path).ok()
}

fn publish(list: &[PathBuf], with_missing: bool) {
    let cur = current();
    let colors = colors().lock().unwrap_or_else(|e| e.into_inner());
    let items: Vec<Value> = list
        .iter()
        .enumerate()
        .map(|(index, p)| {
            let thumb = thumb_path(p);
            let ready = thumb.exists();
            let color = colors.get(&thumb);
            json!({
                "index": index,
                "path": p,
                "color": color.map(|c| c.0.as_str()),
                "rgb": color.map(|c| c.1.as_str()),
                "broken": color.is_some_and(|c| c.0 == BROKEN),
                "name": p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                "thumb": if ready || with_missing { thumb.to_string_lossy().into_owned() } else { String::new() },
                "active": std::fs::canonicalize(p).ok() == cur,
            })
        })
        .collect();
    let rows: Vec<Value> = items
        .chunks(COLUMNS)
        .map(|c| Value::Array(c.to_vec()))
        .collect();
    crate::bus::publish(
        "wallpapers",
        &json!({ "dir": wallpapers_dir().to_string_lossy(), "count": list.len(), "rows": rows }),
    );
}

/// Write `img` as PNG, whole or not at all: `save_with_format` doesn't hear
/// of a full disk, and a cached thumbnail would stay empty for good.
pub(crate) fn save_png(img: &image::DynamicImage, dest: &Path) -> Result<(), String> {
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    crate::settings::write_atomic(dest, png.into_inner())
}

pub(crate) fn open(p: &Path) -> Result<image::DynamicImage, String> {
    image::ImageReader::open(p)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .decode()
        .map_err(|e| format!("{}: {e}", p.display()))
}

/// Give freed decode buffers back to the OS (images are several MB), once nothing moves.
pub(crate) fn trim() {
    super::memory::give_back();
}

/// Dominant color of each image by its thumbnail: (accent, "#rrggbb"). On
/// disk beside them, so a big folder is only looked at once.
type Colors = HashMap<PathBuf, (String, String)>;
/// "Accent" of a file that doesn't decode: it is not tried again.
const BROKEN: &str = "broken";

fn colors() -> &'static Mutex<Colors> {
    static C: OnceLock<Mutex<Colors>> = OnceLock::new();
    C.get_or_init(|| {
        let text = std::fs::read_to_string(colors_file()).unwrap_or_default();
        Mutex::new(parse_colors(&text, &thumbs_dir()))
    })
}

fn colors_file() -> PathBuf {
    thumbs_dir().join("colors")
}

/// `HASH ACCENT #RRGGBB` per line.
fn parse_colors(text: &str, dir: &Path) -> Colors {
    text.lines()
        .filter_map(|l| {
            let mut w = l.split(' ');
            let (hash, accent, rgb) = (w.next()?, w.next()?, w.next()?);
            Some((dir.join(format!("{hash}.png")), (accent.to_owned(), rgb.to_owned())))
        })
        .collect()
}

fn remember_color(thumb: &Path, accent: &str, rgb: [u8; 3]) {
    use std::io::Write;
    let rgb = super::dominant::hex(rgb);
    let mut colors = colors().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(hash) = thumb.file_stem().and_then(|h| h.to_str()) {
        let file = std::fs::OpenOptions::new().create(true).append(true).open(colors_file());
        if let Err(e) = file.and_then(|mut f| writeln!(f, "{hash} {accent} {rgb}")) {
            eprintln!("nosbar: wallpaper: {e}");
        }
    }
    colors.insert(thumb.to_owned(), (accent.to_owned(), rgb));
}

/// The images on screen: their thumbnails go before the others'.
pub fn first(paths: Vec<PathBuf>) {
    *FIRST.lock().unwrap_or_else(|e| e.into_inner()) = paths;
}
/// The next image to decode, by its place in `left`.
fn next(left: &[(PathBuf, PathBuf)], first: &[PathBuf]) -> Option<usize> {
    let shown = first.iter().find_map(|f| left.iter().position(|(p, _)| p == f));
    shown.or_else(|| (!left.is_empty()).then_some(0))
}

/// Rescan the folder, publish at once and fill in missing thumbnails.
pub fn refresh() {
    let mut state = REFRESH.lock().unwrap_or_else(|e| e.into_inner());
    if state.0 {
        state.1 = true;
        return;
    }
    state.0 = true;
    drop(state);
    thread::spawn(|| loop {
        refresh_once();
        let mut state = REFRESH.lock().unwrap_or_else(|e| e.into_inner());
        if state.1 {
            state.1 = false;
        } else {
            state.0 = false;
            break;
        }
    });
}

fn make_thumb(p: &Path, thumb: &Path) -> Result<image::DynamicImage, String> {
    let t = open(p)?.resize_to_fill(THUMB.0, THUMB.1, image::imageops::FilterType::Triangle);
    save_png(&t, thumb)?;
    Ok(t)
}

fn refresh_once() {
    let list = scan();
    *LIST.lock().unwrap_or_else(|e| e.into_inner()) = list.clone();
    publish(&list, false);
    if crate::session::full() && crate::bus::last("wallpaper_accent").is_none() {
        accent_of_current();
    }
    let known = |thumb: &Path| colors().lock().unwrap_or_else(|e| e.into_inner()).get(thumb).map(|c| c.0 == BROKEN);
    let missing: Vec<(PathBuf, PathBuf)> = list
        .iter()
        .map(|p| (p.clone(), thumb_path(p)))
        .filter(|(_, thumb)| match known(thumb) {
            Some(broken) => !broken && !thumb.exists(),
            None => true,
        })
        .collect();
    if missing.is_empty() {
        return;
    }
    // Whole images in pages of their own from the first one.
    trim();
    let threads = DECODERS.min(missing.len());
    let (missing, shown) = (Mutex::new(missing), Mutex::new(Instant::now()));
    let decode = || {
        // This thread only: after whatever the user is doing.
        unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) };
        loop {
            let (p, thumb) = {
                let mut left = missing.lock().unwrap_or_else(|e| e.into_inner());
                let first = FIRST.lock().unwrap_or_else(|e| e.into_inner());
                let Some(i) = next(&left, &first) else { break };
                left.remove(i)
            };
            // A thumbnail from before the colors were kept: only its color.
            let made = if thumb.exists() { open(&thumb) } else { make_thumb(&p, &thumb) };
            match made {
                Ok(t) => {
                    let d = super::dominant::of_image(&t);
                    remember_color(&thumb, d.accent, d.rgb);
                }
                Err(e) => {
                    eprintln!("nosbar: wallpaper: {e}");
                    remember_color(&thumb, BROKEN, [0; 3]);
                }
            }
            // They show up as they are made.
            let mut shown = shown.lock().unwrap_or_else(|e| e.into_inner());
            if shown.elapsed() > Duration::from_millis(200) {
                publish(&list, false);
                *shown = Instant::now();
            }
        }
        trim();
    };
    thread::scope(|s| {
        for _ in 0..threads {
            let _ = thread::Builder::new().name("wall-thumbs".into()).spawn_scoped(s, decode);
        }
    });
    trim();
    publish(&list, false);
}

/// Point ~/.config/wallpaper at `path`. A regular file there is moved into
/// the wallpapers folder first so nothing the user had is lost.
fn link_current(path: &Path) -> Result<(), String> {
    let link = current_link();
    match std::fs::symlink_metadata(&link) {
        Ok(m) if m.is_dir() => {
            return Err(format!(
                "{} is a directory; move its images to {}",
                link.display(),
                wallpapers_dir().display()
            ))
        }
        Ok(m) if m.is_file() => {
            std::fs::create_dir_all(wallpapers_dir()).map_err(|e| e.to_string())?;
            // keep a real extension so the picker lists it
            let ext = image::ImageReader::open(&link)
                .ok()
                .and_then(|r| r.with_guessed_format().ok())
                .and_then(|r| r.format())
                .and_then(|f| f.extensions_str().first().copied())
                .unwrap_or("jpg");
            let mut keep = wallpapers_dir().join(format!("previous-wallpaper.{ext}"));
            let mut n = 1;
            while keep.exists() {
                keep = wallpapers_dir().join(format!("previous-wallpaper-{n}.{ext}"));
                n += 1;
            }
            std::fs::rename(&link, &keep).map_err(|e| e.to_string())?;
        }
        _ => {}
    }
    let tmp = link.with_extension("new");
    let _ = std::fs::remove_file(&tmp);
    std::os::unix::fs::symlink(path, &tmp).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &link).map_err(|e| e.to_string())
}

/// Paint the current wallpaper again: feh draws the root window at the screen
/// size it had at the time, so after a resize the new area would stay black.
/// On Wayland each output's surface follows its own size.
pub fn repaint() {
    if crate::session::is_wayland() {
        return;
    }
    let link = current_link();
    if link.exists() {
        let _ = util::spawn("feh", &["--no-fehbg", "--bg-fill", &link.to_string_lossy()]);
    }
}

fn apply(path: PathBuf) -> Result<(), String> {
    if !path.is_file() {
        return Err(format!("wallpaper: {} is not a file", path.display()));
    }
    let path = std::fs::canonicalize(&path).map_err(|e| e.to_string())?;
    if crate::session::is_gnome() {
        super::gnome::call("fondo.poner", json!({"uri": util::path_to_file_uri(&path)}))?;
        if let Err(e) = link_current(&path) {
            eprintln!("nosbar: wallpaper: {e}");
        }
        // The rest follows from the change itself (`Wake::Gnome`).
        return Ok(());
    }
    link_current(&path)?;
    if crate::session::is_wayland() {
        super::wallpaper_wl::show(path.clone());
    } else {
        util::spawn("feh", &["--no-fehbg", "--bg-fill", &path.to_string_lossy()])?;
    }
    signal(Wake::Changed);
    thread::spawn(move || applied(&path));
    Ok(())
}

/// The one that is about to be chosen, for it to come in at once where the bar
/// paints it. None: nobody is choosing.
pub fn expect(path: Option<&str>) {
    if !cfg!(test) && crate::session::is_wayland() && !crate::session::is_gnome() {
        super::wallpaper_wl::expect(path.map(Path::new));
    }
}

/// `path` is the wallpaper now: the picker, the accent and the background of
/// the search boxes (`wallpaper_background`) go after it.
fn applied(path: &Path) {
    let list = LIST.lock().unwrap_or_else(|e| e.into_inner()).clone();
    // Nobody asked for the list yet: an empty one would pass for the folder.
    if !list.is_empty() {
        publish(&list, false);
    }
    // Refresh the launcher background and ask the UI to invalidate its image cache.
    let dest = config_dir().join("eww/assets/wallpaper.png");
    let img = open(path);
    super::backdrop::changed(path, img.as_ref().ok());
    match img {
        Ok(img) => {
            // The notch always offers it on a full desktop.
            if super::prefs::get().wall_accent || crate::session::full() {
                publish_accent(path, &img.resize_to_fill(THUMB.0, THUMB.1, image::imageops::FilterType::Triangle));
            }
            let small = img.resize(LAUNCHER_WIDTH, u32::MAX, image::imageops::FilterType::Triangle);
            drop(img);
            match save_png(&small, &dest) {
                Ok(()) => {
                    crate::bus::publish(
                        "wallpaper_background",
                        &json!({"path": dest, "seq": BACKGROUND_SEQ.fetch_add(1, Ordering::Relaxed) + 1}),
                    );
                }
                Err(e) => eprintln!("nosbar: wallpaper: {e}"),
            }
        }
        Err(e) => eprintln!("nosbar: wallpaper: {e}"),
    }
    trim();
}

pub fn command(args: &[&str]) -> Result<(), String> {
    match args {
        ["list"] => {
            refresh();
            Ok(())
        }
        ["set", index] => {
            let i: usize = index
                .parse()
                .map_err(|_| "wallpaper: set expects an index (see `list`)")?;
            let path = LIST
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(i)
                .cloned();
            apply(path.ok_or("wallpaper: no such index")?)
        }
        ["file", path] => apply(PathBuf::from(path)),
        ["next"] => apply(next_in_rotation(&scan(), current().as_deref()).ok_or("wallpaper: no other image")?),
        ["random"] => {
            let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
            apply(another(&scan(), current().as_deref(), nanos as usize).ok_or("wallpaper: no other image")?)
        }
        _ => Err("wallpaper: expected list | set INDEX | file PATH | next | random".into()),
    }
}

// ------------------------------------------------------------ rotation and accent

static ACCENT_SEQ: AtomicU64 = AtomicU64::new(0);

/// `wallpaper_accent`: the accent of the current wallpaper.
fn publish_accent(path: &Path, img: &image::DynamicImage) {
    let d = super::dominant::of_image(img);
    crate::bus::publish(
        "wallpaper_accent",
        &json!({
            "accent": d.accent,
            "color": super::dominant::hex(d.rgb),
            "path": path,
            "seq": ACCENT_SEQ.fetch_add(1, Ordering::Relaxed) + 1,
        }),
    );
}

/// Accent of the current wallpaper, decoded here (service threads only).
fn accent_of_current() {
    let Some(path) = current() else { return };
    // Its thumbnail says the same and is a hundred times smaller.
    let thumb = thumb_path(&path);
    match open(if thumb.exists() { &thumb } else { &path }) {
        Ok(img) => publish_accent(&path, &img),
        Err(e) => eprintln!("nosbar: wallpaper: {e}"),
    }
    trim();
}

/// The image after `current` in `list` (name order), wrapping around; the
/// first one if the current wallpaper is not in the folder. None when
/// there is nothing else to show.
pub fn next_in_rotation(list: &[PathBuf], current: Option<&Path>) -> Option<PathBuf> {
    let canon: Vec<Option<PathBuf>> = list.iter().map(|p| std::fs::canonicalize(p).ok()).collect();
    let at = current.and_then(|c| {
        list.iter()
            .zip(&canon)
            .position(|(p, cp)| p == c || cp.as_deref() == Some(c))
    });
    match at {
        Some(i) if list.len() > 1 => Some(list[(i + 1) % list.len()].clone()),
        Some(_) => None,
        None => list.first().cloned(),
    }
}

/// Any of `list` but `current`, by `seed`.
fn another(list: &[PathBuf], current: Option<&Path>, seed: usize) -> Option<PathBuf> {
    let others: Vec<&PathBuf> =
        list.iter().filter(|p| current.is_none_or(|c| p.as_path() != c && std::fs::canonicalize(p).ok().as_deref() != Some(c))).collect();
    others.get(seed % others.len().max(1)).map(|p| (*p).clone())
}

enum Wake {
    /// GNOME's background or theme changed.
    Gnome,
    /// Ajustes changed (folder, rotation, interval or accent).
    Settings,
    /// A wallpaper was applied (picker or rotation): the interval restarts.
    Changed,
}

fn wake_tx() -> &'static Mutex<Option<Sender<Wake>>> {
    static T: OnceLock<Mutex<Option<Sender<Wake>>>> = OnceLock::new();
    T.get_or_init(|| Mutex::new(None))
}

fn signal(w: Wake) {
    if let Some(tx) = wake_tx().lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        let _ = tx.send(w);
    }
}

/// Ajustes → Wallpaper changed. The picker reads a new folder when it
/// opens (not on every keystroke of the folder field: a half-typed
/// `~/Pictures` would thumbnail every image in it).
pub fn reconfigure() {
    signal(Wake::Settings);
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The transition of the extension from here on.
fn tell_entrance(e: &super::prefs::Entrance) {
    super::gnome::send("fondo.entrada", json!({"tipo": e.kind, "ms": e.ms, "lado": e.side, "desde": e.from}));
}

/// Longest single sleep: monotonic waits stop during suspend, so the wall
/// clock decides when the interval is over.
const WALL_CHECK: Duration = Duration::from_secs(60);

/// Where the bar draws the background, put it up: before anything else of the
/// bar, there is nothing behind it. (X11 has feh from the i3 autostart.)
pub(super) fn raise() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    if crate::session::is_wayland() && !crate::session::is_gnome() {
        ONCE.call_once(|| {
            if let Some(path) = current().filter(|p| p.is_file()).or_else(adopt) {
                super::wallpaper_wl::show(path);
            }
        });
    }
}

/// Nobody chose one here yet: GNOME's, if it is one that is read here, the
/// first of the folder, or some colour.
fn adopt() -> Option<PathBuf> {
    let link = current_link();
    // A link to something that isn't there now is still a choice.
    let chosen = std::fs::symlink_metadata(&link).is_ok();
    let key = if super::appearance::read() == Some("dark") { "picture-uri-dark" } else { "picture-uri" };
    let out = util::command("gsettings").args(["get", "org.gnome.desktop.background", key]).stdin(std::process::Stdio::null()).output();
    let of_gnome = out.ok().and_then(|o| uri_said(&String::from_utf8_lossy(&o.stdout))).filter(|p| p.is_file() && is_image(p));
    let Some(path) = of_gnome.or_else(|| scan().into_iter().next()) else { return plain() };
    let path = std::fs::canonicalize(path).ok()?;
    if !chosen {
        if let Err(e) = link_current(&path) {
            eprintln!("nosbar: wallpaper: {e}");
        }
    }
    Some(path)
}

/// Dusk, for a machine with no pictures at all. It is not a choice: the link
/// stays as it was.
fn plain() -> Option<PathBuf> {
    let dest = util::cache_dir().join("wallpaper-plain.png");
    if !dest.exists() {
        let (top, bottom) = ([24.0, 30.0, 54.0], [112.0, 78.0, 122.0]);
        let at = |t: f32| std::array::from_fn(|i| (top[i] + (bottom[i] - top[i]) * t * t).round() as u8);
        let img = image::RgbImage::from_fn(320, 200, |_, y| image::Rgb(at(y as f32 / 199.0)));
        save_png(&image::DynamicImage::ImageRgb8(img), &dest).map_err(|e| eprintln!("nosbar: wallpaper: {e}")).ok()?;
    }
    Some(dest)
}

/// `'file:///a%20b.jpg'`, as gsettings prints it.
fn uri_said(text: &str) -> Option<PathBuf> {
    util::file_uri_to_path(text.trim().trim_matches('\'')).map(PathBuf::from)
}

/// The `wallpaper` thread: rotation timer and the accent at startup and
/// when it is turned on. Idle (blocked on its channel) while both are off.
pub fn start() {
    raise();
    let (tx, rx) = mpsc::channel();
    *wake_tx().lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    thread::Builder::new()
        .name("wallpaper".into())
        .spawn(move || {
            let mut prefs = super::prefs::get();
            let mut shown = None;
            if crate::session::is_gnome() {
                for topic in ["fondo", "tema"] {
                    super::gnome::subscribe(topic, |_| signal(Wake::Gnome));
                }
                tell_entrance(&prefs.wall_entrance);
            } else if prefs.wall_accent || crate::session::full() {
                accent_of_current();
            }
            if !crate::session::is_gnome() {
                super::backdrop::look(current().as_deref());
            }
            let mut due = unix_now() + prefs.wall_interval as u64 * 60;
            loop {
                let wait = if prefs.wall_rotate {
                    Some(Duration::from_secs(due.saturating_sub(unix_now())).min(WALL_CHECK))
                } else {
                    None
                };
                let msg = match wait {
                    Some(w) => rx.recv_timeout(w),
                    None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                };
                match msg {
                    Ok(Wake::Gnome) => {
                        let now = current();
                        if now.is_none() {
                            super::backdrop::look(None);
                        }
                        if now.is_none() || now == shown {
                            continue;
                        }
                        let first = shown.is_none();
                        shown = now;
                        due = unix_now() + prefs.wall_interval as u64 * 60;
                        if let Some(path) = &shown {
                            // Already seen by an earlier run: only the accent.
                            let mark = util::cache_dir().join("wallpaper-shown");
                            let seen = first && std::fs::read_to_string(&mark).is_ok_and(|p| Path::new(&p) == path);
                            if !seen {
                                applied(path);
                                let _ = std::fs::write(&mark, path.to_string_lossy().as_bytes());
                            } else if prefs.wall_accent {
                                accent_of_current();
                            }
                            super::backdrop::look(Some(path));
                        }
                    }
                    Ok(Wake::Changed) => {
                        due = unix_now() + prefs.wall_interval as u64 * 60;
                    }
                    Ok(Wake::Settings) => {
                        let new = super::prefs::get();
                        if new.outline && !prefs.outline {
                            super::backdrop::look(current().as_deref());
                        }
                        if new.wall_accent && !prefs.wall_accent {
                            accent_of_current();
                        }
                        // Another folder: the grid (Ajustes and the picker) lists it now.
                        if new.wall_folder != prefs.wall_folder {
                            refresh();
                        }
                        if new.wall_rotate != prefs.wall_rotate
                            || new.wall_interval != prefs.wall_interval
                        {
                            due = unix_now() + new.wall_interval as u64 * 60;
                        }
                        if new.wall_entrance != prefs.wall_entrance && super::gnome::offers("fondo.entrada") {
                            tell_entrance(&new.wall_entrance);
                        }
                        prefs = new;
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        if prefs.wall_rotate && unix_now() >= due {
                            due = unix_now() + prefs.wall_interval as u64 * 60;
                            let cur = current();
                            if let Some(next) = next_in_rotation(&scan(), cur.as_deref()) {
                                if let Err(e) = apply(next) {
                                    eprintln!("nosbar: wallpaper: {e}");
                                }
                            }
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        })
        .map(drop)
        .unwrap_or_else(|e| eprintln!("nosbar: wallpaper: {e}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_images_on_screen_go_first() {
        let p = PathBuf::from;
        let left: Vec<_> = ["a", "b", "c"].map(|n| (p(n), p("thumb"))).to_vec();
        assert_eq!(next(&left, &[]), Some(0));
        assert_eq!(next(&left, &[p("c"), p("b")]), Some(2));
        // Made already.
        assert_eq!(next(&left, &[p("z"), p("b")]), Some(1));
        assert_eq!(next(&[], &[p("b")]), None);
    }

    #[test]
    fn rotation_goes_to_the_next_name_and_wraps() {
        let l: Vec<PathBuf> = ["/w/a.jpg", "/w/b.png", "/w/c.jpg"].map(PathBuf::from).to_vec();
        let p = |s: &str| PathBuf::from(s);
        assert_eq!(next_in_rotation(&l, Some(Path::new("/w/a.jpg"))), Some(p("/w/b.png")));
        assert_eq!(next_in_rotation(&l, Some(Path::new("/w/c.jpg"))), Some(p("/w/a.jpg")));
        assert_eq!(next_in_rotation(&l, Some(Path::new("/elsewhere.jpg"))), Some(p("/w/a.jpg")));
        assert_eq!(next_in_rotation(&l, None), Some(p("/w/a.jpg")));
        assert_eq!(next_in_rotation(&l[..1], Some(Path::new("/w/a.jpg"))), None);
        assert_eq!(next_in_rotation(&[], None), None);
    }

    #[test]
    fn random_is_never_the_current_one() {
        let l: Vec<PathBuf> = ["/w/a.jpg", "/w/b.png", "/w/c.jpg"].map(PathBuf::from).to_vec();
        for seed in 0..9 {
            assert_ne!(another(&l, Some(Path::new("/w/b.png")), seed), Some(l[1].clone()));
        }
        assert_eq!(another(&l[..1], Some(Path::new("/w/a.jpg")), 3), None);
        assert_eq!(another(&[], None, 3), None);
    }

    #[test]
    fn colors_are_kept_by_thumbnail() {
        let c = parse_colors("00ff teal #10a0a0\nbad\n00fe broken #000000\n00ff red #ff0000\n", Path::new("/t"));
        assert_eq!(c.len(), 2);
        // The last line wins.
        assert_eq!(c[Path::new("/t/00ff.png")], ("red".to_owned(), "#ff0000".to_owned()));
        assert_eq!(c[Path::new("/t/00fe.png")].0, BROKEN);
    }

    #[test]
    fn a_path_survives_its_uri() {
        for p in ["/w/a b.jpg", "/w/ñandú #1 100%.png", "/w/x?y&z.jpg"] {
            let uri = util::path_to_file_uri(Path::new(p));
            assert!(uri.starts_with("file:///w/") && uri.is_ascii() && !uri.contains([' ', '#', '?']), "{uri}");
            assert_eq!(util::file_uri_to_path(&uri).as_deref(), Some(p));
        }
    }

    #[test]
    fn the_background_of_gnome_is_read_as_it_says_it() {
        assert_eq!(uri_said("'file:///w/a%20b.jpg'\n"), Some(PathBuf::from("/w/a b.jpg")));
        assert_eq!(uri_said("''\n"), None);
        assert_eq!(uri_said(""), None);
    }

    #[test]
    fn rotation_follows_symlinks_to_the_current_one() {
        let dir = std::env::temp_dir().join(format!("nosbar-wall-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("real")).unwrap();
        for n in ["x.jpg", "y.jpg"] {
            std::fs::write(dir.join("real").join(n), b"x").unwrap();
            std::os::unix::fs::symlink(dir.join("real").join(n), dir.join(n)).unwrap();
        }
        let list = vec![dir.join("x.jpg"), dir.join("y.jpg")];
        // ~/.config/wallpaper points at the real file, not at the link.
        let cur = std::fs::canonicalize(dir.join("real/x.jpg")).unwrap();
        assert_eq!(next_in_rotation(&list, Some(&cur)), Some(dir.join("y.jpg")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
