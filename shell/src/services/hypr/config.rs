//! The Lua files of the session "Hyprland (nosbar)", in
//! `~/.config/nosbar/hyprland`:
//!
//! * `hyprland.lua`, the main one: it loads the next, or `nosbar-good.lua`,
//!   or a few rescue keys; and then the user's `user.lua`, never written here;
//! * `nosbar.lua`, everything, from the settings: `hyprland/session.lua` (what
//!   never changes) and then monitors, input, looks and shortcuts;
//! * `nosbar-good.lua`, the last one a Hyprland ran to its end;
//! * `nosbar.json`, what is not in settings.toml: the shortcuts, the monitors
//!   as they were left, the colors of the borders.
//!
//! A new `nosbar.lua` is written beside, checked (`Hyprland --verify-config`,
//! 35 ms) and only then put in place; Hyprland reads it again by itself. What
//! the user sees at once goes by `eval` (`aspecto`, `atajos`): the file comes
//! after, with the same.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::super::{hyprland, idle, input, input_hypr, outputs, rules, util};
use super::aspecto::Look;
use super::atajos;
use crate::settings::{self as cfg, Settings};
use hyprland::lua_string;

const MAIN: &str = include_str!("../../../../hyprland/main.lua");
const SESSION: &str = include_str!("../../../../hyprland/session.lua");

/// From the last change to the file: a slider being dragged is one.
const SETTLE: Duration = Duration::from_millis(500);

pub fn dir() -> PathBuf {
    cfg::config_dir().join("nosbar/hyprland")
}

// ---------------------------------------------------------------- nosbar.json

/// A shortcut of the user's own: a command.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Own {
    pub id: String,
    pub name: String,
    pub keys: Vec<String>,
    pub command: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Data {
    /// Only the ones that are not the table's, as GNOME writes them.
    pub keys: BTreeMap<String, Vec<String>>,
    pub own: Vec<Own>,
    /// `hl.monitor` of each one, as it was left.
    pub monitors: BTreeMap<String, Value>,
    /// The ones that were turned off in this Hyprland. Only there: the next one
    /// may come up without the other monitor.
    pub off: Off,
    /// What `colores` said last.
    pub colors: Value,
    /// How the desktop of before had the keyboard and the pointer.
    pub start: Value,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Off {
    /// Its `HYPRLAND_INSTANCE_SIGNATURE`.
    pub session: String,
    pub names: Vec<String>,
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|k| k.as_str().map(str::to_owned)).collect()
}

impl Data {
    fn read(v: &Value) -> Self {
        let text = |v: &Value| v.as_str().unwrap_or("").to_owned();
        Self {
            keys: v["keys"].as_object().into_iter().flatten().map(|(id, k)| (id.clone(), strings(k))).collect(),
            own: v["own"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|o| Own { id: text(&o["id"]), name: text(&o["name"]), keys: strings(&o["keys"]), command: text(&o["command"]) })
                .filter(|o| !o.id.is_empty() && !o.command.is_empty())
                .collect(),
            monitors: v["monitors"].as_object().into_iter().flatten().filter(|(_, m)| m.is_object()).map(|(n, m)| (n.clone(), m.clone())).collect(),
            off: Off { session: text(&v["off"]["session"]), names: strings(&v["off"]["names"]) },
            colors: v["colors"].clone(),
            start: v["start"].clone(),
        }
    }

    fn json(&self) -> Value {
        let own: Vec<Value> = self.own.iter().map(|o| json!({"id": o.id, "name": o.name, "keys": o.keys, "command": o.command})).collect();
        json!({"keys": self.keys, "own": own, "monitors": self.monitors, "off": {"session": self.off.session, "names": self.off.names}, "colors": self.colors, "start": self.start})
    }

    /// The first time there is none: what GNOME has.
    fn first() -> Self {
        Self { own: first::with_terminal(first::own()), monitors: first::monitors(), start: first::start(), ..Self::default() }
    }
}

static DATA: Mutex<Option<Data>> = Mutex::new(None);

fn data_file() -> PathBuf {
    dir().join("nosbar.json")
}

