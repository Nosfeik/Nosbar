//! App icons for the workspace indicators (Ajustes → Workspaces). The bar
//! shows, on each occupied workspace, the icon of the window that had the
//! focus last there (`wm` topic: `apps` and `top`). This thread finds and
//! draws those icons:
//!
//! 0. On GNOME, what the shell says (`known`): the same file it shows.
//! 1. The desktop entry of the window's WM_CLASS (`apps::for_window`:
//!    StartupWMClass, file name or Exec) and its icon through the icon theme,
//!    or an icon named like the class.
//! 2. Else the window's `_NET_WM_ICON`.
//! 3. Else nothing: the bar keeps the ring glyph.
//!
//! Icons are decoded, scaled to the exact device size and tinted (grey style)
//! here, then written as small PNGs under `$XDG_RUNTIME_DIR`, so the UI only
//! loads a few hundred bytes that are already at size. Results are cached per
//! class. A `_NET_WM_ICON` change (PropertyNotify) or a desktop file change
//! (checked when a window opens) draws them again under a new file name.
//!
//! Topic `wsicons`: `{names:{id:name}, icons:{key:path}}`. `app_id` and `key`
//! build the keys; an empty path means no icon (keep the ring).

use serde_json::{json, Map, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ChangeWindowAttributesAux, ConnectionExt, EventMask};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

use super::{apps, util};

/// A window the bar wants an icon or a name for.
#[derive(Clone, Debug, PartialEq)]
pub struct Want {
    pub class: String,
    pub instance: String,
    pub window: u32,
    /// Device px and grey tint (None = color); no render = only the app name.
    pub render: Option<(u32, Option<[u8; 3]>)>,
}

/// What GNOME Shell says of an app.
#[derive(Clone, Debug, PartialEq)]
pub struct Known {
    pub name: String,
    /// The icon file it shows, empty without one.
    pub icon: String,
    /// The X window of an app the shell has no icon for, else 0: its
    /// `_NET_WM_ICON` goes before `icon`, the generic one.
    pub xid: u32,
}

struct Shared {
    pending: Vec<Want>,
    /// Windows i3 just mapped: (class, instance, window).
    opened: Vec<(String, String, u32)>,
    /// Apps GNOME Shell named, by their id.
    known: Vec<(String, Known)>,
    asked: BTreeSet<String>,
    wake: Option<UnixStream>,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    pending: Vec::new(),
    opened: Vec::new(),
    known: Vec::new(),
    asked: BTreeSet::new(),
    wake: None,
});

fn shared() -> std::sync::MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(|e| e.into_inner())
}

fn wake(s: &mut Shared) {
    if let Some(w) = s.wake.as_mut() {
        // Non-blocking: a full socket already means "wake up".
        let _ = w.write(&[1]);
    }
}

/// Cache id of a window: its WM_CLASS class, or the instance without one.
pub fn app_id(class: &str, instance: &str) -> String {
    if class.is_empty() { instance } else { class }.to_owned()
}

/// Key of one drawn icon in the topic's `icons`.
pub fn key(id: &str, size: u32, tint: Option<[u8; 3]>) -> String {
    match tint {
        None => format!("{id}|{size}|color"),
        Some([r, g, b]) => format!("{id}|{size}|grey-{r:02x}{g:02x}{b:02x}"),
    }
}

/// UI thread: ask for an icon or a name the topic doesn't have yet. Never
/// blocks: each key is queued once and the service publishes the result.
pub fn want(w: Want) {
    let id = app_id(&w.class, &w.instance);
    let tag = match w.render {
        Some((size, tint)) => key(&id, size, tint),
        None => format!("name|{id}"),
    };
    let mut s = shared();
    if !s.asked.insert(tag) {
        return;
    }
    s.pending.push(w);
    wake(&mut s);
}

