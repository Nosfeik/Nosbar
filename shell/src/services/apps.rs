//! Applications: the index of `.desktop` files kept in memory (inotify says
//! when it changes), the search of the launchers, what is used the most and
//! how things are opened.

mod desktop;
mod find;

use desktop::Reader;
pub use desktop::{Action, Entry};
pub use find::fold;
use find::Key;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Once};
use std::time::Duration;
use tiny_skia::Pixmap;

use super::usage::{self, Usage};
use super::{gnome, terminal, util, wsicons};

/// Rows of the old launcher's topic.
const MAX_RESULTS: usize = 50;
/// The size icons are looked up for: sharp for 32 px at any scale up to 2.
const ICON_SIZE: u16 = 64;
/// Logical size of an icon in the launcher.
pub const ICON_PX: f32 = 32.0;
/// Quiet time after a change in an applications folder: packages write many.
const SETTLE: Duration = Duration::from_millis(300);
/// The icon of a new app may come after its desktop file.
const LATE_ICON: Duration = Duration::from_secs(5);

/// An application of the index.
#[derive(Clone, Debug, Default)]
pub struct App {
    pub entry: Entry,
    /// The icon's file in the theme.
    pub icon: Option<String>,
    name: Key,
    /// Its name in other languages and its GenericName.
    names: Vec<Key>,
    keywords: Vec<Key>,
    comment: Key,
}

#[derive(Default)]
pub struct Index {
    pub apps: Vec<App>,
    /// Goes up with every change: workspace icons resolve theirs again.
    pub generation: u64,
}

#[derive(Default)]
struct Icons {
    theme: String,
    files: HashMap<String, Option<String>>,
}

/// The launcher's icons drawn at one size: one per app at most.
#[derive(Default)]
struct Drawn {
    px: u32,
    icons: HashMap<String, Option<Arc<Pixmap>>>,
}

static INDEX: Mutex<Option<Arc<Index>>> = Mutex::new(None);
static LOADED: Condvar = Condvar::new();
static ICONS: Mutex<Option<Icons>> = Mutex::new(None);
static DRAWN: Mutex<Option<Drawn>> = Mutex::new(None);
static USAGE: Mutex<Option<Usage>> = Mutex::new(None);
/// Ids of the old launcher's rows (for Enter).
static SHOWN: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn start() {
    crate::bus::publish("apps", &Value::Array(Vec::new()));
    // Elsewhere the first window or the first search reads them.
    if crate::session::full() {
        gnome::subscribe("apps.iconos", |v| {
            if v.as_str().is_some_and(|t| lock(&ICONS).as_ref().is_some_and(|i| i.theme != t)) {
                std::thread::spawn(load);
            }
        });
        gnome::subscribe("apps.abiertas", |_| changed());
        gnome::subscribe("apps.fijas", |_| changed());
        watch();
    }
}

/// The launcher and the emoji look again (`"launcher"` topic).
pub fn changed() {
    static N: AtomicU64 = AtomicU64::new(0);
    crate::bus::publish("launcher", &N.fetch_add(1, Ordering::Relaxed).into());
}

pub fn command(args: &[&str]) -> Result<(), String> {
    match args {
        ["query", text @ ..] => {
            query(&text.join(" "));
            Ok(())
        }
        ["launch", id] => open(id, &How::Open),
        ["launch-first"] => {
            let first = lock(&SHOWN).first().cloned();
            first.map_or(Ok(()), |id| open(&id, &How::Open))
        }
        _ => Err("apps: expected query [TEXT] | launch ID | launch-first".into()),
    }
}

// ---------------------------------------------------------------- index

/// The index, if it was read already: fine on the UI thread.
pub fn index() -> Option<Arc<Index>> {
    lock(&INDEX).clone()
}

/// The index, waiting for the first read. Never on the UI thread.
pub(super) fn index_now() -> Arc<Index> {
    watch();
    let mut guard = lock(&INDEX);
    loop {
        if let Some(i) = guard.as_ref() {
            return i.clone();
        }
        guard = LOADED.wait(guard).unwrap_or_else(|e| e.into_inner());
    }
}

/// The user's first.
pub(super) fn data_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| util::home().join(".local/share"))];
    let sys = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    let sys = if sys.is_empty() {
        "/usr/local/share:/usr/share".to_string()
    } else {
        sys
    };
    dirs.extend(sys.split(':').filter(|s| !s.is_empty()).map(PathBuf::from));
    // Some sessions override XDG_DATA_DIRS without including local/Flatpak exports.
    for dir in [
        PathBuf::from("/usr/local/share"),
        util::home().join(".local/share/flatpak/exports/share"),
        PathBuf::from("/var/lib/flatpak/exports/share"),
    ] {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

fn roots() -> Vec<PathBuf> {
    data_dirs().iter().map(|d| d.join("applications")).collect()
}

/// Read the applications now and again every time their folders change.
fn watch() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        std::thread::spawn(|| loop {
            // Watching before reading: nothing gets lost in between.
            let folders = Watch::new(&roots());
            load();
            let Some(folders) = folders else {
                eprintln!("nosbar: apps: no inotify, new applications show after a restart");
                return;
            };
            let late = index().is_some_and(|i| i.apps.iter().any(|a| a.icon.is_none() && !a.entry.icon.is_empty()));
            // Once is enough: some icons never come.
            if late && !folders.wait(Some(LATE_ICON)) {
                load();
            } else if late {
                continue;
            }
            folders.wait(None);
        });
    });
}

/// Their names are in the other language.
pub(super) fn again() {
    if index().is_some() {
        load();
    }
}

