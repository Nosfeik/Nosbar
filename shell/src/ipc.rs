//! One JSON string-array line per Unix socket client, followed by `ok` or
//! `error: ...`. Backend commands run on client threads, independently of the
//! UI loop: volume, notify, player, apps, wallpaper, clipboard, display, keyboard,
//! i3, workspace and screenshot (which replies when the capture is done).
//! Only theme/bar/toggle/open/close/close-all/settings (window state) enter
//! bus::command and wait for the App's reply. Views also own menu refreshes before opening
//! (apps::query, wallpaper::refresh, clipboard::reset_query, display::refresh).
//! `dump <topic>` is a read-only exception: it returns bus::last as one raw JSON
//! line, or an error if unknown/unpublished. There is no streaming `listen`.

use crate::bus;
use crate::services::{
    apps, clipboard, display, i3, keyboard, media, notifications, pulse, wallpaper, workspace,
};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

pub fn socket_path() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) => PathBuf::from(dir).join("nosbar.sock"),
        None => PathBuf::from(format!("/tmp/nosbar-{}.sock", unsafe {
            libc::getuid()
        })),
    }
}

/// Bind before starting services, so a second invocation cannot start duplicate
/// backends. Keep this guard alive until the UI exits to remove the socket.
pub struct Server {
    listener: UnixListener,
    path: PathBuf,
}

impl Server {
    pub fn bind() -> Result<Self, String> {
        let path = socket_path();
        if UnixStream::connect(&path).is_ok() {
            return Err(format!("already running ({})", path.display()));
        }
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot remove {}: {e}", path.display())),
        }
        let listener = UnixListener::bind(&path)
            .map_err(|e| format!("cannot bind {}: {e}", path.display()))?;
        // The runtime folder is private already; `/tmp` is not.
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        Ok(Self { listener, path })
    }

    pub fn start(&self) -> std::io::Result<()> {
        let listener = self.listener.try_clone()?;
        std::thread::Builder::new()
            .name("ipc".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    let client = |s| std::thread::Builder::new().name("ipc client".into()).spawn(move || handle_client(s));
                    if let Err(e) = stream.and_then(client) {
                        // Out of files or threads: the next one fails too.
                        eprintln!("nosbar: ipc: {e}");
                        std::thread::sleep(Duration::from_millis(200));
                    }
                }
            })?;
        Ok(())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn handle_client(mut stream: UnixStream) {
    // One that connects and says nothing, or never stops talking.
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut line = String::new();
    let reply = match BufReader::new((&stream).take(4 << 20)).read_line(&mut line) {
        Ok(0) => return,
        Ok(_) => match serde_json::from_str::<Vec<String>>(line.trim()) {
            Ok(args) => request(&args),
            Err(e) => Err(format!("expected a JSON array of strings: {e}")),
        },
        Err(e) => Err(e.to_string()),
    };
    match reply {
        Ok(reply) => {
            let _ = writeln!(stream, "{reply}");
        }
        Err(e) => {
            let _ = writeln!(stream, "error: {}", e.replace(['\n', '\r'], " "));
        }
    }
}

fn request(args: &[String]) -> Result<String, String> {
    crate::ui::frames::asked(args);
    if args.first().map(String::as_str) == Some("probe") {
        return crate::ui::frames::command(&args[1..].iter().map(String::as_str).collect::<Vec<_>>());
    }
    if args.first().map(String::as_str) == Some("dump") {
        let [_, topic] = args else {
            return Err("usage: dump <topic>".into());
        };
        if !bus::TOPICS.contains(&topic.as_str()) {
            return Err(format!("unknown topic {topic}"));
        }
        return bus::last(topic).ok_or_else(|| format!("topic {topic} has no value yet"));
    }
    if args.first().map(String::as_str) == Some("gnome") {
        let rest: Vec<&str> = args[1..].iter().map(String::as_str).collect();
        let answer = crate::services::gnome::command(&rest)?;
        return Ok(if answer.is_null() { "ok".into() } else { answer.to_string() });
    }
    if args.first().map(String::as_str) == Some("rec") {
        let rest: Vec<&str> = args[1..].iter().map(String::as_str).collect();
        return Ok(crate::services::recorder::take::command(&rest)?.map_or_else(|| "ok".into(), |v| v.to_string()));
    }
    dispatch(args)?;
    Ok("ok".into())
}

