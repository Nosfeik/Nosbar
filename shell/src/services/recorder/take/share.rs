//! A stream of the screen on Hyprland, whose only way to PipeWire is its
//! portal backend. The desktop's asks the user what to share with a program
//! that every app of the session goes through, so the recorder starts one of
//! its own: the same program on a private bus with nobody else on it, with a
//! settings folder where the one that answers what to share is a script that
//! says what was already chosen. It lives as long as the recording, and the
//! desktop's, with its chooser, is left as it was.

use std::collections::HashMap;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use zbus::blocking::Connection;
use zbus::zvariant::{ObjectPath, OwnedValue, Value};

use super::portal::Portal;
use crate::services::util;

const PROGRAM: &str = "xdg-desktop-portal-hyprland";
/// It is not in the PATH.
const PLACES: [&str; 3] = ["/usr/lib", "/usr/libexec", "/usr/local/lib"];
const DEST: &str = "org.freedesktop.impl.portal.desktop.hyprland";
const ROOT: &str = "/org/freedesktop/portal/desktop";
const IFACE: &str = "org.freedesktop.impl.portal.ScreenCast";
/// It takes some 60 ms.
const STARTS: Duration = Duration::from_secs(5);

/// What is asked for, in what it reads: `screen:eDP-1`,
/// `region:eDP-1@x,y,w,h` or, by Hyprland's address, `window:N`.
const PICK: &str = "NOSBAR_PICK";
/// Its own list says which of its numbers is each window's address. A title
/// has no `>]` in it (the portal takes them out), so nothing can pretend.
const PICKER: &str = r#"#!/bin/sh
case $NOSBAR_PICK in
window:*)
    n=${NOSBAR_PICK#window:}
    case $XDPH_WINDOW_SHARING_LIST in *"[HE>]$n[HA>]"*) ;; *) exit 1 ;; esac
    l=${XDPH_WINDOW_SHARING_LIST%%"[HE>]$n[HA>]"*}
    l=${l##*"[HA>]"}
    echo "[SELECTION]/window:${l%%"[HC>]"*}" ;;
*) echo "[SELECTION]/$NOSBAR_PICK" ;;
esac
"#;

/// Runs until it is dropped.
pub struct Share {
    child: Child,
    // Its connections stay open while it runs.
    bus: Option<Portal>,
    dir: PathBuf,
}

/// The files it is started with.
const FILES: [&str; 2] = ["hypr/xdph.conf", "pick"];
const BUS: &str = "bus";

fn prepare(dir: &Path) -> std::io::Result<()> {
    clear(dir);
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir.join("hypr"))?;
    let put = |name: &str, mode: u32, text: &str| {
        use std::io::Write;
        std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(mode).open(dir.join(name))?.write_all(text.as_bytes())
    };
    // The recorder takes 60 a second: more is work for nothing.
    put(FILES[0], 0o600, &format!("screencopy {{\n    max_fps = 60\n    custom_picker_binary = {}\n}}\n", dir.join(FILES[1]).display()))?;
    put(FILES[1], 0o700, PICKER)
}

fn clear(dir: &Path) {
    for f in FILES.iter().chain([&BUS]) {
        let _ = std::fs::remove_file(dir.join(f));
    }
    // Only if nothing is left in them.
    let _ = std::fs::remove_dir(dir.join("hypr"));
    let _ = std::fs::remove_dir(dir);
}

fn runtime() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from)
}

/// The folders of a bar that died while it recorded.
pub fn sweep() {
    let left = |name: &str| {
        let pid = name.strip_prefix("nosbar-rec-")?.split_once("-share")?.0;
        Some(pid.parse::<u32>().is_ok() && !Path::new("/proc").join(pid).exists())
    };
    for e in std::fs::read_dir(runtime()).into_iter().flatten().flatten() {
        if e.file_name().to_str().and_then(left) == Some(true) {
            clear(&e.path());
        }
    }
}

fn program() -> Option<PathBuf> {
    PLACES.iter().map(|p| Path::new(p).join(PROGRAM)).find(|p| p.is_file())
}

/// Hyprland can be recorded.
pub fn there() -> bool {
    program().is_some()
}