fn load() {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = lock(&ONE);
    if lock(&USAGE).is_none() {
        let u = first_usage();
        *lock(&USAGE) = Some(u);
    }
    let theme = icon_theme();
    let same = lock(&ICONS).as_ref().is_some_and(|i| i.theme == theme);
    if same {
        // What was missing may be there now, and what was there may be gone.
        if let Some(i) = lock(&ICONS).as_mut() {
            i.files.retain(|_, f| f.as_ref().is_some_and(|f| Path::new(f).exists()));
        }
    } else {
        *lock(&ICONS) = Some(Icons { theme, files: HashMap::new() });
    }
    let apps: Vec<App> = Reader::from_env().scan(&roots()).into_iter().map(App::new).collect();
    let mut guard = lock(&INDEX);
    let generation = guard.as_ref().map_or(0, |i| i.generation) + 1;
    *guard = Some(Arc::new(Index { apps, generation }));
    LOADED.notify_all();
    drop(guard);
    let px = lock(&DRAWN).as_ref().map(|d| d.px);
    if crate::session::full() {
        let scale = crate::ui::scale::global();
        draw_icons(px.unwrap_or_else(|| scale.px(ICON_PX).round() as u32));
        changed();
        if px.is_none() && generation == 1 {
            // So the emoji picker opens as fast the first time.
            super::emoji::prepare(scale.px(super::emoji::PICTURE).round() as u32);
            super::emoji::forget();
        }
    } else {
        changed();
    }
}

impl App {
    pub fn new(entry: Entry) -> Self {
        // What it is called in a terminal: `nautilus`, `burpsuite`.
        let program = exec_program(&entry.exec);
        let stem = entry.id.trim_end_matches(".desktop");
        let stem = stem.rsplit('.').next().unwrap_or(stem);
        let mut keywords: Vec<Key> = entry.keywords.iter().map(|k| Key::new(k)).collect();
        keywords.push(Key::new(stem));
        if !matches!(program.as_str(), "" | "sh" | "bash" | "flatpak" | "python3" | "gtk-launch") && program != stem {
            keywords.push(Key::new(&program));
        }
        Self {
            icon: icon_path(&entry.icon),
            name: Key::new(&entry.name),
            names: entry.other_names.iter().map(|n| Key::new(n)).collect(),
            keywords,
            comment: Key::new(&entry.comment),
            entry,
        }
    }

    fn matches(&self, q: &[char]) -> Option<i32> {
        let name = self.name.score(q);
        // Names in another language: the same, a little below.
        let others = self.names.iter().filter_map(|n| n.score(q)).max().map(|s| s - 60);
        let keywords = self.keywords.iter().filter_map(|k| k.plain_score(q, 3)).max().map(|s| s + 330);
        let comment = self.comment.plain_score(q, 4).map(|s| s + 80);
        name.max(others).max(keywords).max(comment)
    }
}

/// Folders with applications, or the closest one that exists of each root:
/// installing the first Flatpak creates the rest.
struct Watch {
    fd: std::os::fd::OwnedFd,
    /// What has to appear in the folders that are not roots.
    waited: HashMap<i32, Vec<u8>>,
}

impl Watch {
    fn new(roots: &[PathBuf]) -> Option<Self> {
        use std::os::fd::FromRawFd;
        // SAFETY: plain syscall; the fd is ours when it is valid.
        let fd = unsafe {
            let fd = libc::inotify_init1(libc::IN_CLOEXEC);
            if fd < 0 {
                return None;
            }
            std::os::fd::OwnedFd::from_raw_fd(fd)
        };
        let mut w = Self { fd, waited: HashMap::new() };
        for root in roots {
            let folders = desktop::folders(root);
            let mask = libc::IN_CREATE | libc::IN_DELETE | libc::IN_CLOSE_WRITE | libc::IN_MOVED_FROM | libc::IN_MOVED_TO;
            for f in &folders {
                w.add(f, mask | libc::IN_DELETE_SELF | libc::IN_MOVE_SELF)?;
            }
            if folders.is_empty() {
                let (mut dir, mut next) = (root.as_path(), None);
                while !dir.is_dir() {
                    next = dir.file_name();
                    dir = dir.parent()?;
                }
                let id = w.add(dir, libc::IN_CREATE | libc::IN_MOVED_TO)?;
                w.waited.insert(id, next?.as_bytes().to_vec());
            }
        }
        Some(w)
    }

    fn add(&self, dir: &Path, mask: u32) -> Option<i32> {
        use std::os::fd::AsRawFd;
        let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
        // SAFETY: a valid fd and a NUL-terminated path.
        let id = unsafe { libc::inotify_add_watch(self.fd.as_raw_fd(), path.as_ptr(), mask | libc::IN_MASK_ADD | libc::IN_ONLYDIR) };
        // One that went away meanwhile is not a reason to stop watching.
        (id >= 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT)).then_some(id)
    }

    /// Sleep until something of interest changes (and settles): true. False
    /// when `limit` passes first.
    fn wait(&self, limit: Option<Duration>) -> bool {
        let end = limit.map(|l| std::time::Instant::now() + l);
        let mut hit = false;
        loop {
            let left = match (hit, end) {
                (true, _) => SETTLE.as_millis() as i32,
                (false, Some(end)) => match end.checked_duration_since(std::time::Instant::now()) {
                    Some(d) => d.as_millis() as i32 + 1,
                    None => return false,
                },
                (false, None) => -1,
            };
            match self.read(left) {
                Some(of_interest) => hit |= of_interest,
                None if hit => return true,
                None => {}
            }
        }
    }

    /// The next events within `ms`: whether one matters. None = none came.
    fn read(&self, ms: i32) -> Option<bool> {
        use std::os::fd::AsRawFd;
        const HEAD: usize = std::mem::size_of::<libc::inotify_event>();
        let mut p = libc::pollfd { fd: self.fd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        let mut buf = [0u8; 4096];
        // SAFETY: one valid pollfd, and a buffer as long as we say.
        let n = unsafe {
            if libc::poll(&mut p, 1, ms) <= 0 {
                return None;
            }
            libc::read(p.fd, buf.as_mut_ptr().cast(), buf.len())
        };
        let mut left = buf.get(..usize::try_from(n).ok()?)?;
        let mut matters = false;
        while left.len() >= HEAD {
            // SAFETY: the kernel wrote a whole event header here; read
            // unaligned because the buffer is bytes.
            let ev = unsafe { left.as_ptr().cast::<libc::inotify_event>().read_unaligned() };
            let name = left.get(HEAD..HEAD + ev.len as usize)?;
            let name = &name[..name.iter().position(|b| *b == 0).unwrap_or(name.len())];
            matters |= match self.waited.get(&ev.wd) {
                Some(next) => next == name,
                None => {
                    ev.mask & (libc::IN_ISDIR | libc::IN_DELETE_SELF | libc::IN_MOVE_SELF | libc::IN_Q_OVERFLOW) != 0
                        || Path::new(OsStr::from_bytes(name)).extension() == Some(OsStr::new("desktop"))
                }
            };
            left = &left[HEAD + ev.len as usize..];
        }
        Some(matters)
    }
}

