//! Hyprland IPC. Subscribe before reading state, including on reconnect.
use super::{
    wm::Wm,
    workspace::{self, Plan, Request, Workspace},
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeSet, HashMap},
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

pub struct Hyprland;

fn directory() -> Result<PathBuf, String> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").ok_or("missing XDG_RUNTIME_DIR")?;
    let signature =
        std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").ok_or("missing Hyprland signature")?;
    Ok(PathBuf::from(dir).join("hypr").join(signature))
}

fn request_at(dir: &Path, command: &str) -> std::io::Result<String> {
    let mut socket = UnixStream::connect(dir.join(".socket.sock"))?;
    let timeout = Some(Duration::from_secs(2));
    socket.set_read_timeout(timeout)?;
    socket.set_write_timeout(timeout)?;
    socket.write_all(command.as_bytes())?;
    let mut reply = String::new();
    socket.read_to_string(&mut reply)?;
    Ok(reply)
}

fn request(command: &str) -> Result<String, String> {
    request_at(&directory()?, command).map_err(|e| format!("{command}: {e}"))
}

pub(super) fn command(command: &str) -> Result<(), String> {
    check_reply(command, &request(command)?)
}

/// Lua that sets what the user may have set in `user.lua`: what is there wins
/// (`hyprland/main.lua`). In a session that is not ours nobody noted it.
pub(super) fn apply(lua: &str) -> Result<(), String> {
    command(&format!("eval local hl = nosbar_ours or hl; {lua}"))
}

/// Say something on the screen without the bar, which may not be there.
pub fn notice(text: &str) -> Result<(), String> {
    // 0: its warning icon.
    command(&format!("notify 0 12000 0 {}", text.replace('\n', " ")))
}

fn check_reply(command: &str, reply: &str) -> Result<(), String> {
    let reply = reply.trim();
    if reply.starts_with("error") {
        return Err(format!("{command}: {reply}"));
    }
    match reply {
        "ok" => Ok(()),
        "" | "nil" if command.starts_with("eval ") => Ok(()),
        _ => Err(format!("{command}: unexpected reply {reply:?}")),
    }
}

/// Ajustes → Animaciones y efectos: one option of the running Hyprland
/// (`decoration:blur:enabled`, `true`) in the syntax it speaks. For a while,
/// so also over `user.lua`.
pub fn set_option(path: &str, value: &str) -> Result<(), String> {
    command(&option_command(syntax()?, path, value))
}

fn option_command(syntax: Syntax, path: &str, value: &str) -> String {
    match syntax {
        Syntax::Lua => format!("eval (nosbar_ours and nosbar_ours.force or hl.config)({})", option_lua(path, value)),
        Syntax::Classic => format!("keyword {path} {value}"),
    }
}