/// i3 mapped a window: an app may have been installed or updated, and a
/// class without an icon may get one from this window's `_NET_WM_ICON`.
pub fn opened(class: &str, instance: &str, window: u32) {
    let mut s = shared();
    if s.wake.is_some() {
        s.opened.push((class.to_owned(), instance.to_owned(), window));
        wake(&mut s);
    }
}

/// GNOME: the app whose windows have this class. Tell it before publishing
/// the class; a new icon draws it again.
pub fn known(class: &str, app: Known) {
    let mut s = shared();
    s.known.push((class.to_owned(), app));
    wake(&mut s);
}

pub fn start() {
    let (rx, tx) = match UnixStream::pair() {
        Ok(p) => p,
        Err(e) => return eprintln!("nosbar: wsicons: {e}"),
    };
    if rx.set_nonblocking(true).is_err() || tx.set_nonblocking(true).is_err() {
        return;
    }
    shared().wake = Some(tx);
    let spawned = std::thread::Builder::new()
        .name("wsicons".into())
        .spawn(move || run(rx));
    if let Err(e) = spawned {
        eprintln!("nosbar: wsicons: {e}");
    }
}

// ---------------------------------------------------------------- pixels

/// Grey style: each pixel's luminance on a ramp that ends at the bar's text
/// color, so the icon keeps its shapes and matches the monochrome bar. With
/// light text (dark theme) the dark parts go to 35 % of it; with dark text
/// the light parts go 65 % of the way to white. Alpha is kept.
pub fn grey(rgba: &mut [u8], tint: [u8; 3]) {
    let luma = |c: [f32; 3]| (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]) / 255.0;
    let t = tint.map(f32::from);
    let (lo, hi) = if luma(t) >= 0.5 {
        (t.map(|c| c * 0.35), t)
    } else {
        (t, t.map(|c| c + (255.0 - c) * 0.65))
    };
    for px in rgba.chunks_exact_mut(4) {
        let l = luma([px[0], px[1], px[2]].map(f32::from));
        for i in 0..3 {
            px[i] = (lo[i] + (hi[i] - lo[i]) * l).round().clamp(0.0, 255.0) as u8;
        }
    }
}

fn premultiply(rgba: &mut [u8]) {
    for px in rgba.chunks_exact_mut(4) {
        let a = u32::from(px[3]);
        for c in &mut px[..3] {
            *c = ((u32::from(*c) * a + 127) / 255) as u8;
        }
    }
}

fn demultiply(rgba: &mut [u8]) {
    for px in rgba.chunks_exact_mut(4) {
        let a = u32::from(px[3]);
        if a == 0 {
            px[..3].fill(0);
        } else if a < 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}

/// Straight RGBA `w`×`h` → `size`×`size`, aspect kept and centered. Scaled
/// premultiplied so transparent pixels don't leave dark fringes.
pub fn fit(w: u32, h: u32, mut rgba: Vec<u8>, size: u32) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || size == 0 || rgba.len() != (w * h * 4) as usize {
        return None;
    }
    let s = (size as f32 / w as f32).min(size as f32 / h as f32);
    let tw = ((w as f32 * s).round() as u32).clamp(1, size);
    let th = ((h as f32 * s).round() as u32).clamp(1, size);
    premultiply(&mut rgba);
    let img = image::RgbaImage::from_raw(w, h, rgba)?;
    let img = if (tw, th) == (w, h) {
        img
    } else {
        image::imageops::resize(&img, tw, th, image::imageops::FilterType::CatmullRom)
    };
    let mut out = vec![0u8; (size * size * 4) as usize];
    let (ox, oy) = ((size - tw) / 2, (size - th) / 2);
    let row = (tw * 4) as usize;
    for (y, src) in img.as_raw().chunks_exact(row).enumerate() {
        let at = (((oy + y as u32) * size + ox) * 4) as usize;
        out[at..at + row].copy_from_slice(src);
    }
    demultiply(&mut out);
    Some(out)
}

fn is_svg(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("svgz"))
}

