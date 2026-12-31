//! `nosbar screenshot region|full`: capture, put it in a frame, save,
//! copy and notify, all in-process (replaces i3/scripts/take_edit_copy.sh
//! with maim/slop/ImageMagick/xclip/notify-send).
//!
//! Flow: grab the whole screen first; `region` then lets the user drag over
//! that frozen image (overlay.rs) and `full` takes the monitor under the
//! pointer. The raw capture goes to ~/Pictures/Screenshots/originals/ and the
//! edited one (edit.rs) to ~/Pictures/Screenshots/, both
//! `Screenshot_<YYYY-mm-dd_HH-MM-SS>.png`. The edited PNG becomes the
//! CLIPBOARD (owner.rs) and a "Captura copiada" notification shows it with
//! Abrir / Carpeta buttons.
//!
//! With the daemon running, the client sends the command over the IPC socket
//! and the daemon does the work on its own `screenshot` thread (never the UI
//! thread); the daemon keeps owning the clipboard. Without it, the client
//! does everything itself and leaves a small `--serve-clipboard` child that
//! owns the clipboard until something else is copied.

pub mod adjust;
pub mod capture;
pub mod controls;
pub mod edit;
pub mod freeze;
pub mod geom;
pub mod gnome;
pub mod lasso;
pub mod marks;
pub mod overlay;
pub mod owner;
pub mod pane;
pub mod reader;
pub mod record;
pub mod snip;
pub mod windows;

use crate::i18n::tr;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};

use super::{notifications, util};

/// Who a notification is from, and what it says.
pub fn app() -> &'static str {
    tr("Captura", "Screenshot")
}
fn copied() -> &'static str {
    tr("Captura copiada", "Screenshot copied")
}
fn failed() -> &'static str {
    tr("No se pudo guardar la captura", "Couldn't save the screenshot")
}
const USAGE: &str = "screenshot: expected region | full [--edit] [--watermark NAME] | bar [clean | video] | window | color | text \
    | record stop | record pause | folder photos | folder videos | delete FILE | edit [FILE]";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Region,
    Full,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub mode: Mode,
    /// Name after the watermark icon (WATERMARK_TEXT of the client).
    pub name: String,
    /// `--edit`: open the editor on the capture (unframed, like the capture
    /// bar's photo) instead of copying it.
    pub edit: bool,
}

/// `region|full [--edit] [--watermark NAME]`.
pub fn parse(args: &[&str]) -> Result<Request, String> {
    parse_with(args, edit::default_name())
}

/// `parse` with the name to use when none is given (Ajustes → Capturas).
pub fn parse_with(args: &[&str], fallback: &str) -> Result<Request, String> {
    let (mode, rest) = match args {
        ["region", rest @ ..] => (Mode::Region, rest),
        ["full", rest @ ..] => (Mode::Full, rest),
        _ => return Err(USAGE.into()),
    };
    let (mut name, mut edit) = (None, false);
    let mut rest = rest.iter();
    while let Some(a) = rest.next() {
        match *a {
            "--edit" if !edit => edit = true,
            "--watermark" if name.is_none() => name = Some(rest.next().ok_or(USAGE)?.to_string()),
            _ => return Err(USAGE.into()),
        }
    }
    Ok(Request {
        mode,
        edit,
        name: name
            .map(|n| clean_name(&n))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| default_name(fallback)),
    })
}

/// The watermark from Ajustes, or `edit::default_name` when it's empty.
fn default_name(setting: &str) -> String {
    Some(clean_name(setting))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| edit::default_name().into())
}

/// Longest watermark name kept: the pill (and the frame) grows with it.
const NAME_MAX: usize = 64;

/// One line of at most NAME_MAX characters: the label is a single line and
/// anything on the IPC socket can send a name.
fn clean_name(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(NAME_MAX)
        .collect::<String>()
        .trim()
        .to_string()
}

pub fn default_dir() -> PathBuf {
    util::home().join("Pictures/Screenshots")
}

/// Ajustes → Capturas → Carpeta, or ~/Pictures/Screenshots.
pub fn output_dir() -> PathBuf {
    super::prefs::folder(&super::prefs::get().shot_folder).unwrap_or_else(default_dir)
}

/// (edited, original) for a capture named `base` (no extension).
pub fn paths(dir: &Path, base: &str) -> (PathBuf, PathBuf) {
    let name = format!("{base}.png");
    (dir.join(&name), dir.join("originals").join(name))
}

