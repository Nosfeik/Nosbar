//! i3 IPC (no i3-msg): workspaces 1-5 and the binding mode,
//! all driven by subscribed events.

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ChangeWindowAttributesAux, ConnectionExt, EventMask};
use x11rb::rust_connection::RustConnection;

const WORKSPACES: i64 = 10;
const MAGIC: &[u8] = b"i3-ipc";
const RUN_COMMAND: u32 = 0;
const SUBSCRIBE: u32 = 2;
const GET_OUTPUTS: u32 = 3;
const GET_TREE: u32 = 4;
const GET_BINDING_STATE: u32 = 12;
const EVENT_WORKSPACE: u32 = 0x8000_0000;
const EVENT_OUTPUT: u32 = 0x8000_0001;
const EVENT_MODE: u32 = 0x8000_0002;
const EVENT_WINDOW: u32 = 0x8000_0003;
const EVENT_SHUTDOWN: u32 = 0x8000_0006;

static MODE: Mutex<String> = Mutex::new(String::new());
/// The bar's gaps from `set_bar_gaps`. Only without the generated include
/// (normally the include carries the gaps, see `screens`).
static BAR_GAPS: Mutex<BarGaps> = Mutex::new(BarGaps { want: None, side: None });

struct BarGaps {
    /// Position and reserved size (logical px) last asked for, re-applied
    /// after a config reload.
    want: Option<(String, f32)>,
    /// The side i3 took the gap on: only after it said yes.
    side: Option<String>,
}

fn socket_path() -> Option<PathBuf> {
    if crate::session::is_wayland() {
        return None;
    }
    // A stale I3SOCK (inherited from an older i3) refuses connections.
    if let Some(p) = std::env::var_os("I3SOCK")
        .map(PathBuf::from)
        .filter(|p| UnixStream::connect(p).is_ok())
    {
        return Some(p);
    }
    // i3 puts its socket at $XDG_RUNTIME_DIR/i3/ipc-socket.<pid>
    let mut dirs = Vec::new();
    if let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR") {
        dirs.push(PathBuf::from(rt).join("i3"));
    }
    if let Ok(entries) = std::fs::read_dir("/tmp") {
        let user = std::env::var("USER").unwrap_or_default();
        dirs.extend(entries.flatten().map(|e| e.path()).filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&format!("i3-{user}")))
        }));
    }
    let sockets: Vec<_> = dirs
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flat_map(|rd| rd.flatten())
        .filter(|e| e.file_name().to_string_lossy().starts_with("ipc-socket"))
        .collect();
    // After a crash or a new login the old ipc-socket.<pid> stays behind and
    // refuses connections: prefer the one whose pid is a running i3.
    let alive = |e: &std::fs::DirEntry| {
        e.file_name()
            .to_string_lossy()
            .rsplit('.')
            .next()
            .and_then(|pid| std::fs::read_to_string(format!("/proc/{pid}/comm")).ok())
            .is_some_and(|comm| comm.trim() == "i3")
    };
    let newest = |list: Vec<&std::fs::DirEntry>| {
        list.into_iter()
            .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
            .map(|e| e.path())
    };
    newest(sockets.iter().filter(|e| alive(e)).collect())
        .or_else(|| newest(sockets.iter().collect()))
}

fn send(stream: &mut UnixStream, kind: u32, payload: &[u8]) -> std::io::Result<()> {
    let mut msg = Vec::with_capacity(14 + payload.len());
    msg.extend_from_slice(MAGIC);
    msg.extend_from_slice(&(payload.len() as u32).to_ne_bytes());
    msg.extend_from_slice(&kind.to_ne_bytes());
    msg.extend_from_slice(payload);
    stream.write_all(&msg)
}

fn recv(stream: &mut UnixStream) -> std::io::Result<(u32, Vec<u8>)> {
    let mut header = [0u8; 14];
    stream.read_exact(&mut header)?;
    if &header[..6] != MAGIC {
        return Err(std::io::Error::other("bad i3 ipc magic"));
    }
    let len = u32::from_ne_bytes(header[6..10].try_into().unwrap_or_default()) as usize;
    let kind = u32::from_ne_bytes(header[10..14].try_into().unwrap_or_default());
    let mut payload = vec![0u8; len];
    stream.read_exact(&mut payload)?;
    Ok((kind, payload))
}

fn request(kind: u32, payload: &str) -> std::io::Result<Vec<u8>> {
    let path = socket_path().ok_or_else(|| std::io::Error::other("i3 socket not found"))?;
    let mut s = UnixStream::connect(path)?;
    send(&mut s, kind, payload.as_bytes())?;
    Ok(recv(&mut s)?.1)
}