/// The UI thread does it, not a service.
pub fn for_windows(args: &[String]) -> bool {
    let first = args.first().map_or("", String::as_str);
    ["theme", "bar", "toggle", "open", "close", "close-all", "settings", "notch", "dock", "switcher"].contains(&first)
}

/// Dispatch backend work directly; window and theme commands wait for the UI.
pub fn dispatch(args: &[String]) -> Result<(), String> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        // The recorder's window is a process of its own.
        ["rec", verb, ..] if crate::studio::VERBS.contains(verb) => crate::studio::launch(&a),
        ["rog", rest @ ..] => crate::services::rog::command(rest),
        ["volume", rest @ ..] => pulse::command(rest),
        ["brightness", rest @ ..] => crate::services::brightness::command(rest),
        ["notify", rest @ ..] => notifications::command(rest),
        ["player", rest @ ..] => media::command(rest),
        ["apps", rest @ ..] => apps::command(rest),
        ["wallpaper", rest @ ..] => wallpaper::command(rest),
        ["clipboard", rest @ ..] => clipboard::command(rest),
        ["display", rest @ ..] => display::command(rest),
        ["keyboard", rest @ ..] => keyboard::command(rest),
        ["input", rest @ ..] => crate::services::input::command(rest),
        ["power", rest @ ..] => crate::services::power::command(rest),
        ["caffeine", rest @ ..] => crate::services::caffeine::command(rest),
        ["game", rest @ ..] => crate::services::game::command(rest),
        ["tiling", rest @ ..] => crate::services::tiling::command(rest),
        ["idle", rest @ ..] => crate::services::idle::command(rest),
        ["weather", rest @ ..] => crate::services::weather::command(rest),
        ["updates", rest @ ..] => crate::services::updates::command(rest),
        ["timer", rest @ ..] => crate::services::timer::command(rest),
        ["i3", rest @ ..] if !rest.is_empty() => i3::run_command(&rest.join(" ")),
        ["workspace", rest @ ..] => workspace::command_args(rest),
        ["screenshot", rest @ ..] => crate::services::screenshot::command(rest),
        ["rec", rest @ ..] => crate::services::recorder::take::command(rest).map(|_| ()),
        ["outputs", rest @ ..] => crate::services::outputs::command(rest),
        ["sound", rest @ ..] => crate::services::sound::command(rest),
        ["bluetooth", rest @ ..] => crate::services::bluetooth::command(rest),
        ["vpn", "copy"] => crate::services::tunnel::copy_address(None),
        ["vpn", "copy", name] => crate::services::tunnel::copy_address(Some(name)),
        ["target", rest @ ..] => crate::services::tunnel::command(rest),
        ["wifi" | "vpn", ..] => crate::services::network::command(&a),
        ["gnome", rest @ ..] => crate::services::gnome::command(rest).map(|_| ()),
        _ if for_windows(args) => {
            // Here, off the UI thread: where the user is, for the windows
            // this command opens. The output the invoker names
            // (`--output NAME`) first; else Hyprland's pointer, sway's
            // focus (`wm::command_output`). It goes with the command, so
            // two shortcuts close together don't swap outputs.
            let (args, named) = split_output(args);
            let at = if opens(&a) {
                named.or_else(crate::services::wm::command_output)
            } else {
                None
            };
            let (tx, rx) = mpsc::channel();
            let written = crate::services::disk::asked();
            crate::supervisor::asked();
            bus::command_at(args, at, tx);
            crate::supervisor::answers();
            rx.recv()
                .map_err(|_| "UI reply channel closed".to_string())??;
            // "ok" is that it is in its file: here, and not on the UI's thread.
            if crate::services::disk::asked() == written { Ok(()) } else { crate::services::disk::safe(written) }
        }
        _ => Err(format!("unknown command: {}", a.join(" "))),
    }
}

