//! What only GNOME Shell knows, through the helper extension that starts
//! this process (gnome/nosbar@nosfeik, docs/GNOME.md): JSON lines on
//! our stdin and stdout. A private pipe and not D-Bus, because the
//! clipboard history goes through it.
//!
//! Extension → us: `{"t": topic, "d": data}`, `{"cmd": [words]}`, the
//! replies `{"id", "ok"}` / `{"id", "err"}` and `{"vivo": true}`, which the
//! UI thread answers with the method `vivo`. Us → extension:
//! `{"id", "m": method, "a": args}`, without `id` when no reply is wanted.
//!
//! On Hyprland there is no extension: what it would do is done in this
//! process (`services/hypr`), behind the same functions, with the same names
//! and JSON. Not all of it, though, and some of it had a way of its own
//! before: whoever calls asks `serves(method)` first and keeps that way when
//! nobody does. `connected` is only about the extension.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::os::fd::FromRawFd;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use super::hypr;

/// The keys of a recording (`recorder::take::keys`).
pub const KEYS: &str = "grabadora.teclas";

type Reply = Result<Value, String>;
type Handler = Box<dyn Fn(&Value) + Send + Sync>;

#[derive(Default)]
struct Bridge {
    /// The Wayland connection GNOME Shell started us with.
    display: Mutex<Option<UnixStream>>,
    /// Our end towards the extension.
    out: Mutex<Option<File>>,
    waiting: Mutex<HashMap<u64, SyncSender<Reply>>>,
    last: Mutex<HashMap<String, Value>>,
    handlers: Mutex<HashMap<String, Vec<std::sync::Arc<Handler>>>>,
    next: AtomicU64,
}

fn bridge() -> &'static Bridge {
    static B: OnceLock<Bridge> = OnceLock::new();
    B.get_or_init(Bridge::default)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Take stdin and stdout for the bridge when the extension started us
/// (`NOSBAR_PUENTE`). First thing in `main`: children must get neither.
pub fn init() {
    if std::env::var_os("NOSBAR_PUENTE").is_none() {
        return;
    }
    std::env::remove_var("NOSBAR_PUENTE");
    // The connection Mutter knows us by (`Meta.WaylandClient`) is for the
    // UI: every other one (scale, services, children) goes to the display.
    if let Some(fd) = std::env::var("WAYLAND_SOCKET").ok().and_then(|v| v.trim().parse::<i32>().ok()) {
        std::env::remove_var("WAYLAND_SOCKET");
        // SAFETY: the fd was handed to this process and nothing else has it.
        let socket = unsafe {
            libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
            UnixStream::from_raw_fd(fd)
        };
        *lock(&bridge().display) = Some(socket);
    }
    // SAFETY: plain fd calls before any thread starts; the duplicates are
    // ours and close on exec.
    let (input, out) = unsafe {
        let input = libc::fcntl(0, libc::F_DUPFD_CLOEXEC, 3);
        let out = libc::fcntl(1, libc::F_DUPFD_CLOEXEC, 3);
        if input < 0 || out < 0 {
            return;
        }
        let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC);
        libc::dup2(null, 0);
        libc::dup2(2, 1);
        libc::close(null);
        (File::from_raw_fd(input), File::from_raw_fd(out))
    };
    *lock(&bridge().out) = Some(out);
    let _ = std::thread::Builder::new().name("gnome".into()).spawn(move || read(input));
}

/// The Wayland connection for the UI, once.
pub fn take_display() -> Option<UnixStream> {
    lock(&bridge().display).take()
}

/// The extension is there. For what only Mutter does: whether a method can
/// be called is `serves`.
pub fn connected() -> bool {
    lock(&bridge().out).is_some()
}

/// Somebody answers `method` here: the extension, which has them all, or the
/// half of `services/hypr` that took it. Never blocks.
pub fn serves(method: &str) -> bool {
    connected() || hypr::has(method)
}

/// The desktop has this part, for what a page offers: on GNOME always, on
/// Hyprland once `services/hypr` has it.
pub fn offers(method: &str) -> bool {
    crate::session::is_gnome() || serves(method)
}

/// Somebody publishes topics here, the extension or `services/hypr`.
pub fn bridged() -> bool {
    connected() || hypr::running()
}

fn read(input: File) {
    let mut input = BufReader::new(input);
    let mut line = Vec::new();
    // Bytes: one bad line is one lost message, not the end of the bridge.
    while input.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
        match serde_json::from_slice::<Value>(&line) {
            Ok(v) => receive(v),
            Err(e) => eprintln!("nosbar: gnome: {e}"),
        }
        line.clear();
        // The clipboard's: up to several MB, once.
        line.shrink_to(1 << 16);
    }
    // GNOME Shell or the extension is gone, and our windows with it.
    lock(&bridge().out).take();
    lock(&bridge().waiting).clear();
}

fn receive(mut v: Value) {
    let b = bridge();
    if let Some(topic) = v["t"].as_str().map(str::to_owned) {
        told(&topic, v["d"].take());
    } else if let Some(words) = v["cmd"].as_array() {
        let words: Vec<String> = words.iter().filter_map(|w| w.as_str().map(str::to_owned)).collect();
        run(words);
    } else if v["vivo"] == true {
        crate::bus::alive();
    } else if let Some(id) = v["id"].as_u64() {
        if let Some(tx) = lock(&b.waiting).remove(&id) {
            let _ = tx.send(match v["err"].as_str() {
                Some(e) => Err(e.to_owned()),
                None => Ok(v["ok"].take()),
            });
        }
    }
}