pub fn run_command(cmd: &str) -> Result<(), String> {
    let reply = request(RUN_COMMAND, cmd).map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_slice(&reply).map_err(|e| e.to_string())?;
    match v
        .as_array()
        .and_then(|a| a.iter().find(|r| r["success"] != true))
    {
        Some(fail) => Err(fail["error"]
            .as_str()
            .unwrap_or("i3 command failed")
            .to_string()),
        None => Ok(()),
    }
}

pub fn start() {
    thread::spawn(|| loop {
        if let Err(e) = event_loop() {
            eprintln!("nosbar: i3: {e}");
        }
        thread::sleep(Duration::from_secs(1));
    });
}

fn event_loop() -> std::io::Result<()> {
    let path = socket_path().ok_or_else(|| std::io::Error::other("i3 socket not found"))?;
    let mut events = UnixStream::connect(path)?;
    send(
        &mut events,
        SUBSCRIBE,
        br#"["workspace","output","window","mode","shutdown"]"#,
    )?;
    recv(&mut events)?; // {"success":true}
    // Workspaces on the wrong monitor since the last run (or a restart).
    super::screens::place_later();
                        // A restarted bar may inherit passthrough with the pointer already outside.
    let binding_state: Value = serde_json::from_slice(&request(GET_BINDING_STATE, "")?)?;
    *MODE.lock().unwrap_or_else(|e| e.into_inner()) = binding_state["name"]
        .as_str()
        .unwrap_or("default")
        .to_string();
    let mut pointer = PointerWatch::new().map_err(std::io::Error::other)?;
    refresh(&mut pointer);
    loop {
        // Queries can queue crossing events while waiting for their replies.
        let mut crossed = false;
        while pointer
            .conn
            .poll_for_event()
            .map_err(std::io::Error::other)?
            .is_some()
        {
            crossed = true;
        }
        if crossed {
            refresh(&mut pointer);
            continue;
        }
        let mut fds = [
            libc::pollfd {
                fd: events.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: pointer.conn.stream().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // Block indefinitely: no timer, thread wakeups or pointer queries at idle.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) };
        if ready < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        if fds[1].revents != 0 {
            // Drain X events before blocking again (also detects a disconnected X server).
            while pointer
                .conn
                .poll_for_event()
                .map_err(std::io::Error::other)?
                .is_some()
            {}
            refresh(&mut pointer);
        }
        if fds[0].revents == 0 {
            continue;
        }
        let (kind, payload) = recv(&mut events)?;
        match kind {
            EVENT_MODE => {
                let v: Value = serde_json::from_slice(&payload).unwrap_or_default();
                *MODE.lock().unwrap_or_else(|e| e.into_inner()) =
                    v["change"].as_str().unwrap_or("default").to_string();
                refresh(&mut pointer);
            }
            EVENT_SHUTDOWN => return Ok(()), // i3 restart/exit: reconnect
            EVENT_OUTPUT => {
                super::screens::place_later();
                refresh(&mut pointer);
            }
            EVENT_WORKSPACE if is_change(&payload, "init") => {
                // Created on the wrong side (a window rule, `move container`).
                super::screens::place_later();
                refresh(&mut pointer);
            }
            EVENT_WINDOW => {
                // A new window may come from an app just installed or updated,
                // or bring the `_NET_WM_ICON` a workspace icon was missing.
                let v: Value = serde_json::from_slice(&payload).unwrap_or_default();
                if v["change"] == "new" {
                    let props = &v["container"]["window_properties"];
                    super::wsicons::opened(
                        props["class"].as_str().unwrap_or(""),
                        props["instance"].as_str().unwrap_or(""),
                        v["container"]["window"].as_u64().unwrap_or(0) as u32,
                    );
                }
                refresh(&mut pointer);
            }
            _ if is_reload(kind, &payload) => {
                // A reload resets `gaps left/top` to the config's 0, so windows
                // slide under the bar: put back the gaps of the current position.
                // Gap commands don't emit a reload, so this can't loop.
                let pos = BAR_GAPS.lock().unwrap_or_else(|e| e.into_inner()).want.clone();
                if let Some((pos, reserved)) = pos {
                    if let Err(e) = set_bar_gaps(&pos, reserved) {
                        eprintln!("nosbar: gaps after reload: {e}");
                    }
                }
                super::input::after_i3_reload();
                refresh(&mut pointer);
            }
            _ => refresh(&mut pointer),
        }
    }
}

fn is_change(payload: &[u8], change: &str) -> bool {
    serde_json::from_slice::<Value>(payload).is_ok_and(|v| v["change"] == change)
}

/// i3 announces a config reload (`i3-msg reload`) as a workspace event
/// with change "reload" (there is no separate config event).
fn is_reload(kind: u32, payload: &[u8]) -> bool {
    kind == EVENT_WORKSPACE
        && serde_json::from_slice::<Value>(payload).is_ok_and(|v| v["change"] == "reload")
}

#[derive(Default)]
struct TreeInfo {
    windows: [u32; WORKSPACES as usize],
    /// Windows of each workspace in tree order (`app` objects).
    apps: [Vec<Value>; WORKSPACES as usize],
    /// Index in `apps` of the window that had the focus last.
    top: [Option<usize>; WORKSPACES as usize],
    active: i64,
    /// The focused workspace shows a fullscreen window (or one is global).
    fullscreen: bool,
}

/// Any container below this node in fullscreen (1 = output, 2 = global).
/// The node itself is not checked: i3 reports every workspace with
/// `fullscreen_mode: 1`.
fn has_fullscreen(node: &Value, min_mode: u64) -> bool {
    ["nodes", "floating_nodes"]
        .iter()
        .filter_map(|k| node[*k].as_array())
        .flatten()
        .any(|c| {
            (c["type"] == "con" && c["fullscreen_mode"].as_u64().unwrap_or(0) >= min_mode)
                || has_fullscreen(c, min_mode)
        })
}

/// The bar steps aside (Ajustes → autohide) when the workspace shown on its
/// own monitor has a fullscreen window, or one is global. A fullscreen
/// window on the other monitor doesn't count, wherever the focus is.
/// `bar_output`: i3's primary output (the bar lives there); without it, or
/// if i3 doesn't have it, the focused workspace decides (`focused_fullscreen`).
fn bar_fullscreen(tree: &Value, bar_output: Option<&str>, focused_fullscreen: bool) -> bool {
    let children = |n: &Value| -> Vec<Value> {
        ["nodes", "floating_nodes"]
            .iter()
            .filter_map(|k| n[*k].as_array())
            .flatten()
            .cloned()
            .collect()
    };
    let outputs: Vec<Value> = children(tree)
        .into_iter()
        .filter(|o| o["type"] == "output" && o["name"] != "__i3")
        .collect();
    // Global fullscreen covers every output.
    let global = outputs.iter().any(|o| has_fullscreen(o, 2));
    let Some(output) = bar_output.and_then(|name| outputs.iter().find(|o| o["name"] == name)) else {
        return focused_fullscreen;
    };
    let shown = children(output)
        .into_iter()
        .filter(|c| c["type"] == "con")
        .find_map(|content| {
            let id = content["focus"][0].as_u64()?;
            children(&content).into_iter().find(|w| w["type"] == "workspace" && w["id"].as_u64() == Some(id))
        });
    global || shown.is_some_and(|ws| has_fullscreen(&ws, 1))
}

/// i3's primary output (GET_OUTPUTS), if any.
fn primary_output() -> Option<String> {
    let reply = request(GET_OUTPUTS, "").ok()?;
    let v: Value = serde_json::from_slice(&reply).ok()?;
    v.as_array()?
        .iter()
        .find(|o| o["primary"] == true && o["active"] == true)
        .and_then(|o| o["name"].as_str())
        .map(str::to_owned)
}

fn count_windows(node: &Value) -> u32 {
    let own = u32::from(node["window"].is_u64());
    let children = ["nodes", "floating_nodes"]
        .iter()
        .filter_map(|k| node[*k].as_array())
        .flatten()
        .map(count_windows)
        .sum::<u32>();
    own + children
}

fn children(node: &Value) -> impl Iterator<Item = &Value> {
    ["nodes", "floating_nodes"]
        .into_iter()
        .filter_map(|k| node[k].as_array())
        .flatten()
}

/// Every window below `node`, in tree order (tiling, then floating).
fn leaves<'a>(node: &'a Value, out: &mut Vec<&'a Value>) {
    if node["window"].is_u64() {
        out.push(node);
    }
    for c in children(node) {
        leaves(c, out);
    }
}

/// The window that had the focus last below `node`: i3 keeps each
/// container's children in focus order (`focus`, most recent first), tiling
/// and floating alike, so following the first entry down gives the last
/// used window, including right after the bar starts.
fn last_focused(node: &Value) -> Option<&Value> {
    if node["window"].is_u64() {
        return Some(node);
    }
    let by_focus = node["focus"].as_array().into_iter().flatten().filter_map(|id| {
        children(node).find(|c| c["id"] == *id)
    });
    // Children missing from `focus` (shouldn't happen) come after.
    by_focus.chain(children(node)).find_map(last_focused)
}

/// The `apps` entry of one window: what the bar's icon and tooltip need.
fn app(node: &Value) -> Value {
    let props = &node["window_properties"];
    json!({
        "class": props["class"].as_str().unwrap_or(""),
        "instance": props["instance"].as_str().unwrap_or(""),
        "title": node["name"].as_str().unwrap_or(""),
        "window": node["window"],
    })
}

fn find_focused(node: &Value) -> Option<&Value> {
    if node["focused"] == true {
        return Some(node);
    }
    ["nodes", "floating_nodes"]
        .iter()
        .filter_map(|k| node[*k].as_array())
        .flatten()
        .find_map(find_focused)
}

fn walk(node: &Value, info: &mut TreeInfo) {
    if node["type"] == "workspace" {
        let num = node["num"].as_i64().unwrap_or(-1);
        if (1..=WORKSPACES).contains(&num) {
            let i = (num - 1) as usize;
            info.windows[i] = count_windows(node);
            let mut windows = Vec::new();
            leaves(node, &mut windows);
            let top = last_focused(node).map(|w| &w["window"]);
            info.top[i] = windows.iter().position(|w| Some(&w["window"]) == top);
            info.apps[i] = windows.into_iter().map(app).collect();
        }
        if find_focused(node).is_some() {
            info.active = num;
            info.fullscreen |= has_fullscreen(node, 1);
        }
        // Global fullscreen (mode 2) covers every output.
        info.fullscreen |= has_fullscreen(node, 2);
        return;
    }
    for child in ["nodes", "floating_nodes"]
        .iter()
        .filter_map(|k| node[*k].as_array())
        .flatten()
    {
        walk(child, info);
    }
}

/// VMware with open-vm-tools grabs only inside its console and releases outside.
/// Passthrough there swallowed host Super+N after release (host-gui tests 3/10).
fn is_vm_console(class: &str, title: &str) -> bool {
    let c = class.to_ascii_lowercase();
    c == "virtualbox machine"
        // Qt changes WM_CLASS after mapping; i3 can retain the initial class.
        // Dialogs and the mini-toolbar also use VirtualBoxVM, without this title.
        || (c == "virtualboxvm" && title.ends_with("- Oracle VirtualBox"))
        || c == "virt-manager"
        || c == "virt-viewer"
        || c == "remote-viewer"
        || c.starts_with("qemu")
}

fn focused_vm(tree: &Value) -> Option<u32> {
    let node = find_focused(tree)?;
    is_vm_console(
        node["window_properties"]["class"].as_str().unwrap_or(""),
        node["name"].as_str().unwrap_or(""),
    )
    .then(|| {
        node["window"]
            .as_u64()
            .and_then(|id| u32::try_from(id).ok())
    })
    .flatten()
}

struct PointerWatch {
    conn: RustConnection,
    client: Option<u32>,
    frame: Option<u32>,
}

impl PointerWatch {
    fn new() -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let (conn, _) = x11rb::connect(None)?;
        Ok(Self {
            conn,
            client: None,
            frame: None,
        })
    }

    fn inside(&mut self, client: Option<u32>) -> bool {
        if self.client != client {
            if let Some(frame) = self.frame.take() {
                // A closed frame may already be gone; consume BadWindow locally.
                if let Ok(cookie) = self.conn.change_window_attributes(
                    frame,
                    &ChangeWindowAttributesAux::new().event_mask(EventMask::NO_EVENT),
                ) {
                    let _ = cookie.check();
                }
            }
            self.client = client;
        }
        let Some(client) = client else {
            return false;
        };
        if self.frame.is_none() {
            // Core Enter/Leave on i3's frame includes the decoration and child
            // crossings. Unlike root motion it costs nothing for unrelated mouse
            // movement, and unlike polling it has no idle wakeups. Query again in
            // sync_passthrough on every IPC/crossing event (host-gui test 9).
            // Private Xvfb+i3 probe: 10s each without a VM, inside, and outside:
            // 0ms scheduler CPU and 0 context switches in all three idle samples.
            let Some(frame) = self
                .conn
                .query_tree(client)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| r.parent)
            else {
                return false;
            };
            let selected = self
                .conn
                .change_window_attributes(
                    frame,
                    &ChangeWindowAttributesAux::new()
                        .event_mask(EventMask::ENTER_WINDOW | EventMask::LEAVE_WINDOW),
                )
                .ok()
                .is_some_and(|c| c.check().is_ok());
            if !selected {
                return false;
            }
            self.frame = Some(frame);
        }
        let frame = self.frame.unwrap();
        // Query the root child as well: an overlay (e.g. the bar) can cover the
        // frame without changing the focused i3 container.
        self.conn
            .query_tree(frame)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| self.conn.query_pointer(r.root).ok()?.reply().ok())
            .is_some_and(|p| p.same_screen && p.child == frame)
    }
}

