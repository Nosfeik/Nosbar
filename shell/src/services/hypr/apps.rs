//! Opening apps in their own scope and with the focus, and which ones are
//! open. The pinned ones (`apps.fijar`, `apps.fijas`) are the
//! dock's.
//!
//! What opens here is not the bar's child for long: it waits in a shell until
//! systemd has it in a scope of its own (`app-nosbar-kitty-1234.scope`), so it
//! outlives the bar and the bar's limits are not its own. Without systemd it
//! opens all the same.
//!
//! The focus: a new window gets it from Hyprland. An app that was open shows
//! the page or the file in the window it had and asks for the focus with the
//! token it was started with; Hyprland then only marks that window as urgent,
//! and it is the event of that mark that gives it the focus here.
//!
//! Methods: `apps.abrir`, `apps.correr`, `apps.web`, `apps.copiar`. Topics:
//! `apps.iconos` (from `sesion`), `apps.abiertas`.

use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use wayland_client::protocol::wl_registry;
use wayland_client::{delegate_noop, Connection, Dispatch, QueueHandle};
use wayland_protocols::xdg::activation::v1::client::{xdg_activation_token_v1 as token, xdg_activation_v1::XdgActivationV1};

use super::super::{apps, guard, hyprland, util};
use super::Reply;

/// Where a minimized window waits.
const MINIMIZED: &str = "special:nosbar-min";
/// What systemd may take to give an app its scope.
const SYSTEMD: Duration = Duration::from_secs(1);

pub fn init() {
    super::serve("apps.abrir", open);
    super::serve("apps.correr", |a| {
        let argv = words(&a["argv"]);
        launch(argv.first().and_then(|p| p.rsplit('/').next()).unwrap_or("orden"), &argv)
    });
    super::serve("apps.web", |a| open_uri(a["uri"].as_str().ok_or("apps.web: uri")?));
    super::serve("apps.copiar", |a| super::portapapeles::copy_text(a["texto"].as_str().ok_or("apps.copiar: texto")?));
    let _ = std::thread::Builder::new().name("hypr apps".into()).spawn(listen);
}

fn words(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|w| w.as_str().map(str::to_owned)).collect()
}

// ---------------------------------------------------------------- opening

/// `argv` is the app as a command, ready for a terminal when it needs one.
fn open(a: &Value) -> Reply {
    let id = a["id"].as_str().ok_or("apps.abrir: id")?;
    let plain = a["accion"].is_null();
    if plain && a["como"] != "ventana" {
        if let Some(w) = windows().into_iter().find(|w| w.app == id) {
            return focus(&w).map(|()| Value::Null);
        }
    }
    let argv = match a["como"] == "ventana" && plain {
        // An app that is open knows better how to make another window.
        true => new_window(id).unwrap_or_else(|| words(&a["argv"])),
        false => words(&a["argv"]),
    };
    // What was open already may only show a window it had.
    expect(id);
    launch(id, &argv)
}

fn new_window(id: &str) -> Option<Vec<String>> {
    let index = apps::index()?;
    let e = &index.apps.iter().find(|a| a.entry.id == id)?.entry;
    let action = e.actions.iter().find(|x| x.id == "new-window")?;
    (!e.terminal && !action.exec.is_empty()).then(|| ["sh", "-c", &apps::action_line(action, e)].map(str::to_owned).to_vec())
}

/// A link or a file (a path too) with the program it belongs to.
pub(super) fn open_uri(uri: &str) -> Reply {
    if guard::active() && !guard::session_bus_allowed(&format!("open {uri}")) {
        return Ok(Value::Null);
    }
    let kind = kind_of(uri);
    let id = kind.as_deref().and_then(default_app);
    let app = id.as_deref().and_then(|id| Some(apps::index()?.apps.iter().find(|a| a.entry.id == id)?.entry.clone()));
    if let Some(id) = &id {
        expect(id);
    }
    // Ours knows which terminal the user has, GLib doesn't.
    if let Some((e, argv)) = app.and_then(|e| Some((e.clone(), apps::open_with(&e, uri)?))) {
        return launch(&e.id, &argv);
    }
    launch(id.as_deref().unwrap_or("abrir"), &["gio", "open", uri].map(str::to_owned))
}

/// `x-scheme-handler/https`, or what a file is.
fn kind_of(uri: &str) -> Option<String> {
    let path = match uri.split_once(':') {
        Some(("file", _)) => util::file_uri_to_path(uri)?,
        Some((scheme, _)) if !uri.starts_with('/') => return Some(format!("x-scheme-handler/{}", scheme.to_ascii_lowercase())),
        _ => uri.to_owned(),
    };
    said("xdg-mime", &["query", "filetype", &path])
}