fn load() -> Data {
    if !cfg::live() {
        return Data::default();
    }
    let file = data_file();
    match std::fs::read(&file) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(v) => return Data::read(&v),
            Err(e) => {
                // It stays, for who wrote it to look at.
                let _ = std::fs::rename(&file, file.with_extension("json.damaged"));
                eprintln!("nosbar: {}: {e}", file.display());
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => eprintln!("nosbar: {}: {e}", file.display()),
    }
    let d = Data::first();
    save(&d);
    d
}

fn save(d: &Data) {
    if !cfg::live() {
        return;
    }
    let text = serde_json::to_string_pretty(&d.json()).unwrap_or_default() + "\n";
    if let Err(e) = cfg::write_if_changed(&data_file(), &text) {
        eprintln!("nosbar: Hyprland: {e}");
    }
}

pub fn with<R>(f: impl FnOnce(&Data) -> R) -> R {
    let mut data = DATA.lock().unwrap_or_else(|e| e.into_inner());
    f(data.get_or_insert_with(load))
}

/// Change it, keep it and write the session again if it says something else.
/// False: it is the same.
pub fn change(f: impl FnOnce(&mut Data)) -> bool {
    let mut data = DATA.lock().unwrap_or_else(|e| e.into_inner());
    let now = data.get_or_insert_with(load);
    let old = now.clone();
    f(now);
    let changed = *now != old;
    if changed {
        save(now);
        later();
    }
    changed
}

/// settings.toml as it is: this is not the UI thread, which has its own.
fn settings() -> Settings {
    if !cfg::live() {
        return Settings::builtin();
    }
    let mut warn = Vec::new();
    let profile = cfg::profile_defaults_path().and_then(|p| std::fs::read_to_string(p).ok());
    let mut s = Settings::with_profile(profile.as_deref(), &mut warn);
    if let Ok(text) = std::fs::read(cfg::path()) {
        s.apply_user(&String::from_utf8_lossy(&text), &mut warn);
    }
    s
}

/// How the windows look now.
pub fn look() -> Look {
    let s = settings();
    with(|d| Look::of(&s, &d.colors))
}

// ---------------------------------------------------------------- nosbar.lua

/// A JSON value as Lua. Tables only with names (`hl.monitor`'s).
fn lua(v: &Value) -> String {
    match v {
        Value::String(s) => lua_string(s),
        Value::Object(o) => {
            let fields: Vec<String> = o.iter().map(|(k, v)| format!("{k} = {}", lua(v))).collect();
            format!("{{ {} }}", fields.join(", "))
        }
        Value::Null | Value::Array(_) => "nil".into(),
        other => other.to_string(),
    }
}

/// All of it.
fn text(s: &Settings, d: &Data, bin: &str) -> String {
    let mut out = String::from(
        "-- Written by nosbar from its settings: what is changed here is lost. Yours is user.lua, next to this file.\n\n",
    );
    let real = std::fs::canonicalize(bin).unwrap_or_else(|_| bin.into());
    let real = format!("^{}$", exactly(&real.to_string_lossy()));
    out += &SESSION.replace("@bin@", &lua_string(&idle::shell_quote(bin))).replace("@real@", &lua_string(&real)).replace("@es@", if crate::i18n::english() { "false" } else { "true" });
    out += "\n-- ------------------------------------------------------------ from the settings\n\n";
    let start = &d.start;
    let cursor = start["cursor"].as_str().filter(|c| !c.is_empty());
    let size = start["cursor_size"].as_u64().unwrap_or(24).clamp(8, 256);
    for name in ["XCURSOR_SIZE", "HYPRCURSOR_SIZE"] {
        out += &format!("hl.env(\"{name}\", \"{size}\")\n");
    }
    if let Some(cursor) = cursor {
        out += &format!("hl.env(\"XCURSOR_THEME\", {})\n", lua_string(cursor));
    }

    out += "\nhl.monitor({ output = \"\", mode = \"preferred\", position = \"auto\", scale = \"auto\" })\nnosbar.monitors = {\n";
    for (name, rule) in &d.monitors {
        out += &format!("    [{}] = {},\n", lua_string(name), lua(rule));
    }
    out += "}\nfor _, rule in pairs(nosbar.monitors) do hl.monitor(rule) end\n";
    if !d.off.names.is_empty() {
        let names: Vec<String> = d.off.names.iter().map(|n| lua_string(n)).collect();
        out += &format!("nosbar.off({}, {{ {} }})\n", lua_string(&d.off.session), names.join(", "));
    }
    if s.b("workspaces.split") {
        let (inside, outside): (Vec<_>, Vec<_>) = d.monitors.iter().map(|(name, _)| name.as_str()).partition(|n| outputs::is_internal(n));
        let name = |n: Option<&&str>| n.map_or("nil".to_owned(), |n| lua_string(n));
        let main = Some(s.s("display.main")).filter(|m| !m.is_empty()).map_or(String::new(), |m| format!(", {}", lua_string(&m)));
        let split = format!("nosbar.split({}, {}{main})", name(inside.first()), name(outside.last()));
        out += &format!("{split}\nhl.on(\"monitor.added\", function() {split} end)\n");
    }

    out += &input_lua(s, start);
    out += "\n";
    out += &with_look(s, d);
    // In this order: a dialog floats whatever is said of its app.
    out += &format!("\n{}nosbar.dialogs()\n\n", super::reglas::lua(&rules::of(s)));
    out += &atajos::lua(d);
    out += "\nreturn \"nosbar\"\n";
    out
}