fn passthrough_command(vm: bool, inside: bool, mode: &str) -> Option<&'static str> {
    match (vm && inside, mode) {
        (true, "" | "default") => Some("mode passthrough"),
        (false, "passthrough") => Some("mode default"),
        _ => None,
    }
}

fn sync_passthrough(tree: &Value, mode: &str, pointer: &mut PointerWatch) {
    let vm = focused_vm(tree);
    let inside = pointer.inside(vm);
    if let Some(command) = passthrough_command(vm.is_some(), inside, mode) {
        let _ = run_command(command);
    }
}

fn refresh(pointer: &mut PointerWatch) {
    let Ok(tree) = request(GET_TREE, "") else {
        return;
    };
    let Ok(tree) = serde_json::from_slice::<Value>(&tree) else {
        return;
    };
    let mut info = TreeInfo::default();
    walk(&tree, &mut info);
    let mode = MODE.lock().unwrap_or_else(|e| e.into_inner()).clone();
    sync_passthrough(&tree, &mode, pointer);
    let workspaces: Vec<Value> = (1..=WORKSPACES)
        .map(|id| {
            let i = (id - 1) as usize;
            json!({
                "id": id,
                "windows": info.windows[i],
                "apps": std::mem::take(&mut info.apps[i]),
                "top": info.top[i],
            })
        })
        .collect();
    let active_empty =
        !(1..=WORKSPACES).contains(&info.active) || info.windows[(info.active - 1) as usize] == 0;
    let sharing = super::notify_policy::sharing_in_tree(&tree);
    // Do-not-disturb keeps following the focused workspace.
    super::notifications::set_context(info.fullscreen, sharing);
    let bar_fs = bar_fullscreen(&tree, primary_output().as_deref(), info.fullscreen);
    crate::bus::publish(
        "wm",
        &json!({
            "workspaces": workspaces,
            "active": info.active,
            "active_empty": active_empty,
            "fullscreen": info.fullscreen,
            "bar_fullscreen": bar_fs,
            "sharing": sharing,
            "mode": if mode.is_empty() { "default".to_string() } else { mode },
        }),
    );
}

