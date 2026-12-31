//! Clipboard history. XFixes reports every new CLIPBOARD owner; the content
//! is then fetched with the regular X selection protocol (INCR included,
//! for large images). Restoring an entry hands it to `xclip`, which keeps
//! serving the selection after it is copied. On GNOME the helper extension
//! does both (`gnome`) and on Hyprland `services/hypr/portapapeles.rs`, with
//! the same messages; on the other Wayland compositors, `wayland`.
//!
//! History lives in memory only, its images in XDG_RUNTIME_DIR. Pinned
//! entries are saved to ~/.cache/bar-daemon. Selections flagged by password
//! managers (`x-kde-passwordManagerHint`) are never recorded.

pub mod content;
pub mod detail;
mod gnome;
mod wayland;

use super::util;
use crate::settings::tr;
use content::{Kind, Sum};
use serde_json::{json, Value};
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, Property, Window, WindowClass,
};
use x11rb::protocol::Event;
use x11rb::{COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT, CURRENT_TIME, NONE};

const MAX_ITEMS: usize = 500;
/// What the old popups list.
const MAX_SHOWN: usize = 30;
/// One copy through X11 or data-control.
const MAX_BYTES: usize = 16 << 20;
/// All of them together, images on one side and the rest on the other.
const MAX_IMAGES: u64 = 200 << 20;
const MAX_TEXTS: u64 = 32 << 20;
const PREVIEW_CHARS: usize = 140;
/// Side of a row's thumbnail and the most the preview needs, in pixels.
const THUMB: u32 = 96;
const VIEW: (u32, u32) = (1280, 800);

#[derive(Clone)]
struct Item {
    id: u64,
    kind: Kind,
    /// The text, the `text/uri-list` or the path of the PNG.
    data: String,
    /// The link's own text.
    title: Option<String>,
    /// What the user called it.
    name: Option<String>,
    /// Bytes of the content: of the files themselves when it is a list.
    bytes: u64,
    size: Option<(u32, u32)>,
    /// Unix time of the copy; 0 = pinned before the date was saved.
    at: i64,
    pinned: bool,
    sum: Sum,
}

impl Item {
    fn is_image(&self) -> bool {
        self.kind == Kind::Image
    }

    /// It has every word, in any order.
    fn matches(&self, words: &[&str]) -> bool {
        // Enough of a long text to find it by, without going through megabytes per key.
        const SEARCHED: usize = 64 << 10;
        let head = |t: &str| t[..t.floor_char_boundary(SEARCHED)].to_owned();
        let mut hay: Vec<String> = self.name.iter().chain(&self.title).cloned().collect();
        match self.kind {
            Kind::Image => hay.push(tr("Imagen", "Image").into()),
            Kind::Files => hay.extend(self.files()),
            Kind::Link => hay.extend([head(&self.data), content::readable_url(&self.data)]),
            _ => hay.push(head(&self.data)),
        }
        let hay = fold(&hay.join("\n"));
        words.iter().all(|w| hay.contains(w))
    }

    fn files(&self) -> Vec<String> {
        content::files(&self.data).unwrap_or_default()
    }

    fn mime(&self) -> &'static str {
        match self.kind {
            Kind::Image => "image/png",
            Kind::Files => "text/uri-list",
            _ => "text/plain",
        }
    }
}

/// Lowercase without accents: what a search compares.
fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            c => c,
        })
        .collect()
}

/// Quick filter, next to the search text.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Filter {
    #[default]
    All,
    Text,
    Images,
    Pinned,
}

impl Filter {
    const ALL: [(Filter, &'static str); 4] = [
        (Filter::All, "all"),
        (Filter::Text, "text"),
        (Filter::Images, "images"),
        (Filter::Pinned, "pinned"),
    ];
    fn parse(name: &str) -> Option<Self> {
        Self::ALL.iter().find(|(_, n)| *n == name).map(|(f, _)| *f)
    }
    fn name(self) -> &'static str {
        Self::ALL.iter().find(|(f, _)| *f == self).map_or("all", |(_, n)| n)
    }
    fn keeps(self, item: &Item) -> bool {
        match self {
            Filter::All => true,
            Filter::Text => !item.is_image(),
            Filter::Images => item.is_image(),
            Filter::Pinned => item.pinned,
        }
    }
}

#[derive(Default)]
struct History {
    items: Vec<Item>, // newest first
    next_id: u64,
    query: String,
    filter: Filter,
    shown: Vec<u64>,
}

static HISTORY: Mutex<Option<History>> = Mutex::new(None);

/// Never read or write files inside: the UI's commands wait for the lock.
fn with<R>(f: impl FnOnce(&mut History) -> R) -> R {
    let mut guard = HISTORY.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(|| History { next_id: 1, items: load_pins(), ..Default::default() }.numbered()))
}

