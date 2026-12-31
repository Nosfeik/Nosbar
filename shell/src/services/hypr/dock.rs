//! What our own dock (`views/dock`) shows and does: the open apps
//! by their desktop file, the monitors with what is on them, the trash and the
//! drives (`board`; the topic `dock_items` says there is a newer one), and
//! what is asked of a window. `orilla` keeps its room and feels the pointer
//! push its edge.
//!
//! Method: `dock {lado, quieto}` (the view has both already, so there is
//! nothing to do: answering it is what says there is a dock). Topics:
//! `apps.fijas`, the pinned ones, which are `dock.pinned`.
//!
//! One thread reads the compositor, when its events say something changed or
//! when asked (`look`).

pub mod orilla;

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{json, Value};

use super::super::{apps, defaults, hyprland, machine, places, util};
use crate::settings as cfg;
use crate::ui::Side;

/// `{gen}`: `board` is newer than that.
pub const TOPIC: &str = "dock_items";
/// The windows put away by hand are here: Hyprland has no minimized ones.
pub const AWAY: &str = "special:nosbar-min";
/// `dock.pinned` without any: empty is "nobody chose yet".
const NONE: &str = "-";
/// Events come in bursts: one reading for all of them.
const SETTLE: Duration = Duration::from_millis(25);

/// An open window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Win {
    pub address: u64,
    pub title: String,
    pub pid: i32,
    /// The workspace it is on, by its name.
    pub workspace: String,
    /// It has the focus.
    pub focused: bool,
    /// Put away (`AWAY`).
    pub away: bool,
    /// 0 is the last one that had the focus.
    pub recent: u64,
    /// It asked for attention and was not looked at since.
    pub calls: bool,
}

/// An app with windows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    /// `kitty.desktop`, or the class of its windows if it has none.
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    /// As they were opened.
    pub windows: Vec<Win>,
}

impl App {
    pub fn focused(&self) -> bool {
        self.windows.iter().any(|w| w.focused)
    }
    pub fn calls(&self) -> bool {
        self.windows.iter().any(|w| w.calls)
    }
    pub fn pids(&self) -> BTreeSet<i32> {
        let own = std::process::id() as i32;
        self.windows.iter().map(|w| w.pid).filter(|p| *p > 1 && *p != own).collect()
    }
}

/// A monitor and the windows on screen there (logical px, from its corner).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mon {
    pub name: String,
    /// Logical px, from the corner of all of them.
    pub at: (f32, f32),
    pub size: (f32, f32),
    pub windows: Vec<[f32; 4]>,
}

