//! Services → UI. Replaces bar-daemon's hub.rs: services keep calling
//! `publish(topic, &value)` with the same topics and JSON as before; instead
//! of fanning lines out to `bar-daemon listen` clients, the latest value is
//! queued for the UI thread, which is woken through a pipe it polls.
//!
//! CONTRACT shared by services/*, ipc.rs and ui/*.

use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::sync::{Mutex, OnceLock};

/// Existing topics retain bar-daemon's JSON contracts (see services/README.md).
/// Additional UI events, with monotonically increasing process-local `seq`
/// values so repeated requests survive value deduplication:
///
/// - `osd`: `{"kind":"volume","seq":1}`. Triggered by volume up/down and
///   sink mute-toggle, not slider changes or microphone mute. UI shows/retriggers
///   the volume OSD for 2000ms; the `volume` topic supplies its contents.
/// - `lock_osd`: `{"caps":true,"num":false,"seq":1}`. Triggered only by a
///   Caps Lock transition, preserving the old behavior. UI shows/retriggers for
///   1200ms only once a bar exists. Initial XKB state does not trigger it.
/// - `screen`: `{"width":1920,"height":1080,"seq":1}`. RandR size change,
///   debounced by 800ms, after requesting a wallpaper repaint. Zero dimensions
///   mean no connected output. UI recreates/repositions its windows and applies
///   i3 gaps for its current bar position. The old VirtualBox workaround exposed
///   the whole screen 1200ms after reopening; that repaint belongs to the UI.
/// - `wallpaper_background`: `{"path":"/home/user/.config/eww/assets/wallpaper.png","seq":1}`.
///   Emitted after writing the resized launcher background. UI invalidates its
///   cached image at `path`; the legacy asset path is retained for compatibility.
///
/// The bus coalesces topics: views must treat these as latest-state triggers,
/// not as a lossless event log, and own all window visibility/expiry timers.
pub const TOPICS: &[&str] = &[
    // What the machine has that no other topic tells (services/machine.rs).
    "machine",
    // Bigger text, more contrast, less motion (services/access.rs).
    "access",
    "rog",
    "tray",
    "tray_menu",
    // The tray menu the notch shows, live while it is open (services/tray.rs).
    "tray_tree",
    // Pomodoro, countdown and stopwatch: once a second while one runs.
    "timer",
    // The month's events, while the clock popup is open (services/agenda.rs).
    "agenda",
    // Packages waiting to be updated (services/updates.rs).
    "updates",
    // Looks and modes saved by the user (services/presets.rs).
    "presets",
    "wm",
    // GNOME's dock: its edge and what it takes there (views/notch/dock.rs).
    "dock",
    // Its settings, mirrored by `dock.*` (services/dock.rs).
    "dock_settings",
    "volume",
    "sys", // Includes nullable system battery telemetry; see services/README.md.
    "notifications",
    "media",
    "media_positions",
    // A cover is ready for the dashboard: `{key}` (views/notch/widgets/art.rs).
    "media_art",
    "apps",
    // A number that changes when the launcher or the emoji have to look
    // again: other applications installed or open, the list read.
    "launcher",
    "wallpapers",
    "clipboard",
    // A new preview is ready (services/clipboard/detail.rs): `{id, gen}`.
    "clipboard_view",
    "display",
    "keyboard",
    "weather",
    "osd",
    "brightness",
    "lock_osd",
    "screen",
    "wallpaper_background",
    // Ajustes → Wallpaper → accent from the wallpaper (services/wallpaper.rs).
    "wallpaper_accent",
    // How light it is was read (services/backdrop.rs): a number that changes.
    "backdrop",
    // A tile of the notch's Wallpapers page has its picture.
    "wall_tiles",
    // Settings: avatar picker thumbnails, GNOME color-scheme changes and the
    // effective settings (`nosbar dump settings`). See settings.rs.
    "avatars",
    "color_scheme",
    "settings",
    // Ajustes: live touchpad/key repeat values, the i3 bindsym list,
    // power-profiles-daemon. See services/{input,power}.rs.
    "input",
    "shortcuts",
    // GNOME: Super went down and up alone with the page of the shortcuts open,
    // a number that changes each time.
    "super_alone",
    "power",
    // What logind lets the power menu do (services/leave.rs), GNOME's idle
    // times (services/idle/gnome.rs), and the two switches of the board:
    // caffeine and game mode, `{"on": bool}`.
    "leave",
    // GNOME's lock screen is up: true or false (services/leave.rs).
    "locked",
    "idle",
    "caffeine",
    "game",
    // Ajustes: Pantalla, Red, Sonido; see services/README.md.
    "outputs",
    "nightlight",
    "wifi",
    "vpn",
    // The VPN's tunnel and the pinned target (services/tunnel.rs).
    "tunnel",
    "netspeed",
    "bluetooth",
    "audio_devices",
    // The models that take the noise away, and the one being downloaded
    // (services/recorder/noise).
    "noise_models",
    // The models that write the captions, and the one being downloaded
    // (services/recorder/voice/shop.rs).
    "caption_models",
    // The model that finds who is in front of the webcam, and how far its
    // download is (services/recorder/matte).
    "person_model",
    // App icons and names of the workspace indicators (services/wsicons.rs).
    "wsicons",
    // A video from the capture bar: `{active, elapsed}` (screenshot/record.rs).
    "recording",
    // How loud the microphone is, while something shows it (recorder/take/meter.rs).
    "mic_level",
    // The camera has a picture to show, its size and which one it is, about
    // 30 times a second while it is shown (recorder/take/look.rs).
    "recorder_camera",
    // What is going on, for the closed notch (services/activity.rs), and its
    // launcher icon in the accent (views/notch/bar_icon.rs).
    "activity",
    "notch_icon",
    // The icon of a notification has a copy that reads on the notch
    // (services/tray_icon.rs).
    "icon_seen",
    // Microphone, camera and screen in use, on GNOME (services/notifications/gnome.rs).
    "privacy",
    // The sessions of Claude Code and which ones wait (services/claude.rs).
    "claude",
    // The notch's notes page (services/notes.rs).
    "notes",
    // GNOME: the capture bar has a selection ready (screenshot/snip.rs) and
    // whether the text reader is installed (views/notch/tools.rs).
    "snip",
    "tools",
    // The notch's dashboard: the machine while its page is open
    // (services/metrics.rs) and the board (services/kanban.rs).
    "metrics",
    "kanban",
    // Hyprland. A picture of a window or a workspace is new, `{gen}`
    // (services/hypr/vistas.rs): the switcher and the dock's previews.
    "thumbs",
    // What our own dock shows: apps, drives, the trash (services/hypr/dock.rs).
    "dock_items",
];