/// What was copied last, if it is text.
pub fn newest_text() -> Option<String> {
    with(|h| h.items.first().filter(|i| !matches!(i.kind, Kind::Image | Kind::Files)).map(|i| i.data.clone()))
}

fn find(id: u64) -> Option<Item> {
    with(|h| h.items.iter().find(|i| i.id == id).cloned())
}

// ------------------------------------------------------------ files

/// Where the images live: gone with the session, like the rest of the history.
fn live_dir() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(d) => PathBuf::from(d).join("nosbar-clip"),
        None => pinned_dir(),
    }
}

fn pinned_dir() -> PathBuf {
    util::cache_dir().join("clipboard")
}

fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

/// Write a whole file only this user can read.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?.write_all(bytes)?;
    std::fs::rename(&tmp, path)
}

/// The small copies next to an image, for its row and for the preview.
fn thumb_of(image: &Path) -> PathBuf {
    image.with_extension("t.png")
}
fn view_of(image: &Path) -> PathBuf {
    image.with_extension("v.png")
}

fn remove_files(items: &[Item]) {
    for i in items.iter().filter(|i| i.is_image()) {
        let p = Path::new(&i.data);
        for f in [p.to_owned(), thumb_of(p), view_of(p)] {
            let _ = std::fs::remove_file(f);
        }
    }
}

/// Take an image and its copies to `dir`; its new path.
fn move_image(image: &str, dir: &Path) -> std::io::Result<String> {
    let from = Path::new(image);
    let to = dir.join(from.file_name().unwrap_or_default());
    if from == to {
        return Ok(image.into());
    }
    private_dir(dir)?;
    std::fs::copy(from, &to)?;
    for of in [thumb_of, view_of] {
        let _ = std::fs::copy(of(from), of(&to));
    }
    Ok(to.to_string_lossy().into_owned())
}