/// `decoration:blur:enabled`, `true` → `{ decoration = { blur = { enabled = true } } }`.
fn option_lua(path: &str, value: &str) -> String {
    path.rsplit(':').fold(value.to_owned(), |inner, part| format!("{{ {part} = {inner} }}"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Syntax {
    Lua,
    Classic,
}

// Don't cache a failed request: the compositor may still be starting.
pub(super) fn syntax() -> Result<Syntax, String> {
    static CACHE: Mutex<Option<Syntax>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(syntax) = *cache {
        return Ok(syntax);
    }
    let syntax = Syntax::from_version(&query("version")?)?;
    *cache = Some(syntax);
    Ok(syntax)
}

// Monitor names are data, never Lua source. Escape controls with fixed-width
// decimal escapes (Lua does not use JSON's backslash-u syntax).
pub(super) fn lua_string(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_ascii_control() => out.push_str(&format!("\\{:03}", c as u8)),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

impl Syntax {
    fn from_version(info: &Value) -> Result<Self, String> {
        for field in ["version", "tag"] {
            let Some(s) = info[field].as_str() else {
                continue;
            };
            let mut parts = s.trim().trim_start_matches('v').split(['.', '-', '+']);
            let mut number = || parts.next()?.parse::<u32>().ok();
            if let (Some(major), Some(minor)) = (number(), number()) {
                return Ok(if (major, minor) >= (0, 57) {
                    Self::Lua
                } else {
                    Self::Classic
                });
            }
        }
        Err("Hyprland: missing version and tag".into())
    }

    fn workspace(self, mode: workspace::Mode, to: i64) -> String {
        use workspace::Mode::*;
        match (self, mode) {
            (Self::Lua, Switch) => format!("dispatch hl.dsp.focus({{ workspace = {to} }})"),
            (Self::Lua, Move) => format!("dispatch hl.dsp.window.move({{ workspace = {to} }})"),
            (Self::Lua, Send) => {
                format!("dispatch hl.dsp.window.move({{ workspace = {to}, follow = false }})")
            }
            (Self::Classic, Switch) => format!("dispatch workspace {to}"),
            (Self::Classic, Move) => format!("dispatch movetoworkspace {to}"),
            (Self::Classic, Send) => format!("dispatch movetoworkspacesilent {to}"),
        }
    }

    fn focus_monitor(self, name: &str) -> String {
        match self {
            Self::Lua => format!(
                "dispatch hl.dsp.focus({{ monitor = {} }})",
                lua_string(name)
            ),
            Self::Classic => format!("dispatch focusmonitor {name}"),
        }
    }

    pub(super) fn move_workspace(self, workspace: i64, monitor: &str) -> String {
        match self {
            Self::Lua => format!(
                "dispatch hl.dsp.workspace.move({{ workspace = {workspace}, monitor = {} }})",
                lua_string(monitor)
            ),
            Self::Classic => format!("dispatch moveworkspacetomonitor {workspace} {monitor}"),
        }
    }
}

/// The focused monitor as the event stream last told it (`focusedmonv2`,
/// and every snapshot): the UI thread reads it without a socket round trip.
static FOCUSED: Mutex<Option<String>> = Mutex::new(None);

fn set_focused(name: Option<&str>) {
    if let Some(name) = name.filter(|n| !n.is_empty()) {
        *FOCUSED.lock().unwrap_or_else(|e| e.into_inner()) = Some(name.to_owned());
    }
}

fn focused_in(monitors: &[Value]) -> Option<&str> {
    monitors.iter().find(|m| m["focused"] == true)?["name"].as_str()
}

/// Name of the monitor Hyprland has the focus on, as the event listener
/// last told it; None outside Hyprland and before its first snapshot. The
/// UI thread calls this: no socket round trip.
pub(crate) fn focused_monitor() -> Option<String> {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    FOCUSED.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Name of the monitor under the pointer (`cursorpos`; the focused one if
/// that fails), None outside Hyprland: for a window command about to be
/// queued, which carries it. Asks the compositor: never on the UI thread.
pub(crate) fn pointer_monitor() -> Option<String> {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    let monitors: Vec<Value> = query("monitors").ok()?;
    cursor_in(&monitors).or_else(|| focused_in(&monitors)).map(str::to_owned)
}

/// The monitor of `monitors` that has the pointer (`cursorpos`).
fn cursor_in(monitors: &[Value]) -> Option<&str> {
    let c = query::<Value>("cursorpos").ok()?;
    let (x, y) = (c["x"].as_f64()?, c["y"].as_f64()?);
    monitors.iter().find(|m| monitor_contains(m, x, y))?["name"].as_str()
}

/// The monitors' names and the one under the pointer, for `screenshot
/// full` (`grim -o`). No fallback to the focused monitor: it can be
/// another one than the pointer's. None outside Hyprland or when the
/// monitors can't be read.
pub(crate) fn monitors_at_cursor() -> Option<(Vec<String>, Option<String>)> {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    let monitors: Vec<Value> = query("monitors").ok()?;
    let at = cursor_in(&monitors).map(str::to_owned);
    let names = monitors.iter().filter_map(|m| m["name"].as_str()).map(str::to_owned).collect();
    Some((names, at))
}

/// `(x, y)` in the layout falls on monitor `m` (its logical box: pixels
/// over scale, sides swapped when it's rotated a quarter turn).
pub(super) fn monitor_contains(m: &Value, x: f64, y: f64) -> bool {
    let num = |k: &str| m[k].as_f64();
    let (Some(mx), Some(my), Some(w), Some(h)) = (num("x"), num("y"), num("width"), num("height")) else {
        return false;
    };
    let scale = num("scale").filter(|s| *s > 0.0).unwrap_or(1.0);
    let (w, h) = if m["transform"].as_i64().is_some_and(|t| t % 2 == 1) { (h, w) } else { (w, h) };
    x >= mx && y >= my && x < mx + w / scale && y < my + h / scale
}

pub(super) fn query<T: serde::de::DeserializeOwned>(name: &str) -> Result<T, String> {
    serde_json::from_str(&request(&format!("j/{name}"))?).map_err(|e| format!("{name}: {e}"))
}

struct Snapshot {
    spaces: Vec<Value>,
    monitors: Vec<Value>,
    clients: Vec<Value>,
    active: i64,
}

fn address(v: &Value) -> Option<u64> {
    u64::from_str_radix(v.as_str()?.trim_start_matches("0x"), 16).ok()
}

/// As on GNOME (`gnome_wm::topic`): the class of an app is its desktop id
/// (`id_of`), so two apps with the same class don't share an icon, and the
/// instance is what the window says of itself.
fn app(c: &Value, id_of: &mut impl FnMut(&str, &str) -> Option<String>) -> Value {
    let initial = c["initialClass"].as_str().unwrap_or_default();
    let class = c["class"].as_str().filter(|s| !s.is_empty()).unwrap_or(initial);
    let id = id_of(class, initial);
    json!({
        "class": id.as_deref().unwrap_or(class),
        "instance": if id.is_some() { class } else { initial },
        "title": quiet_title(c["title"].as_str().unwrap_or_default()),
        "window": address(&c["address"]).unwrap_or_default(),
    })
}

/// Many programs spin something at the start of their title (⠋ ⠙ ⠹): that
/// is neither shown nor news.
fn quiet_title(title: &str) -> String {
    let starts = |c: char| c.is_alphanumeric() || "~/([{\"'«¿¡.$#".contains(c);
    title.trim_start_matches(|c| !starts(c)).chars().take(200).collect()
}

/// The desktop id of the app with that class, remembered while the installed
/// apps don't change. Not on the UI thread.
fn desktop_id(class: &str, initial: &str) -> Option<String> {
    type Ids = HashMap<(String, String), Option<String>>;
    static IDS: Mutex<Option<(u64, Ids)>> = Mutex::new(None);
    let now = super::apps::desktop_generation();
    let mut ids = IDS.lock().unwrap_or_else(|e| e.into_inner());
    let (generation, ids) = ids.get_or_insert_with(|| (now, Ids::new()));
    if *generation != now {
        ids.clear();
        *generation = now;
    }
    ids.entry((class.to_owned(), initial.to_owned()))
        .or_insert_with(|| super::apps::entry(class, initial).map(|(id, ..)| id.strip_suffix(".desktop").unwrap_or(&id).to_owned()))
        .clone()
}

/// Windows that asked for attention and weren't looked at since, and the one
/// with the focus, which has it: only the events say it.
static URGENT: Mutex<(BTreeSet<u64>, Option<u64>)> = Mutex::new((BTreeSet::new(), None));

fn urgent() -> std::sync::MutexGuard<'static, (BTreeSet<u64>, Option<u64>)> {
    URGENT.lock().unwrap_or_else(|e| e.into_inner())
}

/// That window waits to be looked at.
pub(crate) fn calls(window: u64) -> bool {
    urgent().0.contains(&window)
}

/// Topic `privacidad`: somebody else looks at the screen.
static SHARED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What isn't in the compositor's answers.
#[derive(Default)]
struct Aside {
    urgent: BTreeSet<u64>,
    shared: bool,
    /// 1 to 5 on the panel and 6 to 10 on the other monitor (`screens`).
    split: bool,
}

impl Aside {
    fn now() -> Self {
        Self { urgent: urgent().0.clone(), shared: SHARED.load(std::sync::atomic::Ordering::Relaxed), split: super::screens::split() }
    }
}

impl Snapshot {
    fn read() -> Result<Arc<Self>, String> {
        let monitors: Vec<Value> = query("monitors")?;
        set_focused(focused_in(&monitors));
        let shot = Arc::new(Self {
            spaces: query("workspaces")?,
            monitors,
            clients: query("clients")?,
            // 0: one with a name and no number.
            active: query::<Value>("activeworkspace")?["id"].as_i64().unwrap_or(0),
        });
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(shot.clone());
        Ok(shot)
    }

    /// Its windows, without the ones that are on all of them (pinned).
    fn clients(&self, id: i64) -> impl Iterator<Item = &Value> {
        self.clients
            .iter()
            .filter(move |c| c["mapped"] != false && c["pinned"] != true && c["workspace"]["id"] == id)
    }

    /// A window covers the whole monitor there (maximized doesn't count).
    fn covered(&self, id: i64) -> bool {
        self.clients(id).any(|c| c["fullscreen"].as_u64().is_some_and(|f| f & 2 != 0))
    }

    /// Of each monitor, when there is more than one: the workspace it shows
    /// and the ones that are its own.
    fn monitors(&self, split: bool) -> serde_json::Map<String, Value> {
        if self.monitors.len() < 2 {
            return serde_json::Map::new();
        }
        let named = |m: &Value| m["name"].as_str().unwrap_or_default().to_owned();
        let sides = super::screens::sides_of(self.monitors.iter().map(named)).filter(|_| split);
        self.monitors
            .iter()
            .map(|m| {
                let (name, active) = (named(m), m["activeWorkspace"]["id"].as_i64().unwrap_or(0));
                let (from, to) = match &sides {
                    Some((panel, _)) if *panel == name => (1, 5),
                    Some((_, external)) if *external == name => (6, 10),
                    // A third one has the one it shows.
                    Some(_) => (active, active),
                    None => (1, i64::from(u8::MAX)),
                };
                // One out of place shows while it is there.
                (name, json!({"active": active, "from": from.min(active.max(1)), "to": to.max(active)}))
            })
            .collect()
    }

    fn workspaces(&self) -> Vec<Workspace> {
        let mut spaces: Vec<_> = self
            .spaces
            .iter()
            .filter_map(|w| {
                let num = w["id"].as_i64().filter(|n| *n > 0)?;
                Some(Workspace {
                    id: num as u64,
                    num,
                    name: w["name"].as_str().unwrap_or_default().into(),
                    output: w["monitor"].as_str().unwrap_or_default().into(),
                    visible: self
                        .monitors
                        .iter()
                        .any(|m| m["activeWorkspace"]["id"] == num),
                    focused: self.active == num,
                    windows: self
                        .clients(num)
                        .filter_map(|c| address(&c["address"]))
                        .collect(),
                })
            })
            .collect();
        spaces.sort_by_key(|w| w.num);
        spaces
    }

    fn topic(&self, aside: &Aside, mut id_of: impl FnMut(&str, &str) -> Option<String>) -> Value {
        // Past 10 only while they are used, or a third monitor shows one.
        let seen = |n: i64| self.monitors.iter().any(|m| m["activeWorkspace"]["id"] == n);
        let extra: BTreeSet<i64> = self
            .spaces
            .iter()
            .filter_map(|w| w["id"].as_i64())
            .filter(|n| *n > 10 && (*n == self.active || seen(*n) || self.clients(*n).next().is_some()))
            .collect();
        let spaces: Vec<_> = (1..=10)
            .chain(extra)
            .map(|id| {
                let last = self
                    .spaces
                    .iter()
                    .find(|w| w["id"] == id)
                    .and_then(|w| address(&w["lastwindow"]));
                let clients: Vec<_> = self.clients(id).collect();
                let top = clients
                    .iter()
                    .position(|c| last.is_some() && address(&c["address"]) == last)
                    .or_else(|| {
                        clients
                            .iter()
                            .enumerate()
                            .min_by_key(|(_, c)| c["focusHistoryID"].as_u64().unwrap_or(u64::MAX))
                            .map(|(i, _)| i)
                    });
                let urgent = clients.iter().filter_map(|c| address(&c["address"])).any(|a| aside.urgent.contains(&a));
                let apps: Vec<_> = clients.into_iter().map(|c| app(c, &mut id_of)).collect();
                json!({"id":id,"windows":apps.len(),"apps":apps,"top":top,"urgent":urgent})
            })
            .collect();
        // There's a bar on every monitor, in the top layer, and Hyprland draws
        // a fullscreen window over that layer on its own monitor: no bar has
        // to step aside (X11's override-redirect bar does, `bar_fullscreen`).
        let full: Vec<&str> = self
            .monitors
            .iter()
            .filter(|m| m["activeWorkspace"]["id"].as_i64().is_some_and(|id| self.covered(id)))
            .filter_map(|m| m["name"].as_str())
            .collect();
        let sharing = aside.shared
            || self.clients.iter().any(|c| {
                c["mapped"] != false
                    && super::notify_policy::is_share_indicator(
                        c["class"].as_str().unwrap_or_default(),
                        c["initialClass"].as_str().unwrap_or_default(),
                        c["title"].as_str().unwrap_or_default(),
                    )
            });
        json!({
            "workspaces":spaces, "active":self.active, "active_empty":self.clients(self.active).next().is_none(),
            "monitors":self.monitors(aside.split), "fullscreen":self.covered(self.active), "fullscreen_on":full,
            "bar_fullscreen":false, "sharing":sharing, "mode":"default"
        })
    }
}

/// What the switcher shows of a window (`services/hypr/espacios.rs`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placed {
    pub address: u64,
    pub workspace: i64,
    /// On its monitor, in its logical pixels.
    pub at: (f32, f32),
    pub size: (f32, f32),
    pub floating: bool,
    /// 0: the last one used.
    pub used: u64,
}

/// A monitor with what is on it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Desk {
    pub output: String,
    /// Logical size, and how many pixels each of those is.
    pub size: (f32, f32),
    pub scale: f32,
    /// The workspace it shows.
    pub active: i64,
    /// The windows of its workspaces, seen or not.
    pub windows: Vec<Placed>,
}

/// The last answers of the compositor.
static LAST: Mutex<Option<Arc<Snapshot>>> = Mutex::new(None);

/// The monitor named `output`, as it was at the last event. Doesn't ask.
pub(crate) fn desk(output: &str) -> Option<Desk> {
    let shot = LAST.lock().unwrap_or_else(|e| e.into_inner()).clone();
    shot?.desk(output)
}

/// What `output` shows is covered by a window in full screen, as of the last event.
pub(crate) fn covered_now(output: &str) -> bool {
    let shot = LAST.lock().unwrap_or_else(|e| e.into_inner()).clone();
    shot.is_some_and(|s| {
        let m = s.monitors.iter().find(|m| m["name"] == output);
        m.and_then(|m| m["activeWorkspace"]["id"].as_i64()).is_some_and(|id| s.covered(id))
    })
}

/// Ask where everything is: no event says that a window moved or changed its
/// size. Never on the UI thread.
pub(crate) fn look_again() -> Result<(), String> {
    Snapshot::read().map(drop)
}

/// The workspaces as the extension of GNOME tells them.
pub(super) fn spaces() -> Result<Value, String> {
    let shot = Snapshot::read()?;
    Ok(super::hypr::espacios::as_told(&shot.topic(&Aside::now(), desktop_id), focused_in(&shot.monitors)))
}

impl Snapshot {
    fn desk(&self, output: &str) -> Option<Desk> {
        let m = self.monitors.iter().find(|m| m["name"] == output)?;
        let num = |v: &Value| v.as_f64().unwrap_or(0.0) as f32;
        let (w, h, scale) = (num(&m["width"]), num(&m["height"]), num(&m["scale"]).max(0.1));
        let (w, h) = if m["transform"].as_i64().is_some_and(|t| t % 2 == 1) { (h, w) } else { (w, h) };
        let its: Vec<i64> = self.spaces.iter().filter(|s| s["monitor"] == m["name"]).filter_map(|s| s["id"].as_i64()).collect();
        let windows = its
            .iter()
            .flat_map(|id| self.clients(*id).map(move |c| (*id, c)))
            .filter_map(|(workspace, c)| {
                Some(Placed {
                    address: address(&c["address"])?,
                    workspace,
                    at: (num(&c["at"][0]) - num(&m["x"]), num(&c["at"][1]) - num(&m["y"])),
                    size: (num(&c["size"][0]), num(&c["size"][1])),
                    floating: c["floating"] == true,
                    used: c["focusHistoryID"].as_u64().unwrap_or(u64::MAX),
                })
            })
            .collect();
        Some(Desk {
            output: m["name"].as_str()?.to_owned(),
            size: (w / scale, h / scale),
            scale,
            active: m["activeWorkspace"]["id"].as_i64().unwrap_or(0),
            windows,
        })
    }
}

/// A popup of ours with the keyboard, and the workspace the user went to
/// meanwhile. Hyprland gives no window the focus under it, and when it closes
/// it goes back to the last one that had it, wherever that is: from there it
/// jumps to the old workspace.
struct Popup {
    open: bool,
    /// Without the keyboard: the focus never left the windows.
    quiet: bool,
    /// Where the user went, if anywhere, until the popup has been gone for a
    /// moment.
    went: Option<i64>,
    closed: Option<Instant>,
}

static POPUP: Mutex<Popup> = Mutex::new(Popup { open: false, quiet: false, went: None, closed: None });

/// The jump comes as soon as the popup lets go of the keyboard.
const JUMP: Duration = Duration::from_millis(300);

fn popup() -> std::sync::MutexGuard<'static, Popup> {
    POPUP.lock().unwrap_or_else(|e| e.into_inner())
}

/// UI thread: one of our popups has the keyboard, or none.
pub(crate) fn popup_open(open: bool) {
    let mut p = popup();
    if std::mem::replace(&mut p.open, open) != open {
        if open {
            (p.went, p.closed) = (None, None);
        } else {
            p.closed = Some(Instant::now());
        }
    }
}

/// UI thread: the popups that are open left the keyboard where it was.
pub(super) fn popup_quiet(quiet: bool) {
    popup().quiet = quiet;
}

/// What GNOME's extension says when something else takes over: whatever is
/// open closes.
pub(super) fn close_popups() {
    if popup().open {
        super::hypr::publish("ventana", json!({"que": "fuera"}));
    }
}

/// A window came to a workspace that is on screen: as on GNOME, what is open
/// closes, and the window has the focus it could not get under it.
fn came(shot: &Snapshot, c: &Value) {
    let seen = shot.monitors.iter().any(|m| m["activeWorkspace"]["address"] == c["workspace"]["address"]);
    // (What X11 apps open without a name is a menu or a tip of theirs.)
    let nameless = c["class"].as_str().is_none_or(str::is_empty);
    if !seen || nameless || c["mapped"] == false || c["hidden"] == true || !popup().open {
        return;
    }
    close_popups();
    if let Some(id) = address(&c["address"]) {
        thread::spawn(move || {
            wait_free();
            if let Err(e) = command(&format!("dispatch hl.dsp.focus({{ window = \"address:0x{id:x}\" }})")) {
                eprintln!("nosbar: Hyprland: {e}");
            }
        });
    }
}

impl Popup {
    /// The user is on `to` now. Some: Hyprland took them there as a popup
    /// closed, and this is where they were.
    fn moved(&mut self, to: i64) -> Option<i64> {
        if self.open {
            self.went = (!self.quiet).then_some(to);
            return None;
        }
        self.closed.take_if(|t| t.elapsed() < JUMP)?;
        self.went.take().filter(|n| *n != to)
    }
}

/// `workspacev2>>ADDRESS,NAME` and `focusedmonv2>>MONITOR,ADDRESS`: both end in
/// the number of a workspace that has one. Undo the jump, if it was one.
fn stay(data: &str) {
    let to = data.rsplit(',').next().and_then(|n| n.parse().ok());
    if let Some(back) = to.and_then(|n| popup().moved(n)) {
        thread::spawn(move || {
            if let Err(e) = syntax().and_then(|s| command(&s.workspace(workspace::Mode::Switch, back))) {
                eprintln!("nosbar: Hyprland: {e}");
            }
        });
    }
}

/// None of our windows has the keyboard any more, or a moment went by.
pub(crate) fn wait_free() {
    free_within(JUMP);
}

/// The same, for as long as `most`. False: one still has it.
pub(crate) fn free_within(most: Duration) -> bool {
    const ASK: &str = "repl return (function() for _, l in ipairs(hl.get_layers()) do \
        if l.keyboard_interactivity == 1 and l.namespace:find(\"^nosbar\") then return \"held\" end end return \"free\" end)()";
    let until = Instant::now() + most;
    while request(ASK).is_ok_and(|r| r.contains("held")) {
        if Instant::now() > until {
            return false;
        }
        thread::sleep(Duration::from_millis(4));
    }
    true
}

/// Bring a window forward, wherever it is.
pub(crate) fn focus_window(id: u64) -> Result<(), String> {
    // Whoever asked (the launcher, a popup) has to be gone, or it is refused.
    wait_free();
    popup().went = None;
    let shot = Snapshot::read()?;
    let c = shot.clients.iter().find(|c| address(&c["address"]) == Some(id)).ok_or("that window is gone")?;
    let window = format!("address:0x{id:x}");
    // Put away (the dock's minimize is a special workspace): back to the one
    // in use, instead of showing all that is put away.
    if c["workspace"]["type"] == "special" && shot.active > 0 {
        command(&format!("dispatch hl.dsp.window.move({{ window = \"{window}\", workspace = {}, follow = false }})", shot.active))?;
    }
    command(&format!("dispatch hl.dsp.focus({{ window = \"{window}\" }})"))
}

/// Take a window to another workspace, and stay here.
pub(crate) fn send_window(id: u64, workspace: i64) -> Result<(), String> {
    command(&format!("dispatch hl.dsp.window.move({{ window = \"address:0x{id:x}\", workspace = {workspace}, follow = false }})"))
}

#[derive(Debug, PartialEq)]
enum Event {
    Connected,
    Windows,
    Created,
    Opened(u64),
    Layout,
    Monitors,
    /// The config files were read again: monitors and input settings.
    Reloaded,
}

fn event(line: &str) -> Option<Event> {
    let (name, data) = line.split_once(">>")?;
    Some(match name {
        "createworkspacev2" => Event::Created,
        "openwindow" => Event::Opened(
            u64::from_str_radix(data.split(',').next()?.trim_start_matches("0x"), 16).ok()?,
        ),
        "focusedmonv2" => {
            // Right away, not after a folded refresh: a shortcut that opens
            // a popup reads it next.
            set_focused(data.split(',').next());
            stay(data);
            Event::Windows
        }
        // A terminal calls with its bell (kitty, on a bell of its program).
        "urgent" | "bell" => {
            let a = address(&data.into())?;
            let mut u = urgent();
            if u.1 == Some(a) || !u.0.insert(a) {
                return None;
            }
            Event::Windows
        }
        "closewindow" | "activewindowv2" => {
            let a = address(&data.into());
            let mut u = urgent();
            if name == "activewindowv2" {
                u.1 = a;
            }
            if let Some(a) = a {
                u.0.remove(&a);
            }
            Event::Windows
        }
        "workspacev2" => {
            stay(data);
            // Ours, going each to its monitor: nobody went anywhere.
            if !super::screens::placing() {
                close_popups();
            }
            Event::Windows
        }
        "destroyworkspacev2" | "moveworkspacev2" | "movewindowv2" | "fullscreen"
        | "windowtitlev2" | "pin" => Event::Windows,
        "activelayout" => Event::Layout,
        "monitoraddedv2" | "monitorremoved" => Event::Monitors,
        "configreloaded" => Event::Reloaded,
        "custom" => {
            if !super::hypr::espacios::event(data) {
                super::hypr::atajos::command(data);
            }
            return None;
        }
        _ => return None,
    })
}

/// A reload puts Hyprland back to its files. In a session that is not ours
/// they know nothing of Ajustes: the look goes on again, once the burst of
/// reloads of an editor that saves is over.
fn look_after_reload() {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static LAST: AtomicU64 = AtomicU64::new(0);
    if !crate::settings::live() || super::hypr::config::ours() {
        return;
    }
    let n = LAST.fetch_add(1, Relaxed) + 1;
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        if LAST.load(Relaxed) == n {
            super::hypr::aspecto::again();
        }
    });
}

