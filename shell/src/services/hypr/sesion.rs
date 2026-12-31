//! The session: whether it is locked, game mode, the theme and
//! the accent of the apps, and the night light from outside Ajustes.
//!
//! Methods: `sesion.juego {on}`, `tema.poner {oscuro, acento}`, `luz.poner
//! {modo, temp, desde, hasta}`. Topics: `bloqueada`, `tema`, `apps.iconos`.
//!
//! `bloqueada` is true from before the screen locks. Whoever must not go on
//! while a password is typed (the keys of a recording) subscribes to it and
//! has stopped when its handler returns: the lock starts after that. The lock
//! screen itself (`before_lock`) also takes away the listener of the keys,
//! because it may be started without the bar, or with one that hangs.

use serde_json::{json, Value};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;
use wayland_client::protocol::wl_registry;
use wayland_client::{delegate_noop, Connection, Dispatch, QueueHandle};

use super::super::{appearance, guard, hyprland, idle, util, wl};
use super::cliente::protocols::lock_notify::{hyprland_lock_notification_v1 as notification, hyprland_lock_notifier_v1::HyprlandLockNotifierV1 as Notifier};
use super::Reply;

pub fn init() {
    super::serve("sesion.juego", |a| game(a["on"] == true));
    super::serve("tema.poner", put_theme);
    super::serve("luz.poner", put_light);
    super::publish("bloqueada", json!(false));
    let thread = |name: &str| std::thread::Builder::new().name(name.into());
    let _ = thread("hypr lock").spawn(|| loop {
        if let Err(e) = watch_lock() {
            eprintln!("nosbar: session: lock: {e}");
        }
        std::thread::sleep(Duration::from_secs(2));
    });
    let _ = thread("hypr theme").spawn(|| {
        look();
        // Every write of anybody is told on the bus.
        appearance::on_change(&["color-scheme", "accent-color", "icon-theme"], look);
    });
}

// ---------------------------------------------------------------- locked

struct Lock {
    /// What was published last.
    told: bool,
    /// What Hyprland says.
    real: bool,
    /// Locks asked for so far.
    asked: u64,
}

static LOCK: Mutex<Lock> = Mutex::new(Lock { told: false, real: false, asked: 0 });
/// A lock that was asked for and doesn't come, by then didn't.
const LOCK_WITHIN: Duration = Duration::from_secs(8);

/// `Lock::told`, to ask without waiting for the handlers.
static LOCKED: AtomicBool = AtomicBool::new(false);

/// The screen is locked, or about to be.
pub fn locked() -> bool {
    LOCKED.load(Ordering::Acquire)
}

/// `f` changes what is known; what comes of it is told, in order.
fn lock_state(f: impl FnOnce(&mut Lock)) {
    // The handlers run inside, so what is told keeps its order.
    let mut l = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let before = l.told;
    f(&mut l);
    let now = l.told;
    if before != now {
        LOCKED.store(now, Ordering::Release);
        super::publish("bloqueada", json!(now));
    }
}

/// The bar is about to lock: whoever listens to `bloqueada` has been told
/// when this returns.
pub fn locking() {
    if !crate::session::is_hyprland() || !super::running() {
        return;
    }
    let mut this = 0;
    lock_state(|l| {
        l.asked += 1;
        this = l.asked;
        l.told = true;
    });
    std::thread::spawn(move || {
        std::thread::sleep(LOCK_WITHIN);
        let locked = is_locked();
        lock_state(|l| {
            if l.asked == this && !l.real && !locked {
                l.told = false;
            }
        });
    });
}

/// What Hyprland itself says now.
pub fn is_locked() -> bool {
    hyprland::query::<Value>("locked").is_ok_and(|v| v["locked"] == true)
}

/// What the lock screen does first of all, in its own process: with it up,
/// what is typed must not reach Hyprland's event socket. A recording that
/// shows the keys keeps its handler in the global `nosbar_keys`.
pub fn before_lock() {
    if !crate::session::is_hyprland() {
        return;
    }
    let lua = "if nosbar_keys then pcall(function() nosbar_keys:remove() end) nosbar_keys = nil end";
    if let Err(e) = hyprland::command(&format!("eval {lua}")) {
        eprintln!("nosbar: lock: {e}");
    }
}