/// A regular expression (RE2) of only this text.
pub(super) fn exactly(text: &str) -> String {
    text.chars().flat_map(|c| if c.is_ascii_alphanumeric() || "/_-".contains(c) || !c.is_ascii() { vec![c] } else { vec!['\\', c] }).collect()
}

fn with_look(s: &Settings, d: &Data) -> String {
    Look::of(s, &d.colors).lua()
}

/// The keyboard and the pointer: what the user chose in Ajustes, over what
/// they had before.
fn input_lua(s: &Settings, start: &Value) -> String {
    let chosen = |key: &str| s.is_user_set(key);
    let list = |text: &str| input::layout_variant(&input::split_layouts(text));
    let layouts = Some(s.s("keyboard.layouts")).filter(|l| !input::split_layouts(l).is_empty());
    let (layout, variant) = list(&layouts.unwrap_or_else(|| start["layouts"].as_str().unwrap_or("us").to_owned()));
    let options = start["options"].as_str().unwrap_or("");
    let options = if chosen("keyboard.switch") { input_hypr::merge_options(options, &s.s("keyboard.switch")) } else { options.to_owned() };
    let before = (start["delay"].as_u64().unwrap_or(400) as u32, start["rate"].as_u64().unwrap_or(30) as u32);
    let (delay, rate) = Some(s.s("keyboard.repeat")).filter(|_| chosen("keyboard.repeat")).and_then(|r| input::repeat_preset(&r)).unwrap_or(before);
    let on = |key: &str, was: &str, or: bool| if chosen(key) { s.b(key) } else { start[was].as_bool().unwrap_or(or) };
    let speed = |v: Option<f64>| (v.unwrap_or(0.0).clamp(-1.0, 1.0) * 100.0).round() / 100.0;
    let pad = if chosen("keyboard.touchpad_speed") { s.get("keyboard.touchpad_speed").as_float() } else { start["touchpad_speed"].as_f64() };
    format!(
        r#"
hl.config({{ input = {{
    kb_layout = {}, kb_variant = {}, kb_options = {},
    repeat_delay = {delay}, repeat_rate = {rate},
    follow_mouse = 1, sensitivity = {},
    touchpad = {{ natural_scroll = {}, tap_to_click = {}, clickfinger_behavior = {}, disable_while_typing = true }},
}} }})
nosbar.touchpads({})
hl.on("hyprland.start", function() nosbar.touchpads({}) end)
"#,
        lua_string(&layout),
        lua_string(&variant),
        lua_string(&options),
        speed(start["mouse_speed"].as_f64()),
        on("keyboard.natural_scroll", "natural", true),
        on("keyboard.tap", "tap", true),
        start["fingers"].as_bool().unwrap_or(true),
        speed(pad),
        speed(pad),
    )
}