/// Leftovers of a previous run: nothing in memory names them any more.
fn sweep() {
    let dir = live_dir();
    if dir == pinned_dir() {
        return;
    }
    if !crate::session::is_hyprland() {
        // Of a session of Hyprland that didn't end well.
        let _ = std::fs::remove_dir_all(dir.join("kept"));
    }
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        // The extension may be writing a `t-…` right now.
        if !f.file_name().to_string_lossy().starts_with("t-") {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

// ------------------------------------------------------------ pins

/// Texts only, as every version of the bar has written them.
fn pins_file() -> PathBuf {
    util::cache_dir().join("clipboard-pins.json")
}
/// All of them, with their date, title and images.
fn all_pins_file() -> PathBuf {
    util::cache_dir().join("clipboard-pins-all.json")
}

fn load_pins() -> Vec<Item> {
    let read = |p: PathBuf| std::fs::read(p).unwrap_or_default();
    let all: Vec<Value> = serde_json::from_slice(&read(all_pins_file())).unwrap_or_default();
    let texts: Vec<String> = serde_json::from_slice(&read(pins_file())).unwrap_or_default();
    pins_from(&all, &texts)
}

fn pins_from(all: &[Value], texts: &[String]) -> Vec<Item> {
    let mut out: Vec<Item> = all.iter().filter_map(pin_from).collect();
    for t in texts {
        let item = text_item(t, None, 0);
        if !out.iter().any(|i| i.sum == item.sum) {
            out.push(item);
        }
    }
    out.iter_mut().for_each(|i| i.pinned = true);
    out
}

fn pin_from(v: &Value) -> Option<Item> {
    let (data, at) = (v["data"].as_str()?, v["at"].as_i64().unwrap_or(0));
    let item = match v["type"].as_str()? {
        "image" => {
            let (w, h) = image::image_dimensions(data).ok()?;
            Some(Item {
                id: 0,
                kind: Kind::Image,
                data: data.into(),
                title: None,
                name: None,
                bytes: std::fs::metadata(data).ok()?.len(),
                size: Some((w, h)),
                at,
                pinned: true,
                sum: content::sha256(std::fs::File::open(data).ok()?).ok()?,
            })
        }
        "files" => files_item(data, at),
        _ => Some(text_item(data, v["title"].as_str().map(String::from), at)),
    };
    item.map(|i| Item { name: v["name"].as_str().map(String::from), ..i })
}

fn save_pins() {
    // One at a time, so the last one written is the last state.
    static SAVING: Mutex<()> = Mutex::new(());
    let _one = SAVING.lock().unwrap_or_else(|e| e.into_inner());
    let pins: Vec<Item> = with(|h| h.items.iter().filter(|i| i.pinned).cloned().collect());
    let texts: Vec<&str> = pins.iter().filter(|i| text_like(i.kind)).map(|i| i.data.as_str()).collect();
    let all: Vec<Value> =
        pins.iter()
            .map(|i| json!({"type": i.kind.name(), "data": i.data, "title": i.title, "name": i.name, "at": i.at}))
            .collect();
    let _ = std::fs::create_dir_all(util::cache_dir());
    for (path, v) in [(pins_file(), json!(texts)), (all_pins_file(), json!(all))] {
        if let Err(e) = write_private(&path, v.to_string().as_bytes()) {
            eprintln!("nosbar: clipboard: {}: {e}", path.display());
        }
    }
}

fn text_like(kind: Kind) -> bool {
    !matches!(kind, Kind::Image | Kind::Files)
}

// ------------------------------------------------------------ items

fn now() -> i64 {
    chrono::Local::now().timestamp()
}

fn text_item(text: &str, title: Option<String>, at: i64) -> Item {
    Item {
        id: 0,
        kind: Kind::of_text(text),
        data: text.to_string(),
        title,
        name: None,
        bytes: text.len() as u64,
        size: None,
        at,
        pinned: false,
        sum: content::sha256(text.as_bytes()).unwrap_or_default(),
    }
}

fn files_item(list: &str, at: i64) -> Option<Item> {
    let paths = content::files(list)?;
    let bytes = paths.iter().filter_map(|p| std::fs::metadata(p).ok()).filter(|m| m.is_file()).map(|m| m.len()).sum();
    Some(Item { kind: Kind::Files, bytes, ..text_item(list, None, at) })
}

impl History {
    fn numbered(mut self) -> Self {
        for i in self.items.iter_mut() {
            i.id = self.next_id;
            self.next_id += 1;
        }
        self
    }

    /// The same content copied again goes back to the top, with its pin.
    fn touch(&mut self, sum: &Sum, title: Option<&String>, at: i64) -> bool {
        let Some(pos) = self.items.iter().position(|i| i.sum == *sum) else {
            return false;
        };
        let mut item = self.items.remove(pos);
        item.at = item.at.max(at);
        item.title = title.cloned().or(item.title);
        self.insert(item);
        true
    }

    /// By date: a slow image may get here after what was copied next.
    fn insert(&mut self, item: Item) {
        let pos = self.items.iter().position(|i| i.at <= item.at).unwrap_or(self.items.len());
        self.items.insert(pos, item);
    }

    /// Take out the oldest ones beyond the limits; pinned ones stay.
    fn trim(&mut self) -> Vec<Item> {
        let (mut n, mut images, mut texts) = (0, 0, 0);
        let (keep, out) = std::mem::take(&mut self.items).into_iter().partition(|i| {
            if i.pinned {
                return true;
            }
            n += 1;
            let (held, sum, max) = if i.is_image() {
                (i.bytes, &mut images, MAX_IMAGES)
            } else {
                (i.data.len() as u64, &mut texts, MAX_TEXTS)
            };
            *sum += held;
            n <= MAX_ITEMS && *sum <= max
        });
        self.items = keep;
        out
    }

    /// What the search and the filter leave, pinned first.
    fn matching(&self) -> Vec<&Item> {
        let query = fold(&self.query);
        let words: Vec<&str> = query.split_whitespace().collect();
        let mut shown: Vec<&Item> =
            self.items.iter().filter(|i| self.filter.keeps(i) && (words.is_empty() || i.matches(&words))).collect();
        shown.sort_by_key(|i| !i.pinned); // stable: then newest
        shown
    }
}

fn add(mut item: Item) {
    let out = with(|h| {
        if !h.touch(&item.sum, item.title.as_ref(), item.at) {
            item.id = h.next_id;
            h.next_id += 1;
            h.insert(item);
        }
        h.trim()
    });
    remove_files(&out);
    publish();
}

fn take_text(text: &str, title: Option<String>, at: i64) {
    if !text.trim().is_empty() {
        add(text_item(text, title, at));
    }
}

/// Keep the PNG in `file` (in `live_dir`, taken from there).
fn take_image(file: &Path, at: i64) {
    let read = || -> Option<Item> {
        let (w, h) = image::ImageReader::open(file).ok()?.with_guessed_format().ok()?.into_dimensions().ok()?;
        let sum = content::sha256(std::fs::File::open(file).ok()?).ok()?;
        let path = live_dir().join(format!("{}.png", content::hex(&sum[..8])));
        Some(Item {
            id: 0,
            kind: Kind::Image,
            data: path.to_string_lossy().into_owned(),
            title: None,
            name: None,
            bytes: std::fs::metadata(file).ok()?.len(),
            size: Some((w, h)),
            at,
            pinned: false,
            sum,
        })
    };
    let item = read().filter(|item| {
        let known = with(|h| h.touch(&item.sum, None, at));
        if known {
            publish();
        }
        !known && std::fs::rename(file, &item.data).is_ok()
    });
    let Some(item) = item else {
        let _ = std::fs::remove_file(file);
        return;
    };
    let (path, sum) = (PathBuf::from(&item.data), item.sum);
    add(item.clone());
    // The row is there already; its thumbnail comes once decoded.
    detail::shrink(&path, &thumb_of(&path), &view_of(&path));
    match with(|h| h.items.iter().find(|i| i.sum == sum).map(|i| i.data == item.data)) {
        Some(true) => publish(),
        // Deleted or pinned meanwhile.
        Some(false) | None => remove_files(&[item]),
    }
}

/// A copy read by the X11 and data-control backends.
fn store(bytes: Vec<u8>, image: bool) {
    if bytes.is_empty() || bytes.len() > MAX_BYTES {
        return;
    }
    if image {
        let file = live_dir().join("t-new.png");
        if private_dir(&live_dir()).and_then(|()| write_private(&file, &bytes)).is_ok() {
            take_image(&file, now());
        }
    } else {
        take_text(&String::from_utf8_lossy(&bytes), None, now());
    }
}

// ------------------------------------------------------------ topic

/// The four kinds the old popups know.
fn old_kind(kind: Kind) -> &'static str {
    match kind {
        Kind::Image => "IMG",
        Kind::Link => "URL",
        Kind::Color => "HEX",
        _ => "TXT",
    }
}

/// Nerd Font (Material Design) icon for each entry type.
fn kind_icon(kind: &str) -> &'static str {
    match kind {
        "IMG" => "\u{f02e9}", // image
        "URL" => "\u{f0339}", // link
        "HEX" => "\u{f03d8}", // palette
        _ => "\u{f09a8}",     // text
    }
}