// ---------------------------------------------------------------- icons

/// GNOME says its theme through the extension; the rest in GTK's file.
fn icon_theme() -> String {
    if let Some(t) = gnome::last("apps.iconos").and_then(|v| v.as_str().map(str::to_owned)) {
        return t;
    }
    let ini = std::fs::read_to_string(util::home().join(".config/gtk-3.0/settings.ini")).unwrap_or_default();
    ini.lines()
        .find_map(|l| l.trim().strip_prefix("gtk-icon-theme-name"))
        .map(|v| v.trim_start_matches([' ', '=']).trim().trim_matches('"').to_string())
        .unwrap_or_default()
}

fn resolve_icon(name: &str, theme: &str) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    if name.starts_with('/') {
        return Path::new(name).exists().then(|| name.to_string());
    }
    // Some entries write the file's name.
    let name = [".png", ".svg", ".xpm"].iter().find_map(|x| name.strip_suffix(x)).unwrap_or(name);
    let themes = [theme, "Flat-Remix-Blue-Dark", "Adwaita", "hicolor"];
    themes
        .iter()
        .filter(|t| !t.is_empty())
        .find_map(|t| freedesktop_icons::lookup(name).with_size(ICON_SIZE).with_theme(t).find())
        .or_else(|| {
            ["png", "svg", "xpm"]
                .iter()
                .map(|ext| PathBuf::from(format!("/usr/share/pixmaps/{name}.{ext}")))
                .find(|p| p.exists())
        })
        .or_else(|| hicolor_icon(name, &data_dirs()))
        .map(|p| p.to_string_lossy().into_owned())
}

/// The icon in `dirs`, for the ones that are not in XDG_DATA_DIRS (Flatpak's,
/// in some sessions).
fn hicolor_icon(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    ["scalable", "128x128", "64x64", "48x48", "256x256"].iter().find_map(|size| {
        let ext = if *size == "scalable" { "svg" } else { "png" };
        dirs.iter().map(|d| d.join(format!("icons/hicolor/{size}/apps/{name}.{ext}"))).find(|p| p.exists())
    })
}

/// Shared with the notification server (app icons for notifications).
pub fn icon_path(name: &str) -> Option<String> {
    let theme = {
        let mut guard = lock(&ICONS);
        let icons = guard.get_or_insert_with(|| Icons { theme: icon_theme(), files: HashMap::new() });
        if let Some(found) = icons.files.get(name) {
            return found.clone();
        }
        icons.theme.clone()
    };
    let found = resolve_icon(name, &theme);
    if let Some(icons) = lock(&ICONS).as_mut().filter(|i| i.theme == theme) {
        icons.files.insert(name.into(), found.clone());
    }
    found
}

fn draw_icon(file: &str, px: u32) -> Option<Arc<Pixmap>> {
    // Twice as big, to give it another size without losing its edges.
    let big = px * 2;
    let mut rgba = wsicons::load_file(Path::new(file), big)?;
    for p in rgba.as_chunks_mut::<4>().0 {
        let a = u32::from(p[3]);
        for c in &mut p[..3] {
            *c = ((u32::from(*c) * a + 127) / 255) as u8;
        }
    }
    let art = Pixmap::from_vec(rgba, tiny_skia::IntSize::from_wh(big, big)?)?;
    even(&art, px).map(Arc::new)
}

/// `art` on a `px` square, as big as the rest of the column: each icon
/// comes with its own air around, and some with none.
fn even(art: &Pixmap, px: u32) -> Option<Pixmap> {
    const FILL: f32 = 0.94;
    let (mut min, mut max) = ((u32::MAX, u32::MAX), (0, 0));
    for (i, _) in art.pixels().iter().enumerate().filter(|(_, p)| p.alpha() >= 128) {
        let (x, y) = (i as u32 % art.width(), i as u32 / art.width());
        min = (min.0.min(x), min.1.min(y));
        max = (max.0.max(x + 1), max.1.max(y + 1));
    }
    let whole = px as f32 / art.width() as f32;
    let (mut k, mut center) = (whole, (art.width() as f32 / 2.0, art.height() as f32 / 2.0));
    if max.0 > 0 {
        let side = (max.0 - min.0).max(max.1 - min.1) as f32;
        // A small drawing stays small.
        k = (px as f32 * FILL / side).clamp(whole * 0.8, whole * 1.25);
        center = ((min.0 + max.0) as f32 / 2.0, (min.1 + max.1) as f32 / 2.0);
    }
    let mut out = Pixmap::new(px, px)?;
    let half = px as f32 / 2.0;
    let paint = tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
    let at = tiny_skia::Transform::from_row(k, 0.0, 0.0, k, half - center.0 * k, half - center.1 * k);
    out.draw_pixmap(0, 0, art.as_ref(), &paint, at, None);
    Some(out)
}

/// `file` drawn at `px`×`px`, from memory; the first time at another size
/// the rest are drawn in the background.
pub fn icon_image(file: &str, px: u32) -> Option<Arc<Pixmap>> {
    let other_size = {
        let mut guard = lock(&DRAWN);
        let d = guard.get_or_insert_with(Drawn::default);
        if let (true, Some(icon)) = (d.px == px, d.icons.get(file)) {
            return icon.clone();
        }
        d.px != px
    };
    if other_size {
        *lock(&DRAWN) = Some(Drawn { px, icons: HashMap::new() });
        std::thread::spawn(move || draw_icons(px));
    }
    let icon = draw_icon(file, px);
    keep_icon(file, px, icon.clone());
    icon
}