/// The topic `shortcuts`, as i3 has it (`services/input.rs`).
fn publish_shortcuts() {
    if super::gnome::serves("atajos.lista") {
        // `hypr/atajos.rs` says them, with their names.
        return;
    }
    match request("j/binds").and_then(|r| serde_json::from_str(&r).map_err(|e| format!("binds: {e}"))) {
        Ok(binds) => crate::bus::publish("shortcuts", &json!({ "bindings": shortcuts(&binds) })),
        Err(e) => eprintln!("nosbar: Hyprland: {e}"),
    }
}

/// `j/binds` → `{keys, command, mode}` of the ones with a key.
fn shortcuts(binds: &Value) -> Vec<Value> {
    let row = |b: &Value| {
        let text = |k: &str| b[k].as_str().unwrap_or("").trim();
        let key = match (text("key"), b["keycode"].as_u64().unwrap_or(0)) {
            // The row of the numbers, whatever the layout writes with them.
            ("", code @ 10..=19) => ((code - 9) % 10).to_string(),
            ("", _) => return None,
            (k, _) if k.starts_with("mouse") => return None,
            (k, _) => k.to_owned(),
        };
        let mask = b["modmask"].as_u64().unwrap_or(0);
        let mods = [(64, "Super"), (4, "Ctrl"), (8, "Alt"), (1, "Shift")];
        let keys: Vec<&str> = mods.iter().filter(|(bit, _)| mask & bit > 0).map(|(_, n)| *n).chain([key.as_str()]).collect();
        let command = match (text("dispatcher"), text("arg")) {
            ("exec", arg) => arg.to_owned(),
            // A function of the Lua config only has what it says of itself.
            (d, _) if d.is_empty() || d.starts_with("__") => text("description").to_owned(),
            (d, arg) => format!("{d} {arg}").trim().to_owned(),
        };
        let mode = Some(text("submap")).filter(|m| !m.is_empty()).unwrap_or("default");
        (!command.is_empty()).then(|| json!({"keys": super::input::pretty_keys(&keys.join("+")), "command": command, "mode": mode}))
    };
    binds.as_array().map(Vec::as_slice).unwrap_or(&[]).iter().filter_map(row).collect()
}