// ---------------------------------------------------------------- the files

/// What `nosbar.lua` starts the bar with: the installed one, or this one.
pub fn bin() -> String {
    if let Some(p) = std::env::var_os("NOSBAR_BIN").filter(|p| !p.is_empty()) {
        return p.to_string_lossy().into_owned();
    }
    let installed = util::home().join(".local/bin/nosbar");
    if installed.exists() {
        return installed.to_string_lossy().into_owned();
    }
    idle::self_exe()
}

fn main_text(dir: &Path, bin: &str) -> String {
    let at = format!("{}/", dir.display());
    MAIN.replace("@dir@", &lua_string(&at)).replace("@bin@", &lua_string(&idle::shell_quote(bin)))
}

/// Whether Hyprland takes the file, and what it says if it does not.
fn check(file: &Path) -> Result<(), String> {
    let mut child = util::command("Hyprland");
    // It wants one even for this, and leaves nothing in it.
    if std::env::var_os("XDG_RUNTIME_DIR").is_none() {
        child.env("XDG_RUNTIME_DIR", file.parent().unwrap_or(Path::new("/tmp")));
    }
    let child = child
        .args(["--verify-config", "-c"])
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        // Not here yet: an install in another order.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("Hyprland --verify-config: {e}")),
    };
    let out = child.stdout.take();
    let said = std::thread::spawn(move || {
        let mut text = Vec::new();
        if let Some(mut out) = out {
            let _ = std::io::Read::read_to_end(&mut out, &mut text);
        }
        String::from_utf8_lossy(&text).into_owned()
    });
    let end = Instant::now() + Duration::from_secs(8);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(4)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Hyprland --verify-config: no answer".into());
            }
        }
    };
    if status.success() {
        return Ok(());
    }
    let said = said.join().unwrap_or_default();
    let errors = said.split("Config parsing result:").nth(1).unwrap_or(&said).trim();
    Err(errors.lines().take(4).collect::<Vec<_>>().join("; "))
}

/// What became of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Put {
    Same,
    Another,
    /// What it says is not so any more: it was left as it was.
    Old,
}

/// Put `text` in `file` if Hyprland takes it, and it is `still` true then:
/// the look takes a moment, and the file is read as soon as it is there.
fn put(file: &Path, text: &str, still: &dyn Fn() -> bool) -> Result<Put, String> {
    if std::fs::read_to_string(file).is_ok_and(|old| old == text) {
        return Ok(Put::Same);
    }
    // Not a name Hyprland watches, and in the same folder: the swap is whole.
    let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("nosbar.lua");
    let new = file.with_file_name(format!("new-{}-{name}", std::process::id()));
    cfg::write_atomic(&new, text)?;
    let done = check(&new).map_err(|e| format!("{}: {}", file.display(), e.replace(&*new.to_string_lossy(), name))).and_then(|()| {
        if !still() {
            return Ok(Put::Old);
        }
        std::fs::rename(&new, file).map(|()| Put::Another).map_err(|e| format!("{}: {e}", file.display()))
    });
    if done != Ok(Put::Another) {
        let _ = std::fs::remove_file(&new);
    }
    done
}

/// Every file as it should be now. `Another`: Hyprland has something new to
/// read.
fn write_all(still: &dyn Fn() -> bool) -> Result<Put, String> {
    let (dir, bin) = (dir(), bin());
    // The folders between are the user's too.
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let s = settings();
    let text = with(|d| text(&s, d, &bin));
    let main = put(&dir.join("hyprland.lua"), &main_text(&dir, &bin), still);
    let session = if main == Ok(Put::Old) { Ok(Put::Old) } else { put(&dir.join("nosbar.lua"), &text, still) };
    let good = dir.join("nosbar-good.lua");
    if session.is_ok() && !good.exists() {
        cfg::write_atomic(&good, &text)?;
    }
    Ok(match (main?, session?) {
        (_, Put::Old) => Put::Old,
        (Put::Same, Put::Same) => Put::Same,
        _ => Put::Another,
    })
}

