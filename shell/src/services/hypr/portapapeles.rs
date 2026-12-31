//! The clipboard with every format, and pasting for the user.
//!
//! Methods: `copiar {texto}` or `{archivo, tipo, quita}`, `pegar` with the
//! same and `terminal`, `abrir {uri}`. Topics: `clip`, only names of private
//! files in `$XDG_RUNTIME_DIR/nosbar-clip`; the history is
//! `services/clipboard`'s.
//!
//! One thread holds a connection of its own (`data-control`), hears of every
//! copy and serves ours. What is in the clipboard also stays in `kept/`: a
//! copy of ours is served from there, and when the app somebody copied from
//! is closed it goes on being there to paste, which Wayland alone doesn't do
//! (the content dies with its app) and GNOME does. A copy that was cleared by
//! an app that is still open stays cleared.
//!
//! Passwords: what is marked as one, or copied from a password manager or a
//! private window, is neither read nor kept, and with the screen locked
//! nothing is. The little window of a browser's extension (Bitwarden's, 1Password's)
//! is not in Hyprland's lists, so what is copied there without a mark is told
//! by what it is: `from_extension`, or a browser's bare text with the looks of
//! a password or of a code (`could_be_secret`). It is a guess: a password that
//! is a plain word, or a phrase, is kept like any text (docs/HYPRLAND.md).

use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{delegate_noop, event_created_child, Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self as device, ZwlrDataControlDeviceV1 as Device},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1 as Manager,
    zwlr_data_control_offer_v1::{self as offer, ZwlrDataControlOfferV1 as Offer},
    zwlr_data_control_source_v1::{self as source, ZwlrDataControlSourceV1 as Source},
};

use super::super::{hyprland, util, wl};
use super::{apps, Reply};

const MAX_TEXT: usize = 8 << 20;
const MAX_HTML: usize = 512 << 10;
const MAX_IMAGE: usize = 64 << 20;
/// An app that stops giving what it offered.
const STALLED: i32 = 10_000;

const TEXT: [&str; 4] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING"];
const URIS: &str = "text/uri-list";
const HTML: &str = "text/html";
const PNG: &str = "image/png";
/// Where Chromium says a copy was made.
const ORIGIN: &str = "chromium/x-source-url";
/// Any other picture is kept as a PNG, which every app can paste. The first
/// ones are read here, the rest by ffmpeg.
const IMAGES: [&str; 11] = [
    "image/jpeg", "image/webp", "image/bmp", "image/x-bmp", "image/x-ms-bmp", "image/tiff", "image/gif", "image/avif", "image/jxl", "image/heic", "image/heif",
];
/// What KeePassXC, Firefox and others put on passwords.
const MARKS: [&str; 2] = ["x-kde-passwordmanagerhint", "application/x-secret"];
/// Ours, on what we serve: not something new to keep.
const OURS: &str = "application/x-nosbar";

/// Lowercase pieces of the classes and titles of who has secrets.
const SECRET_APPS: [&str; 11] =
    ["keepass", "bitwarden", "1password", "protonpass", "proton-pass", "proton.pass", "proton pass", "enpass", "world.secrets", "seahorse", "gcr-prompter"];
const BROWSERS: [&str; 10] = ["zen", "firefox", "librewolf", "waterfox", "floorp", "chrom", "brave", "vivaldi", "opera", "edge"];
const SECRET_TITLES: [&str; 9] =
    ["bitwarden", "1password", "keepass", "proton pass", "private browsing", "navegación privada", "inprivate", "incognito", "incógnito"];
const TERMINALS: [&str; 11] =
    ["kitty", "alacritty", "ghostty", "wezterm", "ptyxis", "console", "terminal", "konsole", "xterm", "tilix", "terminator"];