/// Something the UI thread must handle.
pub enum Inbound {
    Topic(&'static str, serde_json::Value),
    /// IPC command, the output the pointer was on when it came (Hyprland
    /// shortcuts: where the windows it opens go) and the channel the reply
    /// goes to.
    Command(Vec<String>, Option<String>, Sender<Result<(), String>>),
    /// The GNOME extension asks if this thread still goes round: it answers
    /// with `vivo` (services/gnome.rs).
    Alive,
}

#[derive(Default)]
struct State {
    last: HashMap<&'static str, String>,
    queue: Vec<Inbound>,
    /// Write end of the wake pipe; set by the UI with `set_wake_fd`.
    wake_fd: Option<i32>,
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(Default::default)
}

fn lock() -> std::sync::MutexGuard<'static, State> {
    state().lock().unwrap_or_else(|e| e.into_inner())
}

fn wake(fd: Option<i32>) {
    if let Some(fd) = fd {
        let b = 1u8;
        // Non-blocking pipe: a full pipe already means "wake up".
        unsafe { libc::write(fd, &b as *const u8 as *const libc::c_void, 1) };
    }
}

/// Wake the UI thread for something that is not a topic: it reads it itself.
pub fn wake_ui() {
    let fd = lock().wake_fd;
    wake(fd);
}

/// Publish a new value. Identical consecutive values are dropped.
pub fn publish(topic: &'static str, value: &serde_json::Value) {
    let line = value.to_string();
    let mut s = lock();
    if s.last.get(topic).map(String::as_str) == Some(line.as_str()) {
        return;
    }
    s.last.insert(topic, line);
    // Only the newest value of a topic matters.
    s.queue.retain(|i| !matches!(i, Inbound::Topic(t, _) if *t == topic));
    s.queue.push(Inbound::Topic(topic, value.clone()));
    let fd = s.wake_fd;
    drop(s);
    wake(fd);
}

/// Queue an IPC command for the UI thread.
pub fn command(args: Vec<String>, reply: Sender<Result<(), String>>) {
    command_at(args, None, reply);
}

/// `command` with the output the pointer was on.
pub fn command_at(args: Vec<String>, output: Option<String>, reply: Sender<Result<(), String>>) {
    let mut s = lock();
    s.queue.push(Inbound::Command(args, output, reply));
    let fd = s.wake_fd;
    drop(s);
    wake(fd);
}

/// Ask the UI thread for a sign of life.
pub fn alive() {
    let mut s = lock();
    if !s.queue.iter().any(|i| matches!(i, Inbound::Alive)) {
        s.queue.push(Inbound::Alive);
    }
    let fd = s.wake_fd;
    drop(s);
    wake(fd);
}

/// UI side: register the write end of a non-blocking pipe.
pub fn set_wake_fd(fd: i32) {
    let mut s = lock();
    s.wake_fd = Some(fd);
    let pending = !s.queue.is_empty();
    drop(s);
    if pending {
        wake(Some(fd));
    }
}

/// UI side: take everything queued, in order.
pub fn drain() -> Vec<Inbound> {
    std::mem::take(&mut lock().queue)
}

/// Latest raw JSON of a topic, if any (debugging / `nosbar dump`).
pub fn last(topic: &str) -> Option<String> {
    lock().last.get(topic).cloned()
}