fn keep_icon(file: &str, px: u32, icon: Option<Arc<Pixmap>>) {
    if let Some(d) = lock(&DRAWN).as_mut().filter(|d| d.px == px) {
        d.icons.insert(file.into(), icon);
    }
}

/// Every icon of the index at `px`, and nothing else.
fn draw_icons(px: u32) {
    let Some(index) = index() else { return };
    let files: HashSet<&str> = index.apps.iter().filter_map(|a| a.icon.as_deref()).collect();
    {
        let mut guard = lock(&DRAWN);
        let d = guard.get_or_insert_with(Drawn::default);
        if d.px != px {
            *d = Drawn { px, icons: HashMap::new() };
        }
        d.icons.retain(|f, _| files.contains(f.as_str()));
    }
    for f in files {
        if lock(&DRAWN).as_ref().is_some_and(|d| d.px == px && !d.icons.contains_key(f)) {
            keep_icon(f, px, draw_icon(f, px));
        }
    }
}

// ---------------------------------------------------------------- windows

/// Exec's program in lowercase, without its directory, `env` or VAR=value.
fn exec_program(exec: &str) -> String {
    exec.split_whitespace()
        .map(|w| w.trim_matches(['"', '\'']))
        .find(|w| *w != "env" && !w.contains('='))
        .and_then(|w| w.rsplit('/').next())
        .unwrap_or("")
        .to_lowercase()
}

/// The desktop entry of a window with this WM_CLASS class/instance:
/// `StartupWMClass`, then the desktop file name (or the last part of a
/// reverse-DNS one, org.gnome.Nautilus → nautilus), then Exec's program.
/// Case doesn't matter.
fn match_window<'a>(list: &'a [App], class: &str, instance: &str) -> Option<&'a App> {
    let names: Vec<String> = [class, instance]
        .iter()
        .filter(|s| !s.is_empty())
        .map(|s| s.to_lowercase())
        .collect();
    let hit = |s: &str| !s.is_empty() && names.iter().any(|n| n == s);
    let stem = |a: &App| a.entry.id.strip_suffix(".desktop").unwrap_or(&a.entry.id).to_lowercase();
    list.iter()
        .find(|a| hit(&a.entry.wm_class.to_lowercase()))
        .or_else(|| list.iter().find(|a| hit(&stem(a))))
        .or_else(|| {
            list.iter()
                .find(|a| stem(a).rsplit_once('.').is_some_and(|(_, last)| hit(last)))
        })
        .or_else(|| list.iter().find(|a| hit(&exec_program(&a.entry.exec))))
}

/// Programs that run others, and what many ids end with
/// (`org.telegram.desktop`): a window called like one of them says nothing.
const ANYONES: [&str; 19] = [
    "sh", "bash", "env", "flatpak", "snap", "gtk-launch", "python", "python3", "java", "electron", "wine", "steam", "gapplication", "gjs", "desktop", "client", "app",
    "gui", "main",
];

/// What the windows of the app `id` may be called besides `id` itself: only
/// the names nobody else's would have (`match_window`).
pub fn classes_of(index: &Index, id: &str) -> Vec<String> {
    let Some(app) = index.apps.iter().find(|a| a.entry.id == id) else { return Vec::new() };
    let stem = id.strip_suffix(".desktop").unwrap_or(id);
    let last = stem.rsplit_once('.').map_or("", |(_, l)| l);
    let mut out: Vec<String> = Vec::new();
    for name in [app.entry.wm_class.as_str(), last, &exec_program(&app.entry.exec)] {
        let new = !name.is_empty() && !std::iter::once(stem).chain(out.iter().map(String::as_str)).any(|n| n.eq_ignore_ascii_case(name));
        if new && !ANYONES.contains(&name.to_lowercase().as_str()) && match_window(&index.apps, name, "").is_some_and(|a| a.entry.id == id) {
            out.push(name.to_owned());
        }
    }
    out
}

/// The app that has one of these ids, or whose windows have one of these
/// classes: one that came back from another package is still the same.
pub fn known_as<'a>(index: &'a Index, who: &[String]) -> Option<&'a App> {
    who.iter()
        .find_map(|w| index.apps.iter().find(|a| a.entry.id == *w))
        .or_else(|| who.iter().find_map(|w| match_window(&index.apps, w.strip_suffix(".desktop").unwrap_or(w), "")))
}

/// Name and icon file of the app whose windows have this WM_CLASS
/// (workspace icons). Waits for the index the first time: call it from a
/// service thread, never from the UI.
pub fn for_window(class: &str, instance: &str) -> Option<(String, Option<String>)> {
    entry(class, instance).map(|(_, name, icon)| (name, icon))
}

/// `for_window` with the id (`firefox.desktop`) in front.
pub fn entry(class: &str, instance: &str) -> Option<(String, String, Option<String>)> {
    let index = index_now();
    let app = match_window(&index.apps, class, instance)?;
    Some((app.entry.id.clone(), app.entry.name.clone(), app.icon.clone()))
}

/// How many times the applications changed, so a cache built from
/// `for_window` knows it is stale.
pub fn desktop_generation() -> u64 {
    index_now().generation
}

// ---------------------------------------------------------------- search

/// Before the first use: what Ambxst's launcher and GNOME Shell counted.
fn first_usage() -> Usage {
    let (mut u, known) = Usage::load("apps");
    if known {
        return u;
    }
    let read = |p: &str| std::fs::read_to_string(util::home().join(p)).unwrap_or_default();
    let ambxst: Value = serde_json::from_str(&read(".cache/ambxst/usage.json")).unwrap_or_default();
    for (id, v) in ambxst.as_object().into_iter().flatten() {
        let (count, last) = (v["count"].as_f64().unwrap_or(0.0), v["lastUsed"].as_u64().unwrap_or(0) / 1000);
        u.seed(&format!("{id}.desktop"), count.min(20.0), last);
    }
    for (id, score, last) in gnome_usage(&read(".local/share/gnome-shell/application_state")) {
        u.seed(&id, (1.0 + score).ln(), last);
    }
    u
}