/// `nosbar session config`, for the session's entry and the installer: write
/// what is missing or broken, and say which file to give to Hyprland.
pub fn main() -> ExitCode {
    let done = write_all(&|| true);
    let main = dir().join("hyprland.lua");
    if let Err(e) = &done {
        eprintln!("nosbar: {e}");
    }
    if !main.is_file() {
        return ExitCode::FAILURE;
    }
    println!("{}", main.display());
    ExitCode::SUCCESS
}

// ---------------------------------------------------------------- while it runs

/// The Hyprland of now was started with our files.
static OURS: AtomicBool = AtomicBool::new(false);

pub fn ours() -> bool {
    OURS.load(Ordering::Relaxed)
}

/// Which of our files is running: "nosbar", "nosbar-good" or "rescue".
fn running() -> Option<String> {
    // As JSON, which is what `query` reads.
    let from: String = hyprland::query("repl return string.format('%q', tostring(nosbar_from))").ok()?;
    (from != "nil").then_some(from)
}

static WORKER: OnceLock<Mutex<Sender<()>>> = OnceLock::new();

/// Write the files again in a moment, if they are of this session.
pub fn later() {
    if let Some(tx) = WORKER.get() {
        let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(());
    }
}

pub fn init() {
    if !cfg::live() || running().is_none() {
        return;
    }
    OURS.store(true, Ordering::Relaxed);
    let (tx, rx) = channel();
    if WORKER.set(Mutex::new(tx)).is_err() {
        return;
    }
    let _ = std::thread::Builder::new().name("hypr config".into()).spawn(move || work(rx));
    let _ = std::thread::Builder::new().name("hypr config".into()).spawn(watch);
    ran();
    later();
}

fn work(rx: Receiver<()>) {
    let mut last = String::new();
    while rx.recv().is_ok() {
        loop {
            match rx.recv_timeout(SETTLE) {
                Ok(()) => {}
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        match write_in_turn() {
            Ok(_) => last.clear(),
            // The one there was stays, and it is said once.
            Err(e) if e != last => {
                eprintln!("nosbar: Hyprland: {e}");
                let _ = hyprland::notice(&format!("nosbar: {e}"));
                last = e;
            }
            Err(_) => {}
        }
    }
}

/// The file says how the monitors are and Hyprland reads it at once: one from
/// before a change would undo it. So it waits for the monitors to be still
/// and kept, whatever else there is to say, and nobody of ours moves one
/// while it is being read (`turn`).
fn write_in_turn() -> Result<Put, String> {
    for _ in 0..TRIES {
        while moving() {
            std::thread::sleep(Duration::from_millis(100));
        }
        let _turn = lock(&TURN);
        let reads = READS.load(Ordering::Relaxed);
        match write_all(&|| !moving() && kept_now())? {
            Put::Old => monitors_changed(),
            Put::Same => return Ok(Put::Same),
            Put::Another => {
                let until = Instant::now() + READ_WAIT;
                while READS.load(Ordering::Relaxed) == reads && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(20));
                }
                return Ok(Put::Another);
            }
        }
    }
    write_all(&|| true)
}

/// How many times it waits for the monitors before it writes anyway, and how
/// long Hyprland gets to read the file.
const TRIES: usize = 5;
const READ_WAIT: Duration = Duration::from_millis(1500);
static TURN: Mutex<()> = Mutex::new(());
/// Times Hyprland has read its files.
static READS: AtomicUsize = AtomicUsize::new(0);

fn lock<T>(m: &'static Mutex<T>) -> MutexGuard<'static, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// For whoever moves a monitor: not while Hyprland reads what they were.
pub fn turn() -> Option<MutexGuard<'static, ()>> {
    ours().then(|| lock(&TURN))
}

/// The monitors are as they were kept.
fn kept_now() -> bool {
    let Ok(now) = hyprland::query::<Vec<Value>>("monitors all") else { return true };
    with(|d| d.has(&now, &hyprland_session()))
}

