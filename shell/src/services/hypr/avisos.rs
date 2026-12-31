//! What a notice, an icon of the tray, the calendar and the bar's keyboard
//! pill need of the desktop. The notifications themselves are
//! our own server's (`services/notifications.rs`).
//!
//! It listens to Hyprland's events by itself (`listen`): who asks for
//! attention, which windows come, the screen that is shared (`privacidad`)
//! and the lock keys, that Hyprland tells nobody about: a line of Lua that
//! only looks at those two keys says so.
//!
//! Methods: `bandeja.token {pid}`, `agenda.ver {desde, hasta}`, `agenda.fin`.
//! Topics: `agenda`, `semana`, `osd`.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use super::super::{agenda::server, gnome, hyprland, keyboard, util};
use super::privacidad;

pub fn init() {
    super::serve("bandeja.token", |a| {
        expect(a["pid"].as_u64().unwrap_or(0) as u32);
        // Without one the app may not say that it wants to be seen.
        Ok(json!(token().unwrap_or_default()))
    });
    super::serve("agenda.ver", |a| {
        let at = |k: &str| a[k].as_i64().ok_or("agenda.ver: desde, hasta");
        server::follow(at("desde")?, at("hasta")?).map(|()| Value::Null)
    });
    super::serve("agenda.fin", |_| {
        server::leave();
        Ok(Value::Null)
    });
    let named = |name: &str| thread::Builder::new().name(name.into());
    let _ = named("week").spawn(|| {
        if let Some(day) = week_start() {
            super::publish("semana", json!(day));
        }
    });
    let _ = named("hypr events").spawn(listen);
}

/// The first day of the week chosen in GNOME's settings, from Sunday. None:
/// the one of the language.
fn week_start() -> Option<usize> {
    let mut c = util::command("gsettings");
    c.args(["get", "org.gnome.desktop.calendar", "week-start-day"]).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    day_named(String::from_utf8_lossy(&c.output().ok()?.stdout).trim())
}

fn day_named(value: &str) -> Option<usize> {
    const DAYS: [&str; 7] = ["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"];
    DAYS.iter().position(|d| *d == value.trim_matches('\''))
}

// ---------------------------------------------------------------- events

/// Only the lock keys go through the event socket: what else is typed is
/// nobody's business. Said again after a reload, which forgets it.
const LOCKS: &str = r#"eval if nosbar_locks then pcall(function() nosbar_locks:remove() end) end nosbar_locks = hl.on("input.keyboard.key", function(code) if code == 66 or code == 77 then hl.dispatch(hl.dsp.event("nosbar-locks")) end end)"#;

fn listen() {
    let Some(socket) = std::env::var_os("XDG_RUNTIME_DIR").zip(std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")) else { return };
    let socket = std::path::Path::new(&socket.0).join("hypr").join(&socket.1).join(".socket2.sock");
    loop {
        if let Ok(stream) = UnixStream::connect(&socket) {
            follow_locks();
            privacidad::moved();
            for line in BufReader::new(stream).split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&line);
                if let Some((name, data)) = line.split_once(">>") {
                    heard(name, data);
                }
            }
        }
        // A new connection: what was shared before it is not known.
        privacidad::forget_casts();
        thread::sleep(Duration::from_secs(1));
    }
}

fn heard(name: &str, data: &str) {
    match name {
        "screencastv2" => privacidad::cast(data),
        "fullscreen" | "workspacev2" | "focusedmonv2" | "closewindow" | "movewindowv2" | "activespecialv2" | "monitoraddedv2" | "monitorremovedv2" => {
            privacidad::moved();
        }
        "urgent" | "openwindow" => {
            if let Some(w) = data.split(',').next().and_then(address) {
                wants(w);
            }
        }
        "custom" if data == "nosbar-locks" => {
            // The key is told before Hyprland counts it.
            thread::sleep(Duration::from_millis(30));
            if let Err(e) = keyboard::refresh_hypr() {
                eprintln!("nosbar: keyboard: {e}");
            }
        }
        "configreloaded" => follow_locks(),
        _ => {}
    }
}