/// `paths` for the first of `stamp`, `stamp_2`, `stamp_3`... not taken yet,
/// so two captures in the same second do not overwrite each other.
pub fn free_paths(dir: &Path, stamp: &str) -> (PathBuf, PathBuf) {
    let taken = |(e, o): &(PathBuf, PathBuf)| e.exists() || o.exists();
    let first = paths(dir, stamp);
    if !taken(&first) {
        return first;
    }
    (2..1000)
        .map(|n| paths(dir, &format!("{stamp}_{n}")))
        .find(|p| !taken(p))
        .unwrap_or(first)
}

/// File name (no extension) for a capture taken `now` with the strftime
/// `fmt` from Ajustes. A '/' or control character becomes '-' (the name
/// stays in the folder), leading dots go (no hidden files) and an invalid
/// or empty result falls back to the default format.
pub fn file_base<Tz: chrono::TimeZone>(fmt: &str, now: &chrono::DateTime<Tz>) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let clean = |s: String| {
        let s: String = s
            .chars()
            .map(|c| if c == '/' || c.is_control() { '-' } else { c })
            .collect();
        // Dots and spaces together: ". ." must not leave a hidden ".".
        let s = s.trim_start_matches(|c: char| c == '.' || c.is_whitespace()).trim_end();
        // NAME_MAX of most filesystems is 255 bytes; leave room for "_NNN.png".
        let mut end = s.len().min(240);
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s[..end].to_string()
    };
    // File names keep chrono's English names (ASCII, and the capture
    // thread doesn't carry the UI's settings).
    crate::settings::format_clock_in(fmt, now, true)
        .map(clean)
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| now.format(super::prefs::SHOT_NAME).to_string())
}

/// `/home/me/Pictures` -> `~/Pictures`.
pub fn tilde(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if home != Path::new("/") => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    }
}

pub fn notification_body(w: u32, h: u32, dir: &Path) -> String {
    format!("{w} × {h} · {}", tilde(dir, &util::home()))
}

/// Where the clipboard and the notification go.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sink {
    /// Inside the daemon: its owner thread and notification service.
    Daemon,
    /// No daemon: a detached clipboard child and a D-Bus notification.
    Standalone,
}

/// Capture, edit, save, copy and notify. Ok(false) = cancelled.
fn take(req: &Request, sink: Sink) -> Result<bool, String> {
    if sink == Sink::Daemon && freeze::desk().is_some() {
        return take_frozen(req);
    }
    let shot = if crate::session::is_wayland() {
        grab_wayland(req.mode, sink)?
    } else {
        grab_x11(req, sink)?
    };
    let Some(shot) = shot else { return Ok(false) };
    if req.edit {
        snip::edit_shot(&shot)?;
    } else {
        save(&req.name, sink, shot)?;
    }
    Ok(true)
}

/// Over the frozen screen, on a full desktop.
fn take_frozen(req: &Request) -> Result<bool, String> {
    let shot = match req.mode {
        Mode::Full => freeze::Shot::Rgb(freeze::full()?),
        Mode::Region => match freeze::region()? {
            Some(shot) => shot,
            None => return Ok(false),
        },
    };
    match shot {
        freeze::Shot::Rgb(shot) if req.edit => snip::edit_shot(&shot)?,
        freeze::Shot::Rgb(shot) => finish(shot, &req.name)?,
        shot => snip::keep(&shot)?,
    }
    Ok(true)
}

/// Save a region or a whole screen on a full desktop: framed, with the original next
/// to it, only when Ajustes asks for the watermark.
fn finish(shot: edit::Rgb, name: &str) -> Result<(), String> {
    match super::prefs::get().watermark_on {
        true => save(name, Sink::Daemon, shot),
        false => snip::keep(&freeze::Shot::Rgb(shot)),
    }
}

/// Copy a saved capture and show it, on a full desktop, with what to do with it.
fn announce(path: &Path, dir: &Path, (w, h): (u32, u32)) {
    if let Err(e) = freeze::copy_file(path) {
        eprintln!("nosbar: screenshot: clipboard: {e}");
    }
    let (p, d) = (path.to_string_lossy(), dir.to_string_lossy());
    let run = |what: &str| notifications::local_run(&["screenshot", what, &p]);
    said(notifications::post_local(
        tr("Captura", "Screenshot"),
        tr("Captura copiada", "Screenshot copied"),
        &notification_body(w, h, dir),
        Some(&p),
        &[
            (tr("Editar", "Edit"), &run("edit")),
            (tr("Carpeta", "Folder"), &d),
            (tr("Borrar", "Delete"), &run("delete")),
        ],
    ));
}