/// The first words of a text, on one line.
fn preview(text: &str) -> String {
    // Megabytes of text need not be split to show a line of it.
    let head = &text[..text.floor_char_boundary(16 * PREVIEW_CHARS)];
    let flat = head.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = flat.chars().take(PREVIEW_CHARS).collect();
    if out.len() < flat.len() || head.len() < text.len() {
        out.push('…');
    }
    out
}

/// An item for the views, without its content.
fn shown(i: &Item, with_text: bool) -> Value {
    let when = chrono::DateTime::from_timestamp(i.at, 0).map(|t| t.with_timezone(&chrono::Local));
    let time = when.filter(|_| i.at > 0).map_or(tr("fijado", "pinned").into(), |t| t.format("%H:%M").to_string());
    let lines = if i.is_image() { 0 } else { i.data.lines().filter(|l| !l.trim().is_empty()).count() };
    let old = old_kind(i.kind);
    let mut v = json!({
        "id": i.id,
        "type": i.kind.name(),
        "mime": i.mime(),
        "bytes": i.bytes,
        "at": i.at,
        "sum": format!("{}…{}", content::hex(&i.sum[..4]), content::hex(&i.sum[28..])),
        "title": i.title,
        "name": i.name,
        "lines": lines,
        "pinned": i.pinned,
        // For the old popups.
        "kind": old,
        "icon": kind_icon(old),
        "mono": text_like(i.kind) && content::looks_like_code(&i.data[..i.data.floor_char_boundary(64 << 10)]),
    });
    let more = match i.kind {
        Kind::Image => {
            let (w, h) = i.size.unwrap_or_default();
            let thumb = thumb_of(Path::new(&i.data));
            json!({
                "preview": format!("{} {w}×{h}", tr("Imagen", "Image")), "w": w, "h": h, "image": i.data,
                "meta": format!("{} · {time}", util::human_bytes(i.bytes as f64)), "thumb": thumb,
            })
        }
        Kind::Files => {
            let names: Vec<String> =
                i.files().iter().map(|p| p.trim_end_matches('/').rsplit('/').next().unwrap_or(p).to_owned()).collect();
            json!({"preview": preview(&names.join(", ")), "files": names.len(), "meta": time})
        }
        _ => json!({
            "preview": preview(&i.data),
            "domain": content::domain(i.data.trim()),
            "color": content::color(&i.data).filter(|_| i.kind == Kind::Color),
            "meta": if lines > 1 {
                format!("{} · {time}", crate::i18n::count(lines, ("línea", "líneas"), ("line", "lines")))
            } else {
                format!("{} · {time}", crate::i18n::count(i.data.chars().count(), ("carácter", "caracteres"), ("character", "characters")))
            },
            "text": with_text.then(|| content::cut(&i.data, 40, 240)),
        }),
    };
    if let (Value::Object(v), Value::Object(more)) = (&mut v, more) {
        v.extend(more);
    }
    v
}