/// While the screen is locked: a lock screen that died leaves Hyprland's
/// error page and no way in but another terminal, so ours comes back. Only
/// Hyprland with `misc.allow_session_lock_restore` takes it.
fn mind() {
    static ONE: AtomicBool = AtomicBool::new(false);
    if ONE.swap(true, Ordering::AcqRel) {
        return;
    }
    const LOOK: Duration = Duration::from_secs(3);
    let mut tries = 5;
    loop {
        std::thread::sleep(LOOK);
        if !is_locked() {
            break;
        }
        if tries > 0 && !idle::locker_here() {
            eprintln!("nosbar: session: nobody covers the lock, locking again");
            tries -= 1;
            idle::lock();
        }
    }
    ONE.store(false, Ordering::Release);
}

#[derive(Default)]
struct Watch {
    notifier: Option<Notifier>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for Watch {
    fn event(s: &mut Self, r: &wl_registry::WlRegistry, e: wl_registry::Event, _: &(), _: &Connection, q: &QueueHandle<Self>) {
        if let wl_registry::Event::Global { name, interface, .. } = e {
            if interface == "hyprland_lock_notifier_v1" {
                s.notifier = Some(r.bind(name, 1, q, ()));
            }
        }
    }
}
impl Dispatch<notification::HyprlandLockNotificationV1, ()> for Watch {
    fn event(_: &mut Self, _: &notification::HyprlandLockNotificationV1, e: notification::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let on = matches!(e, notification::Event::Locked);
        lock_state(|l| (l.real, l.told) = (on, on));
        if on {
            let _ = std::thread::Builder::new().name("hypr lock care".into()).spawn(mind);
        }
    }
}
delegate_noop!(Watch: ignore Notifier);

/// Whoever locks: ours, hyprlock… Hyprland says it once the lock is drawn,
/// and right away if it was locked already.
fn watch_lock() -> Result<(), Box<dyn std::error::Error>> {
    let c = Connection::connect_to_env()?;
    let mut queue = c.new_event_queue();
    let (q, mut s) = (queue.handle(), Watch::default());
    c.display().get_registry(&q, ());
    queue.roundtrip(&mut s)?;
    let _told = s.notifier.as_ref().ok_or("Hyprland doesn't tell")?.get_lock_notification(&q, ());
    loop {
        queue.dispatch_pending(&mut s)?;
        wl::wait(&queue, -1, -1)?;
    }
}

// ---------------------------------------------------------------- game mode

/// What `animations:enabled` was before the game.
static ANIMATED: Mutex<Option<bool>> = Mutex::new(None);

fn animated() -> Result<bool, String> {
    let v: Value = hyprland::query("getoption animations:enabled")?;
    Ok(v["bool"].as_bool().unwrap_or(v["int"] != 0))
}

fn game(on: bool) -> Reply {
    let mut was = ANIMATED.lock().unwrap_or_else(|e| e.into_inner());
    let put = |on: bool| hyprland::set_option("animations:enabled", if on { "true" } else { "false" });
    match (on, *was) {
        (true, None) => {
            let now = animated()?;
            put(false)?;
            *was = Some(now);
        }
        (false, Some(before)) => {
            put(before)?;
            *was = None;
        }
        _ => {}
    }
    Ok(Value::Null)
}

/// Hyprland read its config again, and with it went what was set live.
pub(super) fn reloaded() {
    let playing = ANIMATED.lock().unwrap_or_else(|e| e.into_inner()).take().is_some();
    if playing {
        if let Err(e) = game(true) {
            eprintln!("nosbar: game: {e}");
        }
    }
}

// ---------------------------------------------------------------- theme

const SCHEMA: &str = "org.gnome.desktop.interface";

/// What the desktop looks like, as every app reads it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Look {
    /// "" while nobody chose.
    scheme: String,
    accent: String,
    icons: String,
}

/// The first look was taken.
static LOOKED: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
static LAST: Mutex<Option<Look>> = Mutex::new(None);

/// `org.gnome.desktop.interface color-scheme 'prefer-dark'` and the rest.
fn parse(all: &str) -> Look {
    let get = |key: &str| {
        let line = all.lines().find_map(|l| l.strip_prefix(SCHEMA)?.trim_start().strip_prefix(key)?.strip_prefix(' '));
        line.map(|v| v.trim().trim_matches('\'').to_owned()).unwrap_or_default()
    };
    let scheme = Some(get("color-scheme")).filter(|s| s != "default").unwrap_or_default();
    Look { scheme, accent: get("accent-color"), icons: get("icon-theme") }
}