/// Whether a window command may open something: only those say where the user
/// is. One that doesn't leaves alone what is open on another monitor.
fn opens(a: &[&str]) -> bool {
    matches!(a.first(), Some(&("toggle" | "open" | "settings" | "notch" | "dock" | "switcher"))) && !matches!(a, ["settings", "set" | "reset" | "close", ..])
}

/// A window command without its `--output NAME` (or `--output=NAME`), and
/// that name: the output the invoker wants it on (a sway binding or a
/// script that knows where the pointer is; sway's IPC does not say).
fn split_output(args: &[String]) -> (Vec<String>, Option<String>) {
    let mut out = None;
    let mut rest = Vec::with_capacity(args.len());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--output" {
            out = it.next().cloned();
        } else if let Some(name) = a.strip_prefix("--output=") {
            out = Some(name.to_owned());
        } else {
            rest.push(a.clone());
        }
    }
    (rest, out.filter(|o| !o.is_empty()))
}

fn connect(retries: u32) -> std::io::Result<UnixStream> {
    let path = socket_path();
    for attempt in 0..=retries {
        match UnixStream::connect(&path) {
            Ok(stream) => return Ok(stream),
            Err(e) if attempt == retries => return Err(e),
            Err(_) => std::thread::sleep(Duration::from_millis(250)),
        }
    }
    unreachable!()
}

/// Match bar-daemon's autostart retries: bar waits 40 × 250ms, others 4 × 250ms.
/// Return dump JSON to the caller; successful commands have no stdout output.
/// `workspace` has its own entry point (no retries, local fallback).
pub fn run_client(args: &[String]) -> Result<Option<String>, String> {
    if let Some(done) = crate::theme::client(args) {
        return done;
    }
    let retries = match args.first().map(String::as_str) {
        Some("workspace") => return workspace::client(args),
        Some("screenshot") => return crate::services::screenshot::client(args),
        Some("bar") => 40,
        _ => 4,
    };
    // Between two tries of the session's supervisor, or after the last one:
    // it doesn't wait for the user.
    let stream = connect(0)
        .or_else(|_| connect(if crate::supervisor::wanted() { 40 } else { retries }))
        .map_err(|e| format!("daemon not running ({}): {e}", socket_path().display()))?;
    exchange(stream, args)
}

/// One attempt, no retries: None if no daemon is listening.
pub fn try_daemon(args: &[String]) -> Option<Result<Option<String>, String>> {
    let stream = UnixStream::connect(socket_path()).ok()?;
    Some(exchange(stream, args))
}