fn publish() {
    // The notch's page has them all; the old popup, the first ones.
    let full = crate::session::full();
    let out = with(|h| {
        let mut list = h.matching();
        if !full {
            list.truncate(MAX_SHOWN);
        }
        let ids = list.iter().map(|i| i.id).collect();
        let items: Vec<Value> = list.iter().map(|i| shown(i, !full)).collect();
        h.shown = ids;
        json!({ "count": h.items.len(), "filter": h.filter.name(), "query": h.query, "items": items })
    });
    crate::bus::publish("clipboard", &out);
}

/// What is said of each copy is said again.
pub(super) fn again() {
    publish();
}

/// Search from the UI thread: the last one asked for wins.
pub fn search(query: &str, filter: Filter) {
    static ASK: OnceLock<Sender<(String, Filter)>> = OnceLock::new();
    let ask = ASK.get_or_init(|| {
        let (tx, rx) = channel::<(String, Filter)>();
        thread::spawn(move || {
            while let Ok(first) = rx.recv() {
                let (query, filter) = rx.try_iter().last().unwrap_or(first);
                with(|h| (h.query, h.filter) = (query.trim().to_string(), filter));
                publish();
            }
        });
        tx
    });
    let _ = ask.send((query.to_string(), filter));
}

// ------------------------------------------------------------ X side

type XResult<T> = Result<T, Box<dyn std::error::Error>>;
/// A read property: its type, raw bytes and the same as 32-bit values.
type Prop = (Atom, Vec<u8>, Vec<u32>);

enum Pending {
    Idle,
    Targets,
    Data(Atom),
    Incr(Atom, Vec<u8>),
}

struct Atoms {
    clipboard: Atom,
    targets: Atom,
    utf8: Atom,
    png: Atom,
    incr: Atom,
    prop: Atom,
    password_hint: Atom,
}

pub fn start() {
    if crate::services::gnome::offers("copiar") {
        return gnome::start();
    }
    thread::spawn(|| {
        sweep();
        loop {
            let result = if crate::session::is_wayland() {
                publish();
                wayland::run()
            } else {
                run()
            };
            if let Err(e) = result {
                eprintln!("nosbar: clipboard: {e}");
            }
            thread::sleep(Duration::from_secs(5));
        }
    });
}

fn request(
    conn: &impl Connection,
    win: Window,
    a: &Atoms,
    target: Atom,
) -> Result<(), Box<dyn std::error::Error>> {
    conn.convert_selection(win, a.clipboard, target, a.prop, CURRENT_TIME)?;
    conn.flush()?;
    Ok(())
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    let intern = |name: &[u8]| -> Result<Atom, Box<dyn std::error::Error>> {
        Ok(conn.intern_atom(false, name)?.reply()?.atom)
    };
    let a = Atoms {
        clipboard: intern(b"CLIPBOARD")?,
        targets: intern(b"TARGETS")?,
        utf8: intern(b"UTF8_STRING")?,
        png: intern(b"image/png")?,
        incr: intern(b"INCR")?,
        prop: intern(b"BAR_DAEMON_CLIP")?,
        password_hint: intern(b"x-kde-passwordManagerHint")?,
    };
    let win = conn.generate_id()?;
    conn.create_window(
        COPY_DEPTH_FROM_PARENT,
        win,
        root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_OUTPUT,
        COPY_FROM_PARENT,
        &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
    )?;
    conn.xfixes_query_version(5, 0)?.reply()?;
    conn.xfixes_select_selection_input(win, a.clipboard, SelectionEventMask::SET_SELECTION_OWNER)?;
    publish();
    // pick up whatever is in the clipboard already
    request(&conn, win, &a, a.targets)?;
    let mut pending = Pending::Targets;

    let read = |delete: bool| -> XResult<Prop> {
        let r = conn
            .get_property(delete, win, a.prop, AtomEnum::ANY, 0, u32::MAX / 4)?
            .reply()?;
        let atoms: Vec<u32> = r.value32().map(|v| v.collect()).unwrap_or_default();
        Ok((r.type_, r.value, atoms))
    };

    loop {
        match conn.wait_for_event()? {
            Event::XfixesSelectionNotify(e)
                if e.selection == a.clipboard && e.owner != NONE && e.owner != win =>
            {
                request(&conn, win, &a, a.targets)?;
                pending = Pending::Targets;
            }
            Event::SelectionNotify(e) if e.requestor == win => {
                if e.property == NONE {
                    pending = Pending::Idle;
                    continue;
                }
                pending = match pending {
                    Pending::Targets => {
                        let (_, _, targets) = read(true)?;
                        if targets.contains(&a.password_hint) {
                            Pending::Idle
                        } else {
                            let target = [a.utf8, a.png, u32::from(AtomEnum::STRING)]
                                .into_iter()
                                .find(|t| targets.contains(t))
                                .unwrap_or(a.utf8);
                            request(&conn, win, &a, target)?;
                            Pending::Data(target)
                        }
                    }
                    Pending::Data(target) => {
                        let (kind, value, _) = read(true)?;
                        conn.flush()?;
                        if kind == a.incr {
                            // deleting the property (done above) starts the transfer
                            Pending::Incr(target, Vec::new())
                        } else {
                            store(value, target == a.png);
                            Pending::Idle
                        }
                    }
                    other => other,
                };
            }
            Event::PropertyNotify(e)
                if e.window == win && e.atom == a.prop && e.state == Property::NEW_VALUE =>
            {
                if let Pending::Incr(target, buf) = &mut pending {
                    let (_, chunk, _) = read(true)?;
                    conn.flush()?;
                    if chunk.is_empty() {
                        let (image, data) = (*target == a.png, std::mem::take(buf));
                        pending = Pending::Idle;
                        store(data, image);
                    } else if buf.len() + chunk.len() <= MAX_BYTES {
                        buf.extend_from_slice(&chunk);
                    }
                }
            }
            _ => {}
        }
    }
}