fn follow_locks() {
    if let Err(e) = hyprland::command(LOCKS) {
        eprintln!("nosbar: lock keys: {e}");
    }
}

/// `55d0c0ffee00`, with or without its `0x`.
fn address(s: &str) -> Option<u64> {
    u64::from_str_radix(s.trim_start_matches("0x"), 16).ok()
}

// ---------------------------------------------------------------- windows of an app

/// How long an app that was just clicked in the tray or in a notice may ask
/// for its window to come up.
const PATIENCE: Duration = Duration::from_secs(3);

/// Who was clicked, and when.
static EXPECTED: Mutex<Option<(u32, Instant)>> = Mutex::new(None);

fn expected() -> std::sync::MutexGuard<'static, Option<(u32, Instant)>> {
    EXPECTED.lock().unwrap_or_else(|e| e.into_inner())
}

/// The next window of `pid` that comes or asks for attention goes to the
/// front: Hyprland leaves it where it was, only marked.
fn expect(pid: u32) {
    *expected() = (pid > 1).then(|| (pid, Instant::now()));
}

fn wants(window: u64) {
    let Some((pid, _)) = expected().filter(|(_, since)| since.elapsed() < PATIENCE) else { return };
    let list = clients();
    if list.iter().any(|c| of(c) == Some(window) && belongs(c, pid)) {
        *expected() = None;
        go_to(window);
    }
}

fn clients() -> Vec<Value> {
    hyprland::query("clients").unwrap_or_default()
}

fn of(client: &Value) -> Option<u64> {
    client["address"].as_str().and_then(address)
}

/// The window is of that process or of a child of it (Steam's, a browser's).
fn belongs(client: &Value, pid: u32) -> bool {
    let its = client["pid"].as_u64().unwrap_or(0) as u32;
    its > 1 && family(its).contains(&pid)
}

/// The process and the ones it hangs from, but the first one of all.
pub(super) fn family(pid: u32) -> Vec<u32> {
    let mut all = vec![pid];
    while let Some(up) = all.last().and_then(|p| parent(*p)).filter(|p| *p > 1 && !all.contains(p)) {
        all.push(up);
    }
    all
}

fn parent(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name goes in parentheses and may have anything in it.
    stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()
}

/// The window of `pid` or, with none, of the app whose windows are called
/// one of `names`: the one that was used last.
pub(super) fn window_of(pid: u32, names: &[&str]) -> Option<u64> {
    pick(&clients(), |c| pid > 1 && belongs(c, pid), names)
}

/// A process that is no window's own (a browser's that captures) but hangs
/// from one's.
pub(super) fn window_above(pid: u32) -> Option<u64> {
    let up = family(pid);
    pick(&clients(), |c| c["pid"].as_u64().is_some_and(|p| up.contains(&(p as u32))), &[])
}

fn pick(all: &[Value], its: impl Fn(&Value) -> bool, names: &[&str]) -> Option<u64> {
    let last = |of_it: &dyn Fn(&Value) -> bool| all.iter().filter(|c| of_it(c)).min_by_key(|c| c["focusHistoryID"].as_i64().unwrap_or(i64::MAX)).and_then(of);
    let called = |c: &Value| {
        let is = |k: &str| c[k].as_str().is_some_and(|v| !v.is_empty() && names.iter().any(|n| n.eq_ignore_ascii_case(v)));
        is("class") || is("initialClass")
    };
    last(&its).or_else(|| last(&called))
}