pub fn init() {
    let (tx, rx) = channel();
    if ORDERS.set(Mutex::new(tx)).is_err() {
        return;
    }
    if let Err(e) = WAKE.init() {
        return eprintln!("nosbar: clipboard: {e}");
    }
    super::serve("copiar", |a| set(content(a)?).map(|()| Value::Null));
    super::serve("pegar", paste);
    super::serve("abrir", |a| apps::open_uri(a["uri"].as_str().ok_or("abrir: uri")?));
    let _ = std::thread::Builder::new().name("hypr clip".into()).spawn(move || loop {
        if let Err(e) = run(&rx) {
            eprintln!("nosbar: clipboard: {e}");
        }
        std::thread::sleep(Duration::from_secs(2));
    });
}

// ---------------------------------------------------------------- content

/// Something for the clipboard: each part with the types it answers to.
type Parts = Vec<(Vec<String>, Vec<u8>)>;

fn text_parts(text: &str) -> Parts {
    vec![(TEXT.iter().map(|t| (*t).to_owned()).collect(), text.as_bytes().to_vec())]
}

fn typed(kind: Option<&str>, bytes: Vec<u8>) -> Parts {
    let types = match kind {
        None => TEXT.iter().map(|t| (*t).to_owned()).collect(),
        Some(t) if t.starts_with("text/plain") => TEXT.iter().map(|t| (*t).to_owned()).collect(),
        Some(t) => vec![t.to_owned()],
    };
    vec![(types, bytes)]
}

/// What `copiar` and `pegar` bring.
fn content(a: &Value) -> Result<Parts, String> {
    let kind = a["tipo"].as_str();
    if let Some(file) = a["archivo"].as_str() {
        let bytes = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
        if a["quita"] == true {
            let _ = std::fs::remove_file(file);
        }
        return Ok(typed(kind, bytes));
    }
    Ok(typed(kind, a["texto"].as_str().unwrap_or_default().as_bytes().to_vec()))
}

pub(super) fn copy_text(text: &str) -> Reply {
    set(text_parts(text)).map(|()| Value::Null)
}

// ---------------------------------------------------------------- files

fn dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(util::cache_dir, PathBuf::from).join("nosbar-clip")
}