/// The event socket has been connected: there is a topic to tell again.
static CONNECTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn refresh(event: Event) -> Result<(), String> {
    if event == Event::Connected {
        CONNECTED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    if matches!(event, Event::Connected | Event::Reloaded) {
        publish_shortcuts();
        super::hypr::espacios::prepare_keys();
        super::screens::forget_rules();
    }
    let event = if event == Event::Reloaded {
        super::input::after_hypr_reload();
        look_after_reload();
        Event::Monitors
    } else {
        event
    };
    if matches!(event, Event::Connected | Event::Monitors) {
        super::outputs::refresh();
    }
    if matches!(event, Event::Connected | Event::Layout | Event::Monitors) {
        super::keyboard::refresh_hypr()?;
        if event == Event::Layout {
            return Ok(());
        }
    }
    if matches!(
        event,
        Event::Connected | Event::Monitors | Event::Created | Event::Opened(_)
    ) {
        super::screens::place_later();
    }
    // The topic `privacidad` comes on another thread: one at a time.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let snapshot = Snapshot::read()?;
    if let Event::Opened(id) = event {
        if let Some(c) = snapshot
            .clients
            .iter()
            .find(|c| address(&c["address"]) == Some(id))
        {
            // The XID is unused on Wayland. Still check desktop file changes.
            super::wsicons::opened(
                c["class"].as_str().unwrap_or_default(),
                c["initialClass"].as_str().unwrap_or_default(),
                0,
            );
            came(&snapshot, c);
        }
    }
    let topic = snapshot.topic(&Aside::now(), desktop_id);
    super::notifications::set_context(topic["fullscreen"] == true, topic["sharing"] == true);
    crate::bus::publish("wm", &topic);
    Ok(())
}

/// Tell the topic `wm` again, if there is one: something of ours in it
/// changed. Not on this thread.
pub(crate) fn again() {
    if CONNECTED.load(std::sync::atomic::Ordering::Relaxed) {
        thread::spawn(|| {
            if let Err(e) = refresh(Event::Windows) {
                eprintln!("nosbar: Hyprland: {e}");
            }
        });
    }
}

/// Window events (titles, focus) come in bursts, and each refresh reads
/// every client and rebuilds the bar: one is handled at once, the ones that
/// follow within SETTLE are folded into a single refresh after it.
const SETTLE: Duration = Duration::from_millis(100);

/// An event stream that can wait for a while (the socket) or never blocks
/// (a test buffer).
trait Events: Read {
    fn wait_at_most(&self, _: Option<Duration>) {}
}

impl Events for UnixStream {
    fn wait_at_most(&self, t: Option<Duration>) {
        let _ = self.set_read_timeout(t);
    }
}

impl Events for &[u8] {}

fn listen(
    stream: impl Events,
    mut handle: impl FnMut(Event) -> Result<(), String>,
) -> Result<(), String> {
    handle(Event::Connected)?;
    let mut run = |event| {
        // A failed refresh keeps the stream: the next event tries again.
        if let Err(e) = handle(event) {
            eprintln!("nosbar: Hyprland: {e}");
        }
    };
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    let mut last: Option<Instant> = None;
    let mut folded = false;
    loop {
        match reader.read_until(b'\n', &mut line) {
            Ok(0) => return Err("event socket closed".into()),
            Ok(_) if line.ends_with(b"\n") => {
                let text = String::from_utf8_lossy(&line).into_owned();
                line.clear();
                let Some(event) = event(text.trim_end()) else { continue };
                if event == Event::Windows {
                    if last.is_some_and(|t| t.elapsed() < SETTLE) {
                        folded = true;
                        let left = SETTLE.saturating_sub(last.map_or(SETTLE, |t| t.elapsed()));
                        reader.get_ref().wait_at_most(Some(left.max(Duration::from_millis(1))));
                        continue;
                    }
                    last = Some(Instant::now());
                }
                if event != Event::Layout && folded {
                    // This refresh reads everything: nothing left folded.
                    folded = false;
                    reader.get_ref().wait_at_most(None);
                }
                run(event);
            }
            // The end of the stream in the middle of a line: the next read says so.
            Ok(_) => continue,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                reader.get_ref().wait_at_most(None);
                if std::mem::take(&mut folded) {
                    last = Some(Instant::now());
                    run(Event::Windows);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
}

fn reconnect<R: Events>(
    mut connect: impl FnMut() -> std::io::Result<R>,
    delay: Duration,
    mut handle: impl FnMut(Event) -> Result<(), String>,
    retry: impl Fn() -> bool,
) {
    loop {
        if let Err(e) = connect()
            .map_err(|e| e.to_string())
            .and_then(|stream| listen(stream, &mut handle))
        {
            eprintln!("nosbar: Hyprland: {e}");
        }
        if !retry() {
            return;
        }
        thread::sleep(delay);
    }
}

impl Wm for Hyprland {
    fn start(&self) {
        super::gnome::subscribe("privacidad", |v| {
            use std::sync::atomic::Ordering::Relaxed;
            let now = v["pantalla"] == true;
            if SHARED.swap(now, Relaxed) != now {
                again();
            }
        });
        thread::spawn(|| match directory() {
            Ok(dir) => reconnect(
                || UnixStream::connect(dir.join(".socket2.sock")),
                Duration::from_secs(1),
                refresh,
                || true,
            ),
            Err(e) => eprintln!("nosbar: Hyprland: {e}"),
        });
    }

    fn workspaces(&self) -> Result<Vec<Workspace>, String> {
        Ok(Snapshot::read()?.workspaces())
    }

    fn switch(&self, req: Request) -> Result<Option<Plan>, String> {
        let spaces = self.workspaces()?;
        let syntax = syntax()?;
        let mut plan = plan(&spaces, req, syntax, super::screens::split());
        if let Some(p) = &mut plan {
            let output = super::screens::create_on(&spaces, p.to, super::screens::split());
            if let Some(output) = output.filter(|_| req.mode == workspace::Mode::Switch) {
                let focus = syntax.focus_monitor(&output);
                if req.dry_run {
                    p.command = format!("{focus}; {}", p.command);
                } else {
                    command(&focus)?;
                }
            }
            if !req.dry_run {
                command(&p.command)?;
            }
        }
        Ok(plan)
    }
}

fn plan(spaces: &[Workspace], req: Request, syntax: Syntax, split: bool) -> Option<Plan> {
    let current = spaces.iter().position(|w| w.focused);
    // With workspaces of its own on each monitor a step stays on its monitor
    // (and stops at its last one); a number goes to any of them.
    let here = current.filter(|_| split && !matches!(req.target, workspace::Target::Number(_)));
    let own: Vec<Workspace> = spaces.iter().filter(|w| here.is_none_or(|i| w.output == spaces[i].output)).cloned().collect();
    let (to, ..) = workspace::resolve(&own, own.iter().position(|w| w.focused), req.target)?;
    if here.is_some_and(|i| super::screens::apart(spaces, spaces[i].num, to)) {
        return None;
    }
    // Resolve relative targets locally to preserve the configured limit
    // and per-output wraparound, including for moves and dry runs.
    Some(Plan {
        from: current.map_or(-1, |i| spaces[i].num),
        to,
        command: syntax.workspace(req.mode, to),
        marks: vec![],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    fn fixture() -> Snapshot {
        Snapshot {
            monitors: vec![
                json!({"name":"eDP-1","activeWorkspace":{"id":1}}),
                json!({"name":"DP-1","activeWorkspace":{"id":6}}),
            ],
            spaces: vec![
                json!({"id":8,"monitor":"DP-1"}),
                json!({"id":1,"monitor":"eDP-1","hasfullscreen":true}),
                json!({"id":6,"monitor":"DP-1","lastwindow":"0x100000001"}),
                json!({"id":-99}),
            ],
            clients: vec![
                json!({"workspace":{"id":6},"class":"kitty","address":"0xaa","focusHistoryID":0}),
                json!({"workspace":{"id":6},"initialClass":"firefox","title":"a,b","address":"0x100000001"}),
                json!({"workspace":{"id":6},"mapped":false}),
            ],
            active: 6,
        }
    }

    #[test]
    fn wm_shape_and_separate_fullscreen_contexts() {
        let t = fixture().topic(&Aside::default(), |_, _| None);
        assert_eq!(t["workspaces"].as_array().unwrap().len(), 10);
        assert_eq!(
            t["workspaces"][5],
            json!({"id":6,"windows":2,"top":1,"urgent":false,"apps":[
            {"class":"kitty","instance":"","window":170,"title":""},
            {"class":"firefox","instance":"firefox","window":4294967297u64,"title":"a,b"}]})
        );
        assert_eq!(
            t["workspaces"][7],
            json!({"id":8,"windows":0,"top":null,"urgent":false,"apps":[]})
        );
        assert_eq!(t["mode"], "default");
        assert_eq!(t["active"], 6);
        assert_eq!(t["active_empty"], false);
        // Hyprland covers the bar of a fullscreen monitor itself.
        assert_eq!(t["bar_fullscreen"], false);
        assert_eq!(t["fullscreen"], false);
        assert_eq!(t["sharing"], false);
    }

    #[test]
    fn each_monitor_says_what_it_shows_and_what_is_its_own() {
        let two = fixture().topic(&Aside { split: true, ..Aside::default() }, |_, _| None);
        assert_eq!(two["monitors"], json!({"eDP-1": {"active": 1, "from": 1, "to": 5}, "DP-1": {"active": 6, "from": 6, "to": 10}}));
        // All of them on any monitor.
        let loose = fixture().topic(&Aside::default(), |_, _| None);
        assert_eq!(loose["monitors"]["DP-1"], json!({"active": 6, "from": 1, "to": 255}));
        let mut s = fixture();
        // The panel shows one of the others until it is put in its place.
        s.monitors[0]["activeWorkspace"]["id"] = json!(8);
        assert_eq!(s.monitors(true)["eDP-1"], json!({"active": 8, "from": 1, "to": 8}));
        s.monitors.push(json!({"name": "DP-2", "activeWorkspace": {"id": 11}}));
        assert_eq!(s.monitors(true)["DP-2"], json!({"active": 11, "from": 11, "to": 11}));
        // Its bar has it to show, though it is empty and nobody is there.
        s.spaces.push(json!({"id": 11, "name": "11", "windows": 0}));
        let list = s.topic(&Aside { split: true, ..Aside::default() }, |_, _| None)["workspaces"].clone();
        assert!(list.as_array().unwrap().iter().any(|w| w["id"] == 11), "{list}");
        s.monitors.truncate(1);
        assert_eq!(s.monitors(true), serde_json::Map::new());
    }

    #[test]
    fn a_window_that_calls_marks_its_workspace_until_it_is_seen() {
        assert_eq!((event("urgent>>100000001"), urgent().0.contains(&0x1_0000_0001)), (Some(Event::Windows), true));
        let calls = |of: &Snapshot| of.topic(&Aside { urgent: urgent().0.clone(), ..Aside::default() }, |_, _| None)["workspaces"][5]["urgent"].clone();
        assert_eq!(calls(&fixture()), true);
        event("activewindowv2>>");
        assert_eq!(calls(&fixture()), true, "nothing has the focus");
        event("activewindowv2>>100000001");
        assert_eq!(calls(&fixture()), false);
        // The one in use has the attention already.
        assert_eq!((event("bell>>100000001"), calls(&fixture())), (None, json!(false)));
        event("activewindowv2>>");
        event("bell>>100000001");
        assert_eq!(calls(&fixture()), true);
        event("closewindow>>100000001");
        assert_eq!(calls(&fixture()), false);
    }

    #[test]
    fn closing_a_popup_does_not_change_of_workspace() {
        let p = |open, went, ago| Popup { open, quiet: false, went, closed: Instant::now().checked_sub(Duration::from_millis(ago)) };
        // Somebody goes to 3 with a popup open; it closes and Hyprland to 1.
        let mut m = p(true, None, 0);
        assert_eq!((m.moved(3), m.went), (None, Some(3)));
        m.open = false;
        m.closed = Some(Instant::now());
        assert_eq!((m.moved(1), m.moved(3), m.moved(5)), (Some(3), None, None));
        // Nobody went anywhere, it was a while ago, or it is the same one.
        assert_eq!(p(false, None, 0).moved(1), None);
        assert_eq!(p(false, Some(3), 1000).moved(1), None);
        assert_eq!(p(false, Some(3), 0).moved(3), None);
    }

    #[test]
    fn only_what_covers_the_monitor_is_fullscreen() {
        let mut s = fixture();
        s.clients[0]["fullscreen"] = json!(1);
        let t = |s: &Snapshot| s.topic(&Aside::default(), |_, _| None);
        assert_eq!((&t(&s)["fullscreen"], &t(&s)["fullscreen_on"]), (&json!(false), &json!([])));
        s.clients[0]["fullscreen"] = json!(2);
        assert_eq!((&t(&s)["fullscreen"], &t(&s)["fullscreen_on"]), (&json!(true), &json!(["DP-1"])));
        // Seen on the other monitor: no reason to be quiet here.
        s.active = 1;
        assert_eq!((&t(&s)["fullscreen"], &t(&s)["fullscreen_on"]), (&json!(false), &json!(["DP-1"])));
        assert_eq!(s.topic(&Aside { shared: true, ..Aside::default() }, |_, _| None)["sharing"], true);
    }

    #[test]
    fn an_app_goes_by_its_desktop_id() {
        let c = json!({"class": "install4j-burp-StartBurp", "initialClass": "burp", "title": "⠹ ~/x", "address": "0xb"});
        assert_eq!(app(&c, &mut |_, _| Some("burpsuite".into())), json!({"class": "burpsuite", "instance": "install4j-burp-StartBurp", "title": "~/x", "window": 11}));
        assert_eq!(app(&c, &mut |_, _| None)["class"], "install4j-burp-StartBurp");
        assert_eq!((quiet_title("✳ Claude Code"), quiet_title("«a»"), quiet_title("⠋⠙")), ("Claude Code".into(), "«a»".into(), String::new()));
    }

    #[test]
    fn a_pinned_window_is_of_no_workspace() {
        let mut s = fixture();
        s.clients[0]["pinned"] = json!(true);
        assert_eq!(s.topic(&Aside::default(), |_, _| None)["workspaces"][5]["windows"], 1);
    }

    #[test]
    fn a_monitor_with_its_windows() {
        let mut s = fixture();
        s.monitors[1] = json!({"name": "DP-1", "focused": true, "x": 1920, "y": 0, "width": 1600, "height": 2560, "scale": 1.25, "transform": 1, "activeWorkspace": {"id": 6}});
        s.clients[0]["at"] = json!([2000, 50]);
        s.clients[0]["size"] = json!([300, 200]);
        let d = s.desk("DP-1").unwrap();
        assert_eq!((d.output.as_str(), d.size, d.scale, d.active, d.windows.len()), ("DP-1", (2048.0, 1280.0), 1.25, 6, 2));
        assert_eq!(d.windows[0], Placed { address: 170, workspace: 6, at: (80.0, 50.0), size: (300.0, 200.0), floating: false, used: 0 });
        assert_eq!(s.desk("eDP-1").unwrap().windows, []);
        assert_eq!(s.desk("gone"), None);
    }

    #[test]
    fn a_step_stays_on_its_monitor() {
        let mut spaces = fixture().workspaces();
        let to = |spaces: &[Workspace], args: &[&str], split| plan(spaces, Request::parse(args).unwrap(), Syntax::Lua, split).map(|p| p.to);
        // The external monitor on 6, with 8 besides; the panel on 1.
        assert_eq!((to(&spaces, &["prev"], true), to(&spaces, &["prev"], false)), (None, Some(5)));
        assert_eq!((to(&spaces, &["next"], true), to(&spaces, &["3"], true)), (Some(7), Some(3)));
        for w in &mut spaces {
            w.focused = w.num == 1;
        }
        // Nothing with windows on the panel after it: a new one, and never
        // the ones of the other monitor.
        spaces[0].windows = vec![1];
        assert_eq!((to(&spaces, &["swipe_next"], true), to(&spaces, &["next_on_output"], true)), (Some(2), Some(1)));
        spaces[0].num = 5;
        assert_eq!((to(&spaces, &["swipe_next"], true), to(&spaces, &["next"], true)), (None, None));
    }

    #[test]
    fn navigation_and_dispatch() {
        let spaces = fixture().workspaces();
        assert_eq!(spaces.len(), 3);
        for (args, lua, classic) in [
            (
                vec!["next_on_output", "--move"],
                "hl.dsp.window.move({ workspace = 8 })",
                "movetoworkspace 8",
            ),
            (
                vec!["prev_on_output", "--send"],
                "hl.dsp.window.move({ workspace = 8, follow = false })",
                "movetoworkspacesilent 8",
            ),
            (
                vec!["3", "--dry-run"],
                "hl.dsp.focus({ workspace = 3 })",
                "workspace 3",
            ),
            (
                vec!["prev"],
                "hl.dsp.focus({ workspace = 5 })",
                "workspace 5",
            ),
            (
                vec!["next"],
                "hl.dsp.focus({ workspace = 7 })",
                "workspace 7",
            ),
            (
                vec!["next_on_output"],
                "hl.dsp.focus({ workspace = 8 })",
                "workspace 8",
            ),
            (
                vec!["prev_on_output"],
                "hl.dsp.focus({ workspace = 8 })",
                "workspace 8",
            ),
        ] {
            for (syntax, expected) in [(Syntax::Lua, lua), (Syntax::Classic, classic)] {
                let p = plan(&spaces, Request::parse(&args).unwrap(), syntax, false).unwrap();
                assert_eq!(p.command, format!("dispatch {expected}"));
                assert!(p.marks.is_empty());
            }
        }
    }

    #[test]
    fn select_syntax_by_release() {
        use Syntax::*;
        for (version, expected) in [
            ("0.57.0", Lua),
            ("v0.57.1-dev", Lua),
            ("1.0.0", Lua),
            ("0.56.9", Classic),
        ] {
            assert_eq!(
                Syntax::from_version(&json!({"version":version})),
                Ok(expected)
            );
        }
        assert_eq!(Syntax::from_version(&json!({"tag":"v0.48.1"})), Ok(Classic));
        assert!(Syntax::from_version(&json!({})).is_err());
    }

    #[test]
    fn focus_and_workspace_placement() {
        use Syntax::*;
        assert_eq!(
            Lua.focus_monitor("WAYLAND-1"),
            r#"dispatch hl.dsp.focus({ monitor = "WAYLAND-1" })"#
        );
        assert_eq!(
            Lua.move_workspace(6, "DP-1"),
            r#"dispatch hl.dsp.workspace.move({ workspace = 6, monitor = "DP-1" })"#
        );
        assert_eq!(Classic.focus_monitor("DP-1"), "dispatch focusmonitor DP-1");
        assert_eq!(
            Classic.move_workspace(6, "DP-1"),
            "dispatch moveworkspacetomonitor 6 DP-1"
        );
        assert_eq!(lua_string("a\"b\\c\n"), r#""a\"b\\c\010""#);
    }

    #[test]
    fn options_become_nested_lua_tables() {
        assert_eq!(option_lua("decoration:blur:enabled", "true"), "{ decoration = { blur = { enabled = true } } }");
        assert_eq!(option_lua("animations:enabled", "false"), "{ animations = { enabled = false } }");
    }

    #[test]
    fn reject_errors_for_dispatch_and_eval() {
        for command in [
            "eval hl.monitor({})",
            "dispatch hl.dsp.focus({ workspace = 2 })",
            "switchxkblayout all 0",
        ] {
            assert!(check_reply(command, "ok\n").is_ok());
            let error = check_reply(command, " error: 3 syntax error\n").unwrap_err();
            assert!(error.contains("error: 3 syntax error"));
            assert!(check_reply(command, "unknown request").is_err());
        }
        assert!(check_reply("eval hl.monitor({})", "").is_ok());
    }

    #[test]
    fn reconnect_with_event_streams() {
        let mut events = Vec::new();
        let mut messages = [
            "openwindow>>ff,1,kitty,title,more\nurgent>>ff\n",
            "activelayout>>kbd,Spanish\n",
        ]
        .into_iter();
        let retry = std::cell::Cell::new(true);
        reconnect(
            || Ok(messages.next().unwrap().as_bytes()),
            Duration::ZERO,
            |event| {
                events.push(event);
                Ok(())
            },
            || retry.replace(false),
        );
        use Event::*;
        assert_eq!(events, [Connected, Opened(255), Windows, Connected, Layout]);
    }

    #[test]
    fn the_cursor_picks_the_monitor_by_its_logical_box() {
        let wide = json!({"name": "DP-1", "x": 0, "y": 0, "width": 2560, "height": 1600, "scale": 1.6, "transform": 0});
        assert!(monitor_contains(&wide, 0.0, 0.0) && monitor_contains(&wide, 1599.0, 999.0));
        assert!(!monitor_contains(&wide, 1600.0, 10.0) && !monitor_contains(&wide, 10.0, 1000.0));
        // Rotated: 1080 wide, 1920 tall in the layout, right of the first.
        let tall = json!({"name": "HDMI-A-1", "x": 1600, "y": 0, "width": 1920, "height": 1080, "scale": 1, "transform": 1});
        assert!(monitor_contains(&tall, 1600.0 + 1079.0, 1919.0));
        assert!(!monitor_contains(&tall, 1600.0 + 1080.0, 10.0));
        assert!(!monitor_contains(&json!({"name": "x"}), 0.0, 0.0));
    }

    #[test]
    fn title_bursts_fold_into_one_refresh() {
        let (mut tx, rx) = UnixStream::pair().unwrap();
        let writer = thread::spawn(move || {
            for i in 0..6 {
                writeln!(tx, "windowtitlev2>>ff,title {i}").unwrap();
            }
            thread::sleep(Duration::from_millis(400));
            // After the burst settled: handled at once again.
            writeln!(tx, "windowtitlev2>>ff,later").unwrap();
            thread::sleep(Duration::from_millis(50));
        });
        let mut seen = Vec::new();
        let r = listen(rx, |e| {
            let first = e == Event::Connected;
            seen.push(e);
            if first { Ok(()) } else { Err("refresh failed".into()) }
        });
        writer.join().unwrap();
        assert!(r.is_err());
        use Event::*;
        // A failing refresh doesn't end the stream; six titles make two refreshes.
        assert_eq!(seen, [Connected, Windows, Windows, Windows]);
    }

    #[test]
    fn binds_are_shortcuts() {
        let b = |mask: u32, key: &str, dispatcher: &str, arg: &str| json!({"modmask": mask, "submap": "", "key": key, "keycode": 0, "dispatcher": dispatcher, "arg": arg, "description": ""});
        let mut moded = b(0, "l", "resizeactive", "10 0");
        moded["submap"] = "resize".into();
        let mut code = b(65, "", "movetoworkspace", "10");
        code["keycode"] = 19.into();
        let mut lua = b(64, "e", "__lua", "4");
        let unnamed = lua.clone();
        lua["description"] = "Files".into();
        let list = shortcuts(&json!([b(64, "Return", "exec", "kitty"), b(77, "q", "killactive", ""), moded, code, lua, unnamed, b(64, "mouse:272", "mouse", "movewindow")]));
        let got: Vec<_> = list.iter().map(|b| ["keys", "command", "mode"].map(|k| b[k].as_str().unwrap())).collect();
        assert_eq!(got, [
            ["Super+Enter", "kitty", "default"],
            ["Super+Ctrl+Alt+Shift+Q", "killactive", "default"],
            ["L", "resizeactive 10 0", "resize"],
            ["Super+Shift+0", "movetoworkspace 10", "default"],
            ["Super+E", "Files", "default"],
        ]);
        assert!(shortcuts(&json!({})).is_empty() && shortcuts(&json!([1, null, {"key": 4}])).is_empty());
    }

    #[test]
    fn reconnect_after_eof_and_parse_events() {
        let dir = std::env::temp_dir().join(format!(
            "nosbar-hypr-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_micros()
        ));
        std::fs::create_dir(&dir).unwrap();
        let listener = UnixListener::bind(dir.join(".socket2.sock")).unwrap();
        let requests = UnixListener::bind(dir.join(".socket.sock")).unwrap();
        let server = thread::spawn(move || {
            for msg in [
                "bad\nother>>foo\nworkspacev2>>6,6\nactivelayout>>kbd,English (US)\n",
                "monitoraddedv2>>2,DP-1,Panel\nclosewindow>>abcdef\nconfigreloaded>>\n",
            ] {
                let (mut s, _) = listener.accept().unwrap();
                let (mut r, _) = requests.accept().unwrap();
                let mut buf = [0; 9];
                r.read_exact(&mut buf).unwrap();
                assert_eq!(&buf, b"j/clients");
                r.write_all(b"[]").unwrap();
                s.write_all(msg.as_bytes()).unwrap();
            }
        });
        let mut seen = Vec::new();
        let retry = std::cell::Cell::new(true);
        reconnect(
            || UnixStream::connect(dir.join(".socket2.sock")),
            Duration::ZERO,
            |e| {
                if e == Event::Connected {
                    assert_eq!(request_at(&dir, "j/clients").unwrap(), "[]");
                }
                seen.push(e);
                Ok(())
            },
            || retry.replace(false),
        );
        server.join().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        use Event::*;
        assert_eq!(
            seen,
            [Connected, Windows, Layout, Connected, Monitors, Windows, Reloaded]
        );
    }
}