/// `<application id="kitty.desktop" score="13267" last-seen="1798004126"/>`,
/// the score being time with the focus.
fn gnome_usage(xml: &str) -> Vec<(String, f64, u64)> {
    xml.split("<application ")
        .skip(1)
        .filter_map(|e| {
            let get = |k: &str| e.split_once(&format!("{k}=\""))?.1.split('"').next();
            Some((get("id")?.to_string(), get("score")?.parse().ok()?, get("last-seen")?.parse().ok()?))
        })
        .collect()
}

/// What matches `text`, best first, as (score, place in `index.apps`): how
/// well it matches and, close enough, what is used the most. Everything by
/// use when there is no text. Microseconds: fine on the UI thread.
pub fn search(index: &Index, text: &str) -> Vec<(i32, usize)> {
    let usage = lock(&USAGE);
    let now = usage::now();
    let used = |a: &App| usage.as_ref().map_or(0.0, |u| u.score(&a.entry.id, now));
    rank(&index.apps, text, used)
}

fn rank(apps: &[App], text: &str, used: impl Fn(&App) -> f64) -> Vec<(i32, usize)> {
    let whole = fold(text);
    let mut hits: Vec<(i32, usize)> = if whole.is_empty() {
        apps.iter().enumerate().map(|(i, a)| ((used(a) * 1000.0) as i32, i)).collect()
    } else {
        let words: Vec<&[char]> = whole.split(|c| c.is_whitespace()).filter(|w| !w.is_empty()).collect();
        // "libre office" is LibreOffice.
        let joined: Vec<char> = whole.iter().copied().filter(|c| !c.is_whitespace()).collect();
        let score = |a: &App| -> Option<i32> {
            let one = a.matches(&whole).max((words.len() > 1).then(|| a.name.score(&joined)).flatten());
            let each = (words.len() > 1)
                .then(|| words.iter().map(|w| a.matches(w)).sum::<Option<i32>>().map(|s| s / words.len() as i32))
                .flatten();
            one.max(each)
        };
        let mut hits: Vec<_> = apps
            .iter()
            .enumerate()
            .filter_map(|(i, a)| {
                let s = score(a)?;
                Some((s, s + (120.0 * (1.0 - 1.0 / (1.0 + used(a)))) as i32, i))
            })
            .collect();
        // Loose letters and descriptions only when nothing is called that.
        let sure = hits.iter().any(|h| h.0 > 800);
        hits.retain(|h| !sure || h.0 > 430);
        hits.into_iter().map(|(_, s, i)| (s, i)).collect()
    };
    // The apps come by name, and the sort keeps that for equals.
    hits.sort_by_key(|h| std::cmp::Reverse(h.0));
    hits
}

/// How well a name that is not an application's answers `text`, on the
/// scale of `search`; only whole words of it, or how they start.
pub fn name_score(name: &str, text: &str) -> Option<i32> {
    Key::new(name).score(&fold(text)).filter(|s| *s > 780)
}

/// Filter the list and publish it for the old launcher (i3, Hyprland...).
pub fn query(text: &str) {
    let index = index_now();
    let picked: Vec<&App> = search(&index, text).into_iter().take(MAX_RESULTS).map(|(_, i)| &index.apps[i]).collect();
    *lock(&SHOWN) = picked.iter().map(|a| a.entry.id.clone()).collect();
    let out: Vec<Value> = picked
        .iter()
        .map(|a| {
            json!({
                "name": a.entry.name,
                "desktop": a.entry.id,
                "description": if a.entry.comment.is_empty() { Value::Null } else { Value::String(a.entry.comment.clone()) },
                "icon": a.icon.clone().unwrap_or_default(),
            })
        })
        .collect();
    crate::bus::publish("apps", &Value::Array(out));
}

// ---------------------------------------------------------------- opening

#[derive(Clone, Debug, PartialEq)]
pub enum How {
    /// Its window if it has one, else open it.
    Open,
    NewWindow,
    /// An action of its desktop file.
    Action(String),
}

/// `sh` line in `dir`.
fn in_dir(line: &str, dir: &str) -> String {
    if dir.is_empty() {
        line.into()
    } else {
        format!("cd '{}' && {line}", dir.replace('\'', "'\\''"))
    }
}

/// Open an application. Waits for the answer: off the UI thread.
pub fn open(id: &str, how: &How) -> Result<(), String> {
    let index = index_now();
    let e = &index.apps.iter().find(|a| a.entry.id == id).ok_or_else(|| format!("apps: no such application {id}"))?.entry;
    if let Some(u) = lock(&USAGE).as_mut() {
        u.used(id);
        u.save();
    }
    let action = match how {
        How::Action(a) => Some(e.actions.iter().find(|x| x.id == *a).ok_or_else(|| format!("apps: {id} has no {a}"))?),
        _ => None,
    };
    let exec = action.map_or(&e.exec, |a| &a.exec);
    let line = match exec.is_empty() {
        true => format!("gapplication launch {}", id.trim_end_matches(".desktop")),
        false => in_dir(&desktop::command_line(exec, e), &e.path),
    };
    let argv = match e.terminal {
        true => terminal::command(Some(id.trim_end_matches(".desktop")), &["sh", "-c", &line])?,
        false => ["sh", "-c", &line].map(str::to_owned).to_vec(),
    };
    if gnome::serves("apps.abrir") {
        // The shell opens it: focus, startup animation and its own scope.
        // GLib doesn't know the terminal, so those come as a command.
        let how = match how {
            How::NewWindow => "ventana",
            _ => "abrir",
        };
        let args = json!({"id": id, "como": how, "accion": action.map(|a| &a.id), "terminal": e.terminal, "argv": argv});
        match gnome::call("apps.abrir", args) {
            Ok(_) => return Ok(()),
            Err(e) => eprintln!("nosbar: {e}"),
        }
    }
    spawn(&argv)
}