fn private(dir: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

fn create(path: &Path) -> std::io::Result<File> {
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

fn fresh() -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    dir().join(format!("t-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)))
}

/// What the clipboard has now, to go on having it. `kept/what.json`: the
/// session it is of and the types of each file.
struct Kept;

impl Kept {
    fn dir() -> PathBuf {
        dir().join("kept")
    }

    fn session() -> String {
        std::env::var("HYPRLAND_INSTANCE_SIGNATURE").unwrap_or_default()
    }

    fn forget() {
        let _ = std::fs::remove_dir_all(Self::dir());
    }

    /// In place of what there was. Who is still reading the old one has it
    /// open, and reads it whole.
    fn put(parts: &[(Vec<String>, &Path)]) -> std::io::Result<()> {
        Self::forget();
        let to = Self::dir();
        private(&to)?;
        let mut what = Vec::new();
        for (i, (types, from)) in parts.iter().enumerate() {
            let file = to.join(i.to_string());
            // The same bytes, with another name.
            if std::fs::hard_link(from, &file).is_err() {
                std::fs::copy(from, &file)?;
            }
            what.push(json!(types));
        }
        create(&to.join("what.json"))?.write_all(json!({"session": Self::session(), "parts": what}).to_string().as_bytes())
    }

    /// Its types, each with its file. None: nothing, or of another session.
    fn get() -> Option<Vec<(Vec<String>, PathBuf)>> {
        let to = Self::dir();
        let what: Value = serde_json::from_slice(&std::fs::read(to.join("what.json")).ok()?).ok()?;
        if what["session"].as_str() != Some(&Self::session()) {
            Self::forget();
            return None;
        }
        let parts = what["parts"].as_array()?;
        let types = |v: &Value| v.as_array().into_iter().flatten().filter_map(|t| t.as_str().map(str::to_owned)).collect();
        Some(parts.iter().enumerate().map(|(i, v)| (types(v), to.join(i.to_string()))).collect()).filter(|p: &Vec<_>| !p.is_empty())
    }
}

/// The session ends: what was copied in it ends too.
pub fn forget() {
    drop_kept();
}

// ---------------------------------------------------------------- secrets

fn has_any(text: &str, pieces: &[&str]) -> bool {
    let text = text.to_lowercase();
    pieces.iter().any(|p| text.contains(p))
}

/// Not to be read: marked as a password, or of who has them.
fn secret(types: &[String], from: Option<&apps::Window>) -> bool {
    if types.iter().any(|t| MARKS.contains(&t.to_ascii_lowercase().as_str())) {
        return true;
    }
    let Some(w) = from else { return false };
    has_any(&w.class, &SECRET_APPS) || (has_any(&w.class, &BROWSERS) && has_any(&w.title, &SECRET_TITLES))
}

/// What is copied in a page comes with its HTML too; what comes bare is of a
/// field, of a button that copies or of an extension.
fn bare(types: &[String], from: Option<&apps::Window>) -> bool {
    from.is_some_and(|w| has_any(&w.class, &BROWSERS)) && !types.iter().any(|t| t.eq_ignore_ascii_case(HTML))
}

/// The page it was copied in is one of an extension.
fn from_extension(origin: &str) -> bool {
    let origin = origin.trim_start_matches('\0').trim_start();
    origin.split_once("://").is_some_and(|(scheme, _)| scheme.ends_with("-extension"))
}

/// A made up password (one word of 8 or more with three of: small letters,
/// capitals, digits, signs), or a code of 6 to 8 digits.
fn could_be_secret(text: &str) -> bool {
    let t = text.trim();
    let n = t.chars().count();
    if t.chars().any(char::is_whitespace) || n > 128 {
        return false;
    }
    if t.bytes().all(|b| b.is_ascii_digit()) {
        return (6..=8).contains(&n);
    }
    // Addresses, mails and paths have a bit of everything.
    let known = t.contains("://") || t.starts_with(['/', '~']) || t.starts_with("www.") || t.split_once('@').is_some_and(|(a, b)| !a.is_empty() && !b.contains('@') && b.contains('.') && b.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '-')));
    let has = |f: fn(char) -> bool| usize::from(t.chars().any(f));
    let kinds = has(char::is_lowercase) + has(char::is_uppercase) + has(|c| c.is_ascii_digit()) + has(|c| !c.is_alphanumeric());
    n >= 8 && !known && kinds >= 3
}

fn terminal(class: &str) -> bool {
    has_any(class, &TERMINALS) || class.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| matches!(w, "foot" | "footclient"))
}

// ---------------------------------------------------------------- the thread

struct Order {
    parts: Parts,
    done: Sender<Result<(), String>>,
}

static ORDERS: OnceLock<Mutex<Sender<Order>>> = OnceLock::new();
static WAKE: wl::Wake = wl::Wake::new();
/// The copy being read: a newer one ends it.
static COPY: AtomicU64 = AtomicU64::new(0);
/// Held to change what is kept, and to tell of it.
static KEEPING: Mutex<()> = Mutex::new(());

/// Nothing is kept from here on; what is being read doesn't count either.
fn drop_kept() {
    let _one = KEEPING.lock().unwrap_or_else(|e| e.into_inner());
    COPY.fetch_add(1, Ordering::Relaxed);
    Kept::forget();
}

/// Put `parts` in the clipboard. When it returns, Hyprland has them.
fn set(parts: Parts) -> Result<(), String> {
    if super::sesion::locked() {
        return Ok(());
    }
    let (tx, rx) = channel();
    let orders = ORDERS.get().ok_or("clipboard: not started")?;
    orders.lock().unwrap_or_else(|e| e.into_inner()).send(Order { parts, done: tx }).map_err(|e| e.to_string())?;
    WAKE.signal();
    rx.recv_timeout(Duration::from_secs(2)).map_err(|_| "clipboard: no answer from the compositor".to_string())?
}