/// Hyprland read its files (or the bar has just come up): if it ran ours to
/// the end, that is the one to go back to.
pub fn ran() {
    if !ours() {
        return;
    }
    READS.fetch_add(1, Ordering::Relaxed);
    match running().as_deref() {
        Some("nosbar") => {
            let dir = dir();
            if let Ok(text) = std::fs::read_to_string(dir.join("nosbar.lua")) {
                if let Err(e) = cfg::write_if_changed(&dir.join("nosbar-good.lua"), &text) {
                    eprintln!("nosbar: Hyprland: {e}");
                }
            }
        }
        // It broke: written again.
        _ => later(),
    }
}

/// settings.toml, and our files in somebody else's hands.
fn watch() {
    use std::os::unix::ffi::OsStrExt;
    let settings = cfg::path();
    let (Some(folder), ours) = (settings.parent().map(Path::to_path_buf), dir()) else { return };
    // SAFETY: plain syscalls with a NUL-terminated path and a descriptor of
    // ours, which lives as long as this thread.
    let fd = unsafe {
        let fd = libc::inotify_init1(libc::IN_CLOEXEC);
        for dir in [&folder, &ours] {
            if let Ok(path) = std::ffi::CString::new(dir.as_os_str().as_bytes()) {
                libc::inotify_add_watch(fd, path.as_ptr(), libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_DELETE);
            }
        }
        fd
    };
    if fd < 0 {
        return eprintln!("nosbar: Hyprland: no inotify, its files follow the settings after a restart");
    }
    let names = [settings.file_name().map(|n| n.as_bytes().to_vec()).unwrap_or_default(), b"hyprland.lua".to_vec(), b"nosbar.lua".to_vec()];
    let mut buf = [0u8; 4096];
    loop {
        // SAFETY: a buffer as long as we say.
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        let Ok(n) = usize::try_from(n) else {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return;
        };
        let changed = changed_names(&buf[..n]);
        // A user.lua that was not there is not watched by Hyprland yet.
        if changed.iter().any(|c| c == b"user.lua") && hyprland::query::<bool>("repl return nosbar_user == true").is_ok_and(|on| !on) {
            if let Err(e) = hyprland::command("reload") {
                eprintln!("nosbar: Hyprland: {e}");
            }
        }
        if changed.iter().any(|c| names.contains(c)) {
            later();
        }
    }
}

/// The names of a read of inotify.
fn changed_names(mut left: &[u8]) -> Vec<Vec<u8>> {
    const HEAD: usize = std::mem::size_of::<libc::inotify_event>();
    let mut out = Vec::new();
    while left.len() >= HEAD {
        let len = u32::from_ne_bytes(left[HEAD - 4..HEAD].try_into().unwrap_or_default()) as usize;
        let Some(name) = left.get(HEAD..HEAD + len) else { break };
        out.push(name.iter().copied().take_while(|b| *b != 0).collect());
        left = &left[HEAD + len..];
    }
    out
}

// ---------------------------------------------------------------- the monitors

/// When something last moved on them, until that is kept.
static MOVED: Mutex<Option<Instant>> = Mutex::new(None);
/// They are still after this long without a change, and kept as they are
/// after `AT_MOST`.
const STILL: Duration = Duration::from_millis(1500);
const AT_MOST: Duration = Duration::from_secs(90);

fn moving() -> bool {
    lock(&MOVED).is_some()
}

/// Something moved on them. Kept once it is for good: a change waits for its
/// "keep", a monitor that was just plugged in takes a moment, and one change
/// may come after another.
pub fn monitors_changed() {
    if !ours() || lock(&MOVED).replace(Instant::now()).is_some() {
        return;
    }
    let spawned = std::thread::Builder::new().name("hypr monitors".into()).spawn(|| {
        let until = Instant::now() + AT_MOST;
        while Instant::now() < until {
            std::thread::sleep(Duration::from_millis(300));
            if lock(&MOVED).is_some_and(|t| t.elapsed() < STILL) {
                continue;
            }
            let topic: Value = crate::bus::last("outputs").and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
            if topic["layout"].is_string() && topic["pending"].is_null() {
                break;
            }
        }
        // What moves from here on is another turn.
        *lock(&MOVED) = None;
        match hyprland::query::<Vec<Value>>("monitors all") {
            Ok(now) => {
                change(|d| d.keep(&now, &hyprland_session()));
            }
            Err(e) => eprintln!("nosbar: Hyprland: {e}"),
        }
    });
    if spawned.is_err() {
        *lock(&MOVED) = None;
    }
}