/// A value of a topic, from either end: kept as the last one and handed to
/// whoever subscribed.
pub(super) fn told(topic: &str, data: Value) {
    let b = bridge();
    // What was pressed is for who records it, and is not kept.
    if topic != KEYS {
        lock(&b.last).insert(topic.to_owned(), data.clone());
    }
    let handlers = lock(&b.handlers).get(topic).cloned().unwrap_or_default();
    for h in handlers {
        h(&data);
    }
}

/// What moves windows runs one after the other: open and close a moment
/// apart must not swap. The rest takes its time, each on its own.
pub(super) fn run(words: Vec<String>) {
    fn go(words: &[String]) {
        if let Err(e) = crate::ipc::dispatch(words) {
            eprintln!("nosbar: {}: {e}", words.join(" "));
        }
    }
    static WINDOWS: OnceLock<std::sync::mpsc::Sender<Vec<String>>> = OnceLock::new();
    let thread = |name: &str| std::thread::Builder::new().name(name.into());
    let started = if crate::ipc::for_windows(&words) {
        let queue = WINDOWS.get_or_init(|| {
            let (tx, rx) = std::sync::mpsc::channel::<Vec<String>>();
            let _ = thread("orders").spawn(move || rx.iter().for_each(|w| go(&w)));
            tx
        });
        queue.send(words).map_err(|e| e.to_string())
    } else {
        thread("order").spawn(move || go(&words)).map(drop).map_err(|e| e.to_string())
    };
    if let Err(e) = started {
        eprintln!("nosbar: gnome: {e}");
    }
}

fn write(v: &Value) -> Result<(), String> {
    let mut line = v.to_string();
    line.push('\n');
    match lock(&bridge().out).as_mut() {
        Some(f) => f.write_all(line.as_bytes()).map_err(|e| e.to_string()),
        None => Err("GNOME: the helper extension is not there".into()),
    }
}

/// Ask the other end and wait for the answer. Never on the UI thread, nor
/// in a `subscribe` handler (the answer comes through the same thread).
pub fn call(method: &str, args: Value) -> Reply {
    call_for(method, args, Duration::from_secs(5))
}

pub fn call_for(method: &str, args: Value, wait: Duration) -> Reply {
    if !connected() {
        if let Some(r) = hypr::call(method, &args, wait) {
            return r;
        }
    }
    let b = bridge();
    let id = b.next.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = sync_channel(1);
    lock(&b.waiting).insert(id, tx);
    let sent = write(&json!({"id": id, "m": method, "a": args}));
    let r = sent.and_then(|()| rx.recv_timeout(wait).map_err(|_| format!("GNOME: no answer to {method}"))?);
    lock(&b.waiting).remove(&id);
    r
}

/// `nosbar gnome METHOD [JSON]`: call the other end, print its answer. On
/// Hyprland `metodos` says which ones there are.
pub fn command(args: &[&str]) -> Result<Value, String> {
    let (method, arg) = match args {
        [m] => (*m, Value::Null),
        [m, json] => (*m, serde_json::from_str(json).unwrap_or_else(|_| Value::String((*json).into()))),
        _ => return Err("usage: gnome METHOD [JSON]".into()),
    };
    call(method, arg)
}

/// Tell the other end something without waiting: fine on any thread.
pub fn send(method: &str, args: Value) {
    if !connected() && hypr::send(method, &args) {
        return;
    }
    if let Err(e) = write(&json!({"m": method, "a": args})) {
        eprintln!("nosbar: {method}: {e}");
    }
}

/// Call `f` with every value of `topic`, and now with the last one if there
/// is one. It runs on the bridge's thread: keep it short.
pub fn subscribe(topic: &str, f: impl Fn(&Value) + Send + Sync + 'static) {
    let b = bridge();
    let f: std::sync::Arc<Handler> = std::sync::Arc::new(Box::new(f));
    let last = {
        let mut handlers = lock(&b.handlers);
        handlers.entry(topic.into()).or_default().push(f.clone());
        lock(&b.last).get(topic).cloned()
    };
    if let Some(v) = last {
        f(&v);
    }
}

/// Last value of a topic of the other end.
pub fn last(topic: &str) -> Option<Value> {
    lock(&bridge().last).get(topic).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topics_reach_their_handlers_and_stay_as_last() {
        receive(json!({"t": "test.a", "d": {"n": 1}}));
        assert_eq!(last("test.a"), Some(json!({"n": 1})));
        let (tx, rx) = std::sync::mpsc::channel();
        subscribe("test.a", move |v| {
            let _ = tx.send(v["n"].as_i64());
        });
        receive(json!({"t": "test.a", "d": {"n": 2}}));
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [Some(1), Some(2)]);
    }

    #[test]
    fn a_call_without_the_extension_fails_at_once() {
        assert!(call("nothing", Value::Null).is_err());
        assert!(!connected() && !serves("nothing"));
    }

    /// The other end, in this process: the callers don't know which one it is.
    #[test]
    fn a_method_of_hyprland_answers_like_one_of_the_extension() {
        hypr::serve("prueba.eco", |a| Ok(json!({"eco": a["n"]})));
        hypr::serve("prueba.no", |_| Err("no".into()));
        assert!(serves("prueba.eco") && !connected());
        assert_eq!(call("prueba.eco", json!({"n": 3})), Ok(json!({"eco": 3})));
        assert_eq!(command(&["prueba.eco", r#"{"n": 4}"#]), Ok(json!({"eco": 4})));
        assert_eq!(call("prueba.no", Value::Null), Err("no".into()));
        // The one nobody took still fails as before.
        assert!(call("prueba.nadie", Value::Null).is_err() && !serves("prueba.nadie"));
        hypr::publish("prueba.tema", json!({"n": 5}));
        assert_eq!(last("prueba.tema"), Some(json!({"n": 5})));
    }
}