/// The notice of the last capture.
static SAID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn said(id: u32) {
    SAID.store(id, Ordering::Relaxed);
}

/// Take the notice of the last capture off the screen, so it isn't in the
/// next one: it stays in the list. True: it was on it.
pub(super) fn hush() -> bool {
    match SAID.swap(0, Ordering::Relaxed) {
        0 => false,
        id => notifications::put_away(&[id]),
    }
}

/// This program, also when an update put another one in its place since it
/// started (the kernel then calls the old one "… (deleted)").
pub fn own_exe() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(match exe.to_str().and_then(|p| p.strip_suffix(" (deleted)")) {
        Some(path) if !exe.exists() => path.into(),
        _ => exe,
    })
}


/// slurp, with the daemon's open popup keeping the keyboard away meanwhile:
/// slurp takes it (Escape) and the popup, which would close on losing it,
/// stays and shows in the capture. Taken back once slurp is done.
fn slurp(sink: Sink, args: &[&str]) -> std::io::Result<std::process::Output> {
    let held = sink == Sink::Daemon;
    if held {
        keyboard("hold-keyboard");
    }
    let out = util::command("slurp").args(args).output();
    if held {
        keyboard("regrab-keyboard");
    }
    out
}

fn grab_wayland(mode: Mode, sink: Sink) -> Result<Option<edit::Rgb>, String> {
    let mut grim = util::command("grim");
    if mode == Mode::Region {
        let selection = slurp(sink, &[]).map_err(|e| format!("slurp: {e}"))?;
        let geometry = String::from_utf8_lossy(&selection.stdout);
        if !selection.status.success() || geometry.trim().is_empty() {
            return Ok(None);
        }
        grim.args(["-g", geometry.trim()]);
    } else {
        // Full: only the monitor under the pointer, like on X11, and
        // never the whole layout.
        let (outputs, pointer) = outputs_and_pointer();
        let name = match full_target(outputs.as_deref(), pointer.as_deref()) {
            Target::Output(name) => name,
            Target::Ask => match pick_output(sink)? {
                Some(name) => name,
                None => return Ok(None),
            },
        };
        grim.args(["-o", &name]);
    }
    let output = grim.arg("-").output().map_err(|e| format!("grim: {e}"))?;
    if !output.status.success() {
        return Err(format!("grim: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    let img = image::load_from_memory_with_format(&output.stdout, image::ImageFormat::Png)
        .map_err(|e| format!("grim: {e}"))?.into_rgb8();
    Ok(Some(edit::Rgb { w: img.width(), h: img.height(), data: img.into_raw() }))
}

/// The output `screenshot full` takes.
#[derive(Debug, PartialEq, Eq)]
enum Target {
    Output(String),
    /// Several outputs and none known to be under the pointer: the user
    /// picks one.
    Ask,
}

/// The pointer's output when it's known, else the only output there is.
/// `outputs` None: they couldn't be listed.
fn full_target(outputs: Option<&[String]>, pointer: Option<&str>) -> Target {
    match (outputs, pointer) {
        (Some(all), Some(p)) if all.iter().any(|o| o == p) => Target::Output(p.to_owned()),
        (None, Some(p)) => Target::Output(p.to_owned()),
        (Some([only]), _) => Target::Output(only.clone()),
        _ => Target::Ask,
    }
}

/// The Wayland outputs and the one under the pointer. Hyprland has both;
/// sway only lists them (its focused output may not be the pointer's);
/// elsewhere the `outputs` topic lists the enabled ones.
fn outputs_and_pointer() -> (Option<Vec<String>>, Option<String>) {
    use crate::session::Wm;
    match crate::session::wm() {
        Wm::Hyprland => match crate::services::hyprland::monitors_at_cursor() {
            Some((all, at)) => (Some(all), at),
            None => (None, None),
        },
        Wm::Sway => {
            let listed = util::command("swaymsg")
                .args(["-t", "get_outputs", "-r"])
                .output()
                .ok()
                .and_then(|out| serde_json::from_slice::<Vec<serde_json::Value>>(&out.stdout).ok());
            let names = listed.map(|all| {
                all.iter()
                    .filter(|o| o["active"] != false)
                    .filter_map(|o| o["name"].as_str())
                    .map(str::to_owned)
                    .collect()
            });
            (names, None)
        }
        _ => {
            let topic = crate::bus::last("outputs").and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
            let names = topic.and_then(|v| {
                let all: Vec<String> = v["outputs"]
                    .as_array()?
                    .iter()
                    .filter(|o| o["enabled"] == true)
                    .filter_map(|o| o["name"].as_str())
                    .map(str::to_owned)
                    .collect();
                (!all.is_empty()).then_some(all)
            });
            (names, None)
        }
    }
}

/// Let the user click the output to take (`slurp -o`). Ok(None) =
/// cancelled; Err when slurp can't run, so nothing is taken.
fn pick_output(sink: Sink) -> Result<Option<String>, String> {
    let picked = slurp(sink, &["-o", "-f", "%o"])
        .map_err(|e| format!("screenshot full: several outputs and none under the pointer (slurp: {e})"))?;
    let name = String::from_utf8_lossy(&picked.stdout).trim().to_owned();
    Ok((picked.status.success() && !name.is_empty()).then_some(name))
}

fn grab_x11(req: &Request, sink: Sink) -> Result<Option<edit::Rgb>, String> {
    let (conn, screen_num) = x11rb::connect(None).map_err(|e| e.to_string())?;
    let (root, sw, sh) = {
        let s = &x11rb::connection::Connection::setup(&conn).roots[screen_num];
        (s.root, s.width_in_pixels, s.height_in_pixels)
    };
    let frame = capture::grab_root(&conn, root, sw, sh)?;
    let rect = match req.mode {
        Mode::Full => capture::monitor_under_pointer(&conn, root, frame.bounds()),
        Mode::Region => {
            if sink == Sink::Daemon {
                release_keyboard();
            }
            match overlay::select(&conn, screen_num, &frame, crate::ui::scale::global())? {
                Some(r) => r,
                None => return Ok(None),
            }
        }
    };
    drop(conn);
    if !rect.is_capture() {
        return Ok(None);
    }
    Ok(Some(frame.crop_rgb(rect)))
}

fn save(name: &str, sink: Sink, shot: edit::Rgb) -> Result<(), String> {
    let dir = output_dir();
    if crate::services::guard::may_write(&dir.join("originals")) {
        std::fs::create_dir_all(dir.join("originals"))
            .map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let base = file_base(&super::prefs::get().shot_name, &chrono::Local::now());
    let (edited, original) = free_paths(&dir, &base);
    let (edited_png, saved) = std::thread::scope(|s| {
        let raw = s.spawn(|| {
            let png = edit::encode_png(&shot)?;
            edit::write_atomic(&original, &png)
        });
        let png = edit::encode_png(&edit::compose(&shot, name));
        let saved = raw.join().unwrap_or_else(|_| Err("encoder panicked".into()));
        (png, saved)
    });
    saved?;
    let edited_png = edited_png?;
    edit::write_atomic(&edited, &edited_png)?;

    let edited_s = edited.to_string_lossy().into_owned();
    let dir_s = dir.to_string_lossy().into_owned();
    let body = notification_body(shot.w, shot.h, &dir);
    if sink == Sink::Daemon && freeze::desk().is_some() {
        announce(&edited, &dir, (shot.w, shot.h));
        return Ok(());
    }
    let copy = if crate::session::is_wayland() {
        copy_wayland(&edited)
    } else if sink == Sink::Daemon {
        owner::daemon().and_then(|o| o.set_png(edited_png))
    } else {
        spawn_clipboard_child(&edited)
    };
    if let Err(e) = copy {
        eprintln!("nosbar: screenshot: clipboard: {e}");
    }
    match sink {
        Sink::Daemon => {
            notifications::post_local(
                app(),
                copied(),
                &body,
                Some(&edited_s),
                &[(tr("Abrir", "Open"), &edited_s), (tr("Carpeta", "Folder"), &dir_s)],
            );
        }
        Sink::Standalone => {
            if let Err(e) = notify_dbus(&body, &edited_s) {
                eprintln!("nosbar: screenshot: notification: {e}");
            }
        }
    }
    Ok(())
}

pub(super) fn copy_wayland(path: &Path) -> Result<(), String> {
    let png = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let status = util::command("wl-copy").args(["--type", "image/png"])
        .stdin(png).status().map_err(|e| format!("wl-copy: {e}"))?;
    if !status.success() {
        return Err(format!("wl-copy: {status}"));
    }
    Ok(())
}

// ------------------------------------------------------------ daemon

/// Ask the UI thread to let go of the keyboard before the overlay grabs:
/// an open dialog or popup holds it, and Escape would not reach the
/// overlay. The popups stay open (the frame already shows them) and take
/// the keyboard back once the overlay is done. The UI replies before it
/// ungrabs, so this only waits for the command to be taken; the overlay's
/// grab retries cover the rest.
fn release_keyboard() {
    keyboard("release-keyboard");
}

/// One of the UI's keyboard commands (release-, hold-, regrab-keyboard).
pub(in crate::services) fn keyboard(cmd: &str) {
    let (tx, rx) = channel();
    crate::bus::command(vec![cmd.into()], tx);
    let _ = rx.recv_timeout(std::time::Duration::from_secs(1));
}

enum Job {
    /// Super+S and Print: one capture, replied to when done.
    Shot(Request, Sender<Result<(), String>>),
    /// The capture bar (Super+Shift+S); nobody waits for it.
    Snip,
    /// A full desktop: a selection for something else than a file, or the window.
    Pick(freeze::Want, bool),
    Window,
}

static BUSY: AtomicBool = AtomicBool::new(false);

/// The daemon's screenshot thread: keeps its font and label caches between
/// captures and runs one capture at a time.
fn worker() -> Result<Sender<Job>, String> {
    static TX: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
    if let Some(tx) = TX.get() {
        return Ok(tx.lock().unwrap_or_else(|e| e.into_inner()).clone());
    }
    let (tx, rx) = channel::<Job>();
    std::thread::Builder::new()
        .name("screenshot".into())
        .spawn(move || {
            for job in rx {
                let (r, reply) = match job {
                    Job::Shot(req, reply) => (take(&req, Sink::Daemon).map(|_| ()), Some(reply)),
                    Job::Snip if freeze::desk().is_some() => (freeze::session(freeze::Want::Bar, false), None),
                    Job::Snip => (snip::session(), None),
                    Job::Pick(want, clean) => {
                        let done = freeze::session(want, clean);
                        reader::gave_up();
                        (done, None)
                    }
                    Job::Window => (freeze::window(), None),
                };
                // From a key binding nobody sees the IPC error (e.g. a folder
                // from Ajustes that can't be written): say so.
                if let Err(e) = &r {
                    notifications::post_local(app(), failed(), &crate::i18n::errors::said(e), None, &[]);
                }
                // Hand the capture's big buffers (frame, edit, shadow) back to
                // the system instead of keeping them in this thread's arena.
                // SAFETY: plain glibc call, no pointers involved.
                unsafe { libc::malloc_trim(0) };
                BUSY.store(false, Ordering::SeqCst);
                if let Some(reply) = reply {
                    let _ = reply.send(r);
                }
            }
        })
        .map_err(|e| e.to_string())?;
    let tx = TX.get_or_init(|| Mutex::new(tx));
    Ok(tx.lock().unwrap_or_else(|e| e.into_inner()).clone())
}

/// Open the capture bar on the screenshot thread (returns at once).
fn start_snip() -> Result<(), String> {
    if BUSY.swap(true, Ordering::SeqCst) {
        return Err("screenshot: already taking one".into());
    }
    worker()
        .and_then(|w| w.send(Job::Snip).map_err(|e| e.to_string()))
        .map_err(|e| {
            BUSY.store(false, Ordering::SeqCst);
            format!("screenshot: {e}")
        })
}

/// The captures a full desktop adds. None: not one of them, or not on one.
fn desk_command(args: &[&str]) -> Option<Result<(), String>> {
    let desk = freeze::desk()?;
    use freeze::Want;
    // `clean`: asked from a menu of ours, which is not part of the picture.
    let job = match args {
        ["bar"] | ["bar", "clean" | "video"] => {
            if snip::active() || record::recording() {
                desk.pressed_again();
                return Some(snip::bar_key());
            }
            if args.get(1) == Some(&"video") {
                snip::start_with(snip::Kind::Video);
            }
            Job::Pick(Want::Bar, args.get(1) == Some(&"clean"))
        }
        // A second press gives up, like the capture bar's key.
        ["region"] if snip::active() => {
            snip::cancel();
            desk.pressed_again();
            return Some(Ok(()));
        }
        ["window"] => Job::Window,
        ["color"] => Job::Pick(Want::Color, true),
        ["text"] => Job::Pick(Want::Text, true),
        ["record", "pause"] => return Some(record::toggle_pause()),
        ["tools"] => {
            reader::publish_tools();
            return Some(Ok(()));
        }
        ["folder", what @ ("photos" | "videos")] => {
            let dir = if *what == "photos" { output_dir() } else { record::video_dir() };
            let made = !super::guard::may_write(&dir) || std::fs::create_dir_all(&dir).is_ok();
            return Some(match made {
                true => util::spawn("xdg-open", &[&dir.to_string_lossy()]),
                false => Err(dir.display().to_string()),
            });
        }
        _ => return None,
    };
    BUSY.store(true, Ordering::SeqCst);
    Some(worker().and_then(|w| w.send(job).map_err(|e| e.to_string())).map_err(|e| format!("screenshot: {e}")))
}

/// IPC command in the daemon: replies once the capture is saved and copied
/// (or cancelled).
pub fn command(args: &[&str]) -> Result<(), String> {
    if let Some(r) = desk_command(args) {
        return r;
    }
    match args {
        // Super+Shift+S: the capture bar, or stop the recording.
        ["bar"] if crate::session::is_wayland() => return command(&["region"]),
        ["bar"] => return snip::bar_key(),
        ["snip", "close"] => {
            snip::cancel();
            crate::services::recorder::take::cancel();
            return Ok(());
        }
        ["record", "stop"] => return record::stop().map(|_| ()).map_err(|e| format!("screenshot: {e}")),
        _ => {}
    }
    let req = parse_with(args, &super::prefs::get().watermark)?;
    // A full desktop queues it: on GNOME the screen is already frozen for it.
    if BUSY.swap(true, Ordering::SeqCst) && freeze::desk().is_none() {
        return Err("screenshot: already taking one".into());
    }
    let (tx, rx) = channel();
    let sent = worker().and_then(|w| w.send(Job::Shot(req, tx)).map_err(|e| e.to_string()));
    if let Err(e) = sent {
        BUSY.store(false, Ordering::SeqCst);
        return Err(format!("screenshot: {e}"));
    }
    rx.recv()
        .map_err(|_| "screenshot: worker stopped".to_string())?
        .map_err(|e| format!("screenshot: {e}"))
}

// ------------------------------------------------------------ client

/// `nosbar screenshot ...`: through the daemon if it runs, else here.
pub fn client(args: &[String]) -> Result<Option<String>, String> {
    let words: Vec<&str> = args.iter().skip(1).map(String::as_str).collect();
    if let ["--serve-clipboard", path] = words.as_slice() {
        if crate::session::is_wayland() { return copy_wayland(Path::new(path)).map(|_| None); }
        return serve_clipboard(Path::new(path)).map(|_| None);
    }
    // The bar and the recorder live in the daemon. Without it the key
    // still takes a region.
    match words.as_slice() {
        ["bar"] => {
            if let Some(reply) = crate::ipc::try_daemon(args) {
                return reply;
            }
            let mut region = args.to_vec();
            region[1] = "region".into();
            return client(&region);
        }
        ["delete", path] => {
            let (path, shots) = (Path::new(path), output_dir());
            let own = [shots.join("originals"), shots, record::video_dir()];
            reader::discard(path, &own)?;
            // What it looked like before the watermark goes with it.
            let original = path.with_file_name("originals").join(path.file_name().unwrap_or_default());
            return match original.exists() {
                true => reader::discard(&original, &own),
                false => Ok(()),
            }
            .map(|()| None);
        }
        ["snip" | "record" | "folder", ..] | ["window" | "color" | "text"] | ["bar", _] => {
            return crate::ipc::try_daemon(args).unwrap_or_else(|| Err("daemon not running".into()));
        }
        _ => {}
    }
    let mut req = parse(&words)?;
    let name = std::env::var("WATERMARK_TEXT").ok().filter(|n| !n.is_empty());
    let mut forward = args.to_vec();
    if let (Some(name), false) = (&name, words.contains(&"--watermark")) {
        forward.extend(["--watermark".into(), name.clone()]);
        let name = clean_name(name);
        if !name.is_empty() {
            req.name = name;
        }
    }
    if let Some(reply) = crate::ipc::try_daemon(&forward) {
        return reply;
    }
    // No daemon: the watermark from Ajustes unless one was given.
    if !forward.iter().any(|a| a == "--watermark") {
        req.name = default_name(&super::prefs::get().watermark);
    }
    take(&req, Sink::Standalone).map(|_| None).inspect_err(|e| {
        let _ = notify_dbus_as(failed(), e, "");
    })
}

/// Start `nosbar screenshot --serve-clipboard FILE` detached and wait
/// until it owns the clipboard.
fn spawn_clipboard_child(png: &Path) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    let exe = own_exe()?;
    let mut child = util::command(exe)
        .arg("screenshot")
        .arg("--serve-clipboard")
        .arg(png)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut line = String::new();
    if let Some(out) = child.stdout.take() {
        let _ = BufReader::new(out).read_line(&mut line);
    }
    if line.trim() == "ok" {
        Ok(())
    } else {
        let _ = child.kill();
        let _ = child.wait();
        Err("the clipboard child did not start".into())
    }
}

/// Child side: own the clipboard with the PNG until something else is copied.
fn serve_clipboard(path: &Path) -> Result<(), String> {
    use std::io::Write;
    let png = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let (owner, served) = owner::spawn(true)?;
    owner.set_png(png)?;
    let mut out = std::io::stdout();
    let _ = writeln!(out, "ok");
    let _ = out.flush();
    // Detach stdout from the parent's pipe (its read ends even if it waits
    // for EOF) without leaving fd 1 free for the next open() to take.
    if let Ok(null) = std::fs::OpenOptions::new().write(true).open("/dev/null") {
        use std::os::fd::AsRawFd;
        // SAFETY: dup2 onto stdout of two valid descriptors.
        unsafe { libc::dup2(null.as_raw_fd(), 1) };
    }
    served
        .join()
        .unwrap_or_else(|_| Err("clipboard thread panicked".into()))
}

/// Standalone notification through whatever notification daemon runs.
fn notify_dbus(body: &str, image: &str) -> Result<(), String> {
    notify_dbus_as(copied(), body, image)
}

fn notify_dbus_as(summary: &str, body: &str, image: &str) -> Result<(), String> {
    use std::collections::HashMap;
    use zbus::zvariant::Value;
    let conn = zbus::blocking::Connection::session().map_err(|e| e.to_string())?;
    let mut hints: HashMap<&str, Value> = HashMap::new();
    if !image.is_empty() {
        hints.insert("image-path", Value::from(image));
    }
    conn.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        &(app(), 0u32, image, summary, body, Vec::<&str>::new(), hints, -1i32),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_shot_takes_one_known_output_or_asks() {
        let two = ["eDP-1".to_string(), "HDMI-A-1".to_string()];
        let one = ["eDP-1".to_string()];
        let out = |n: &str| Target::Output(n.into());
        assert_eq!(full_target(Some(&two), Some("HDMI-A-1")), out("HDMI-A-1"));
        assert_eq!(full_target(Some(&one), None), out("eDP-1"));
        assert_eq!(full_target(None, Some("eDP-1")), out("eDP-1"));
        // Several and the pointer's unknown (or stale): never the whole layout.
        assert_eq!(full_target(Some(&two), None), Target::Ask);
        assert_eq!(full_target(Some(&two), Some("DP-3")), Target::Ask);
        assert_eq!(full_target(None, None), Target::Ask);
        assert_eq!(full_target(Some(&[]), None), Target::Ask);
    }

    #[test]
    fn parses_modes_and_watermark() {
        assert_eq!(parse(&["region"]).unwrap().mode, Mode::Region);
        assert_eq!(parse(&["full"]).unwrap().name, edit::default_name());
        assert_eq!(parse(&["full", "--watermark", "Yo"]).unwrap().name, "Yo");
        assert_eq!(parse(&["full", "--watermark", ""]).unwrap().name, edit::default_name());
        assert!(parse(&[]).is_err());
        assert!(parse(&["window"]).is_err());
        assert!(parse(&["full", "extra"]).is_err());
        assert!(!parse(&["region"]).unwrap().edit);
        let r = parse(&["region", "--edit", "--watermark", "Yo"]).unwrap();
        assert!(r.edit && r.name == "Yo");
        assert!(parse(&["region", "--watermark", "Yo", "--edit"]).unwrap().edit);
        assert!(parse(&["region", "--edit", "--edit"]).is_err());
        assert!(parse(&["region", "--watermark"]).is_err());
        assert_eq!(parse(&["full", "--watermark", " \n "]).unwrap().name, edit::default_name());
        assert_eq!(parse(&["full", "--watermark", "a\nb"]).unwrap().name, "a b");
        let long = "x".repeat(500);
        assert_eq!(parse(&["full", "--watermark", &long]).unwrap().name.len(), NAME_MAX);
    }

    #[test]
    fn watermark_falls_back_to_the_setting_then_the_default() {
        assert_eq!(parse_with(&["full"], "Blog").unwrap().name, "Blog");
        assert_eq!(parse_with(&["full"], "").unwrap().name, edit::default_name());
        assert_eq!(parse_with(&["full"], " \t ").unwrap().name, edit::default_name());
        assert_eq!(parse_with(&["full", "--watermark", "Yo"], "Blog").unwrap().name, "Yo");
        let long = "y".repeat(100);
        assert_eq!(parse_with(&["region"], &long).unwrap().name.len(), NAME_MAX);
        assert_eq!(parse_with(&["region"], "a\nb").unwrap().name, "a b");
    }

    #[test]
    fn file_name_format_is_sanitized() {
        use chrono::TimeZone;
        let t = chrono::Local.with_ymd_and_hms(2026, 12, 7, 9, 5, 3).unwrap();
        assert_eq!(file_base(crate::services::prefs::SHOT_NAME, &t), "Screenshot_2026-12-07_09-05-03");
        assert_eq!(file_base("%Y%m%d_%H%M%S", &t), "20261207_090503");
        assert_eq!(file_base("shots/%Y", &t), "shots-2026");
        assert_eq!(file_base("../%H", &t), "-09");
        assert_eq!(file_base(".hidden_%M", &t), "hidden_05");
        // Invalid or empty formats use the default name.
        assert_eq!(file_base("%Q", &t), "Screenshot_2026-12-07_09-05-03");
        assert_eq!(file_base("", &t), "Screenshot_2026-12-07_09-05-03");
        assert_eq!(file_base(" .. ", &t), "Screenshot_2026-12-07_09-05-03");
        assert_eq!(file_base(". .", &t), "Screenshot_2026-12-07_09-05-03");
        assert_eq!(file_base(". . %H", &t), "09");
        assert_eq!(file_base("a/../../%H", &t), "a-..-..-09");
    }

    #[test]
    fn same_second_captures_get_their_own_names() {
        let dir = std::env::temp_dir().join(format!("nosbar-shot-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("originals")).unwrap();
        let stamp = "2026-12-07_09-05-03";
        assert_eq!(free_paths(&dir, stamp), paths(&dir, stamp));
        std::fs::write(paths(&dir, stamp).1, b"x").unwrap();
        assert_eq!(free_paths(&dir, stamp), paths(&dir, &format!("{stamp}_2")));
        std::fs::write(paths(&dir, &format!("{stamp}_2")).0, b"x").unwrap();
        assert_eq!(free_paths(&dir, stamp), paths(&dir, &format!("{stamp}_3")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn file_names_match_the_script() {
        use chrono::TimeZone;
        let t = chrono::Local.with_ymd_and_hms(2026, 12, 7, 9, 5, 3).unwrap();
        let base = file_base(crate::services::prefs::SHOT_NAME, &t);
        assert_eq!(base, "Screenshot_2026-12-07_09-05-03");
        let dir = Path::new("/home/me/Pictures/Screenshots");
        let (edited, original) = paths(dir, &base);
        assert_eq!(
            edited,
            Path::new("/home/me/Pictures/Screenshots/Screenshot_2026-12-07_09-05-03.png")
        );
        assert_eq!(
            original,
            Path::new("/home/me/Pictures/Screenshots/originals/Screenshot_2026-12-07_09-05-03.png")
        );
        assert_eq!(tilde(dir, Path::new("/home/me")), "~/Pictures/Screenshots");
        assert_eq!(tilde(dir, Path::new("/home/other")), dir.display().to_string());
    }
}