/// An icon file at `size`×`size`, straight RGBA. XPM and broken files: None.
pub fn load_file(path: &Path, size: u32) -> Option<Vec<u8>> {
    if !super::util::is_picture(path) {
        return None;
    }
    if is_svg(path) {
        let data = std::fs::read(path).ok()?;
        let tree = resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default()).ok()?;
        let (sw, sh) = (tree.size().width(), tree.size().height());
        let s = (size as f32 / sw).min(size as f32 / sh);
        let mut pm = tiny_skia::Pixmap::new(size, size)?;
        let (tx, ty) = ((size as f32 - sw * s) / 2.0, (size as f32 - sh * s) / 2.0);
        resvg::render(&tree, tiny_skia::Transform::from_row(s, 0.0, 0.0, s, tx, ty), &mut pm.as_mut());
        let mut rgba = pm.take();
        demultiply(&mut rgba);
        return Some(rgba);
    }
    let img = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?
        .into_rgba8();
    fit(img.width(), img.height(), img.into_raw(), size)
}

/// `_NET_WM_ICON` is a list of (width, height, width×height ARGB pixels):
/// the smallest one at least `size` px, else the biggest, as straight RGBA.
pub fn pick_icon(data: &[u32], size: u32) -> Option<(u32, u32, Vec<u8>)> {
    let mut best: Option<(u32, u32, usize)> = None;
    let mut i = 0;
    while i + 2 <= data.len() {
        let (w, h) = (data[i], data[i + 1]);
        let n = w as usize * h as usize;
        if w == 0 || h == 0 || w > 1024 || h > 1024 || i + 2 + n > data.len() {
            break;
        }
        let better = best.is_none_or(|(bw, bh, _)| {
            let (s, bs) = (w.min(h), bw.min(bh));
            if bs >= size {
                s >= size && s < bs
            } else {
                s > bs
            }
        });
        if better {
            best = Some((w, h, i + 2));
        }
        i += 2 + n;
    }
    let (w, h, start) = best?;
    let rgba = data[start..start + w as usize * h as usize]
        .iter()
        .flat_map(|p| {
            let [a, r, g, b] = p.to_be_bytes();
            [r, g, b, a]
        })
        .collect();
    Some((w, h, rgba))
}

// ---------------------------------------------------------------- service

struct X {
    conn: RustConnection,
    net_wm_icon: u32,
    watched: HashSet<u32>,
    events: EventMask,
}

impl X {
    fn new() -> Option<Self> {
        let (conn, _) = x11rb::connect(None).ok()?;
        let net_wm_icon = conn.intern_atom(false, b"_NET_WM_ICON").ok()?.reply().ok()?.atom;
        // Xwayland only stays while someone is connected: on GNOME, until the
        // last window read here closes.
        let closing = if crate::session::is_gnome() { EventMask::STRUCTURE_NOTIFY } else { EventMask::NO_EVENT };
        Some(Self { conn, net_wm_icon, watched: HashSet::new(), events: EventMask::PROPERTY_CHANGE | closing })
    }

    /// Connect for the icon of this window (0: none to read).
    fn reach(x: &mut Option<X>, xid: u32) {
        if xid != 0 && x.is_none() {
            *x = X::new();
        }
    }

    fn icon(&mut self, window: u32, size: u32) -> Option<(u32, u32, Vec<u8>)> {
        // Draw it again when the app sets or changes it: many set it only
        // after i3 maps the window. Watch first, so no change falls in between.
        if window != 0 && self.watched.insert(window) {
            let aux = ChangeWindowAttributesAux::new().event_mask(self.events);
            // A window that just closed answers BadWindow: consume it here.
            let asked = self.conn.change_window_attributes(window, &aux);
            if !asked.is_ok_and(|cookie| cookie.check().is_ok()) {
                self.watched.remove(&window);
            }
        }
        let reply = self
            .conn
            .get_property(false, window, self.net_wm_icon, AtomEnum::CARDINAL, 0, 1 << 20)
            .ok()?
            .reply()
            .ok()?;
        let data: Vec<u32> = reply.value32()?.collect();
        pick_icon(&data, size)
    }
}