fn exchange(mut stream: UnixStream, args: &[String]) -> Result<Option<String>, String> {
    let line = serde_json::to_string(args).map_err(|e| e.to_string())?;
    writeln!(stream, "{line}").map_err(|e| e.to_string())?;
    let mut reply = String::new();
    BufReader::new(stream)
        .read_line(&mut reply)
        .map_err(|e| e.to_string())?;
    let reply = reply.trim();
    if let Some(error) = reply.strip_prefix("error: ") {
        return Err(error.into());
    }
    if reply.is_empty() {
        return Err("daemon closed without a reply".into());
    }
    if reply == "ok" {
        Ok(None)
    } else if matches!(args.first().map(String::as_str), Some("dump" | "gnome" | "rec" | "probe")) {
        serde_json::from_str::<serde_json::Value>(reply).map_err(|e| e.to_string())?;
        Ok(Some(reply.into()))
    } else {
        Err(format!("unexpected reply: {reply}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn a_window_command_can_name_its_output() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(split_output(&args(&["toggle", "calendar"])), (args(&["toggle", "calendar"]), None));
        let named = (args(&["toggle", "quicksettings"]), Some("HDMI-A-1".to_string()));
        assert_eq!(split_output(&args(&["toggle", "quicksettings", "--output", "HDMI-A-1"])), named);
        assert_eq!(split_output(&args(&["toggle", "--output=HDMI-A-1", "quicksettings"])), named);
        // Without a name: as if not given.
        assert_eq!(split_output(&args(&["open", "calendar", "--output"])), (args(&["open", "calendar"]), None));
        assert_eq!(split_output(&args(&["open", "calendar", "--output="])), (args(&["open", "calendar"]), None));
    }

    #[test]
    fn a_setting_changed_from_a_script_opens_nothing() {
        assert!(!opens(&["settings", "set", "workspaces.count", "5"]) && !opens(&["settings", "reset", "all"]) && !opens(&["close", "settings"]));
        assert!(opens(&["settings"]) && opens(&["settings", "open", "bar"]) && opens(&["notch", "tools"]) && opens(&["toggle", "rog"]));
    }

    fn exchange(line: &str) -> String {
        let (mut client, server) = UnixStream::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let worker = std::thread::spawn(move || handle_client(server));
        writeln!(client, "{line}").unwrap();
        let mut reply = String::new();
        BufReader::new(client).read_line(&mut reply).unwrap();
        worker.join().unwrap();
        reply
    }

    #[test]
    fn protocol_and_command_routing() {
        assert!(exchange("{}").starts_with("error: expected a JSON array"));
        assert!(exchange(r#"["listen","wm"]"#).starts_with("error: unknown command"));
        assert!(exchange(r#"["dump","not-a-topic"]"#).starts_with("error: unknown topic"));
        assert!(exchange(r#"["dump"]"#).starts_with("error: usage:"));
        assert!(exchange(r#"["dump","wm"]"#).contains("has no value yet"));
        let value = serde_json::json!({"active": 2, "mode": "default"});
        bus::publish("wm", &value);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&exchange(r#"["dump","wm"]"#)).unwrap(),
            value
        );
        // Validation of backend commands does not wait for an App reply.
        assert!(exchange(r#"["volume","invalid"]"#).starts_with("error: volume:"));
        assert!(exchange(r#"["apps","invalid"]"#).starts_with("error: apps:"));
        assert!(exchange(r#"["wallpaper","invalid"]"#).starts_with("error: wallpaper:"));
        assert!(exchange(r#"["clipboard","invalid"]"#).starts_with("error: clipboard:"));
        assert!(exchange(r#"["display","invalid"]"#).starts_with("error: display:"));
        assert!(exchange(r#"["notify","invalid"]"#).starts_with("error: notify:"));
        assert!(exchange(r#"["workspace","nope"]"#).starts_with("error: usage: workspace"));
        assert!(exchange(r#"["screenshot","window"]"#).starts_with("error: screenshot:"));
        // Tailscale is gone from the bar: no command reaches its CLI.
        assert!(exchange(r#"["tailscale","up"]"#).starts_with("error: unknown command"));

        for command in ["theme", "bar", "toggle", "open", "close", "close-all"] {
            let args = vec![command.to_string(), "calendar".into()];
            let expected = args.clone();
            let worker = std::thread::spawn(move || dispatch(&args));
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                let queued = bus::drain();
                if let Some((args, reply)) = queued.into_iter().find_map(|i| match i {
                    bus::Inbound::Command(args, _, reply) => Some((args, reply)),
                    _ => None,
                }) {
                    assert_eq!(args, expected);
                    reply.send(Err("view rejected command".into())).unwrap();
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "UI command never reached the bus"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(worker.join().unwrap(), Err("view rejected command".into()));
        }
    }
}