#[derive(Default)]
struct State {
    manager: Option<Manager>,
    seat: Option<wl_seat::WlSeat>,
    device: Option<Device>,
    offers: HashMap<wayland_client::backend::ObjectId, Vec<String>>,
    /// The one of ours the clipboard has now.
    source: Option<Source>,
    /// What came with the last `selection`: a copy, or nothing.
    came: Option<Option<(Offer, Vec<String>)>>,
    /// The window it was copied in.
    from: Option<apps::Window>,
    finished: bool,
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(s: &mut Self, r: &wl_registry::WlRegistry, e: wl_registry::Event, _: &(), _: &Connection, q: &QueueHandle<Self>) {
        if let wl_registry::Event::Global { name, interface, .. } = e {
            match interface.as_str() {
                "wl_seat" if s.seat.is_none() => s.seat = Some(r.bind(name, 1, q, ())),
                // The first version doesn't tell of the primary selection.
                "zwlr_data_control_manager_v1" => s.manager = Some(r.bind(name, 1, q, ())),
                _ => {}
            }
        }
    }
}
impl Dispatch<Device, ()> for State {
    event_created_child!(State, Device, [device::EVT_DATA_OFFER_OPCODE => (Offer, ())]);
    fn event(s: &mut Self, _: &Device, e: device::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match e {
            device::Event::DataOffer { id } => {
                s.offers.insert(id.id(), Vec::new());
            }
            device::Event::Selection { id } => {
                if let Some(Some((old, _))) = s.came.take() {
                    old.destroy();
                }
                s.came = Some(id.map(|o| {
                    let types = s.offers.remove(&o.id()).unwrap_or_default();
                    (o, types)
                }));
            }
            device::Event::Finished => s.finished = true,
            _ => {}
        }
    }
}
impl Dispatch<Offer, ()> for State {
    fn event(s: &mut Self, o: &Offer, e: offer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let offer::Event::Offer { mime_type } = e {
            s.offers.entry(o.id()).or_default().push(mime_type);
        }
    }
}
impl Dispatch<Source, ()> for State {
    fn event(s: &mut Self, src: &Source, e: source::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match e {
            source::Event::Send { mime_type, fd } => give(&mime_type, fd),
            source::Event::Cancelled => {
                src.destroy();
                if s.source.as_ref() == Some(src) {
                    s.source = None;
                }
            }
            _ => {}
        }
    }
}
delegate_noop!(State: ignore Manager);
delegate_noop!(State: ignore wl_seat::WlSeat);

/// Write what is kept to who pastes, who may take their time.
fn give(kind: &str, to: OwnedFd) {
    let Some(file) = Kept::get().and_then(|parts| parts.into_iter().find(|(types, _)| types.iter().any(|t| t == kind)).map(|(_, f)| f)) else { return };
    let Ok(mut from) = File::open(file) else { return };
    std::thread::spawn(move || {
        // Who doesn't want it all closes its end; that is no error.
        let _ = std::io::copy(&mut from, &mut File::from(to));
    });
}

impl State {
    /// Serve what is kept from now on.
    fn serve(&mut self, q: &QueueHandle<Self>) -> Result<(), String> {
        let parts = Kept::get().ok_or("nothing to serve")?;
        let (manager, device) = (self.manager.as_ref().ok_or("no data control")?, self.device.as_ref().ok_or("no data control")?);
        let source = manager.create_data_source(q, ());
        for t in parts.iter().flat_map(|(types, _)| types) {
            source.offer(t.clone());
        }
        source.offer(OURS.into());
        device.set_selection(Some(&source));
        // The one before gets its `cancelled`.
        self.source = Some(source);
        Ok(())
    }