/// Apply the bar's reserved space without opening any windows. The UI calls
/// this after choosing a position: `reserved` logical px (53 left or 35 top,
/// as in bar-daemon, times the bar size). Persistence is separate so
/// `bar default` need not overwrite the preference.
pub fn set_bar_gaps(pos: &str, reserved: f32) -> Result<(), String> {
    if crate::session::is_wayland() {
        return Ok(());
    }
    let gap = crate::ui::scale::i3_gap(reserved);
    apply_gaps(&BAR_GAPS, pos, gap, reserved, gap_side_file().as_deref(), run_command)
}

/// `set_bar_gaps` with its state, file and i3 command passed in.
fn apply_gaps(
    state: &Mutex<BarGaps>,
    pos: &str,
    gap: impl std::fmt::Display,
    reserved: f32,
    file: Option<&std::path::Path>,
    run: impl FnOnce(&str) -> Result<(), String>,
) -> Result<(), String> {
    // Held across the command and the file: two calls can't both start
    // from one side, nor write the file in the other order.
    let mut gaps = state.lock().unwrap_or_else(|e| e.into_inner());
    // The side this bar (or the one before it in this i3) took.
    let previous = gaps.side.clone().or_else(|| {
        let text = std::fs::read_to_string(file?).ok()?;
        Some(text.trim().to_owned())
    });
    let command = gaps_command(pos, gap, previous.as_deref())?;
    gaps.want = Some((pos.to_owned(), reserved));
    run(&command)?;
    // Only now: a refused command leaves the old side to clear next time.
    gaps.side = Some(pos.to_owned());
    if let Some(f) = file {
        if let Err(e) = crate::settings::write_atomic(f, pos) {
            eprintln!("nosbar: i3 gap side: {e}");
        }
    }
    Ok(())
}