// ------------------------------------------------------------ commands

fn copy(id: u64) -> Result<(), String> {
    let item = find(id).ok_or("clipboard: no such entry")?;
    if crate::services::gnome::offers("copiar") {
        return gnome::copy(&item);
    }
    match item.kind {
        Kind::Image => hand_over("image/png", std::fs::read(&item.data).map_err(|e| e.to_string())?),
        Kind::Files => hand_over("text/uri-list", item.data.into_bytes()),
        _ => copy_text(&item.data),
    }
}

/// A text that is not an entry (a color in another notation).
fn copy_text(text: &str) -> Result<(), String> {
    if crate::services::gnome::offers("copiar") {
        crate::services::gnome::send("copiar", json!({"texto": text}));
        return Ok(());
    }
    if crate::session::is_wayland() {
        return hand_over("text/plain;charset=utf-8", text.into());
    }
    // Without a type `xclip` offers every name texts have in X11.
    util::spawn_with_stdin("xclip", &["-selection", "clipboard"], text.into())
}

/// Files, to be pasted in a folder or in a chat.
fn copy_files(paths: &[&str]) -> Result<(), String> {
    let uris: Vec<String> = paths.iter().map(|p| std::path::absolute(p).unwrap_or_else(|_| p.into())).filter(|p| p.exists()).map(|p| util::path_to_file_uri(&p)).collect();
    if uris.is_empty() {
        return Err("clipboard: no such file".into());
    }
    let list = uris.join("\r\n") + "\r\n";
    if crate::services::gnome::offers("copiar") {
        crate::services::gnome::send("copiar", json!({"texto": list, "tipo": "text/uri-list"}));
        return Ok(());
    }
    hand_over("text/uri-list", list.into_bytes())
}

/// To the program that serves the selection from now on.
fn hand_over(mime: &str, bytes: Vec<u8>) -> Result<(), String> {
    if crate::session::is_wayland() {
        util::spawn_with_stdin("wl-copy", &["--type", mime], bytes)
    } else {
        util::spawn_with_stdin("xclip", &["-selection", "clipboard", "-t", mime], bytes)
    }
}

/// The link, the files or the image in their program.
fn open(id: u64) -> Result<(), String> {
    let item = find(id).ok_or("clipboard: no such entry")?;
    let target = match item.kind {
        Kind::Link => item.data.trim().to_string(),
        Kind::Files => item.data.lines().map(str::trim).find(|l| l.starts_with("file://")).unwrap_or("").into(),
        Kind::Image => format!("file://{}", item.data),
        _ => return Err("clipboard: nothing to open".into()),
    };
    if crate::services::gnome::offers("abrir") {
        crate::services::gnome::send("abrir", json!({"uri": target}));
        return Ok(());
    }
    util::spawn("xdg-open", &[&target])
}

fn toggle_pin(id: u64) -> Result<(), String> {
    let item = find(id).ok_or("clipboard: no such entry")?;
    let pin = !item.pinned;
    // An image lives where the entry does: with the session, or for good.
    let data = if item.is_image() {
        move_image(&item.data, &if pin { pinned_dir() } else { live_dir() }).map_err(|e| e.to_string())?
    } else {
        item.data.clone()
    };
    let mut gone = item.clone();
    let moved = data != item.data;
    let there = with(|h| {
        let i = h.items.iter_mut().find(|i| i.id == id);
        let there = i.is_some();
        match i {
            Some(i) => (i.pinned, i.data) = (pin, data),
            None => gone.data = data,
        }
        there
    });
    if moved || !there {
        remove_files(&[gone]);
    }
    save_pins();
    publish();
    Ok(())
}