/// Bring a window to the front, wherever it is.
pub(super) fn go_to(window: u64) {
    // An open popup has the keyboard, and would keep it from the window.
    match crate::ipc::dispatch(&["close-all".into()]) {
        Ok(_) => thread::sleep(Duration::from_millis(80)),
        Err(e) => eprintln!("nosbar: close-all: {e}"),
    }
    // Whoever has the windows knows about the minimized ones.
    let r = if gnome::serves("ventana") {
        gnome::call("ventana", json!({"id": window})).map(drop)
    } else {
        hyprland::command(&format!(r#"dispatch hl.dsp.focus({{ window = "address:0x{window:x}" }})"#))
    };
    if let Err(e) = r {
        eprintln!("nosbar: {e}");
    }
}

/// A notice was opened: its app brings up the window it is about or, if it
/// says nothing, the one that was used last. False: it has none.
/// `told`: the app was asked first (`ActionInvoked`).
pub fn to_app(pid: u32, names: &[&str], told: bool) -> bool {
    if told {
        // (`expect` came before it was told.)
        let until = Instant::now() + Duration::from_millis(500);
        while Instant::now() < until {
            if expected().is_none() {
                return true;
            }
            thread::sleep(Duration::from_millis(25));
        }
    }
    window_of(pid, names).map(go_to).is_some()
}

/// Before an app is told that its notice was clicked: the token it asks for
/// its window with.
pub fn token_for(pid: u32) -> Option<String> {
    expect(pid);
    token()
}

// ---------------------------------------------------------------- activation

/// What an app shows to say that the user asked for it (`xdg-activation-v1`).
/// Hyprland gives this one no right to the focus (it has no click of ours in
/// it): with it the window asks for attention, and `wants` does the rest.
fn token() -> Option<String> {
    use wayland_client::globals::{registry_queue_init, GlobalListContents};
    use wayland_client::protocol::wl_registry::{self, WlRegistry};
    use wayland_client::{delegate_noop, Connection, Dispatch, QueueHandle};
    use wayland_protocols::xdg::activation::v1::client::xdg_activation_token_v1::{Event, XdgActivationTokenV1};
    use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

    struct Got(Option<String>);
    impl Dispatch<WlRegistry, GlobalListContents> for Got {
        fn event(_: &mut Self, _: &WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
    }
    impl Dispatch<XdgActivationTokenV1, ()> for Got {
        fn event(got: &mut Self, _: &XdgActivationTokenV1, e: Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
            if let Event::Done { token } = e {
                got.0 = Some(token).filter(|t| !t.is_empty());
            }
        }
    }
    delegate_noop!(Got: ignore XdgActivationV1);

    let (globals, mut queue) = registry_queue_init::<Got>(&Connection::connect_to_env().ok()?).ok()?;
    let hand: XdgActivationV1 = globals.bind(&queue.handle(), 1..=1, ()).ok()?;
    let ask = hand.get_activation_token(&queue.handle(), ());
    ask.commit();
    let mut got = Got(None);
    queue.roundtrip(&mut got).ok()?;
    got.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_of_an_app_is_the_one_used_last() {
        // A family of its own: who runs the tests may be nobody's child.
        let me = std::process::id();
        let mut child = crate::services::util::command("sleep").arg("60").spawn().unwrap();
        let its = child.id();
        let all = [
            json!({"address": "0xa1", "pid": 0, "class": "kitty", "focusHistoryID": 0}),
            json!({"address": "0xb2", "pid": its, "class": "zoom", "focusHistoryID": 3}),
            json!({"address": "0xc3", "pid": its, "class": "zoom", "focusHistoryID": 1}),
            json!({"address": "0xd4", "pid": 0, "class": "", "initialClass": "", "focusHistoryID": -1}),
        ];
        let of_pid = |pid: u32| move |c: &Value| belongs(c, pid);
        let (own, up, family) = (pick(&all, of_pid(its), &[]), pick(&all, of_pid(me), &[]), family(its));
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(own, Some(0xc3));
        // A child's window is of the one it hangs from too.
        assert_eq!(up, Some(0xc3));
        assert_eq!(pick(&all, of_pid(0), &["Kitty"]), Some(0xa1));
        assert_eq!(pick(&all, of_pid(0), &["", "nobody"]), None);
        assert!(family.starts_with(&[its, me]) && !family.contains(&1));
    }

    #[test]
    fn small_things_of_the_events() {
        assert_eq!((address("55d0c0ffee00"), address("0xff"), address("")), (Some(0x55d0_c0ff_ee00), Some(255), None));
        assert_eq!((day_named("'monday'"), day_named("'default'"), day_named("")), (Some(1), None, None));
    }
}