struct Class {
    class: String,
    instance: String,
    /// A window of this class, for `_NET_WM_ICON`.
    window: u32,
    name: String,
    file: Option<PathBuf>,
}

impl Known {
    fn file(&self) -> Option<PathBuf> {
        (!self.icon.is_empty()).then(|| PathBuf::from(&self.icon))
    }
}

#[derive(Default)]
struct Cache {
    dir: PathBuf,
    generation: u64,
    known: HashMap<String, Known>,
    classes: HashMap<String, Class>,
    /// key → (id, size, tint) of every icon drawn, to draw them again.
    renders: HashMap<String, (String, u32, Option<[u8; 3]>)>,
    names: Map<String, Value>,
    icons: Map<String, Value>,
}

fn hash_of(v: impl Hash) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

fn resolve(class: &str, instance: &str) -> (String, Option<PathBuf>) {
    let (name, icon) = apps::for_window(class, instance).unwrap_or_default();
    // No desktop entry (or no icon in it): an icon named like the class.
    let icon = icon.or_else(|| {
        [class, instance]
            .iter()
            .filter(|n| !n.is_empty())
            .find_map(|n| apps::icon_path(&n.to_lowercase()))
    });
    (name, icon.map(PathBuf::from))
}

impl Cache {
    fn class(&mut self, w: &Want) -> &mut Class {
        let id = app_id(&w.class, &w.instance);
        self.classes.entry(id.clone()).or_insert_with(|| {
            let (name, file) = match self.known.get(&id) {
                Some(k) => (k.name.clone(), k.file()),
                None => resolve(&w.class, &w.instance),
            };
            self.names.insert(id, name.clone().into());
            Class { class: w.class.clone(), instance: w.instance.clone(), window: w.window, name, file }
        })
    }

    /// Draw one icon; returns the PNG path or "" (none: keep the ring).
    fn draw(&mut self, id: &str, size: u32, tint: Option<[u8; 3]>, mut x: Option<&mut X>) -> String {
        let Some(c) = self.classes.get(id) else {
            return String::new();
        };
        let style = tint.map(|t| t.to_vec());
        if let Some(xid) = self.known.get(id).map(|k| k.xid).filter(|w| *w != 0) {
            let path = self.draw_window(xid, size, tint, x.as_deref_mut());
            if !path.is_empty() {
                return path;
            }
        }
        if let Some(file) = &c.file {
            let mtime = std::fs::metadata(file).and_then(|m| m.modified()).ok();
            let path = self.dir.join(format!("{:016x}.png", hash_of((file, mtime, size, &style))));
            if path.is_file() {
                return path.to_string_lossy().into_owned();
            }
            if let Some(rgba) = load_file(file, size) {
                return self.save(&path, rgba, size, tint);
            }
        }
        self.draw_window(c.window, size, tint, x)
    }

    /// The icon the window itself carries (`_NET_WM_ICON`).
    fn draw_window(&self, window: u32, size: u32, tint: Option<[u8; 3]>, x: Option<&mut X>) -> String {
        let style = tint.map(|t| t.to_vec());
        let Some((w, h, rgba)) = x.and_then(|x| x.icon(window, size)) else {
            return String::new();
        };
        let path = self.dir.join(format!("{:016x}.png", hash_of((w, h, &rgba, size, &style))));
        if path.is_file() {
            return path.to_string_lossy().into_owned();
        }
        match fit(w, h, rgba, size) {
            Some(rgba) => self.save(&path, rgba, size, tint),
            None => String::new(),
        }
    }

    fn save(&self, path: &Path, mut rgba: Vec<u8>, size: u32, tint: Option<[u8; 3]>) -> String {
        if let Some(t) = tint {
            grey(&mut rgba, t);
        }
        let _ = std::fs::create_dir_all(&self.dir);
        match image::save_buffer(path, &rgba, size, size, image::ColorType::Rgba8) {
            Ok(()) => path.to_string_lossy().into_owned(),
            Err(e) => {
                eprintln!("nosbar: wsicons: {}: {e}", path.display());
                String::new()
            }
        }
    }