fn default_app(kind: &str) -> Option<String> {
    said("xdg-mime", &["query", "default", kind]).map(|l| l.split(';').next().unwrap_or_default().to_owned())
}

fn said(program: &str, args: &[&str]) -> Option<String> {
    let out = util::command(program).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let line = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!line.is_empty()).then_some(line)
}

/// Start `argv` as the app `name`, in a scope of its own.
pub(super) fn launch(name: &str, argv: &[String]) -> Reply {
    if argv.is_empty() {
        return Err(format!("{name}: nothing to run"));
    }
    let mut cmd = util::command("sh");
    // It waits to be in its scope: what it starts is born there too.
    cmd.args(["-c", "read -r _; exec \"$@\" </dev/null", "nosbar"])
        .args(argv)
        .current_dir(util::home())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    match activation_token() {
        Some(t) => cmd.env("XDG_ACTIVATION_TOKEN", &t).env("DESKTOP_STARTUP_ID", &t),
        None => cmd.env_remove("XDG_ACTIVATION_TOKEN").env_remove("DESKTOP_STARTUP_ID"),
    };
    let mut child = cmd.spawn().map_err(|e| format!("{}: {e}", argv[0]))?;
    if let Err(e) = scope(name, child.id()) {
        eprintln!("nosbar: apps: {name}: no scope of its own: {e}");
    }
    if let Some(mut go) = child.stdin.take() {
        let _ = go.write_all(b"\n");
    }
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(Value::Null)
}

/// `org.gnome.Nautilus.desktop`, 77 → `app-nosbar-org.gnome.Nautilus-77.scope`,
/// with systemd's escapes for what a name can't have.
fn scope_name(app: &str, pid: u32) -> String {
    let mut out = String::from("app-nosbar-");
    for b in app.strip_suffix(".desktop").unwrap_or(app).bytes() {
        // A unit's name has 255 at most, escapes and all.
        if out.len() > 200 {
            break;
        }
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'_' | b':' => out.push(b as char),
            _ => out.push_str(&format!("\\x{b:02x}")),
        }
    }
    format!("{out}-{pid}.scope")
}

/// Ask systemd for the scope of `pid` and wait until it is in it.
fn scope(app: &str, pid: u32) -> Result<(), String> {
    if !guard::session_bus_allowed("dbus org.freedesktop.systemd1 StartTransientUnit") {
        return Ok(());
    }
    let (name, about) = (scope_name(app, pid), format!("{app} (nosbar)"));
    let (tx, rx) = std::sync::mpsc::channel();
    let unit = name.clone();
    // Apart: an answer that doesn't come must not keep the app from opening.
    std::thread::spawn(move || {
        let _ = tx.send(ask_scope(&unit, &about, pid).map_err(|e| e.to_string()));
    });
    rx.recv_timeout(SYSTEMD).map_err(|_| "systemd doesn't answer".to_string())??;
    // Taken is not done: the process moves when the job runs.
    let end = Instant::now() + SYSTEMD;
    while Instant::now() < end {
        if std::fs::read_to_string(format!("/proc/{pid}/cgroup")).is_ok_and(|c| c.trim_end().ends_with(&name)) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Err("systemd didn't move it".into())
}

fn ask_scope(unit: &str, about: &str, pid: u32) -> zbus::Result<()> {
    use zbus::zvariant::Value as V;
    let props: Vec<(&str, V)> = vec![
        ("Description", V::from(about)),
        ("PIDs", V::from(vec![pid])),
        ("Slice", V::from("app.slice")),
        // One that failed leaves nothing behind.
        ("CollectMode", V::from("inactive-or-failed")),
    ];
    let aux: Vec<(&str, Vec<(&str, V)>)> = Vec::new();
    zbus::blocking::Connection::session()?
        .call_method(
            Some("org.freedesktop.systemd1"),
            "/org/freedesktop/systemd1",
            Some("org.freedesktop.systemd1.Manager"),
            "StartTransientUnit",
            &(unit, "fail", props, aux),
        )
        .map(drop)
}

// ---------------------------------------------------------------- the focus

/// A token to start a program with, so it can ask for the focus: without one
/// it doesn't even try. Hyprland gives it to anybody, only as "urgent".
pub(super) fn activation_token() -> Option<String> {
    #[derive(Default)]
    struct Got {
        manager: Option<XdgActivationV1>,
        token: Option<String>,
    }
    impl Dispatch<wl_registry::WlRegistry, ()> for Got {
        fn event(s: &mut Self, r: &wl_registry::WlRegistry, e: wl_registry::Event, _: &(), _: &Connection, q: &QueueHandle<Self>) {
            if let wl_registry::Event::Global { name, interface, .. } = e {
                if interface == "xdg_activation_v1" {
                    s.manager = Some(r.bind(name, 1, q, ()));
                }
            }
        }
    }
    impl Dispatch<token::XdgActivationTokenV1, ()> for Got {
        fn event(s: &mut Self, _: &token::XdgActivationTokenV1, e: token::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
            if let token::Event::Done { token } = e {
                s.token = Some(token);
            }
        }
    }
    delegate_noop!(Got: ignore XdgActivationV1);
    let c = Connection::connect_to_env().ok()?;
    let mut queue = c.new_event_queue();
    let (q, mut s) = (queue.handle(), Got::default());
    c.display().get_registry(&q, ());
    queue.roundtrip(&mut s).ok()?;
    s.manager.as_ref()?.get_activation_token(&q, ()).commit();
    queue.roundtrip(&mut s).ok()?;
    s.token.filter(|t| !t.is_empty())
}

/// Who was just opened, and until when its window may take the focus.
static EXPECTED: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());