/// The stream of `pick`, and its node. On the thread of the recording: it
/// ends with it.
pub fn start(pick: &str) -> Result<(Share, u32), String> {
    let exe = program().ok_or_else(|| format!("{PROGRAM}: not installed"))?;
    // One begins before the other ends when what is shared changes its size.
    static N: AtomicU32 = AtomicU32::new(0);
    let dir = runtime().join(format!("nosbar-rec-{}-share{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let fail = |e: std::io::Error| format!("{}: {e}", dir.display());
    prepare(&dir).map_err(fail)?;
    let (tx, rx) = channel();
    let started = Portal::empty(&dir.join(BUS), tx).and_then(|bus| {
        let mut cmd = util::command(exe);
        cmd.env("DBUS_SESSION_BUS_ADDRESS", bus.address())
            .env("XDG_CONFIG_HOME", &dir)
            .env(PICK, pick)
            .arg("--quiet")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        // SAFETY: prctl is async-signal-safe and touches no Rust state.
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        let child = cmd.spawn().map_err(|e| format!("{PROGRAM}: {e}"))?;
        Ok(Share { child, bus: Some(bus), dir: dir.clone() })
    });
    if started.is_err() {
        clear(&dir);
    }
    let mut share = started?;
    let conn = connection(&rx, &mut share.child)?;
    let node = asked(&conn, &mut share.child)?;
    Ok((share, node))
}

/// `node`, with an end to the wait. What comes while it is still starting
/// stays in its queue until something else comes: it is knocked at.
fn asked(c: &Connection, child: &mut Child) -> Result<u32, String> {
    let (tx, rx) = channel();
    let theirs = c.clone();
    std::thread::Builder::new().name("recorder share".into()).spawn(move || tx.send(node(&theirs))).map_err(|e| e.to_string())?;
    let until = Instant::now() + STARTS;
    loop {
        if let Ok(n) = rx.recv_timeout(Duration::from_millis(25)) {
            return n;
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!("{PROGRAM}: {status}"));
        }
        if Instant::now() > until {
            return Err(format!("{PROGRAM}: it says nothing"));
        }
        let _ = knock(c);
    }
}

fn knock(c: &Connection) -> zbus::Result<()> {
    let ping = zbus::Message::method(ROOT, "Ping")?.destination(DEST)?.interface("org.freedesktop.DBus.Peer")?.with_flags(zbus::message::Flags::NoReplyExpected)?;
    c.send(&ping.build(&())?)
}

/// The connection it does its work in: the one that asks for its name. Its
/// libraries make some more.
fn connection(rx: &Receiver<Connection>, child: &mut Child) -> Result<Connection, String> {
    let until = Instant::now() + STARTS;
    loop {
        if let Ok(c) = rx.recv_timeout(Duration::from_millis(50)) {
            return Ok(c);
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!("{PROGRAM}: {status}"));
        }
        if Instant::now() > until {
            return Err(format!("{PROGRAM}: it says nothing"));
        }
    }
}

type Options<'a> = HashMap<&'a str, Value<'a>>;

/// The three steps of the portal, asked as the desktop's would.
fn node(c: &Connection) -> Result<u32, String> {
    let path = |p: &str| ObjectPath::try_from(format!("{ROOT}/{p}")).map_err(|e| e.to_string());
    let session = path("session/1_1/nosbar")?;
    let app = "nosbar";
    let request = |n: &str| path(&format!("request/1_1/{n}"));
    let ask = |method: &str, body: &dyn Fn() -> zbus::Result<zbus::Message>| -> Result<HashMap<String, OwnedValue>, String> {
        let answer = body().map_err(|e| format!("{PROGRAM}: {method}: {e}"))?;
        let (code, found): (u32, HashMap<String, OwnedValue>) = answer.body().deserialize().map_err(|e| format!("{PROGRAM}: {method}: {e}"))?;
        // The only one that is refused is what isn't there.
        if code == 0 { Ok(found) } else { Err(format!("{PROGRAM}: {method}: {code}: sin ventana")) }
    };
    let (a, b, s) = (request("a")?, request("b")?, request("c")?);
    let none = Options::new;
    let hidden = || Options::from([("types", Value::from(7u32)), ("cursor_mode", Value::from(1u32))]);
    ask("CreateSession", &|| c.call_method(Some(DEST), ROOT, Some(IFACE), "CreateSession", &(&a, &session, app, none())))?;
    ask("SelectSources", &|| c.call_method(Some(DEST), ROOT, Some(IFACE), "SelectSources", &(&b, &session, app, hidden())))?;
    let mut found = ask("Start", &|| c.call_method(Some(DEST), ROOT, Some(IFACE), "Start", &(&s, &session, app, "", none())))?;
    let streams: Vec<(u32, HashMap<String, OwnedValue>)> =
        found.remove("streams").and_then(|v| v.try_into().ok()).ok_or_else(|| format!("{PROGRAM}: no stream"))?;
    streams.first().map(|(node, _)| *node).ok_or_else(|| format!("{PROGRAM}: no stream"))
}

fn end(child: &mut Child) {
    // SAFETY: plain kill(2) on our own child's pid.
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    let until = Instant::now() + Duration::from_secs(1);
    while Instant::now() < until {
        if matches!(child.try_wait(), Ok(Some(_)) | Err(_)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = child.kill();
    let _ = child.wait();
}

impl Drop for Share {
    fn drop(&mut self) {
        end(&mut self.child);
        self.bus.take();
        clear(&self.dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The script says what was chosen, and a window by the number the
    /// portal gave it, whatever the titles say.
    #[test]
    fn the_script_answers_for_us() {
        let dir = std::env::temp_dir().join(format!("nosbar-share-{}", std::process::id()));
        prepare(&dir).unwrap();
        let list = "11[HC>]uno[HT>]a [HE> ]42[HA> ][HE>]94093969934800[HA>]22[HC>]uno[HT>]b 'c'[HE>]42[HA>]33[HC>][HT>][HE>]421[HA>]";
        let says = |pick: &str| {
            let out = util::command(dir.join("pick")).env(PICK, pick).env("XDPH_WINDOW_SHARING_LIST", list).output().unwrap();
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        assert_eq!(says("screen:eDP-1"), "[SELECTION]/screen:eDP-1");
        assert_eq!(says("region:eDP-1@1,2,30,40"), "[SELECTION]/region:eDP-1@1,2,30,40");
        assert_eq!(says("window:42"), "[SELECTION]/window:22");
        assert_eq!(says("window:421"), "[SELECTION]/window:33");
        assert_eq!(says("window:94093969934800"), "[SELECTION]/window:11");
        assert_eq!(says("window:4"), "");
        assert!(std::fs::read_to_string(dir.join("hypr/xdph.conf")).unwrap().contains("max_fps = 60"));
        clear(&dir);
        assert!(!dir.exists());
    }
}