/// Something mounted that can go away.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drive {
    pub path: String,
    pub name: String,
    pub icon: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trash {
    pub full: bool,
    pub icon: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Board {
    pub apps: Vec<App>,
    pub monitors: Vec<Mon>,
    /// The monitor of a dock that is on one only.
    pub primary: String,
    pub trash: Option<Trash>,
    pub drives: Vec<Drive>,
}

static BOARD: Mutex<Option<Arc<Board>>> = Mutex::new(None);
static ASK: Mutex<Option<Sender<()>>> = Mutex::new(None);
/// What GNOME's dock has, for the first time.
static FIRST: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn init() {
    super::serve("dock", |_| Ok(Value::Null));
    // `apps` may have its own (the last one registered wins).
    super::serve("apps.fijar", |a| {
        pin(a["id"].as_str().ok_or("apps.fijar: id")?, a["fija"] == true)?;
        Ok(Value::Null)
    });
    let (tx, rx) = channel();
    *lock(&ASK) = Some(tx.clone());
    let _ = std::thread::Builder::new().name("dock".into()).spawn(move || watch(&rx));
    let _ = std::thread::Builder::new().name("dock events".into()).spawn(move || events(&tx));
}

/// The last reading.
pub fn board() -> Arc<Board> {
    #[cfg(test)]
    if let Some(b) = PRETEND.with_borrow(Clone::clone) {
        return b;
    }
    lock(&BOARD).clone().unwrap_or_default()
}

#[cfg(test)]
thread_local! {
    pub static PRETEND: std::cell::RefCell<Option<Arc<Board>>> = const { std::cell::RefCell::new(None) };
}

/// What it needs of `dock.*`, which only the UI thread has.
#[derive(Clone, Debug, Default, PartialEq)]
struct Know {
    enabled: bool,
    pinned: String,
    trash: bool,
    drives: bool,
    /// It hides when in the way.
    covered: bool,
}
static KNOW: Mutex<Option<Know>> = Mutex::new(None);

fn know() -> Know {
    lock(&KNOW).clone().unwrap_or_default()
}

/// The settings are these from now on. From the UI thread; cheap when nothing
/// changed.
pub fn follow() {
    let now = cfg::with(|s| Know {
        enabled: s.b("dock.enabled"),
        pinned: s.s("dock.pinned"),
        trash: s.b("dock.trash"),
        drives: s.b("dock.drives"),
        covered: s.s("dock.hide") == "covered",
    });
    {
        let mut k = lock(&KNOW);
        if k.as_ref() == Some(&now) {
            return;
        }
        *k = Some(now);
    }
    look();
}

/// Read it all again.
pub fn look() {
    if let Some(tx) = lock(&ASK).as_ref() {
        let _ = tx.send(());
    }
}

// ---------------------------------------------------------------- pins

fn listed(said: &str) -> Vec<String> {
    said.split(',').map(str::trim).filter(|s| !s.is_empty() && *s != NONE).map(str::to_owned).collect()
}

/// The pinned apps, in order, for the UI thread.
pub fn pins() -> Vec<String> {
    chosen(&cfg::with(|s| s.s("dock.pinned")))
}
fn chosen(said: &str) -> Vec<String> {
    if said.is_empty() { lock(&FIRST).clone() } else { listed(said) }
}

/// `dock.pinned` with these.
pub fn said(pins: &[String]) -> String {
    if pins.is_empty() { NONE.into() } else { pins.join(",") }
}

/// `pins` with `id` at `at` among the others, or without it.
pub fn placed(mut pins: Vec<String>, id: &str, at: Option<usize>) -> Vec<String> {
    pins.retain(|p| p != id);
    if let Some(at) = at {
        pins.insert(at.min(pins.len()), id.to_owned());
    }
    pins
}

/// Pin an app at the end, or let it go. Off the UI thread.
pub fn pin(id: &str, on: bool) -> Result<(), String> {
    let now = chosen(&know().pinned);
    if now.iter().any(|p| p == id) == on {
        return Ok(());
    }
    let to = said(&placed(now, id, on.then_some(usize::MAX)));
    tell(&["settings", "set", "dock.pinned", &to])
}

/// A command for the UI thread, and what it says.
pub fn tell(words: &[&str]) -> Result<(), String> {
    let (tx, rx) = channel();
    crate::bus::command(words.iter().map(|w| (*w).to_owned()).collect(), tx);
    rx.recv_timeout(Duration::from_secs(2)).map_err(|_| "dock: no answer".to_owned())?
}

/// The favorites of GNOME's dock, or the first of each that is installed.
fn first() -> Vec<String> {
    let out = util::command("gsettings").args(["get", "org.gnome.shell", "favorite-apps"]).stdin(std::process::Stdio::null()).output();
    let said = out.ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let theirs: Vec<String> = said.split('\'').skip(1).step_by(2).map(str::to_owned).collect();
    let there = |id: &str| apps::index().is_some_and(|x| x.apps.iter().any(|a| a.entry.id == id));
    if theirs.iter().filter(|id| there(id)).count() > 1 {
        return theirs;
    }
    // Files, a terminal, the web and text: what this person opens each with.
    let own = [defaults::app(defaults::FOLDER), defaults::terminal().map(|(id, _)| id), defaults::app(defaults::WEB), defaults::app(defaults::TEXT)];
    each_one(own, there)
}

/// The usual ones, where nobody chose.
const USUAL: [&[&str]; 4] = [
    &["org.gnome.Nautilus.desktop", "org.kde.dolphin.desktop", "thunar.desktop", "nemo.desktop", "caja.desktop", "pcmanfm.desktop", "com.system76.CosmicFiles.desktop"],
    &[
        "org.gnome.Ptyxis.desktop", "org.gnome.Console.desktop", "org.gnome.Terminal.desktop", "org.kde.konsole.desktop", "foot.desktop", "kitty.desktop",
        "Alacritty.desktop", "com.mitchellh.ghostty.desktop", "org.wezfurlong.wezterm.desktop", "xfce4-terminal.desktop", "xterm.desktop",
    ],
    &[
        "firefox.desktop", "org.mozilla.firefox.desktop", "firefox-esr.desktop", "firefox_firefox.desktop", "chromium.desktop", "google-chrome.desktop", "brave-browser.desktop",
        "org.gnome.Epiphany.desktop", "vivaldi-stable.desktop", "microsoft-edge.desktop",
    ],
    &["org.gnome.TextEditor.desktop", "org.gnome.gedit.desktop", "org.kde.kate.desktop", "org.xfce.mousepad.desktop"],
];

fn each_one(own: [Option<String>; 4], there: impl Fn(&str) -> bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (own, usual) in own.into_iter().zip(USUAL) {
        let one = own.filter(|id| there(id)).or_else(|| usual.iter().find(|id| there(id)).map(|id| (*id).to_owned()));
        // The same one may do for two.
        out.extend(one.filter(|id| !out.contains(id)));
    }
    out
}

// ---------------------------------------------------------------- reading

fn watch(asked: &Receiver<()>) {
    // It waits for the index of apps.
    apps::desktop_generation();
    *lock(&FIRST) = first();
    let mut told: Option<Vec<String>> = None;
    let mut order: Vec<String> = Vec::new();
    let mut floats = false;
    loop {
        let k = know();
        let pins = chosen(&k.pinned);
        // Not before somebody said which.
        if told.as_ref() != Some(&pins) && lock(&KNOW).is_some() {
            super::publish("apps.fijas", json!(pins));
            told = Some(pins);
        }
        match read(&mut order, &k) {
            Ok((b, loose)) => {
                floats = loose;
                let mut now = lock(&BOARD);
                if now.as_deref() != Some(&b) {
                    *now = Some(Arc::new(b));
                    drop(now);
                    static GEN: AtomicU64 = AtomicU64::new(0);
                    crate::bus::publish(TOPIC, &json!({"gen": GEN.fetch_add(1, Relaxed) + 1}));
                }
            }
            Err(e) => eprintln!("nosbar: dock: {e}"),
        }
        // What nobody tells is looked at now and then, and only if it shows.
        let again = match () {
            // Or under a bar of glass, that shows it (`behind::over_a_bar`).
            _ if floats && !(k.enabled && k.covered) && crate::ui::glass::Recipe::now().is_some() => Some(Duration::from_secs(1)),
            _ if !k.enabled => None,
            // A window that floats may be dragged over the dock.
            _ if k.covered && floats => Some(Duration::from_millis(700)),
            _ if k.trash || k.drives => Some(Duration::from_secs(5)),
            _ => None,
        };
        let got = match again {
            Some(t) => asked.recv_timeout(t),
            None => asked.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match got {
            Ok(()) => {
                std::thread::sleep(SETTLE);
                while asked.try_recv().is_ok() {}
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn events(tx: &Sender<()>) {
    // No event says how the apps' folder is: `openwindow` comes after.
    const CARE: &[&str] = &[
        "openwindow", "closewindow", "movewindowv2", "activewindowv2", "windowtitlev2", "workspacev2", "focusedmonv2", "fullscreen", "changefloatingmode", "urgent", "bell",
        "monitoraddedv2", "monitorremovedv2", "activespecialv2", "configreloaded",
    ];
    let (Some(dir), Some(sign)) = (std::env::var_os("XDG_RUNTIME_DIR"), std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")) else { return };
    let path = PathBuf::from(dir).join("hypr").join(sign).join(".socket2.sock");
    loop {
        if let Ok(s) = UnixStream::connect(&path) {
            if tx.send(()).is_err() {
                return;
            }
            let mut r = BufReader::new(s);
            let mut line = Vec::new();
            while r.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                let name = line.split(|b| *b == b'>').next().unwrap_or_default();
                if CARE.iter().any(|c| c.as_bytes() == name) && tx.send(()).is_err() {
                    return;
                }
                line.clear();
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// And whether a window floats.
fn read(order: &mut Vec<String>, k: &Know) -> Result<(Board, bool), String> {
    let clients: Vec<Value> = hyprland::query("clients")?;
    let monitors: Vec<Value> = hyprland::query("monitors")?;
    let focus: Value = hyprland::query("activewindow").unwrap_or(Value::Null);
    let floats = clients.iter().any(|c| c["floating"] == true && c["visible"] != false);
    let mut open = grouped(&clients, address(&focus["address"]), order, |class, instance| apps::entry(class, instance));
    for w in open.iter_mut().flat_map(|a| &mut a.windows) {
        w.calls = !w.focused && hyprland::calls(w.address);
    }
    let board = Board {
        apps: open,
        monitors: monitors.iter().map(|m| monitor(m, &clients)).collect(),
        primary: primary(&monitors),
        trash: k.trash.then(trash_now),
        drives: if k.drives { drives_now(&std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default()) } else { Vec::new() },
    };
    Ok((board, floats))
}

fn address(v: &Value) -> Option<u64> {
    u64::from_str_radix(v.as_str()?.trim_start_matches("0x"), 16).ok()
}

/// The windows by app, the ones there were in their `order` and the new ones
/// after.
fn grouped(clients: &[Value], focus: Option<u64>, order: &mut Vec<String>, entry: impl Fn(&str, &str) -> Option<(String, String, Option<String>)>) -> Vec<App> {
    let mut all: Vec<App> = Vec::new();
    // As they were opened: they come by how they are stacked.
    let born = |c: &Value| c["stableId"].as_str().and_then(|s| u64::from_str_radix(s, 16).ok());
    let mut clients: Vec<&Value> = clients.iter().filter(|c| c["mapped"] != false).collect();
    clients.sort_by_key(|c| born(c));
    for c in clients {
        let instance = c["initialClass"].as_str().unwrap_or_default();
        let class = c["class"].as_str().filter(|s| !s.is_empty()).unwrap_or(instance);
        let Some(address) = address(&c["address"]).filter(|_| !class.is_empty()) else { continue };
        let name = c["workspace"]["name"].as_str().unwrap_or_default();
        let win = Win {
            address,
            title: c["title"].as_str().unwrap_or_default().to_owned(),
            pid: c["pid"].as_i64().unwrap_or(0) as i32,
            workspace: name.to_owned(),
            focused: focus == Some(address),
            away: name == AWAY,
            recent: c["focusHistoryID"].as_u64().unwrap_or(u64::MAX),
            calls: false,
        };
        let (id, name, icon) = entry(class, instance).unwrap_or_else(|| {
            let icon = apps::icon_path(class).or_else(|| apps::icon_path("application-x-executable"));
            (class.to_owned(), class.to_owned(), icon)
        });
        match all.iter_mut().find(|a| a.id == id) {
            Some(a) => a.windows.push(win),
            None => all.push(App { id, name, icon, windows: vec![win] }),
        }
    }
    order.retain(|id| all.iter().any(|a| a.id == *id));
    for a in &all {
        if !order.contains(&a.id) {
            order.push(a.id.clone());
        }
    }
    all.sort_by_key(|a| order.iter().position(|id| *id == a.id));
    all
}

fn monitor(m: &Value, clients: &[Value]) -> Mon {
    let f = |v: &Value| v.as_f64().unwrap_or(0.0) as f32;
    let (x, y) = (f(&m["x"]), f(&m["y"]));
    let shown = [&m["activeWorkspace"]["name"], &m["specialWorkspace"]["name"]];
    let windows = clients
        .iter()
        .filter(|c| c["mapped"] != false && c["hidden"] != true && c["monitor"] == m["id"])
        .filter(|c| c["pinned"] == true || shown.iter().any(|n| n.as_str().is_some_and(|n| !n.is_empty() && c["workspace"]["name"] == n)))
        .map(|c| [f(&c["at"][0]) - x, f(&c["at"][1]) - y, f(&c["size"][0]), f(&c["size"][1])])
        .collect();
    Mon { name: m["name"].as_str().unwrap_or_default().to_owned(), at: (x, y), size: logical(m), windows }
}

/// Another one is past that edge of `output`: the pointer goes on to it.
pub fn beyond(all: &[Mon], output: &str, edge: Side) -> bool {
    let Some(own) = all.iter().find(|m| m.name == output) else { return false };
    let ends = |m: &Mon| (m.at.0, m.at.1, m.at.0 + m.size.0, m.at.1 + m.size.1);
    let (l, t, r, b) = ends(own);
    let near = |a: f32, b: f32| (a - b).abs() <= 1.0;
    all.iter().filter(|m| m.name != output).map(ends).any(|(ol, ot, or, ob)| {
        let (beside, over) = (ot < b && ob > t, ol < r && or > l);
        match edge {
            Side::Left => beside && near(or, l),
            Side::Right => beside && near(ol, r),
            Side::Top => over && near(ob, t),
            Side::Bottom => over && near(ot, b),
        }
    })
}

fn logical(m: &Value) -> (f32, f32) {
    let f = |v: &Value| v.as_f64().unwrap_or(0.0) as f32;
    let scale = Some(f(&m["scale"])).filter(|s| *s > 0.0).unwrap_or(1.0);
    let (w, h) = ((f(&m["width"]) / scale).round(), (f(&m["height"]) / scale).round());
    if m["transform"].as_i64().unwrap_or(0) % 2 == 1 { (h, w) } else { (w, h) }
}

/// As the UI picks it: the one it is told, the panel, the first one.
fn primary(monitors: &[Value]) -> String {
    let wanted = std::env::var("NOSBAR_OUTPUT").ok();
    let names = || monitors.iter().filter_map(|m| m["name"].as_str());
    names()
        .find(|n| wanted.as_deref() == Some(*n))
        .or_else(|| places::main_of(names()))
        .unwrap_or_default()
        .to_owned()
}

fn trash_now() -> Trash {
    let data = std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()).map_or_else(|| util::home().join(".local/share"), PathBuf::from);
    let full = std::fs::read_dir(data.join("Trash/files")).is_ok_and(|mut d| d.next().is_some());
    Trash { full, icon: apps::icon_path(if full { "user-trash-full" } else { "user-trash" }) }
}

/// What udisks mounts for the user, from `/proc/self/mountinfo`.
fn drives_now(table: &str) -> Vec<Drive> {
    let mut all: Vec<Drive> = Vec::new();
    for line in table.lines() {
        let Some(at) = line.split(' ').nth(4) else { continue };
        // Spaces and the like come in octal.
        let mut path = String::new();
        let mut rest = at;
        while let Some((before, after)) = rest.split_once('\\') {
            path.push_str(before);
            match after.get(..3).and_then(|o| u8::from_str_radix(o, 8).ok()) {
                Some(c) => {
                    path.push(c as char);
                    rest = &after[3..];
                }
                None => {
                    path.push('\\');
                    rest = after;
                }
            }
        }
        path.push_str(rest);
        let deep = path.strip_prefix("/run/media/").map(|r| r.split('/').count());
        if (deep == Some(2) || path.strip_prefix("/media/").is_some_and(|r| !r.is_empty())) && !all.iter().any(|d| d.path == path) {
            let name = Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let icon = apps::icon_path("drive-removable-media").or_else(|| apps::icon_path("drive-harddisk"));
            all.push(Drive { path, name, icon });
        }
    }
    all
}

// ---------------------------------------------------------------- asking

/// Off the UI thread, and only say so if it goes wrong.
pub fn go(f: impl FnOnce() -> Result<(), String> + Send + 'static) {
    std::thread::spawn(move || {
        if let Err(e) = f() {
            eprintln!("nosbar: dock: {e}");
        }
    });
}

/// Do all of it with the pointer where it is: Hyprland takes it to a window
/// that gets the focus, and here it is on the dock.
fn still(all: &[String]) -> Result<(), String> {
    hyprland::command(&quietly(all))
}

fn quietly(all: &[String]) -> String {
    let all: String = all.iter().map(|d| format!("hl.dispatch({d}); ")).collect();
    format!("eval local was = hl.get_config(\"cursor.no_warps\"); hl.config({{ cursor = {{ no_warps = true }} }}); {all}hl.config({{ cursor = {{ no_warps = was }} }})")
}

/// Shift and Control are down. The dock has no keyboard, so nobody tells it.
pub fn held() -> (bool, bool) {
    let down = |key: &str| format!("tostring(hl.is_key_down(\"{key}_L\") or hl.is_key_down(\"{key}_R\"))");
    hyprland::query(&format!("repl return \"[\" .. {} .. \",\" .. {} .. \"]\"", down("Shift"), down("Control"))).unwrap_or_default()
}

/// Give it the focus, wherever it is.
pub fn focus(w: &Win) -> Result<(), String> {
    let window = format!("window = \"address:0x{:x}\"", w.address);
    let mut all = Vec::new();
    if w.away {
        let now: Value = hyprland::query("activeworkspace")?;
        let to = hyprland::lua_string(&workspace(now["name"].as_str().unwrap_or("1")));
        all.push(format!("hl.dsp.window.move({{ {window}, workspace = {to}, follow = false }})"));
    }
    all.push(format!("hl.dsp.focus({{ {window} }})"));
    // A floating one may be under others.
    all.push(format!("hl.dsp.window.alter_zorder({{ {window}, mode = \"top\" }})"));
    still(&all)
}

/// A workspace by its name, as the dispatchers want it.
fn workspace(name: &str) -> String {
    if name.parse::<i64>().is_ok() || name.starts_with("special:") { name.to_owned() } else { format!("name:{name}") }
}

/// Put them away (`AWAY`).
pub fn minimize(all: &[u64]) -> Result<(), String> {
    let one = |a: &u64| format!("hl.dsp.window.move({{ window = \"address:0x{a:x}\", workspace = \"{AWAY}\", follow = false }})");
    still(&all.iter().map(one).collect::<Vec<_>>())
}

pub fn close(all: &[u64]) -> Result<(), String> {
    let one = |a: &u64| format!("hl.dsp.window.close({{ window = \"address:0x{a:x}\" }})");
    still(&all.iter().map(one).collect::<Vec<_>>())
}

/// The ones that don't answer any more, too.
pub fn kill(pids: &BTreeSet<i32>) {
    for p in pids {
        // SAFETY: a plain signal to a process that has a window (`App::pids`).
        unsafe { libc::kill(*p, libc::SIGKILL) };
    }
}

/// The file manager does it, and asks first.
pub fn empty_trash() -> Result<(), String> {
    if !machine::installed("nautilus") {
        // Another one's: it opens it, and there it is emptied.
        return util::spawn("gio", &["open", "trash:///"]);
    }
    let to = ["call", "--session", "--dest", "org.gnome.Nautilus", "--object-path", "/org/gnome/Nautilus/FileOperations2", "--method"];
    util::spawn("gdbus", &[&to[..], &["org.gnome.Nautilus.FileOperations2.EmptyTrash", "true", "{}"]].concat())
}

pub fn eject(path: &str) -> Result<(), String> {
    util::spawn("gio", &["mount", "-e", path])
}

/// The dock came out by itself or was left: once the pointer is not in the
/// `deep` px of its edge either, the UI hears `dock leave OUTPUT`.
pub fn wait_leave(output: String, edge: crate::ui::Side, deep: f32) {
    static WAITS: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    if !lock(&WAITS).insert(output.clone()) {
        return;
    }
    std::thread::spawn(move || {
        while in_band(&output, edge, deep).unwrap_or(false) {
            std::thread::sleep(Duration::from_millis(150));
        }
        lock(&WAITS).remove(&output);
        let _ = tell(&["dock", "leave", &output]);
    });
}

fn in_band(output: &str, edge: crate::ui::Side, deep: f32) -> Result<bool, String> {
    use crate::ui::Side;
    let at: Value = hyprland::query("cursorpos")?;
    let all: Vec<Value> = hyprland::query("monitors")?;
    let Some(m) = all.iter().find(|m| m["name"] == output) else { return Ok(false) };
    let f = |v: &Value| v.as_f64().unwrap_or(0.0) as f32;
    let (w, h) = logical(m);
    let (x, y) = (f(&at["x"]) - f(&m["x"]), f(&at["y"]) - f(&m["y"]));
    let inside = (0.0..=w).contains(&x) && (0.0..=h).contains(&y);
    Ok(inside
        && match edge {
            Side::Left => x <= deep,
            Side::Right => x >= w - deep,
            Side::Top => y <= deep,
            Side::Bottom => y >= h - deep,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_pins_are_of_whoever_uses_it() {
        let all = ["org.kde.dolphin.desktop", "org.kde.konsole.desktop", "librewolf.desktop", "org.kde.kate.desktop", "firefox.desktop"];
        let there = |id: &str| all.contains(&id);
        let own = |id: &str| Some(id.to_owned());
        let nobody = [None, None, None, None];
        assert_eq!(each_one(nobody.clone(), there), ["org.kde.dolphin.desktop", "org.kde.konsole.desktop", "firefox.desktop", "org.kde.kate.desktop"]);
        // What they chose, unless it is gone; and nothing twice.
        let chose = [own("gone.desktop"), None, own("librewolf.desktop"), own("librewolf.desktop")];
        assert_eq!(each_one(chose, there), ["org.kde.dolphin.desktop", "org.kde.konsole.desktop", "librewolf.desktop"]);
        assert!(each_one(nobody, |_| false).is_empty());
    }

    fn client(address: &str, class: &str, workspace: &str) -> Value {
        json!({"address": address, "class": class, "initialClass": class, "title": address, "pid": 40, "mapped": true, "monitor": 0,
            "workspace": {"name": workspace}, "at": [110, 20], "size": [300, 200], "focusHistoryID": 1})
    }

    #[test]
    fn windows_go_by_app_and_keep_their_place() {
        let entry = |class: &str, _: &str| (class != "loose").then(|| (format!("{class}.desktop"), class.to_uppercase(), None));
        let mut order = Vec::new();
        let ids = |all: &[App]| all.iter().map(|a| (a.id.clone(), a.windows.len())).collect::<Vec<_>>();
        let a = [client("0x1", "foot", "1"), client("0x2", "loose", "1"), client("0x3", "foot", AWAY)];
        let all = grouped(&a, Some(3), &mut order, entry);
        assert_eq!(ids(&all), [("foot.desktop".into(), 2), ("loose".into(), 1)]);
        assert!(all[0].focused() && all[0].windows[1].away && !all[1].focused());
        // Another order from the compositor is the same one here; a new app goes last.
        let b = [client("0x4", "files", "1"), client("0x2", "loose", "1"), client("0x1", "foot", "1")];
        assert_eq!(ids(&grouped(&b, None, &mut order, entry)), [("foot.desktop".into(), 1), ("loose".into(), 1), ("files.desktop".into(), 1)]);
        // One that closed and came back is new.
        grouped(&b[..2], None, &mut order, entry);
        assert_eq!(ids(&grouped(&b, None, &mut order, entry))[2].0, "foot.desktop");
        // Never this process, which has windows too.
        let mut own = all[0].clone();
        own.windows[0].pid = std::process::id() as i32;
        assert_eq!(own.pids(), BTreeSet::from([40]));
    }

    #[test]
    fn the_pointer_stays_on_the_dock() {
        assert_eq!(
            quietly(&["hl.dsp.focus({ window = \"address:0x1\" })".into()]),
            "eval local was = hl.get_config(\"cursor.no_warps\"); hl.config({ cursor = { no_warps = true } }); \
             hl.dispatch(hl.dsp.focus({ window = \"address:0x1\" })); hl.config({ cursor = { no_warps = was } })"
        );
        assert_eq!((workspace("3"), workspace("Web"), workspace(AWAY)), ("3".into(), "name:Web".into(), AWAY.into()));
        // Raised, a window is the last one of the list; it keeps its turn.
        let raised = |a: &str, id: &str| {
            let mut c = client(a, "foot", "1");
            c["stableId"] = json!(id);
            c
        };
        let all = grouped(&[raised("0x2", "18000002"), raised("0x1", "18000001")], None, &mut Vec::new(), |_, _| None);
        assert_eq!(all[0].windows.iter().map(|w| w.address).collect::<Vec<_>>(), [1, 2]);
    }

    /// Side by side at 1.25 and 1, and another one over the first: which edges
    /// the pointer goes on from.
    #[test]
    fn an_edge_with_another_monitor_past_it_is_not_an_end() {
        let mon = |name: &str, at: (f32, f32), size: (f32, f32)| Mon { name: name.into(), at, size, windows: vec![] };
        let all = [mon("eDP-1", (0.0, 0.0), (2048.0, 1280.0)), mon("HDMI-A-1", (2048.0, 0.0), (1920.0, 1080.0)), mon("DP-1", (0.0, -1080.0), (1920.0, 1080.0))];
        let open = |out: &str| [Side::Left, Side::Right, Side::Top, Side::Bottom].map(|s| beyond(&all, out, s));
        assert_eq!(open("eDP-1"), [false, true, true, false]);
        assert_eq!(open("HDMI-A-1"), [true, false, false, false], "DP-1 only touches its corner");
        assert_eq!(open("DP-1"), [false, false, false, true]);
        assert_eq!(open("DP-9"), [false; 4]);
        assert!(!beyond(&all[..1], "eDP-1", Side::Right));
    }

    #[test]
    fn a_monitor_has_what_is_on_screen_there() {
        let m = json!({"id": 0, "name": "eDP-1", "x": 100, "y": 0, "activeWorkspace": {"name": "1"}, "specialWorkspace": {"name": ""}});
        let mut other = client("0x3", "foot", "1");
        other["monitor"] = json!(1);
        let all = [client("0x1", "foot", "1"), client("0x2", "foot", "2"), other];
        assert_eq!(monitor(&m, &all).windows, [[10.0, 20.0, 300.0, 200.0]]);
        let named = |n: &str| json!({"name": n});
        assert_eq!(primary(&[named("DP-1"), named("eDP-1")]), "eDP-1");
        assert_eq!(primary(&[named("DP-1"), named("HDMI-A-1")]), "DP-1");
    }

    #[test]
    fn pins_are_a_list_and_none_is_not_the_same_as_never_chosen() {
        let v = |all: &[&str]| all.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(listed("a.desktop, b.desktop"), v(&["a.desktop", "b.desktop"]));
        assert_eq!((said(&[]), listed(&said(&[]))), (NONE.to_owned(), v(&[])));
        assert_eq!(placed(v(&["a", "b", "c"]), "a", Some(1)), v(&["b", "a", "c"]));
        assert_eq!(placed(v(&["a", "b"]), "x", Some(9)), v(&["a", "b", "x"]));
        assert_eq!(placed(v(&["a", "b"]), "a", None), v(&["b"]));
    }

    #[test]
    fn drives_are_what_the_user_mounted() {
        let table = "36 1 0:32 / / rw - btrfs /dev/sda rw\n90 36 8:1 / /run/media/me/My\\040Stick rw - vfat /dev/sdb1 rw\n91 36 8:2 / /run/media/me rw - tmpfs x rw\n";
        let all = drives_now(table);
        assert_eq!(all.iter().map(|d| (&*d.path, &*d.name)).collect::<Vec<_>>(), [("/run/media/me/My Stick", "My Stick")]);
    }
}