    fn put(&mut self, parts: &Parts, q: &QueueHandle<Self>) -> Result<(), String> {
        let _one = KEEPING.lock().unwrap_or_else(|e| e.into_inner());
        COPY.fetch_add(1, Ordering::Relaxed);
        let write = || -> std::io::Result<Vec<(Vec<String>, PathBuf)>> {
            private(&dir())?;
            parts
                .iter()
                .map(|(types, bytes)| {
                    let file = fresh();
                    create(&file)?.write_all(bytes)?;
                    Ok((types.clone(), file))
                })
                .collect()
        };
        let files = write().map_err(|e| format!("clipboard: {e}"))?;
        let kept = Kept::put(&files.iter().map(|(t, f)| (t.clone(), f.as_path())).collect::<Vec<_>>());
        files.iter().for_each(|(_, f)| drop(std::fs::remove_file(f)));
        kept.map_err(|e| format!("clipboard: {e}"))?;
        self.from = None;
        self.serve(q)
    }

    /// Something was copied, or the clipboard is empty.
    fn look(&mut self, came: Option<(Offer, Vec<String>)>, first: bool, q: &QueueHandle<Self>) {
        let Some((offer, types)) = came else {
            return self.emptied(first, q);
        };
        if types.iter().any(|t| t == OURS) || super::sesion::locked() {
            return offer.destroy();
        }
        // Who copied is who has the focus, or had it a moment ago.
        self.from = apps::active();
        if types.is_empty() || secret(&types, self.from.as_ref()) {
            drop_kept();
            return offer.destroy();
        }
        let n = COPY.fetch_add(1, Ordering::Relaxed) + 1;
        let mut read = Vec::new();
        for (part, kind, max) in wanted(&types) {
            match std::io::pipe() {
                Ok((from, to)) => {
                    offer.receive(kind.clone(), to.as_fd());
                    read.push(Part { part, kind, max, from: File::from(OwnedFd::from(from)), bytes: Vec::new(), done: false });
                }
                Err(e) => eprintln!("nosbar: clipboard: {e}"),
            }
        }
        offer.destroy();
        let at = chrono::Local::now().timestamp();
        let bare = bare(&types, self.from.as_ref());
        std::thread::spawn(move || {
            if let Err(e) = keep(read, n, at, first, bare) {
                eprintln!("nosbar: clipboard: {e}");
            }
        });
    }

    /// Nothing in the clipboard: its app was closed, or cleared it.
    fn emptied(&mut self, first: bool, q: &QueueHandle<Self>) {
        COPY.fetch_add(1, Ordering::Relaxed);
        let from = self.from.take();
        let there = from.is_some_and(|w| apps::windows().iter().any(|o| o.address == w.address));
        if there {
            // It is open: it wanted it empty, as password managers do some
            // time after a copy. The history hears of an empty text.
            drop_kept();
            let file = fresh();
            if private(&dir()).and_then(|()| create(&file)).is_ok() {
                super::publish("clip", json!({"texto": file, "hora": chrono::Local::now().timestamp(), "memoria": false}));
            }
            return;
        }
        let Some(parts) = Kept::get() else { return };
        if let Err(e) = self.serve(q) {
            return eprintln!("nosbar: clipboard: {e}");
        }
        if first {
            // The bar started again, and with it the history.
            let _ = tell(&parts, chrono::Local::now().timestamp());
        }
    }
}

/// The parts of a copy that are worth reading, with the most of each.
fn wanted(types: &[String]) -> Vec<(&'static str, String, usize)> {
    let first = |list: &[&str]| list.iter().find_map(|w| types.iter().find(|t| t.eq_ignore_ascii_case(w))).cloned();
    let mut out = Vec::new();
    if let Some(t) = first(&[URIS]) {
        out.push(("uris", t, MAX_HTML));
    }
    if let Some(t) = first(&TEXT) {
        out.push(("texto", t, MAX_TEXT));
    } else if let Some(t) = first(&[PNG]).or_else(|| first(&IMAGES)) {
        out.push(("imagen", t, MAX_IMAGE));
    }
    if let Some(t) = first(&[HTML]) {
        out.push(("html", t, MAX_HTML));
    }
    if let Some(t) = first(&[ORIGIN]) {
        out.push(("origen", t, 64 << 10));
    }
    out
}

struct Part {
    part: &'static str,
    kind: String,
    max: usize,
    from: File,
    bytes: Vec<u8>,
    done: bool,
}