/// `e` as a command that opens `uri`, in the user's terminal when it needs
/// one. None: only D-Bus starts it.
pub(super) fn open_with(e: &Entry, uri: &str) -> Option<Vec<String>> {
    if e.exec.is_empty() {
        return None;
    }
    let line = in_dir(&desktop::command_line_for(&e.exec, e, Some(uri)), &e.path);
    match e.terminal {
        true => terminal::command(Some(e.id.trim_end_matches(".desktop")), &["sh", "-c", &line]).ok(),
        false => Some(["sh", "-c", &line].map(str::to_owned).to_vec()),
    }
}

/// The `sh` line of an action of `e`.
pub(super) fn action_line(action: &Action, e: &Entry) -> String {
    in_dir(&desktop::command_line(&action.exec, e), &e.path)
}

fn spawn(argv: &[String]) -> Result<(), String> {
    util::spawn(&argv[0], &argv[1..].iter().map(String::as_str).collect::<Vec<_>>())
}

/// Run a `sh` line, in a terminal or not. Off the UI thread.
pub fn run(line: &str, terminal: bool) -> Result<(), String> {
    // The terminal stays open with what the command said.
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "sh".into());
    let kept = format!("{line}; exec {shell}");
    let argv = match terminal {
        true => terminal::command(None, &[&shell, "-ic", &kept])?,
        false => ["sh", "-c", line].map(str::to_owned).to_vec(),
    };
    if gnome::serves("apps.correr") && gnome::call("apps.correr", json!({"argv": argv})).is_ok() {
        return Ok(());
    }
    spawn(&argv)
}

/// Open a link with the default browser. Off the UI thread.
pub fn browse(uri: &str) -> Result<(), String> {
    if gnome::serves("apps.web") && gnome::call("apps.web", json!({"uri": uri})).is_ok() {
        return Ok(());
    }
    util::spawn("xdg-open", &[uri])
}

/// Put text in the clipboard. Off the UI thread.
pub fn copy(text: &str) -> Result<(), String> {
    if gnome::serves("apps.copiar") && gnome::call("apps.copiar", json!({"texto": text})).is_ok() {
        return Ok(());
    }
    let bytes = text.as_bytes().to_vec();
    match crate::session::is_wayland() {
        true => util::spawn_with_stdin("wl-copy", &["--type", "text/plain;charset=utf-8"], bytes),
        false => util::spawn_with_stdin("xclip", &["-selection", "clipboard"], bytes),
    }
}

/// Ids of the applications with windows, as GNOME sees them.
pub fn running() -> HashSet<String> {
    ids("apps.abiertas").unwrap_or_default()
}

/// The applications of the dock. None: no dock to pin them to.
pub fn pinned() -> Option<HashSet<String>> {
    ids("apps.fijas")
}
pub fn pin(id: &str, on: bool) -> Result<(), String> {
    gnome::call("apps.fijar", json!({"id": id, "fija": on})).map(drop)
}