/// Where the side of the bar's gap is kept for a restarted bar: the
/// runtime dir lives as long as the login, like i3's runtime gaps, and
/// the name carries the i3 instance (its socket), so two i3 sessions of
/// one user don't share it.
fn gap_side_file() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    let socket = socket_path()?;
    dir.is_absolute().then(|| dir.join(gap_side_name(&socket)))
}

/// `/run/user/1000/i3/ipc-socket.812` -> `nosbar-i3-bar-side.run_user_1000_i3_ipc-socket.812`.
fn gap_side_name(socket: &std::path::Path) -> String {
    let id: String = socket
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-') { c } else { '_' })
        .collect();
    format!("nosbar-i3-bar-side.{}", id.trim_start_matches('_'))
}

/// The bar's gap on `pos`, and 0 only on the side it just left: the user's
/// own gaps on the other sides stay.
fn gaps_command(pos: &str, gap: impl std::fmt::Display, previous: Option<&str>) -> Result<String, String> {
    const SIDES: [&str; 4] = ["left", "top", "right", "bottom"];
    if !SIDES.contains(&pos) {
        return Err("bar: position must be 'left', 'top', 'right' or 'bottom'".into());
    }
    let mut command = format!("gaps {pos} all set {gap}");
    if let Some(old) = previous.filter(|p| *p != pos && SIDES.contains(p)) {
        command.push_str(&format!("; gaps {old} all set 0"));
    }
    Ok(command)
}