/// Read them all at once: which one an app writes first is its business.
fn read(parts: &mut [Part], n: u64) -> Result<bool, String> {
    let mut chunk = vec![0; 64 << 10];
    loop {
        let mut fds: Vec<libc::pollfd> =
            parts.iter().map(|p| libc::pollfd { fd: if p.done { -1 } else { p.from.as_raw_fd() }, events: libc::POLLIN, revents: 0 }).collect();
        if parts.iter().all(|p| p.done) {
            return Ok(true);
        }
        // SAFETY: valid descriptors, or -1, which poll skips.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, STALLED) };
        if COPY.load(Ordering::Relaxed) != n {
            return Ok(false);
        }
        if ready == 0 {
            return Err("an app stopped giving what it copied".into());
        }
        for (p, fd) in parts.iter_mut().zip(&fds) {
            if fd.revents == 0 {
                continue;
            }
            match p.from.read(&mut chunk) {
                Ok(0) => p.done = true,
                Ok(n) if p.bytes.len() + n <= p.max => p.bytes.extend_from_slice(&chunk[..n]),
                Ok(_) => {
                    // Too much of it: as if it was not there.
                    p.bytes = Vec::new();
                    p.done = true;
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e.to_string()),
            }
        }
    }
}

/// Read a copy, keep it and tell the history. `bare`: it may be a password of
/// an extension.
fn keep(mut parts: Vec<Part>, n: u64, at: i64, memory: bool, bare: bool) -> Result<(), String> {
    if !read(&mut parts, n)? {
        return Ok(());
    }
    let said = |part: &str| parts.iter().find(|p| p.part == part).map(|p| String::from_utf8_lossy(&p.bytes));
    if said("origen").is_some_and(|o| from_extension(&o)) || (bare && said("texto").is_some_and(|t| could_be_secret(&t))) {
        // Who copied it goes on giving it: it can be pasted all the same.
        if COPY.load(Ordering::Relaxed) == n {
            drop_kept();
        }
        return Ok(());
    }
    parts.retain(|p| p.part != "origen");
    private(&dir()).map_err(|e| e.to_string())?;
    let mut files: Vec<(&'static str, Vec<String>, PathBuf)> = Vec::new();
    for p in parts.iter().filter(|p| !p.bytes.is_empty() || p.part == "texto") {
        let file = fresh();
        create(&file).and_then(|mut f| f.write_all(&p.bytes)).map_err(|e| e.to_string())?;
        let (file, types) = match p.part {
            "imagen" if p.kind != PNG => match png(&file) {
                Some(png) => (png, vec![PNG.to_owned()]),
                None => continue,
            },
            "texto" => (file, TEXT.iter().map(|t| (*t).to_owned()).collect()),
            _ => (file, vec![p.kind.clone()]),
        };
        files.push((p.part, types, file));
    }
    // One at a time, and only the last.
    let _one = KEEPING.lock().unwrap_or_else(|e| e.into_inner());
    if COPY.load(Ordering::Relaxed) != n || files.is_empty() || super::sesion::locked() {
        files.iter().for_each(|(.., f)| drop(std::fs::remove_file(f)));
        return Ok(());
    }
    if let Err(e) = Kept::put(&files.iter().map(|(_, t, f)| (t.clone(), f.as_path())).collect::<Vec<_>>()) {
        eprintln!("nosbar: clipboard: {e}");
    }
    let mut out: Map<String, Value> = files.iter().map(|(part, _, f)| ((*part).to_owned(), json!(f))).collect();
    out.insert("hora".into(), at.into());
    out.insert("memoria".into(), memory.into());
    super::publish("clip", Value::Object(out));
    Ok(())
}

/// What is kept, for the history of a bar that just started.
fn tell(parts: &[(Vec<String>, PathBuf)], at: i64) -> std::io::Result<()> {
    let mut out = Map::new();
    for (types, file) in parts {
        let part = match types.first().map(String::as_str) {
            Some(URIS) => "uris",
            Some(HTML) => "html",
            Some(PNG) => "imagen",
            _ => "texto",
        };
        let copy = fresh();
        std::fs::copy(file, &copy)?;
        out.insert(part.into(), json!(copy));
    }
    out.insert("hora".into(), at.into());
    out.insert("memoria".into(), true.into());
    super::publish("clip", Value::Object(out));
    Ok(())
}

/// `file` as a PNG, in its place.
fn png(file: &Path) -> Option<PathBuf> {
    let to = fresh();
    let ours = || -> Option<()> {
        let img = image::ImageReader::open(file).ok()?.with_guessed_format().ok()?.decode().ok()?;
        img.write_to(&mut std::io::BufWriter::new(create(&to).ok()?), image::ImageFormat::Png).ok()
    };
    let theirs = || -> Option<()> {
        let _ = std::fs::remove_file(&to);
        drop(create(&to).ok()?);
        let mut cmd = util::command("ffmpeg");
        cmd.args(["-v", "error", "-nostdin", "-y", "-i"]).arg(file).args(["-frames:v", "1", "-c:v", "png", "-f", "image2pipe"]).arg(&to);
        cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        cmd.status().ok()?.success().then_some(())
    };
    let done = ours().or_else(theirs);
    let _ = std::fs::remove_file(file);
    if done.is_none() {
        let _ = std::fs::remove_file(&to);
    }
    done.map(|()| to)
}

fn run(orders: &Receiver<Order>) -> Result<(), Box<dyn std::error::Error>> {
    let conn = Connection::connect_to_env()?;
    let mut queue = conn.new_event_queue();
    let (q, mut s) = (queue.handle(), State::default());
    conn.display().get_registry(&q, ());
    queue.roundtrip(&mut s)?;
    let (manager, seat) = (s.manager.clone().ok_or("no data control")?, s.seat.clone().ok_or("no seat")?);
    s.device = Some(manager.get_data_device(&seat, &q, ()));
    let mut first = true;
    loop {
        queue.dispatch_pending(&mut s)?;
        if let Some(came) = s.came.take() {
            s.look(came, std::mem::take(&mut first), &q);
        }
        while let Ok(o) = orders.try_recv() {
            let r = s.put(&o.parts, &q);
            // Hyprland has told whoever has the focus before it answers this.
            if r.is_ok() {
                queue.roundtrip(&mut s)?;
            }
            let _ = o.done.send(r);
        }
        if s.finished {
            return Err("the compositor ended it".into());
        }
        WAKE.wait(&queue, -1)?;
    }
}

// ---------------------------------------------------------------- pasting

/// In the window that has the focus, or had it before our popup. With a
/// `texto` or an `archivo` they are copied first; `terminal` is what is
/// pasted instead if that window is a terminal.
fn paste(a: &Value) -> Reply {
    let to = apps::active();
    let in_terminal = to.as_ref().is_some_and(|w| terminal(&w.class));
    let mut picture = a["tipo"].as_str().is_some_and(|t| t.starts_with("image/"));
    if let Some(text) = a["terminal"].as_str().filter(|_| in_terminal) {
        set(text_parts(text))?;
        picture = false;
    } else if a["texto"].is_string() || a["archivo"].is_string() {
        set(content(a)?)?;
    }
    let Some(w) = to else { return Ok(Value::Null) };
    if !apps::popups_closed() {
        return Ok(Value::Null);
    }
    // Under Xwayland the copy goes through one more program.
    std::thread::sleep(Duration::from_millis(if w.xwayland { 60 } else { 15 }));
    if super::sesion::locked() || apps::active().is_none_or(|now| now.address != w.address) {
        return Ok(Value::Null);
    }
    // The programs of a terminal that take pictures do it with Ctrl+V.
    let mods = if in_terminal && !picture { "CTRL SHIFT" } else { "CTRL" };
    press(mods, &w)
}

/// `mods`+V in `w`. By its place where the layout in use has no `v`.
fn press(mods: &str, w: &apps::Window) -> Reply {
    let to = hyprland::lua_string(&format!("address:{}", w.address));
    let with = |key: &str| hyprland::command(&format!("dispatch hl.dsp.send_shortcut({{ mods = \"{mods}\", key = \"{key}\", window = {to} }})"));
    with("v").or_else(|_| with("code:55")).map(|()| Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn types(list: &[&str]) -> Vec<String> {
        list.iter().map(|t| (*t).to_owned()).collect()
    }

    fn window(class: &str, title: &str) -> apps::Window {
        apps::Window { class: class.into(), title: title.into(), ..Default::default() }
    }

    #[test]
    fn what_is_read_of_a_copy() {
        let parts = |list: &[&str]| wanted(&types(list)).into_iter().map(|(p, t, _)| (p, t)).collect::<Vec<_>>();
        assert_eq!(parts(&["text/html", "STRING", "text/plain;charset=UTF-8"]), [("texto", "text/plain;charset=UTF-8".into()), ("html", "text/html".into())]);
        // A picture only when there is no text of it.
        assert_eq!(parts(&["image/bmp", "image/png", "text/html"]), [("imagen", "image/png".into()), ("html", "text/html".into())]);
        assert_eq!(parts(&["image/tiff", "image/webp"]), [("imagen", "image/webp".into())]);
        assert_eq!(parts(&["x-special/gnome-copied-files", "text/uri-list", "text/plain"])[0].0, "uris");
        assert!(parts(&["application/octet-stream"]).is_empty());
    }

    #[test]
    fn secrets_are_left_alone() {
        let plain = types(&["text/plain"]);
        assert!(secret(&types(&["text/plain", "x-kde-passwordManagerHint"]), None));
        assert!(secret(&plain, Some(&window("org.keepassxc.KeePassXC", "db"))));
        assert!(secret(&plain, Some(&window("zen", "Page — Zen Browser Private Browsing"))));
        assert!(!secret(&plain, Some(&window("zen", "Page — Zen Browser"))));
        // The title counts in a browser only: a file called that is a file.
        assert!(!secret(&plain, Some(&window("kitty", "nvim incognito.md"))));
        assert!(!secret(&plain, None));
    }

    #[test]
    fn what_an_extension_copies_is_guessed() {
        let zen = window("zen", "Page — Zen Browser");
        assert!(bare(&types(&["text/plain", "UTF8_STRING"]), Some(&zen)));
        assert!(!bare(&types(&["text/html", "text/plain"]), Some(&zen)) && !bare(&types(&["text/plain"]), Some(&window("kitty", "~"))));
        assert!(from_extension("chrome-extension://nngceckbapebfimnlniiiahkandclblb/popup/index.html"));
        assert!(!from_extension("https://example.org/a-extension://x"));
        for t in ["kX9#vQ2!mZ", "Tr0ub4dor&3", "aB3dE5fG7h", "123456", "00417299"] {
            assert!(could_be_secret(t), "{t}");
        }
        for t in ["hola", "correct-horse-battery", "https://a.org/Ab1?x=2", "Ada.Byron9@example.com", "/usr/lib/X11", "Una frase, con 2 Cosas", "2026", "5555550123", "f3a9c1d"] {
            assert!(!could_be_secret(t), "{t}");
        }
    }

    #[test]
    fn terminals_paste_another_way() {
        for t in ["kitty", "org.gnome.Ptyxis", "com.mitchellh.ghostty", "foot", "footclient", "org.gnome.Console"] {
            assert!(terminal(t), "{t}");
        }
        for t in ["firefox", "football", "org.gnome.TextEditor"] {
            assert!(!terminal(t), "{t}");
        }
    }

    #[test]
    fn a_text_answers_to_every_name_it_has() {
        let p = content(&json!({"texto": "ñ"})).unwrap();
        assert_eq!((p[0].0.len(), p[0].1.as_slice()), (4, "ñ".as_bytes()));
        assert_eq!(content(&json!({"texto": "file:///a\r\n", "tipo": "text/uri-list"})).unwrap()[0].0, ["text/uri-list"]);
    }
}