/// The window of `app` that asks for the focus in the next seconds gets it.
pub(super) fn expect(app: &str) {
    const FOR: Duration = Duration::from_secs(10);
    let mut e = EXPECTED.lock().unwrap_or_else(|e| e.into_inner());
    e.retain(|(a, until)| a != app && *until > Instant::now());
    e.push((app.into(), Instant::now() + FOR));
}

fn expected(app: &str) -> bool {
    let mut e = EXPECTED.lock().unwrap_or_else(|e| e.into_inner());
    let there = e.iter().position(|(a, until)| a == app && *until > Instant::now());
    there.map(|i| e.remove(i)).is_some()
}

/// A window as `hyprctl clients` has it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Window {
    /// With its `0x`.
    pub address: String,
    pub class: String,
    pub title: String,
    /// Desktop id of its app ("" when it has none).
    pub app: String,
    pub workspace: String,
    pub xwayland: bool,
    /// 0 = the one with the focus, 1 = the one before…
    pub last: i64,
}

impl Window {
    /// What its app is called.
    pub fn name(&self) -> String {
        let index = apps::index();
        let known = index.as_ref().and_then(|i| i.apps.iter().find(|a| a.entry.id == self.app));
        known.map_or_else(|| self.class.clone(), |a| a.entry.name.clone())
    }
}

fn window_of(c: &Value, app: impl Fn(&str, &str) -> Option<String>) -> Option<Window> {
    let text = |k: &str| c[k].as_str().unwrap_or_default().to_owned();
    let initial = text("initialClass");
    let class = Some(text("class")).filter(|t| !t.is_empty()).unwrap_or_else(|| initial.clone());
    Some(Window {
        address: c["address"].as_str()?.to_owned(),
        app: app(&class, &initial).unwrap_or_default(),
        class,
        title: text("title"),
        workspace: c["workspace"]["name"].as_str().unwrap_or_default().to_owned(),
        xwayland: c["xwayland"] == true,
        last: c["focusHistoryID"].as_i64().unwrap_or(i64::MAX),
    })
}

fn app_id(class: &str, initial: &str) -> Option<String> {
    apps::entry(class, initial).map(|(id, ..)| id)
}

/// Every window, the one used last first.
pub fn windows() -> Vec<Window> {
    let all: Vec<Value> = hyprland::query("clients").unwrap_or_default();
    let mut all: Vec<Window> = all.iter().filter(|c| c["mapped"] != false).filter_map(|c| window_of(c, app_id)).collect();
    all.sort_by_key(|w| w.last);
    all
}

/// The window with the focus, also while a popup of ours has the keyboard.
pub(super) fn active() -> Option<Window> {
    window_of(&hyprland::query::<Value>("activewindow").ok()?, |_, _| None)
}

/// Give the keyboard to `w`. With a popup of ours on screen Hyprland would
/// refuse: it waits for it to close.
pub fn focus(w: &Window) -> Result<(), String> {
    popups_closed();
    if w.workspace == MINIMIZED && super::has("ventana") {
        // Whoever put it there knows the way back.
        let id = u64::from_str_radix(w.address.trim_start_matches("0x"), 16).unwrap_or(0);
        return super::call("ventana", &json!({"id": id}), Duration::from_secs(2)).unwrap_or(Ok(Value::Null)).map(drop);
    }
    hyprland::command(&format!("dispatch hl.dsp.focus({{ window = {} }})", hyprland::lua_string(&format!("address:{}", w.address))))
}

/// Wait until none of our popups has the keyboard: they let go of it as they
/// start to close. False: one stays.
pub(super) fn popups_closed() -> bool {
    hyprland::free_within(Duration::from_millis(1500))
}