    /// Draw `key` (again); true when its path changed.
    fn redraw(&mut self, key: &str, x: &mut Option<X>) -> bool {
        let Some((id, size, tint)) = self.renders.get(key).cloned() else {
            return false;
        };
        let path = self.draw(&id, size, tint, x.as_mut());
        let old = self.icons.insert(key.to_owned(), path.clone().into());
        let changed = old.as_ref().and_then(Value::as_str) != Some(path.as_str());
        // The UI still holds the old pixels; the file isn't needed anymore.
        if let Some(old) = old.as_ref().and_then(Value::as_str).filter(|o| changed && !o.is_empty()) {
            if !self.icons.values().any(|v| v.as_str() == Some(old)) {
                let _ = std::fs::remove_file(old);
            }
        }
        changed
    }

    fn redraw_class(&mut self, id: &str, x: &mut Option<X>) -> bool {
        let keys: Vec<String> =
            self.renders.iter().filter(|(_, (i, ..))| i == id).map(|(k, _)| k.clone()).collect();
        keys.iter().fold(false, |changed, k| self.redraw(k, x) | changed)
    }

    fn want(&mut self, w: Want, x: &mut Option<X>) -> bool {
        let id = app_id(&w.class, &w.instance);
        let had_name = self.classes.contains_key(&id);
        let xid = self.known.get(&id).map(|k| k.xid);
        let class = self.class(&w);
        let Some((size, tint)) = w.render else {
            return !had_name;
        };
        // The window the bar shows right now: a live `_NET_WM_ICON`.
        class.window = xid.unwrap_or(w.window);
        X::reach(x, xid.unwrap_or(0));
        let k = key(&id, size, tint);
        self.renders.insert(k.clone(), (id, size, tint));
        self.redraw(&k, x) || !had_name
    }

    /// Desktop files changed since the classes were resolved: resolve and
    /// draw everything again.
    fn sync_generation(&mut self, x: &mut Option<X>) -> bool {
        let g = apps::desktop_generation();
        let stale = g != self.generation && !self.classes.is_empty();
        self.generation = g;
        if !stale {
            return false;
        }
        let mut changed = false;
        let ids: Vec<String> = self.classes.keys().cloned().collect();
        for id in ids {
            let Some(c) = self.classes.get_mut(&id) else { continue };
            let (name, file) = resolve(&c.class, &c.instance);
            c.file = file;
            if c.name != name {
                c.name = name.clone();
                self.names.insert(id.clone(), name.into());
                changed = true;
            }
            changed |= self.redraw_class(&id, x);
        }
        changed
    }

    fn learn(&mut self, id: String, app: Known, x: &mut Option<X>) -> bool {
        let (name, file, xid) = (app.name.clone(), app.file(), app.xid);
        self.known.insert(id.clone(), app);
        let Some(c) = self.classes.get_mut(&id) else {
            return false;
        };
        c.file = file;
        c.window = xid;
        X::reach(x, xid);
        let renamed = c.name != name;
        if renamed {
            c.name = name.clone();
            self.names.insert(id.clone(), name.into());
        }
        self.redraw_class(&id, x) | renamed
    }

    fn opened(&mut self, class: &str, instance: &str, window: u32, x: &mut Option<X>) -> bool {
        let id = app_id(class, instance);
        let Some(c) = self.classes.get_mut(&id) else {
            return false;
        };
        if c.window == window {
            return false;
        }
        c.window = window;
        // Only icons that come (or could come) from the window change.
        if c.file.is_some() {
            return false;
        }
        self.redraw_class(&id, x)
    }