fn ids(topic: &str) -> Option<HashSet<String>> {
    let v = gnome::last(topic)?;
    Some(v.as_array()?.iter().filter_map(|i| i.as_str().map(str::to_owned)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, wm_class: &str, exec: &str) -> App {
        let entry = Entry { id: id.into(), name: id.into(), exec: exec.into(), wm_class: wm_class.into(), ..Entry::default() };
        App { entry, ..App::default() }
    }

    #[test]
    fn windows_find_their_desktop_entry() {
        let list = vec![
            app("burpsuite.desktop", "burp-StartBurp", "/usr/bin/burpsuite"),
            app("org.gnome.Nautilus.desktop", "", "nautilus --new-window %U"),
            app("vmware-workstation.desktop", "", "env GDK_BACKEND=x11 /usr/bin/vmware %U"),
            app("kali-wireshark.desktop", "", "\"/usr/bin/wireshark\" %f"),
            app("kitty.desktop", "", "kitty"),
            app("firefox.desktop", "", "/usr/lib/firefox/firefox %u"),
            app("term.desktop", "Alacritty", "kitty --single-instance"),
            app("org.telegram.desktop.desktop", "TelegramDesktop", "Telegram -- %U"),
        ];
        let id = |c: &str, i: &str| match_window(&list, c, i).map(|a| a.entry.id.as_str());
        // StartupWMClass, case-insensitive.
        assert_eq!(id("burp-StartBurp", "burp-StartBurp"), Some("burpsuite.desktop"));
        assert_eq!(id("ALACRITTY", "x"), Some("term.desktop"));
        // Desktop file name, or the tail of a reverse-DNS one.
        assert_eq!(id("org.gnome.Nautilus", "org.gnome.Nautilus"), Some("org.gnome.Nautilus.desktop"));
        assert_eq!(id("Nautilus", "nautilus"), Some("org.gnome.Nautilus.desktop"));
        assert_eq!(id("firefox", "Navigator"), Some("firefox.desktop"));
        // A file name beats Exec (term.desktop also runs kitty).
        assert_eq!(id("kitty", "kitty"), Some("kitty.desktop"));
        // Exec's program, through env and quotes.
        assert_eq!(id("Vmware", "vmware"), Some("vmware-workstation.desktop"));
        assert_eq!(id("Wireshark", "wireshark"), Some("kali-wireshark.desktop"));
        // And the other way round, without what is somebody else's.
        let index = Index { apps: list.clone(), generation: 1 };
        let classes = |id: &str| classes_of(&index, id);
        assert_eq!(classes("org.gnome.Nautilus.desktop"), ["Nautilus"]);
        assert_eq!(classes("vmware-workstation.desktop"), ["vmware"]);
        assert_eq!(classes("org.telegram.desktop.desktop"), ["TelegramDesktop", "telegram"]);
        assert_eq!((classes("term.desktop"), classes("kitty.desktop").len()), (vec!["Alacritty".to_owned()], 0));
        let who = |w: &[&str]| known_as(&index, &w.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>()).map(|a| a.entry.id.as_str());
        assert_eq!(who(&["org.wireshark.Wireshark.desktop", "wireshark"]), Some("kali-wireshark.desktop"));
        assert_eq!((who(&["Nautilus"]), who(&["nobody"])), (Some("org.gnome.Nautilus.desktop"), None));
        // No match: the bar falls back to _NET_WM_ICON.
        assert_eq!(id("XEyes", "xeyes"), None);
        assert_eq!(id("", ""), None);
        assert_eq!(exec_program("env A=1 B=2 \"/opt/x/Bin\" --flag"), "bin");
    }

    #[test]
    fn a_window_finds_its_entry_among_others_like_it() {
        // `heron-app` beside another entry of the same name, two of `tapir`,
        // and `pigeon`, whose instance is empty.
        let list = vec![
            app("tapir.desktop", "", "tapir"),
            app("new-tapir.desktop", "tapir", "new-tapir %U"),
            app("heron-mobile.desktop", "", "/home/u/.local/bin/heron-mobile"),
            app("heron-app.desktop", "heron-app", "/home/u/.local/bin/heron-app"),
            app("pigeon.desktop", "pigeon", "\"/home/u/.local/bin/pigeon\""),
        ];
        let id = |c: &str, i: &str| match_window(&list, c, i).map(|a| a.entry.id.as_str());
        assert_eq!(id("heron-app", "heron-app"), Some("heron-app.desktop"));
        assert_eq!(id("pigeon", ""), Some("pigeon.desktop"));
        // Without StartupWMClass: by the file name, or by Exec.
        let bare: Vec<App> = list.iter().map(|a| app(&a.entry.id, "", &a.entry.exec)).collect();
        let id = |c: &str, i: &str| match_window(&bare, c, i).map(|a| a.entry.id.as_str());
        assert_eq!(id("heron-app", "heron-app"), Some("heron-app.desktop"));
        assert_eq!(id("Pigeon", ""), Some("pigeon.desktop"));
        let exec_only: Vec<App> = bare.iter().map(|a| app(&format!("x-{}", a.entry.id), "", &a.entry.exec)).collect();
        assert_eq!(match_window(&exec_only, "pigeon", "").map(|a| a.entry.id.as_str()), Some("x-pigeon.desktop"));
    }

    #[test]
    fn icons_with_and_without_air_take_the_same_room() {
        let wide = |side: f32| {
            let mut art = Pixmap::new(64, 64).unwrap();
            let r = tiny_skia::Rect::from_xywh((64.0 - side) / 2.0, 0.0, side, side).unwrap();
            art.fill_rect(r, &tiny_skia::Paint::default(), tiny_skia::Transform::identity(), None);
            let out = even(&art, 32).unwrap();
            // Of the middle row: as wide as what is drawn in it.
            (0..32).filter(|x| out.pixel(*x, 16).unwrap().alpha() >= 128).count()
        };
        assert_eq!((wide(64.0), wide(56.0)), (30, 30));
        assert!(wide(20.0) < 14, "a small drawing stays small");
        assert!(even(&Pixmap::new(8, 8).unwrap(), 4).is_some());
    }

    #[test]
    fn icons_next_to_the_applications_are_found() {
        let dir = std::env::temp_dir().join(format!("nosbar-icons-{}", std::process::id()));
        let sizes = ["scalable", "48x48"].map(|s| dir.join("b/icons/hicolor").join(s).join("apps"));
        sizes.iter().for_each(|d| std::fs::create_dir_all(d).unwrap());
        std::fs::write(sizes[1].join("org.x.png"), "").unwrap();
        let dirs = [dir.join("a"), dir.join("b")];
        assert_eq!(hicolor_icon("org.x", &dirs), Some(sizes[1].join("org.x.png")));
        std::fs::write(sizes[0].join("org.x.svg"), "").unwrap();
        assert_eq!(hicolor_icon("org.x", &dirs), Some(sizes[0].join("org.x.svg")));
        assert_eq!(hicolor_icon("org.y", &dirs), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The applications folders as `scan` reads them, without icons.
    type Named<'a> = (&'a str, &'a str, &'a [&'a str], &'a [&'a str], &'a str);
    fn named(list: &[Named]) -> Vec<App> {
        list.iter()
            .map(|(id, name, names, keywords, comment)| {
                let own = |l: &[&str]| l.iter().map(|s| (*s).to_string()).collect();
                App::new(Entry {
                    id: format!("{id}.desktop"),
                    name: (*name).into(),
                    other_names: own(names),
                    keywords: own(keywords),
                    comment: (*comment).into(),
                    exec: format!("/usr/bin/{} %U", id.rsplit('.').next().unwrap()),
                    ..Entry::default()
                })
            })
            .collect()
    }

    fn sample() -> Vec<App> {
        named(&[
            ("org.gnome.Calculator", "Calculator", &["Calculadora"], &["calculation", "math", "suma"], "Perform calculations"),
            ("org.gnome.Calendar", "Calendar", &["Calendario"], &["event"], "Manage your schedule"),
            ("org.gnome.Nautilus", "Files", &["Archivos", "File Manager"], &["folder", "carpeta"], "Access and organize files"),
            ("firefox", "Firefox", &["Web Browser", "Navegador web"], &["internet"], "Browse the web"),
            ("kitty", "kitty", &["Terminal emulator"], &[], "Fast, GPU based terminal"),
            ("libreoffice-writer", "LibreOffice Writer", &["Word Processor"], &["texto"], "Create and edit text"),
            ("org.telegram.desktop", "Telegram", &[], &["tg", "chat"], "New era of messaging"),
            ("org.gnome.TextEditor", "Text Editor", &["Editor de texto"], &["notepad"], "View and edit text files"),
            ("code", "Visual Studio Code", &["Text Editor"], &["vscode"], "Code Editing. Redefined."),
        ])
    }

    fn found(text: &str, used: &[(&str, f64)]) -> Vec<String> {
        let apps = sample();
        let used = |a: &App| used.iter().find(|u| a.entry.id.starts_with(u.0)).map_or(0.0, |u| u.1);
        rank(&apps, text, used).into_iter().map(|(_, i)| apps[i].entry.name.clone()).collect()
    }

    #[test]
    fn what_is_typed_finds_the_app() {
        for (text, first) in [
            ("calc", "Calculator"),
            ("calculadora", "Calculator"),
            ("ARCHIVOS", "Files"),
            ("nautilus", "Files"),
            ("carpeta", "Files"),
            ("navegador", "Firefox"),
            ("firfox", "Firefox"),
            ("libre office", "LibreOffice Writer"),
            ("office wri", "LibreOffice Writer"),
            ("vsc", "Visual Studio Code"),
            ("tg", "Telegram"),
            ("terminal", "kitty"),
            ("editor texto", "Text Editor"),
            ("math", "Calculator"),
        ] {
            assert_eq!(found(text, &[]).first().map(String::as_str), Some(first), "{text}: {:?}", found(text, &[]));
        }
        assert!(found("zzzz", &[]).is_empty());
        assert!(found("firefox zzzz", &[]).is_empty(), "every word counts");
        assert_eq!(found("firefox", &[]), ["Firefox"], "nothing else when it is called that");
    }

    #[test]
    fn use_decides_between_close_matches_only() {
        assert_eq!(found("te", &[])[..2], ["Telegram", "Text Editor"]);
        assert_eq!(found("te", &[("org.gnome.TextEditor", 6.0)])[0], "Text Editor");
        assert_eq!(found("cal", &[("org.gnome.Calendar", 1.0)])[0], "Calendar");
        // Kitty is used all day and still is not what "calc" means.
        assert_eq!(found("calc", &[("kitty", 500.0)])[0], "Calculator");
        assert_eq!(found("", &[("kitty", 9.0), ("firefox", 2.0)])[..3], ["kitty", "Firefox", "Calculator"]);
        assert_eq!(found("", &[]).len(), 9);
    }

    #[test]
    fn uses_counted_by_gnome_shell() {
        let xml = "<?xml version=\"1.0\"?>\n<application-state>\n  <context id=\"\">\n    <application id=\"kitty.desktop\" \
            score=\"13267\" last-seen=\"1798004126\"/>\n    <application id=\"bad\"/>\n  </context>\n</application-state>";
        assert_eq!(gnome_usage(xml), [("kitty.desktop".to_string(), 13267.0, 1_798_004_126)]);
        assert!(gnome_usage("").is_empty());
    }

    #[test]
    fn a_folder_to_start_in() {
        assert_eq!(in_dir("x", ""), "x");
        assert_eq!(in_dir("x -a", "/opt/it's"), "cd '/opt/it'\\''s' && x -a");
    }

    #[test]
    fn inotify_says_when_applications_change() {
        let temp = std::env::temp_dir().join(format!("nosbar-apps-{}", std::process::id()));
        std::fs::create_dir_all(&temp).unwrap();
        let root = temp.join("share/applications");
        let roots = [root.clone()];
        let soon = Some(Duration::from_millis(400));
        // A root that is not there yet, two folders deep.
        let w = Watch::new(&roots).unwrap();
        std::fs::create_dir(temp.join("other")).unwrap();
        assert!(!w.wait(soon), "something else appeared");
        std::fs::create_dir_all(root.join("vendor")).unwrap();
        assert!(w.wait(soon), "the way to the root appeared");
        let w = Watch::new(&roots).unwrap();
        std::fs::write(root.join("mimeinfo.cache"), "x").unwrap();
        assert!(!w.wait(soon), "not an application");
        std::fs::write(root.join("vendor/a.desktop"), "x").unwrap();
        assert!(w.wait(soon), "a new one in a folder below");
        std::fs::remove_file(root.join("vendor/a.desktop")).unwrap();
        assert!(w.wait(soon), "one less");
        std::fs::remove_dir_all(&temp).unwrap();
        assert!(w.wait(soon), "the folder went away");
        let w = Watch::new(&roots).unwrap();
        assert!(!w.wait(Some(Duration::from_millis(1))));
    }
}

#[cfg(test)]
mod bench {
    use super::*;
    use std::time::Instant;

    /// This machine's applications: `scripts/dev/cargo-prueba test --release bench_apps -- --ignored --nocapture`.
    #[test]
    #[ignore = "microbenchmark: run in release with --ignored --nocapture"]
    fn bench_apps() {
        let t = Instant::now();
        let entries = Reader::from_env().scan(&roots());
        let read = t.elapsed();
        let apps: Vec<App> = entries.into_iter().map(App::new).collect();
        println!("{} apps: read {read:?}, with icons {:?}", apps.len(), t.elapsed());
        let typed = ["f", "fi", "fire", "firefox", "carpeta", "libre office", "visual studio", "xqzw", "configuracion", "vsc", ""];
        let t = Instant::now();
        for _ in 0..100 {
            for q in typed {
                std::hint::black_box(rank(&apps, q, |_| 1.0));
            }
        }
        println!("search: {:?} per key", t.elapsed() / 100 / typed.len() as u32);
        let px = 40;
        let t = Instant::now();
        let mut slow: Vec<_> = apps
            .iter()
            .filter_map(|a| {
                let t = Instant::now();
                let ok = draw_icon(a.icon.as_ref()?, px).is_some();
                Some((t.elapsed(), ok, a.icon.clone()?))
            })
            .collect();
        println!("{} icons at {px} px: {:?}", slow.len(), t.elapsed());
        slow.sort_by(|a, b| b.cmp(a));
        println!("slowest: {:#?}", &slow[..3]);
        println!("not drawn: {:?}", slow.iter().filter(|s| !s.1).map(|s| &s.2).collect::<Vec<_>>());
        println!("no icon: {:?}", apps.iter().filter(|a| a.icon.is_none()).map(|a| (&a.entry.id, &a.entry.icon)).collect::<Vec<_>>());
    }
}