/// Tell what changed since the last time.
fn look() {
    let out = util::command("gsettings").args(["list-recursively", SCHEMA]).stdin(Stdio::null()).stderr(Stdio::null()).output();
    if let Some(now) = out.ok().filter(|o| o.status.success()).map(|o| parse(&String::from_utf8_lossy(&o.stdout))) {
        // Held until it is told: two looks at once would swap.
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let before = last.clone().unwrap_or_default();
        if last.is_none() || before != now {
            if !now.scheme.is_empty() && (before.scheme != now.scheme || before.accent != now.accent) {
                super::publish("tema", json!({"oscuro": now.scheme == "prefer-dark", "acento": now.accent}));
            }
            if !now.icons.is_empty() && before.icons != now.icons {
                super::publish("apps.iconos", json!(now.icons));
            }
            *last = Some(now);
        }
    }
    *LOOKED.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
    LOOKED.1.notify_all();
}

/// Wait for the first look, a few milliseconds after the start: the bar
/// comes up in the theme of the desktop, not in another for a moment.
pub fn looked() {
    if !super::running() {
        return;
    }
    let done = LOOKED.0.lock().unwrap_or_else(|e| e.into_inner());
    let _ = LOOKED.1.wait_timeout_while(done, Duration::from_millis(700), |d| !*d);
}

fn put(key: &str, value: &str) -> Result<(), String> {
    // The settings of a test session are its own when its bus is.
    if !guard::session_bus_allowed(&format!("gsettings set {key} {value}")) {
        return Ok(());
    }
    let out = util::command("gsettings").args(["set", SCHEMA, key, value]).stdin(Stdio::null()).output().map_err(|e| format!("gsettings: {e}"))?;
    match out.status.success() {
        true => Ok(()),
        false => Err(format!("gsettings: {}", String::from_utf8_lossy(&out.stderr).trim())),
    }
}

/// Every app follows these two: GTK by itself, the rest through the portal.
fn put_theme(a: &Value) -> Reply {
    let now = LAST.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default();
    if let Some(dark) = a["oscuro"].as_bool() {
        let scheme = if dark { "prefer-dark" } else { "prefer-light" };
        if scheme != now.scheme {
            put("color-scheme", scheme)?;
        }
    }
    if let Some(accent) = a["acento"].as_str().filter(|n| *n != now.accent) {
        put("accent-color", accent)?;
    }
    look();
    Ok(Value::Null)
}

// ---------------------------------------------------------------- night light

/// `display.night_*` are the ones that count here: hours in minutes there.
fn put_light(a: &Value) -> Reply {
    for (key, value) in light_settings(a) {
        crate::ipc::dispatch(&["settings".into(), "set".into(), key.into(), value])?;
    }
    Ok(Value::Null)
}

fn light_settings(a: &Value) -> Vec<(&'static str, String)> {
    let minutes = |k: &str| a[k].as_f64().map(|h| ((h * 60.0).round() as i64).rem_euclid(1440).to_string());
    [
        ("display.night_temp", a["temp"].as_f64().map(|t| format!("{t:.0}"))),
        ("display.night_start", minutes("desde")),
        ("display.night_end", minutes("hasta")),
        ("display.night_light", a["modo"].as_str().map(str::to_owned)),
    ]
    .into_iter()
    .filter_map(|(k, v)| Some((k, v?)))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_look_of_the_desktop() {
        let all = "org.gnome.desktop.interface accent-color 'purple'\norg.gnome.desktop.interface color-scheme 'prefer-light'\n\
            org.gnome.desktop.interface icon-theme 'WhiteSur-dark'\norg.gnome.desktop.interface icon-theme-x 'no'\n";
        assert_eq!(parse(all), Look { scheme: "prefer-light".into(), accent: "purple".into(), icons: "WhiteSur-dark".into() });
        // Nobody chose: the bar goes on with its own.
        assert_eq!(parse("org.gnome.desktop.interface color-scheme 'default'\n").scheme, "");
    }

    #[test]
    fn the_night_light_of_gnome_in_our_settings() {
        let all = light_settings(&json!({"modo": "auto", "temp": 3500, "desde": 20.5, "hasta": 24.0}));
        let want = [("display.night_temp", "3500"), ("display.night_start", "1230"), ("display.night_end", "0"), ("display.night_light", "auto")];
        assert_eq!(all, want.map(|(k, v)| (k, v.to_owned())));
        assert!(light_settings(&Value::Null).is_empty());
    }
}