    fn icon_changed(&mut self, window: u32, x: &mut Option<X>) -> bool {
        let ids: Vec<String> = self
            .classes
            .iter()
            .filter(|(_, c)| c.window == window)
            .map(|(id, _)| id.clone())
            .collect();
        ids.iter().fold(false, |changed, id| self.redraw_class(id, x) | changed)
    }

    fn publish(&self) {
        crate::bus::publish("wsicons", &json!({"names": self.names, "icons": self.icons}));
    }
}

fn out_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .map(|p| p.join("nosbar/wsicons"))
        .unwrap_or_else(|| util::cache_dir().join("wsicons"))
}

fn run(mut wake: UnixStream) {
    let dir = out_dir();
    // Files of the previous run: their keys are gone.
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            if e.path().extension().is_some_and(|x| x == "png") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let mut cache = Cache { dir, ..Default::default() };
    let mut x = if crate::session::is_wayland() { None } else { X::new() };
    let gnome = crate::session::is_gnome();
    loop {
        let (pending, opened, known) = {
            let mut s = shared();
            (std::mem::take(&mut s.pending), std::mem::take(&mut s.opened), std::mem::take(&mut s.known))
        };
        let mut changed = false;
        for (id, app) in known {
            changed |= cache.learn(id, app, &mut x);
        }
        // GNOME Shell watches the desktop files itself.
        if !gnome && (!pending.is_empty() || !opened.is_empty()) {
            changed |= cache.sync_generation(&mut x);
        }
        for w in pending {
            changed |= cache.want(w, &mut x);
        }
        for (class, instance, window) in opened {
            changed |= cache.opened(&class, &instance, window, &mut x);
        }
        // Replies above may have queued events: read them before blocking.
        let mut icons = Vec::new();
        let mut lost = false;
        if let Some(xc) = x.as_mut() {
            loop {
                match xc.conn.poll_for_event() {
                    Ok(Some(Event::PropertyNotify(p))) if p.atom == xc.net_wm_icon => icons.push(p.window),
                    Ok(Some(Event::DestroyNotify(d))) => {
                        xc.watched.remove(&d.window);
                    }
                    Ok(Some(_)) => {}
                    Ok(None) => break,
                    Err(_) => {
                        lost = true;
                        break;
                    }
                }
            }
        }
        if lost || (gnome && x.as_ref().is_some_and(|x| x.watched.is_empty())) {
            // X went away (logout) or has nothing left to read: keep the
            // cache, stop reading X.
            x = None;
        }
        icons.sort_unstable();
        icons.dedup();
        for window in icons {
            changed |= cache.icon_changed(window, &mut x);
        }
        if changed {
            cache.publish();
        }
        let mut fds = vec![libc::pollfd { fd: wake.as_raw_fd(), events: libc::POLLIN, revents: 0 }];
        if let Some(xc) = x.as_ref() {
            fds.push(libc::pollfd { fd: xc.conn.stream().as_raw_fd(), events: libc::POLLIN, revents: 0 });
        }
        // Block until a request or an X event: no timers.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) };
        if ready < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return eprintln!("nosbar: wsicons: poll: {}", std::io::Error::last_os_error());
        }
        let mut buf = [0u8; 64];
        while matches!(wake.read(&mut buf), Ok(n) if n > 0) {}
    }
}