/// Read the old daemon's preference; the UI owns the current position and
/// resolves `bar default <fallback>` and `bar toggle` against it.
pub fn saved_bar_position() -> Option<String> {
    let text = std::fs::read_to_string(super::util::cache_dir().join("bar-position")).ok()?;
    let pos = text.trim();
    matches!(pos, "left" | "top" | "right" | "bottom").then(|| pos.to_owned())
}

/// Remember an explicit position or toggle in the same cache file as before.
pub fn remember_bar_position(pos: &str) -> Result<(), String> {
    if !matches!(pos, "left" | "top" | "right" | "bottom") {
        return Err("bar: position must be 'left', 'top', 'right' or 'bottom'".into());
    }
    let dir = super::util::cache_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("bar-position"), pos).map_err(|e| e.to_string())
}

/// The loaded config (GET_CONFIG): `{config, included_configs:[{path, raw_contents, ...}]}`.
pub fn get_config() -> Result<Value, String> {
    const GET_CONFIG: u32 = 9;
    let reply = request(GET_CONFIG, "").map_err(|e| e.to_string())?;
    serde_json::from_slice(&reply).map_err(|e| e.to_string())
}

/// Full layout tree (GET_TREE) as JSON.
pub fn tree() -> Result<Value, String> {
    let reply = request(GET_TREE, "").map_err(|e| e.to_string())?;
    serde_json::from_slice(&reply).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaps_clear_only_the_side_the_bar_left() {
        assert_eq!(gaps_command("left", 53, None).unwrap(), "gaps left all set 53");
        assert_eq!(gaps_command("left", 53, Some("left")).unwrap(), "gaps left all set 53");
        assert_eq!(gaps_command("top", 35, Some("left")).unwrap(), "gaps top all set 35; gaps left all set 0");
        assert_eq!(gaps_command("top", 35, Some("bogus")).unwrap(), "gaps top all set 35");
        assert!(gaps_command("middle", 35, None).is_err());
    }

    #[test]
    fn the_gap_file_follows_the_side_i3_took() {
        let dir = std::env::temp_dir().join(format!("nosbar-i3-gaps-{}", std::process::id()));
        let file = dir.join("side");
        let state = || Mutex::new(BarGaps { want: None, side: None });
        let read = || std::fs::read_to_string(&file).unwrap();
        let st = state();
        apply_gaps(&st, "left", 53, 53.0, Some(&file), |_| Ok(())).unwrap();
        assert_eq!(read(), "left");
        // Refused: the file and the side stay on the old one.
        let refused = apply_gaps(&st, "top", 35, 35.0, Some(&file), |_| Err("no".into()));
        assert!(refused.is_err());
        assert_eq!((read().as_str(), st.lock().unwrap().side.as_deref()), ("left", Some("left")));
        // A restarted bar starts from the file.
        let fresh = state();
        let mut sent = String::new();
        apply_gaps(&fresh, "top", 35, 35.0, Some(&file), |c| {
            sent = c.to_owned();
            Ok(())
        })
        .unwrap();
        assert_eq!(sent, "gaps top all set 35; gaps left all set 0");
        // Changes racing from several threads: the file ends on the side
        // the last command gave i3.
        let st = std::sync::Arc::new(state());
        let threads: Vec<_> = (0..16)
            .map(|i| {
                let (st, file) = (st.clone(), file.clone());
                std::thread::spawn(move || {
                    let pos = ["left", "top", "right", "bottom"][i % 4];
                    apply_gaps(&st, pos, 10, 10.0, Some(&file), |_| {
                        std::thread::sleep(std::time::Duration::from_millis((i as u64 * 7) % 5));
                        Ok(())
                    })
                    .unwrap();
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(Some(read().as_str()), st.lock().unwrap().side.as_deref());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_i3_keeps_its_own_gap_side() {
        let a = gap_side_name(std::path::Path::new("/run/user/1000/i3/ipc-socket.812"));
        let b = gap_side_name(std::path::Path::new("/run/user/1000/i3/ipc-socket.4407"));
        assert_eq!(a, "nosbar-i3-bar-side.run_user_1000_i3_ipc-socket.812");
        assert_ne!(a, b);
        assert!(!gap_side_name(std::path::Path::new("/tmp/i3 x/../s")).contains('/'));
    }

    fn tree(fs: u64, focused_ws: i64) -> Value {
        let ws = |num: i64, child_fs: u64| {
            json!({"type": "workspace", "num": num, "fullscreen_mode": 1, "nodes": [
                {"type": "con", "window": 1, "fullscreen_mode": child_fs,
                 "focused": num == focused_ws, "nodes": [], "floating_nodes": []}
            ], "floating_nodes": []})
        };
        json!({"type": "root", "nodes": [{"type": "output", "nodes": [
            {"type": "con", "nodes": [ws(1, 0), ws(4, fs)], "floating_nodes": []}
        ], "floating_nodes": []}], "floating_nodes": []})
    }

    fn info(t: &Value) -> TreeInfo {
        let mut i = TreeInfo::default();
        walk(t, &mut i);
        i
    }

    #[test]
    fn reload_is_a_workspace_event() {
        assert!(is_reload(EVENT_WORKSPACE, br#"{"change":"reload"}"#));
        assert!(!is_reload(EVENT_WORKSPACE, br#"{"change":"focus"}"#));
        assert!(!is_reload(EVENT_MODE, br#"{"change":"reload"}"#));
        assert!(!is_reload(EVENT_WORKSPACE, b"not json"));
    }

    #[test]
    fn vm_console_classes() {
        for class in [
            "VirtualBox Machine",
            "virt-manager",
            "virt-viewer",
            "remote-viewer",
            "qemu-system-x86_64",
        ] {
            assert!(is_vm_console(class, "guest"));
        }
        for class in ["Vmware", "kitty", "VirtualBox Manager"] {
            assert!(!is_vm_console(class, "guest"));
        }
        assert!(is_vm_console(
            "VirtualBoxVM",
            "Kali [Running] - Oracle VirtualBox"
        ));
        for title in ["", "Settings", "Kali - Oracle VirtualBox - Settings"] {
            assert!(!is_vm_console("VirtualBoxVM", title));
        }
    }

    #[test]
    fn pointer_and_mode_policy() {
        assert_eq!(
            passthrough_command(true, true, "default"),
            Some("mode passthrough")
        );
        assert_eq!(
            passthrough_command(true, true, ""),
            Some("mode passthrough")
        );
        // Outside + mode default must stay default, including a mode IPC event.
        assert_eq!(passthrough_command(true, false, "default"), None);
        assert_eq!(
            passthrough_command(true, false, "passthrough"),
            Some("mode default")
        );
        assert_eq!(
            passthrough_command(false, true, "passthrough"),
            Some("mode default")
        );
        assert_eq!(passthrough_command(true, true, "passthrough"), None);
        for inside in [false, true] {
            assert_eq!(passthrough_command(true, inside, "resize"), None);
        }
    }

    #[test]
    fn focused_console_uses_i3_title_and_actual_focus() {
        let mut t = json!({"nodes": [], "floating_nodes": [{
            "focused": true, "window": 42, "name": "Kali - Oracle VirtualBox",
            "window_properties": {"class": "VirtualBoxVM"}
        }]});
        assert_eq!(focused_vm(&t), Some(42));
        t["floating_nodes"][0]["name"] = json!("");
        assert_eq!(focused_vm(&t), None);
        t["floating_nodes"][0]["window_properties"]["class"] = json!("qemu");
        t["floating_nodes"][0]["focused"] = json!(false);
        assert_eq!(focused_vm(&t), None);
    }

    #[test]
    fn workspace_fullscreen_flag_alone_is_ignored() {
        assert!(!info(&tree(0, 4)).fullscreen);
    }

    #[test]
    fn fullscreen_window_on_focused_workspace() {
        let i = info(&tree(1, 4));
        assert_eq!(i.active, 4);
        assert!(i.fullscreen);
    }

    #[test]
    fn fullscreen_window_on_other_workspace() {
        assert!(!info(&tree(1, 1)).fullscreen);
    }

    /// eDP-1 shows `edp_ws`, HDMI-1-0 shows `ext_ws`; `fs` = (workspace, mode)
    /// of the one fullscreen window; `focus` = focused workspace.
    fn two_monitors(edp_ws: i64, ext_ws: i64, fs: Option<(i64, u64)>, focus: i64) -> Value {
        let ws = |num: i64| {
            let mode = fs.filter(|(n, _)| *n == num).map_or(0, |(_, m)| m);
            json!({"type": "workspace", "id": num as u64 * 100, "num": num, "fullscreen_mode": 1,
                   "nodes": [{"type": "con", "window": num, "fullscreen_mode": mode, "focused": num == focus,
                              "nodes": [], "floating_nodes": []}], "floating_nodes": []})
        };
        let output = |name: &str, shown: i64, all: &[i64]| {
            json!({"type": "output", "name": name, "floating_nodes": [], "nodes": [
                {"type": "dockarea", "nodes": [], "floating_nodes": []},
                {"type": "con", "focus": [shown as u64 * 100], "floating_nodes": [],
                 "nodes": all.iter().map(|n| ws(*n)).collect::<Vec<_>>()}]})
        };
        json!({"type": "root", "floating_nodes": [], "nodes": [
            {"type": "output", "name": "__i3", "nodes": [], "floating_nodes": []},
            output("eDP-1", edp_ws, &[2, 3]),
            output("HDMI-1-0", ext_ws, &[6, 7]),
        ]})
    }

    fn bar_fs(t: &Value, bar: Option<&str>) -> bool {
        bar_fullscreen(t, bar, info(t).fullscreen)
    }

    #[test]
    fn fullscreen_on_the_other_monitor_keeps_the_bar() {
        // Bar on the laptop, fullscreen on the external: stays, wherever the focus is.
        for focus in [6, 2] {
            let t = two_monitors(2, 6, Some((6, 1)), focus);
            assert!(!bar_fs(&t, Some("eDP-1")), "focus {focus}");
        }
        // Fullscreen on the laptop's visible workspace: hides, even with the focus outside.
        for focus in [2, 6] {
            let t = two_monitors(2, 6, Some((2, 1)), focus);
            assert!(bar_fs(&t, Some("eDP-1")), "focus {focus}");
        }
        // The fullscreen window is on a hidden workspace of the laptop: stays.
        assert!(!bar_fs(&two_monitors(2, 6, Some((3, 1)), 2), Some("eDP-1")));
        // Global fullscreen covers the bar too.
        assert!(bar_fs(&two_monitors(2, 6, Some((6, 2)), 6), Some("eDP-1")));
    }

    #[test]
    fn primary_on_the_external_turns_it_around() {
        assert!(bar_fs(&two_monitors(2, 6, Some((6, 1)), 2), Some("HDMI-1-0")));
        assert!(!bar_fs(&two_monitors(2, 6, Some((2, 1)), 2), Some("HDMI-1-0")));
    }

    #[test]
    fn without_a_known_bar_output_the_focus_decides() {
        // As before: the focused workspace.
        let t = two_monitors(2, 6, Some((6, 1)), 6);
        assert!(bar_fs(&t, None));
        assert!(bar_fs(&t, Some("DP-9")));
        assert!(!bar_fs(&two_monitors(2, 6, Some((6, 1)), 2), None));
        // One monitor: same answer as the focused workspace.
        for (fs, focus) in [(1, 4), (1, 1), (0, 4), (2, 1)] {
            let mut t = tree(fs, focus);
            t["nodes"][0]["name"] = json!("eDP-1");
            t["nodes"][0]["nodes"][0]["focus"] = json!([0]);
            for (i, w) in t["nodes"][0]["nodes"][0]["nodes"].as_array_mut().unwrap().iter_mut().enumerate() {
                w["id"] = json!(i);
            }
            // The output shows the focused workspace (index 1 for ws 4).
            t["nodes"][0]["nodes"][0]["focus"] = json!([if focus == 4 { 1 } else { 0 }]);
            assert_eq!(bar_fs(&t, Some("eDP-1")), info(&t).fullscreen, "fs {fs} focus {focus}");
        }
    }

    #[test]
    fn global_fullscreen_anywhere() {
        assert!(info(&tree(2, 1)).fullscreen);
    }

    #[test]
    fn last_focused_window_follows_i3s_focus_order() {
        let leaf = |id: u64, window: u64, class: &str| {
            json!({"id": id, "window": window, "name": format!("title {window}"),
                   "window_properties": {"class": class, "instance": class.to_lowercase()},
                   "nodes": [], "floating_nodes": [], "focus": []})
        };
        // A split with kitty and firefox (firefox used last) and a floating GIMP.
        let mut ws = json!({"type": "workspace", "num": 3, "id": 100, "focus": [10, 20],
            "nodes": [{"id": 10, "focus": [12, 11], "floating_nodes": [],
                       "nodes": [leaf(11, 1, "kitty"), leaf(12, 2, "firefox")]}],
            "floating_nodes": [{"id": 20, "focus": [21], "floating_nodes": [],
                                "nodes": [leaf(21, 3, "Gimp")]}]});
        assert_eq!(last_focused(&ws).unwrap()["window"], 2);
        // Focusing the floating window puts it first in the workspace's list.
        ws["focus"] = json!([20, 10]);
        assert_eq!(last_focused(&ws).unwrap()["window"], 3);
        // Back to the split, where kitty was focused after firefox.
        ws["focus"] = json!([10, 20]);
        ws["nodes"][0]["focus"] = json!([11, 12]);
        assert_eq!(last_focused(&ws).unwrap()["window"], 1);
        // Without focus lists: the first window.
        let bare = json!({"nodes": [{"nodes": [leaf(5, 7, "a"), leaf(6, 8, "b")]}]});
        assert_eq!(last_focused(&bare).unwrap()["window"], 7);

        // The topic lists the windows in tree order and points at the last used one.
        let t = json!({"type": "root", "nodes": [{"type": "output", "nodes": [ws]}]});
        let i = info(&t);
        assert_eq!(i.windows[2], 3);
        let classes: Vec<_> = i.apps[2].iter().map(|a| a["class"].as_str().unwrap()).collect();
        assert_eq!(classes, ["kitty", "firefox", "Gimp"]);
        assert_eq!(i.top[2], Some(0));
        assert_eq!(i.apps[2][0]["instance"], "kitty");
        assert_eq!(i.apps[2][0]["title"], "title 1");
        assert!(i.apps[0].is_empty() && i.top[0].is_none());
    }
}