// ---------------------------------------------------------------- what is open

/// Hyprland's events, for this file and `sesion`. It connects again by
/// itself; with the compositor gone, so is this process.
fn listen() {
    loop {
        if let Err(e) = events() {
            eprintln!("nosbar: apps: Hyprland's events: {e}");
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

fn events() -> Result<(), String> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).ok_or("no XDG_RUNTIME_DIR")?;
    let instance = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").ok_or("no Hyprland")?;
    let socket = UnixStream::connect(dir.join("hypr").join(instance).join(".socket2.sock")).map_err(|e| e.to_string())?;
    tell_open();
    let mut socket = BufReader::new(socket);
    let mut line = Vec::new();
    while socket.read_until(b'\n', &mut line).map_err(|e| e.to_string())? > 0 {
        let text = String::from_utf8_lossy(&line);
        match text.trim_end().split_once(">>") {
            Some(("openwindow" | "closewindow", _)) => tell_open(),
            Some(("urgent", w)) => asked(w),
            Some(("configreloaded", _)) => super::sesion::reloaded(),
            _ => {}
        }
        line.clear();
    }
    Ok(())
}

/// A window wants the focus: it gets it if it is of what was just opened.
fn asked(address: &str) {
    let address = format!("0x{address}");
    if let Some(w) = windows().into_iter().find(|w| w.address == address).filter(|w| expected(&w.app)) {
        // Not here: it may wait for a popup, and the events don't.
        std::thread::spawn(move || {
            if let Err(e) = focus(&w) {
                eprintln!("nosbar: apps: {e}");
            }
        });
    }
}

/// `apps.abiertas`, when it is not what was said last.
pub(super) fn tell_open() {
    static LAST: Mutex<Option<BTreeSet<String>>> = Mutex::new(None);
    let now: BTreeSet<String> = windows().into_iter().map(|w| w.app).filter(|a| !a.is_empty()).collect();
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.as_ref() != Some(&now) {
        super::publish("apps.abiertas", json!(now));
        *last = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scope_has_a_name_systemd_takes() {
        assert_eq!(scope_name("org.gnome.Nautilus.desktop", 77), "app-nosbar-org.gnome.Nautilus-77.scope");
        assert_eq!(scope_name("Proton Mail-1.desktop", 5), "app-nosbar-Proton\\x20Mail\\x2d1-5.scope");
        assert!(scope_name(&"ñ".repeat(300), 1).len() < 256);
    }

    #[test]
    fn a_window_knows_its_app() {
        let c = json!({"address": "0x5a", "class": "", "initialClass": "kitty", "title": "~", "workspace": {"name": "2"}, "xwayland": false, "focusHistoryID": 3});
        let w = window_of(&c, |c, i| (c == "kitty" && i == "kitty").then(|| "kitty.desktop".into())).unwrap();
        assert_eq!((w.address.as_str(), w.app.as_str(), w.workspace.as_str(), w.last), ("0x5a", "kitty.desktop", "2", 3));
        // With nothing focused Hyprland answers an empty object.
        assert_eq!(window_of(&json!({}), |_, _| None), None);
    }

    #[test]
    fn what_was_opened_gets_the_focus_once() {
        expect("prueba-a.desktop");
        assert!(!expected("prueba-b.desktop"));
        assert!(expected("prueba-a.desktop") && !expected("prueba-a.desktop"));
    }

    #[test]
    fn a_link_says_who_opens_it() {
        assert_eq!(kind_of("HTTPS://example.com/a:b").as_deref(), Some("x-scheme-handler/https"));
        assert_eq!(kind_of("mailto:a@b.c").as_deref(), Some("x-scheme-handler/mailto"));
    }

    /// On this machine's systemd, with a process of ours that shows nothing:
    /// `cargo test -- --ignored an_app_is_in_a_scope_of_its_own`.
    #[test]
    #[ignore = "asks the user's systemd for a scope"]
    fn an_app_is_in_a_scope_of_its_own() {
        let mark = format!("/tmp/nosbar-scope-{}", std::process::id());
        let line = format!("cat /proc/self/cgroup > {mark}; sleep 1");
        let from = Instant::now();
        launch("prueba.desktop", &["sh", "-c", &line].map(str::to_owned)).unwrap();
        println!("launched in {:?}", from.elapsed());
        std::thread::sleep(Duration::from_millis(400));
        let where_ = std::fs::read_to_string(&mark).unwrap();
        let _ = std::fs::remove_file(&mark);
        println!("{where_}");
        assert!(where_.contains("/app.slice/app-nosbar-prueba-"), "{where_}");
    }
}