fn hyprland_session() -> String {
    std::env::var("HYPRLAND_INSTANCE_SIGNATURE").unwrap_or_default()
}

/// How it was kept the last time it was on.
pub fn kept(m: &Value) -> Option<Value> {
    let key = kept_as(m)?;
    with(|d| d.monitors.get(&key).or_else(|| d.monitors.get(m["name"].as_str()?)).cloned())
}

/// What it is called here, and in its rule. The laptop's by its name; the
/// others by who made them, not by their connector: another one in the same
/// connector has its own place.
fn kept_as(m: &Value) -> Option<String> {
    let name = m["name"].as_str()?;
    let about = m["description"].as_str().unwrap_or("").trim_end_matches(&format!("({name})")).trim();
    Some(if outputs::is_internal(name) || about.is_empty() { name.to_owned() } else { format!("desc:{about}") })
}

impl Data {
    /// They are as it has them, but for the ones that were off in another
    /// Hyprland.
    fn has(&self, now: &[Value], session: &str) -> bool {
        let mut new = self.clone();
        new.keep(now, session);
        let off = new.off.names == self.off.names || (new.off.names.is_empty() && self.off.session != session);
        off && new.monitors == self.monitors
    }

    /// The monitors as they are now: `monitors all` of Hyprland.
    fn keep(&mut self, now: &[Value], session: &str) {
        let mirrors = |m: &Value| m["mirrorOf"].as_str().is_some_and(|of| of != "none" && !of.is_empty());
        for (name, rule) in rules(now) {
            self.monitors.insert(name, rule);
        }
        // One that mirrors has no place nor scale of its own: the ones it had
        // stay, for when it stops.
        for m in now.iter().filter(|m| m["disabled"] != true && mirrors(m)) {
            let of = now.iter().find(|o| o["id"].as_i64().is_some_and(|id| m["mirrorOf"] == id.to_string().as_str()));
            let (Some(output), Some(of)) = (kept_as(m), of.and_then(|o| o["name"].as_str())) else { continue };
            let new = json!({"output": output, "mode": "preferred", "position": "auto", "scale": "auto"});
            self.monitors.entry(output).or_insert(new)["mirror"] = json!(of);
        }
        // A test's host leaves one that never was on.
        let off = |m: &&Value| m["disabled"] == true && !m["name"].as_str().is_some_and(|n| n.starts_with("WAYLAND-") || n == "FALLBACK");
        let names: Vec<String> = now.iter().filter(off).filter_map(|m| m["name"].as_str().map(str::to_owned)).collect();
        self.off = if names.is_empty() { Off::default() } else { Off { session: session.to_owned(), names } };
    }
}

/// `hl.monitor` of each one that is on by itself.
fn rules(monitors: &[Value]) -> Vec<(String, Value)> {
    monitors
        .iter()
        // Without any, Hyprland makes one up.
        .filter(|m| m["disabled"] != true && m["name"] != "FALLBACK" && m["mirrorOf"].as_str().is_none_or(|of| of == "none"))
        .filter_map(|m| {
            let output = kept_as(m)?;
            let (w, h) = (m["width"].as_u64()?, m["height"].as_u64()?);
            let rate = m["refreshRate"].as_f64()?;
            let scale = outputs::hypr_scale(u16::try_from(w).ok()?, u16::try_from(h).ok()?, m["scale"].as_f64()?);
            let rule = json!({
                "output": output,
                "mode": format!("{w}x{h}@{rate:.3}"),
                "position": format!("{}x{}", m["x"].as_i64()?, m["y"].as_i64()?),
                "scale": (scale * 1e6).round() / 1e6,
                "transform": m["transform"].as_u64().unwrap_or(0),
            });
            Some((output, rule))
        })
        .collect()
}

pub mod autostart;
mod first;

#[cfg(test)]
mod tests;