/// Call an entry something; without words, by its content again. One with a
/// name is one to keep.
fn name(id: u64, name: &str) -> Result<(), String> {
    let name = (!name.is_empty()).then(|| name.to_owned());
    let named = name.is_some();
    let pinned = with(|h| {
        let i = h.items.iter_mut().find(|i| i.id == id)?;
        i.name = name;
        Some(i.pinned)
    });
    match pinned.ok_or("clipboard: no such entry")? {
        false if named => toggle_pin(id),
        pinned => {
            if pinned {
                save_pins();
            }
            publish();
            Ok(())
        }
    }
}

/// Take entries out for good.
fn delete(gone: impl Fn(&Item) -> bool) {
    let out: Vec<Item> = with(|h| {
        let (out, keep) = std::mem::take(&mut h.items).into_iter().partition(|i| gone(i));
        h.items = keep;
        out
    });
    remove_files(&out);
    if out.iter().any(|i| i.pinned) {
        save_pins();
    }
    publish();
}

pub fn reset_query() {
    with(|h| {
        h.query.clear();
        h.filter = Filter::All;
    });
    publish();
}

pub fn command(args: &[&str]) -> Result<(), String> {
    let id = |s: &str| {
        s.parse::<u64>()
            .map_err(|_| "clipboard: expected an entry id".to_string())
    };
    match args {
        ["query", text @ ..] => {
            with(|h| h.query = text.join(" ").trim().to_string());
            publish();
            Ok(())
        }
        ["filter", name] => {
            let filter = Filter::parse(name)
                .ok_or("clipboard: filter expects all | text | images | pinned")?;
            with(|h| h.filter = filter);
            publish();
            Ok(())
        }
        ["copy", n] => copy(id(n)?),
        ["copy-first"] => match with(|h| h.shown.first().copied()) {
            Some(first) => copy(first),
            None => Ok(()),
        },
        ["copy-text", text] => copy_text(text),
        ["copy-files", paths @ ..] => copy_files(paths),
        ["paste", n] if crate::services::gnome::offers("pegar") => {
            gnome::paste(&find(id(n)?).ok_or("clipboard: no such entry")?)
        }
        ["paste", n] => copy(id(n)?),
        ["open", n] => open(id(n)?),
        ["pin", n] => toggle_pin(id(n)?),
        ["name", n, text @ ..] => name(id(n)?, text.join(" ").trim()),
        ["delete", n] => {
            let n = id(n)?;
            delete(|i| i.id == n);
            Ok(())
        }
        ["clear"] => {
            delete(|i| !i.pinned);
            Ok(())
        }
        _ => Err(
            "clipboard: expected query [TEXT] | filter NAME | copy ID | copy-first | copy-files PATH… | paste ID | open ID | pin ID | name ID [TEXT] | delete ID | clear"
                .into(),
        ),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn text(t: &str, at: i64) -> Item {
        text_item(t, None, at)
    }
    fn image(name: &str, bytes: u64, at: i64) -> Item {
        Item { kind: Kind::Image, bytes, size: Some((4, 3)), ..text(name, at) }
    }
    fn history(items: Vec<Item>) -> History {
        History { items, next_id: 1, ..Default::default() }.numbered()
    }
    fn previews(items: &[&Item]) -> Vec<String> {
        items.iter().map(|i| i.data.clone()).collect()
    }

    /// Fill the real history (the caller points XDG_* to its own folder) and
    /// return the topic as the views get it.
    pub(crate) fn sample(images: &[&Path], files: &str) -> Value {
        let now = now();
        for (i, p) in images.iter().enumerate() {
            private_dir(&live_dir()).unwrap();
            let file = live_dir().join("t-sample.png");
            std::fs::copy(p, &file).unwrap();
            take_image(&file, now - 40 - 600 * i as i64);
        }
        for (t, title, ago) in [
            ("https://github.com/rust-lang/rust", None, 95),
            ("https://example.com/docs/drawing/", Some("Drawing | Example • How to draw on a canvas, step by step"), 180),
            ("window.addEventListener('load', () => {\n  // Un círculo en medio del lienzo\n  const canvas = document.querySelector(\"canvas.drawing\");\n  canvas.onclick = function (event) {\n    console.log(`[+] ${event.x}`);\n    return null;\n  };\n  const max = 0x1f4;\n});", None, 260),
            ("#60a5fa", None, 420),
            ("Este es un texto de ejemplo con más de un párrafo, para ver cómo se acomoda en la vista previa del portapapeles.\n\nEl segundo párrafo es más largo que el primero, porque tiene que ocupar varios renglones y dejar que se vea dónde se corta cada uno, sin decir nada que le importe a nadie en particular.", None, 2400),
            ("cat notes.txt | sort | uniq -c | grep -i milk", None, 7300),
            ("eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIiwibmFtZSI6IkpvaG4gRG9lIiwiaWF0IjoxNTE2MjM5MDIyfQ.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c", None, 90000),
        ] {
            take_text(t, title.map(String::from), now - ago);
        }
        add(files_item(files, now - 330).unwrap());
        let pin = with(|h| h.items.iter().find(|i| i.data.starts_with("cat")).map(|i| i.id));
        toggle_pin(pin.unwrap()).unwrap();
        topic()
    }

    pub(crate) fn topic() -> Value {
        serde_json::from_str(&crate::bus::last("clipboard").unwrap()).unwrap()
    }

    #[test]
    fn copying_again_moves_it_up_and_keeps_its_pin() {
        let mut h = history(vec![text("b", 20), text("a", 10)]);
        h.items[1].pinned = true;
        let (sum, id) = (h.items[1].sum, h.items[1].id);
        assert!(h.touch(&sum, Some(&"título".into()), 30));
        assert_eq!((h.items[0].id, h.items[0].at, h.items[0].pinned), (id, 30, true));
        assert_eq!(h.items[0].title.as_deref(), Some("título"));
        assert!(!h.touch(&text("c", 0).sum, None, 40));
        // An image that took long to arrive goes where its time says.
        h.insert(image("i", 1, 25));
        assert_eq!(previews(&h.items.iter().collect::<Vec<_>>()), ["a", "i", "b"]);
    }

    #[test]
    fn limits_take_out_the_oldest_and_never_a_pin() {
        let mut items: Vec<Item> = (0..MAX_ITEMS as i64 + 3).map(|i| text(&i.to_string(), 10_000 - i)).collect();
        items.last_mut().unwrap().pinned = true;
        let mut h = history(items);
        let out = h.trim();
        assert_eq!(previews(&out.iter().collect::<Vec<_>>()), ["500", "501"]);
        assert_eq!(h.items.len(), MAX_ITEMS + 1);
        // Large images push out older images, not texts.
        let big = MAX_IMAGES / 2;
        let mut h = history(vec![image("1", big, 5), image("2", big, 4), text("t", 3), image("3", big, 2), text("u", 1)]);
        assert_eq!(previews(&h.trim().iter().collect::<Vec<_>>()), ["3"]);
    }

    #[test]
    fn searches_ignore_case_and_accents_and_pins_go_first() {
        let mut h = history(vec![text("Configuración del proxy", 5), text("otra cosa", 4), text("CONFIGURACION", 3)]);
        h.items[2].pinned = true;
        h.query = "configuración".into();
        assert_eq!(previews(&h.matching()), ["CONFIGURACION", "Configuración del proxy"]);
        h.filter = Filter::Pinned;
        assert_eq!(h.matching().len(), 1);
        h.query = String::new();
        h.filter = Filter::Images;
        assert!(h.matching().is_empty());
        let mut titled = text("https://a.b/c", 1);
        titled.title = Some("Página".into());
        assert!(titled.matches(&["pagina"]));
        // Every word, in any order, in its name too.
        let named = Item { name: Some("Clave del router".into()), ..text("hola mundo", 1) };
        assert!(named.matches(&["mundo", "router"]) && !named.matches(&["mundo", "otro"]));
        assert!(text("https://a.b/caf%C3%A9", 1).matches(&["cafe"]));
    }

    #[test]
    fn pins_of_older_versions_are_kept() {
        let all = [json!({"type": "link", "data": "https://a.b", "title": "Uno", "at": 7})];
        let pins = pins_from(&all, &["https://a.b".into(), "hola".into()]);
        assert_eq!(previews(&pins.iter().collect::<Vec<_>>()), ["https://a.b", "hola"]);
        assert!(pins.iter().all(|p| p.pinned));
        assert_eq!((pins[0].title.as_deref(), pins[0].at, pins[1].at), (Some("Uno"), 7, 0));
    }

    #[test]
    fn previews_are_one_short_line() {
        assert_eq!(preview("  a\n\n b "), "a b");
        assert_eq!(preview(&"ñ".repeat(5000)).chars().count(), PREVIEW_CHARS + 1);
        assert!(preview(&"ñ".repeat(141)).ends_with('…'));
    }
}