/// Resolve and draw one icon on the caller's thread, without X (review shots).
#[cfg(test)]
pub(crate) fn draw_now(class: &str, instance: &str, size: u32, tint: Option<[u8; 3]>, dir: &Path) -> (String, String) {
    let mut cache = Cache { dir: dir.to_owned(), ..Default::default() };
    let render = Some((size, tint));
    cache.want(Want { class: class.into(), instance: instance.into(), window: 0, render }, &mut None);
    let id = app_id(class, instance);
    let path = cache.icons.get(&key(&id, size, tint)).and_then(Value::as_str).unwrap_or("").to_owned();
    let name = cache.names.get(&id).and_then(Value::as_str).unwrap_or("").to_owned();
    (name, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grey_follows_the_bar_text_color() {
        // Dark theme (#eeeeee text): white stays the text color, black gets
        // 35 % of it, colors become greys in between; alpha is untouched.
        let mut px = vec![255, 255, 255, 255, 0, 0, 0, 128, 255, 0, 0, 255, 10, 200, 30, 0];
        grey(&mut px, [0xee, 0xee, 0xee]);
        assert_eq!(&px[0..4], &[0xee, 0xee, 0xee, 255]);
        assert_eq!(&px[4..8], &[83, 83, 83, 128]);
        assert!(px[8] == px[9] && px[9] == px[10] && px[8] > 83 && px[8] < 0xee);
        assert_eq!(px[15], 0);
        // A green pixel is lighter than a red one (luminance, not average).
        assert!(px[12] > px[8]);
        // Light theme (#1f1f1f text): black is the text color, white a light grey.
        let mut px = vec![0, 0, 0, 255, 255, 255, 255, 255];
        grey(&mut px, [0x1f, 0x1f, 0x1f]);
        assert_eq!(&px[0..4], &[0x1f, 0x1f, 0x1f, 255]);
        assert_eq!(&px[4..8], &[177, 177, 177, 255]);
        // A tinted text color tints the icon.
        let mut px = vec![255, 255, 255, 255];
        grey(&mut px, [200, 150, 100]);
        assert_eq!(&px[..3], &[200, 150, 100]);
    }

    #[test]
    fn net_wm_icon_picks_the_closest_size() {
        let entry = |w: u32, h: u32, argb: u32| {
            let mut v = vec![w, h];
            v.extend(std::iter::repeat_n(argb, (w * h) as usize));
            v
        };
        let mut data = entry(16, 16, 0xff00_0000);
        data.extend(entry(32, 32, 0x80ff_0000));
        data.extend(entry(64, 64, 0xff00_ff00));
        let (w, h, rgba) = pick_icon(&data, 24).unwrap();
        assert_eq!((w, h), (32, 32));
        // ARGB → straight RGBA.
        assert_eq!(&rgba[..4], &[0xff, 0, 0, 0x80]);
        assert_eq!(pick_icon(&data, 48).unwrap().0, 64);
        assert_eq!(pick_icon(&data, 128).unwrap().0, 64);
        assert_eq!(pick_icon(&data, 8).unwrap().0, 16);
        // A truncated entry is ignored, the complete ones before it still count.
        let mut cut = entry(16, 16, 1);
        cut.extend([64, 64, 5, 5]);
        assert_eq!(pick_icon(&cut, 24).unwrap().0, 16);
        assert!(pick_icon(&[], 24).is_none());
        assert!(pick_icon(&[0, 0], 24).is_none());
    }

    #[test]
    fn fit_keeps_aspect_and_centers() {
        // 4×2 opaque red into 8×8: 8×4 in the middle rows.
        let red = [255u8, 0, 0, 255].repeat(8);
        let out = fit(4, 2, red, 8).unwrap();
        assert_eq!(out.len(), 8 * 8 * 4);
        let at = |x: usize, y: usize| &out[(y * 8 + x) * 4..(y * 8 + x) * 4 + 4];
        assert_eq!(at(0, 0)[3], 0);
        assert_eq!(at(0, 2), &[255, 0, 0, 255]);
        assert_eq!(at(7, 5), &[255, 0, 0, 255]);
        assert_eq!(at(7, 7)[3], 0);
        assert!(fit(0, 2, vec![], 8).is_none());
        assert!(fit(2, 2, vec![0; 3], 8).is_none());
    }

    #[test]
    fn keys_and_ids() {
        assert_eq!(app_id("firefox", "Navigator"), "firefox");
        assert_eq!(app_id("", "xeyes"), "xeyes");
        assert_eq!(key("firefox", 24, None), "firefox|24|color");
        assert_eq!(key("firefox", 24, Some([0xee, 0xee, 0xee])), "firefox|24|grey-eeeeee");
    }
}
