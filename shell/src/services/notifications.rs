//! org.freedesktop.Notifications server (zbus) producing the same JSON the
//! original gjs `myshell` produced: { dnd, count, icon, notifications, popups }.
//! On GNOME the shell is the server: `gnome` mirrors its list and sends back
//! what the user does. On Hyprland this server does what GNOME's does
//! (`full`): critical ones wait and pass do not disturb, quiet ones only go to
//! the list, a click brings the app up, an app that quits leaves its history.

use super::notify_policy::{self as policy, Context, Reason, Rule};
use super::{apps, util};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use zbus::zvariant::{OwnedValue, Value};

mod gnome;

const PATH: &str = "/org/freedesktop/Notifications";
const IFACE: &str = "org.freedesktop.Notifications";

#[derive(Clone, Serialize, Deserialize)]
struct Action {
    id: String,
    label: String,
    /// position in the list; eww passes this back instead of the raw key so
    /// app-provided strings never reach a shell command line
    #[serde(default)]
    index: usize,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Time {
    hour: String,
    minute: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Urgency {
    Low,
    #[default]
    Normal,
    Critical,
}

fn no(b: &bool) -> bool {
    !*b
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Notification {
    id: u32,
    app_name: String,
    app_icon: String,
    summary: String,
    body: String,
    actions: Vec<Action>,
    time: Time,
    #[serde(default)]
    timestamp: i64,
    image: Option<String>,
    /// Posted by nosbar itself (`post_local`), never by a D-Bus client:
    /// only these may run their `xdg-open:` actions.
    #[serde(default, skip_serializing_if = "no")]
    local: bool,
    #[serde(default)]
    urgency: Urgency,
    /// Stays after its actions run (a player's).
    #[serde(default, skip_serializing_if = "no")]
    resident: bool,
    /// Only a popup: neither listed nor saved.
    #[serde(default, skip_serializing_if = "no")]
    transient: bool,
    /// It has an action of its own for a click.
    #[serde(default, skip_serializing_if = "no")]
    default_action: bool,
    /// Desktop file and one-color icon name (GNOME).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    app_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    symbol: String,
    /// The extension's id while GNOME still has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    gnome: Option<u64>,
    /// When GNOME last asked to show it (Unix ms).
    #[serde(skip)]
    asked: i64,
    /// Who sent it and can still be answered: its name on the bus and its
    /// process (0: not known).
    #[serde(skip)]
    sender: Option<(String, u32)>,
}

struct Popup {
    id: u32,
    /// How long it stays once it is on screen; None = until it is closed.
    wait: Option<Duration>,
    /// Set while it counts: on screen and with nothing holding it.
    until: Option<Instant>,
}

#[derive(Default)]
struct State {
    next_id: u32,
    /// The manual do not disturb switch.
    dnd: bool,
    list: Vec<Notification>,
    popups: Vec<Popup>,
    /// The pointer is over the popups: their time stops.
    held: bool,
    /// Ids of GNOME closed here: it may still list them for a moment.
    closed: Vec<u64>,
    /// Ajustes → Notificaciones (`configure`).
    cfg: policy::Config,
    /// Fullscreen / screen sharing, from the i3 service.
    ctx: Context,
    /// Effective do not disturb at the last publish.
    active: Option<Reason>,
    /// Hash of the history last written to disk.
    saved: u64,
    /// The screen is locked: nobody would see a popup. What came meanwhile
    /// and its time.
    locked: bool,
    waiting: Vec<(u32, Duration)>,
}

impl State {
    fn reason(&self) -> Option<Reason> {
        policy::dnd_reason(self.dnd, &self.cfg, self.ctx, now_minute())
    }
}

fn now_minute() -> u16 {
    use chrono::Timelike;
    let now = chrono::Local::now();
    (now.hour() * 60 + now.minute()) as u16
}

enum Signal {
    Closed(u32, u32),
    /// With the process that sent it (0: not known).
    Action(u32, String, u32),
    /// Its own action, asked for with a click on it: where there is a window
    /// to bring up, the app gets the word for it first.
    Open(u32, Origin),
}

/// The app of a notification, to find its window.
#[derive(Default)]
struct Origin {
    pid: u32,
    app_id: String,
    name: String,
}

/// Own server of a full desktop: it behaves as GNOME's.
fn full() -> bool {
    crate::session::is_hyprland()
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static SIGNALS: OnceLock<Mutex<Sender<Signal>>> = OnceLock::new();
/// Wakes the schedule thread.
static SCHEDULE: OnceLock<Mutex<Sender<()>>> = OnceLock::new();

/// The popups or the schedule changed: `schedule_loop` looks again.
fn wake() {
    if let Some(tx) = SCHEDULE.get() {
        let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(());
    }
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let st = guard.get_or_insert_with(load);
    let r = f(st);
    sync(st);
    r
}

/// Drop the oldest entries past the history limit (their images too). GNOME
/// lets go of them as well, or they would be back once the list is cleared.
fn trim(st: &mut State) {
    let extra = st.list.len().saturating_sub(policy::HISTORY_MAX);
    let old: Vec<u32> = st.list[..extra].iter().map(|n| n.id).collect();
    gnome::expire(st, &old);
    for id in old {
        remove(st, id);
    }
}

fn cache_file() -> PathBuf {
    util::cache_dir().join("notifications.json")
}

fn image_dir() -> PathBuf {
    util::cache_dir().join("notifications")
}

/// Images this server wrote itself (`<image_dir>/<id>.png`): the only ones
/// it deletes. A client's `image-path` (even `<image_dir>/../x`) never is.
fn own_image(path: &str) -> bool {
    let p = std::path::Path::new(path);
    p.parent() == Some(image_dir().as_path())
        && p.file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".png"))
            .is_some_and(|id| id.parse::<u32>().is_ok())
}

/// A history file bigger than this is not read (100 capped entries are far smaller).
const HISTORY_FILE_MAX: u64 = 16 << 20;

fn load() -> State {
    use std::os::unix::fs::PermissionsExt;
    let file = cache_file();
    let mut list: Vec<Notification> = Vec::new();
    if let Ok(meta) = std::fs::metadata(&file) {
        // It holds message text: owner only (older builds wrote it 0644).
        if meta.permissions().mode() & 0o077 != 0 {
            let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600));
        }
        let parsed = (meta.len() <= HISTORY_FILE_MAX)
            .then(|| std::fs::read(&file).ok())
            .flatten()
            .and_then(|b| serde_json::from_slice::<Vec<Notification>>(&b).ok());
        match parsed {
            Some(l) => list = l,
            None => {
                // Keep the bad file aside instead of overwriting it on the next change.
                let bad = file.with_extension("json.bad");
                eprintln!("nosbar: notifications: unreadable history, moved to {}", bad.display());
                let _ = std::fs::rename(&file, bad);
            }
        }
    }
    // History: only the newest HISTORY_MAX survive a restart.
    let extra = list.len().saturating_sub(policy::HISTORY_MAX);
    for old in list.drain(..extra) {
        if let Some(img) = old.image.filter(|i| own_image(i)) {
            let _ = std::fs::remove_file(img);
        }
    }
    let next_id = list.iter().map(|n| n.id).max().unwrap_or(0) + 1;
    let saved = if extra == 0 { serde_json::to_vec(&list).map_or(0, |d| hash(&d)) } else { 0 };
    State {
        next_id,
        list,
        saved,
        dnd: full() && dnd_file().exists(),
        ..Default::default()
    }
}

/// Do not disturb outlives the session, as GNOME's does.
fn dnd_file() -> PathBuf {
    util::cache_dir().join("do-not-disturb")
}

fn hash(data: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    data.hash(&mut h);
    h.finish()
}

/// Atomic write (temporary file + rename), so a crash never leaves half a history.
fn save_history(data: &[u8]) -> std::io::Result<()> {
    let dir = util::cache_dir();
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!(".notifications.json.{}.tmp", std::process::id()));
    // Owner only: the history holds message text.
    let write = || -> std::io::Result<()> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        f.write_all(data)
    };
    write().inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    std::fs::rename(&tmp, cache_file()).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

fn sync(st: &mut State) {
    let reason = st.reason();
    if reason.is_some() && st.active.is_none() {
        // Do not disturb just turned on: only high-priority popups stay.
        let keep: Vec<u32> = st
            .list
            .iter()
            .filter(|n| policy::rule_for(&st.cfg.rules, &n.app_name) == Rule::High || sticky(n))
            .map(|n| n.id)
            .collect();
        st.popups.retain(|p| keep.contains(&p.id));
    }
    st.active = reason;
    st.held &= !st.popups.is_empty();
    let popups: Vec<&Notification> = st
        .popups
        .iter()
        .filter_map(|p| st.list.iter().find(|n| n.id == p.id))
        .collect();
    let list: Vec<&Notification> = st.list.iter().filter(|n| !n.transient).collect();
    let on = reason.is_some();
    let icon = if on {
        "󰂛"
    } else if list.is_empty() {
        "󰂚"
    } else {
        "󱅫"
    };
    crate::bus::publish(
        "notifications",
        &json!({
            "dnd": {
                // `enabled`/`state` are the manual switch (quicksettings tile);
                // `active` and `reason` say whether popups are held right now.
                "enabled": st.dnd,
                "state": if st.dnd { "on" } else { "off" },
                "icon": if on { "󰂛" } else { "󰂚" },
                "active": on,
                "reason": reason.map(Reason::as_str),
            },
            "count": list.len(),
            "icon": icon,
            "notifications": list,
            "popups": popups,
        }),
    );
    if let Ok(data) = serde_json::to_vec(&list) {
        let h = hash(&data);
        if h != st.saved {
            match save_history(&data) {
                Ok(()) => st.saved = h,
                Err(e) => eprintln!("nosbar: notifications: {}: {e}", cache_file().display()),
            }
        }
    }
}

/// Settings changed (UI thread; never blocks on I/O beyond the publish).
pub fn configure(cfg: policy::Config) {
    {
        let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let st = guard.get_or_insert_with(load);
        if st.cfg == cfg {
            return;
        }
        st.cfg = cfg;
        sync(st);
    }
    wake();
}

/// Fullscreen / screen sharing changed (i3 service). Cheap when nothing changed.
pub fn set_context(fullscreen: bool, sharing: bool) {
    static LAST: AtomicU8 = AtomicU8::new(0);
    let bits = 0x80 | u8::from(fullscreen) | u8::from(sharing) << 1;
    if LAST.swap(bits, Ordering::Relaxed) != bits {
        with_state(|st| st.ctx = Context { fullscreen, sharing: sharing || SHARED.load(Ordering::Relaxed) });
    }
}

/// The screen is shared, for sure and not by the title of a window
/// (`hypr/privacidad.rs`).
static SHARED: AtomicBool = AtomicBool::new(false);

fn set_shared(on: bool) {
    if SHARED.swap(on, Ordering::Relaxed) != on {
        with_state(|st| st.ctx.sharing = on);
    }
}

/// The lock screen came or went. The last ones that came meanwhile come out
/// when it goes, as GNOME does.
fn lock(st: &mut State, on: bool) {
    st.locked = on;
    if on {
        return;
    }
    let came = std::mem::take(&mut st.waiting);
    for (id, wait) in &came[came.len().saturating_sub(policy::NOTCH_STACK)..] {
        show(st, *id, *wait);
    }
}

/// Critical ones wait for the user (elsewhere they always timed out).
fn sticky(n: &Notification) -> bool {
    n.urgency == Urgency::Critical && crate::session::full()
}

/// Popups whose time is over go away.
fn expire(st: &mut State, now: Instant) {
    let over: Vec<u32> = st.popups.iter().filter(|p| p.until.is_some_and(|t| t <= now)).map(|p| p.id).collect();
    st.popups.retain(|p| !over.contains(&p.id));
    let gone: Vec<u32> = st.list.iter().filter(|n| n.transient && over.contains(&n.id)).map(|n| n.id).collect();
    gnome::expire(st, &gone);
    for id in gone {
        if remove(st, id) {
            emit(Signal::Closed(id, 1));
        }
    }
}

/// Start the time of the popups on screen; the ones behind them wait their
/// turn. How long until the first one is over.
fn arm(st: &mut State, now: Instant) -> Option<Duration> {
    if st.held {
        return None;
    }
    // Only ones that wait for the user in sight: the last makes room.
    if let Some(next) = st.popups.iter().position(|p| p.wait.is_some()).filter(|i| *i >= st.cfg.stack) {
        let p = st.popups.remove(next);
        st.popups.insert(st.cfg.stack - 1, p);
    }
    let shown = st.popups.iter_mut().take(st.cfg.stack);
    let ends = shown.filter_map(|p| {
        let wait = p.wait?;
        Some(*p.until.get_or_insert(now + wait))
    });
    ends.min().map(|t| t.saturating_duration_since(now))
}

/// Stop their time, and go on with what was left (a moment at least).
fn hold(st: &mut State, on: bool, now: Instant) {
    st.held = on;
    for p in st.popups.iter_mut().filter(|_| on) {
        if let Some(t) = p.until.take() {
            p.wait = Some(t.saturating_duration_since(now).max(Duration::from_millis(1500)));
        }
    }
}

/// Ends the popups' time, and republishes at every schedule edge so the bell
/// and popups follow the clock.
fn schedule_loop(rx: Receiver<()>) {
    loop {
        let (popup, edge) = with_state(|st| {
            let now = Instant::now();
            expire(st, now);
            let edge = st
                .cfg
                .schedule
                .map(|(from, to)| policy::minutes_to_edge(now_minute(), from, to));
            (arm(st, now), edge)
        });
        // A few seconds past the minute, so the edge has really passed.
        let edge = edge.map(|min| {
            use chrono::Timelike;
            let sec = u64::from(chrono::Local::now().second());
            Duration::from_millis((u64::from(min) * 60).saturating_sub(sec) * 1000 + 2000)
        });
        let r = match popup.into_iter().chain(edge).min() {
            Some(wait) => rx.recv_timeout(wait),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        if matches!(r, Err(RecvTimeoutError::Disconnected)) {
            return;
        }
    }
}

fn emit(sig: Signal) {
    if let Some(tx) = SIGNALS.get() {
        let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(sig);
    }
}

/// GNOME's id of `id`, which from now on is not listed again.
fn forget(st: &mut State, id: u32) -> Option<u64> {
    let gid = st.list.iter().find(|n| n.id == id)?.gnome?;
    st.closed.push(gid);
    Some(gid)
}

/// Close it here and wherever it came from.
fn close(st: &mut State, ids: &[u32]) {
    let gone: Vec<u64> = ids.iter().filter_map(|id| forget(st, *id)).collect();
    gnome::close(&gone);
    for id in ids {
        if remove(st, *id) {
            emit(Signal::Closed(*id, 2));
        }
    }
}

fn dismiss(st: &mut State, id: u32) {
    st.popups.retain(|p| p.id != id);
    if st.list.iter().any(|n| n.id == id && n.transient) {
        close(st, &[id]);
    }
}

/// A click on it: its own action, or its app.
fn activate(st: &mut State, id: u32) -> Option<Vec<String>> {
    let n = st.list.iter().find(|n| n.id == id)?;
    if let Some(gid) = n.gnome {
        gnome::activate(gid);
        // GNOME says when it is gone (a resident one stays).
        st.popups.retain(|p| p.id != id);
        return None;
    }
    let words = |w: &[&str]| Some(w.iter().map(|s| (*s).to_string()).collect());
    let open = n.actions.first().filter(|_| n.local).and_then(|a| a.id.strip_prefix(LOCAL_OPEN));
    let run = match open {
        Some(path) => words(&["xdg-open", path]),
        None if full() && !n.local => {
            let origin = Origin { pid: n.sender.as_ref().map_or(0, |s| s.1), app_id: n.app_id.clone(), name: n.app_name.clone() };
            let told = n.default_action && n.sender.is_some();
            let stays = told && n.resident;
            st.popups.retain(|p| p.id != id);
            if told {
                emit(Signal::Open(id, origin));
            } else {
                // On a thread: it asks Hyprland, and the list of apps.
                thread::spawn(move || bring(&origin, false));
            }
            if !stays {
                close(st, &[id]);
            }
            return None;
        }
        None if !n.app_id.is_empty() => words(&["", &n.app_id]),
        None if n.default_action => {
            emit(Signal::Action(id, "default".into(), 0));
            None
        }
        None => {
            dismiss(st, id);
            return None;
        }
    };
    close(st, &[id]);
    run
}

/// Bring up the window of the app or, with none, start the app.
fn bring(app: &Origin, told: bool) {
    let class = app.app_id.trim_end_matches(".desktop");
    if super::hypr::avisos::to_app(app.pid, &[class, &app.name], told) || app.app_id.is_empty() || told {
        return;
    }
    if let Err(e) = apps::command(&["launch", &app.app_id]) {
        eprintln!("nosbar: notifications: {e}");
    }
}

/// The app that sent some is gone: nobody hears their buttons any more. (A
/// script's go away at once and their app is not known: they stay as they
/// are, another process may be listening for it.)
fn orphan(st: &mut State, sender: &str) {
    for n in st.list.iter_mut().filter(|n| n.sender.as_ref().is_some_and(|s| s.0 == sender) && !n.app_id.is_empty()) {
        n.sender = None;
        n.default_action = false;
        n.resident = false;
        n.actions.clear();
    }
}

fn remove(st: &mut State, id: u32) -> bool {
    st.popups.retain(|p| p.id != id);
    let Some(pos) = st.list.iter().position(|n| n.id == id) else {
        return false;
    };
    let n = st.list.remove(pos);
    if let Some(img) = n.image.filter(|i| own_image(i)) {
        let _ = std::fs::remove_file(img);
    }
    true
}

pub fn command(args: &[&str]) -> Result<(), String> {
    let id = |s: &str| s.parse::<u32>().map_err(|_| format!("notify: {s} is not an id"));
    match args {
        ["close", list @ ..] if !list.is_empty() => {
            let list = list.iter().map(|n| id(n)).collect::<Result<Vec<_>, _>>()?;
            with_state(|st| close(st, &list));
        }
        ["dismiss", n] => {
            let n = id(n)?;
            with_state(|st| dismiss(st, n));
        }
        ["activate", n] => {
            let n = id(n)?;
            match with_state(|st| activate(st, n)).as_deref() {
                Some([open, path]) if !open.is_empty() => util::spawn(open, &[path])?,
                Some([_, app]) => apps::command(&["launch", app])?,
                _ => {}
            }
        }
        ["hold", v @ ("on" | "off")] => with_state(|st| hold(st, *v == "on", Instant::now())),
        ["seen"] => gnome::seen(),
        ["action", n, index] => {
            let (n, index) = (id(n)?, index.parse::<usize>().map_err(|e| e.to_string())?);
            let key = with_state(|st| {
                let found = st.list.iter().find(|x| x.id == n)?;
                if let Some(gid) = found.gnome {
                    let stays = found.resident;
                    gnome::action(gid, index);
                    st.popups.retain(|p| p.id != n || stays);
                    return None;
                }
                let pid = found.sender.as_ref().map_or(0, |s| s.1);
                let key = (found.actions.get(index)?.id.clone(), found.local, found.resident, pid);
                if !found.resident {
                    remove(st, n);
                }
                Some(key)
            });
            if let Some((key, local, stays, pid)) = key {
                match key.strip_prefix(LOCAL_OPEN).filter(|_| local) {
                    Some(path) => match path.strip_prefix(LOCAL_RUN) {
                        Some(words) => {
                            let exe = super::screenshot::own_exe()?;
                            util::spawn(&exe.to_string_lossy(), &words.split(WORD).collect::<Vec<_>>())?;
                        }
                        None => util::spawn("xdg-open", &[path])?,
                    },
                    None => emit(Signal::Action(n, key, pid)),
                }
                if !stays {
                    emit(Signal::Closed(n, 2));
                }
            }
        }
        ["clear"] => {
            with_state(|st| {
                let ids: Vec<u32> = st.list.iter().map(|n| n.id).collect();
                close(st, &ids);
            });
        }
        ["dnd"] => set_dnd(None),
        ["dnd", v @ ("on" | "off")] => set_dnd(Some(*v == "on")),
        _ => {
            return Err("notify: expected close ID...|dismiss ID|activate ID|action ID INDEX|hold on|off|seen|clear|dnd [on|off]".into())
        }
    }
    // Popups came or went: the ones behind them start their time.
    wake();
    Ok(())
}

fn set_dnd(on: Option<bool>) {
    let on = with_state(|st| {
        st.dnd = on.unwrap_or(!st.dnd);
        st.dnd
    });
    if full() {
        let file = dnd_file();
        let _ = if on { std::fs::create_dir_all(util::cache_dir()).and_then(|()| std::fs::write(&file, "")) } else { std::fs::remove_file(&file) };
    }
    gnome::dnd(on);
}

/// Save the `image-data` hint (iiibiiay) as a PNG.
fn save_image_data(v: &OwnedValue, id: u32) -> Option<String> {
    let value: Value = v.try_clone().ok()?.into();
    let (w, h, stride, alpha, bits, channels, data) =
        <(i32, i32, i32, bool, i32, i32, Vec<u8>)>::try_from(value).ok()?;
    if w <= 0 || h <= 0 || bits != 8 || !(3..=4).contains(&channels) {
        return None;
    }
    // Client-controlled sizes: no allocation before the data is known to fit.
    if w > 4096 || h > 4096 || stride < w * channels {
        return None;
    }
    let (w, h, stride, channels) = (w as usize, h as usize, stride as usize, channels as usize);
    if data.len() < stride * (h - 1) + w * channels {
        return None;
    }
    let mut pixels = Vec::with_capacity(w * h * channels);
    for row in 0..h {
        let start = row * stride;
        pixels.extend_from_slice(data.get(start..start + w * channels)?);
    }
    std::fs::create_dir_all(image_dir()).ok()?;
    let path = image_dir().join(format!("{id}.png"));
    let file = std::fs::File::create(&path).ok()?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
    enc.set_color(if alpha && channels == 4 {
        png::ColorType::Rgba
    } else {
        png::ColorType::Rgb
    });
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().ok()?;
    writer.write_image_data(&pixels).ok()?;
    Some(path.to_string_lossy().into_owned())
}

fn icon_or_path(s: &str) -> Option<String> {
    if s.is_empty() {
        return None;
    }
    if let Some(p) = util::file_uri_to_path(s) {
        return std::path::Path::new(&p).exists().then_some(p);
    }
    apps::icon_path(s)
}

/// Action key prefix of local notifications: open the rest with xdg-open.
pub const LOCAL_OPEN: &str = "xdg-open:";
/// After it, a command of our own instead of a path (`local_run`).
const LOCAL_RUN: &str = "nosbar:";
const WORD: char = '\u{1f}';

/// A button of `post_local` that runs `nosbar WORDS…`.
pub fn local_run(words: &[&str]) -> String {
    format!("{LOCAL_RUN}{}", words.join(&WORD.to_string()))
}

#[derive(Default)]
struct Post<'a> {
    app_name: String,
    replaces_id: u32,
    app_icon: String,
    summary: String,
    body: String,
    /// (key, label) pairs.
    actions: Vec<(String, String)>,
    image_data: Vec<&'a OwnedValue>,
    image_path: Option<String>,
    symbol: String,
    expire_timeout: i32,
    urgency: Urgency,
    transient: bool,
    default_action: bool,
    local: bool,
    /// The bar's own warnings and answers: a popup even with do not disturb on.
    urgent: bool,
    resident: bool,
    app_id: String,
    sender: Option<(String, u32)>,
    /// A file, or the name of a sound of the system.
    sound: Option<String>,
}

/// At most `max` bytes, cut at a char boundary.
fn clip(mut s: String, max: usize) -> String {
    if s.len() > max {
        let mut end = max;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
    }
    s
}

fn post(p: Post) -> u32 {
    put(p).0
}

/// Whether one of `app` is over the screen now, or only in the list.
fn admits(st: &State, app: &str, urgent: bool) -> bool {
    policy::shows_popup(policy::rule_for(&st.cfg.rules, app), st.reason(), urgent)
}

/// Its id, and if it is over the screen.
fn put(mut p: Post) -> (u32, bool) {
    // As GNOME's: what can't wait passes do not disturb, and what is of no
    // hurry comes out only in the list.
    let quiet = full() && !p.local && p.urgency == Urgency::Low;
    p.urgent |= full() && p.urgency == Urgency::Critical;
    // A client can send any size; the history keeps 100 of these on disk.
    p.app_name = clip(p.app_name, 256);
    p.app_icon = clip(p.app_icon, 1024);
    p.summary = clip(p.summary, 1024);
    p.body = clip(p.body, 8192);
    p.actions.truncate(8);
    if full() && !p.local {
        faces(&mut p);
    }
    let actions: Vec<Action> = p
        .actions
        .into_iter()
        .map(|(id, label)| (clip(id, 4096), clip(label, 256)))
        .filter(|(_, label)| !label.is_empty())
        .enumerate()
        .map(|(index, (id, label))| Action { id, label, index })
        .collect();
    let now = chrono::Local::now();
    let time = Time {
        hour: now.format("%-H").to_string(),
        minute: now.format("%M").to_string(),
    };

    let (id, popup, timeout) = {
        let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let st = guard.get_or_insert_with(load);
        let id = if p.replaces_id > 0 && st.list.iter().any(|n| n.id == p.replaces_id) {
            p.replaces_id
        } else {
            st.next_id += 1;
            st.next_id - 1
        };
        (id, !quiet && admits(st, &p.app_name, p.urgent), st.cfg.timeout_ms)
    };
    if full() && !p.local && p.transient && !popup {
        // Over before it starts.
        emit(Signal::Closed(id, 1));
        return (id, false);
    }

    let image = p
        .image_data
        .iter()
        .find_map(|v| save_image_data(v, id))
        .or_else(|| p.image_path.as_deref().and_then(icon_or_path))
        .or_else(|| icon_or_path(&p.app_icon))
        // The app's desktop entry first (StartupWMClass, as for workspace
        // icons): Orca IDE is "orca" there, while the icon named "orca" is
        // the GNOME screen reader's.
        .or_else(|| apps::for_window(&p.app_name, "").and_then(|(_, icon)| icon))
        .or_else(|| icon_or_path(&p.app_name.to_lowercase()));

    let n = Notification {
        id,
        app_name: p.app_name,
        app_icon: p.app_icon,
        summary: p.summary,
        body: p.body,
        actions,
        time,
        timestamp: now.timestamp(),
        image,
        symbol: p.symbol,
        local: p.local,
        urgency: p.urgency,
        transient: p.transient && popup,
        default_action: p.default_action,
        resident: p.resident,
        app_id: p.app_id,
        sender: p.sender,
        ..Default::default()
    };
    let locked = with_state(|st| {
        match st.list.iter_mut().find(|x| x.id == id) {
            Some(slot) => *slot = n,
            None => st.list.push(n),
        }
        trim(st);
        if popup {
            let ms = u64::try_from(p.expire_timeout).ok().filter(|t| *t > 0).unwrap_or(timeout);
            if st.locked {
                st.waiting.retain(|(w, _)| *w != id);
                st.waiting.push((id, Duration::from_millis(ms)));
            } else {
                show(st, id, Duration::from_millis(ms));
            }
        }
        st.locked
    });
    wake();
    if let Some(sound) = p.sound.filter(|_| popup && !locked) {
        play(&sound);
    }
    (id, popup)
}

/// The app's icon for the corner of its picture, or alone, as a file; an icon
/// of one color is a sign (`named_glyph`).
fn faces(p: &mut Post) {
    let picture = !p.image_data.is_empty() || p.image_path.is_some();
    let class = p.app_id.trim_end_matches(".desktop");
    if p.app_icon.ends_with("-symbolic") {
        p.symbol = std::mem::take(&mut p.app_icon);
    }
    let its = apps::for_window(class, "").or_else(|| apps::for_window(&p.app_name, "")).and_then(|(_, icon)| icon);
    p.app_icon = match icon_or_path(&p.app_icon) {
        // Some give the picture as the icon of the app.
        Some(icon) if !picture || its.is_none() => icon,
        _ => its.unwrap_or_default(),
    };
}

/// The sound an app gives its notification.
fn play(sound: &str) {
    let file = if sound.starts_with('/') { Some(PathBuf::from(sound)) } else { sound_file(sound) };
    let Some(file) = file.filter(|f| util::is_picture(f)) else { return };
    if super::guard::sound_allowed(&format!("notification {}", file.display())) {
        let _ = util::spawn("pw-play", &["--media-role", "Notification", &file.to_string_lossy()]);
    }
}

/// A sound of the freedesktop theme, which every desktop has.
fn sound_file(name: &str) -> Option<PathBuf> {
    // A name, never a way out of the folder.
    if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return None;
    }
    ["oga", "ogg", "wav"].iter().map(|ext| PathBuf::from(format!("/usr/share/sounds/freedesktop/stereo/{name}.{ext}"))).find(|f| f.exists())
}

/// Put it among the popups, or give it its whole time again.
fn show(st: &mut State, id: u32, wait: Duration) {
    let high = |st: &State, id: u32| {
        st.list
            .iter()
            .find(|n| n.id == id)
            .is_some_and(|n| sticky(n) || policy::rule_for(&st.cfg.rules, &n.app_name) == Rule::High)
    };
    let Some(n) = st.list.iter().find(|n| n.id == id) else { return };
    let popup = Popup { id, wait: (!sticky(n)).then_some(wait), until: None };
    if let Some(p) = st.popups.iter_mut().find(|p| p.id == id) {
        *p = popup;
        return;
    }
    // High priority goes above the normal popups, and so does what waits
    // for the user: a low battery is not for the end of the line.
    let at = if high(st, id) {
        st.popups.iter().position(|p| !high(st, p.id)).unwrap_or(st.popups.len())
    } else {
        st.popups.len()
    };
    st.popups.insert(at, popup);
}

/// A notification from nosbar itself (no D-Bus round trip). `open`
/// holds (label, path) buttons that open the path with xdg-open.
pub fn post_local(
    app_name: &str,
    summary: &str,
    body: &str,
    image: Option<&str>,
    open: &[(&str, &str)],
) -> u32 {
    post_marked("", app_name, summary, body, image, open)
}

/// `post_local` with the name of an icon that says what happened
/// (`named_glyph`): over the corner of the picture, or alone without one.
pub fn post_marked(
    symbol: &str,
    app_name: &str,
    summary: &str,
    body: &str,
    image: Option<&str>,
    open: &[(&str, &str)],
) -> u32 {
    post(marked(symbol, app_name, summary, body, image, open))
}

fn marked(symbol: &str, app_name: &str, summary: &str, body: &str, image: Option<&str>, open: &[(&str, &str)]) -> Post<'static> {
    Post {
        symbol: symbol.into(),
        app_name: app_name.into(),
        summary: summary.into(),
        body: body.into(),
        actions: open
            .iter()
            .map(|(label, path)| (format!("{LOCAL_OPEN}{path}"), (*label).to_string()))
            .collect(),
        image_path: image.map(str::to_string),
        local: true,
        ..Default::default()
    }
}

/// `post_marked` for what answers to something that was just asked for: with
/// do not disturb on too, and it goes away by itself like any other. Its id,
/// and if it is over the screen: an app that is silenced is not.
pub fn post_answer(symbol: &str, app_name: &str, summary: &str, body: &str, image: Option<&str>, open: &[(&str, &str)]) -> (u32, bool) {
    put(Post { urgent: true, ..marked(symbol, app_name, summary, body, image, open) })
}

/// Off the screen, and only in the list. True: one of them was on it.
pub fn put_away(ids: &[u32]) -> bool {
    if ids.is_empty() {
        return false;
    }
    let was = with_state(|st| put_out(st, ids));
    wake();
    was
}

fn put_out(st: &mut State, ids: &[u32]) -> bool {
    let was = st.popups.iter().any(|p| ids.contains(&p.id));
    ids.iter().for_each(|id| dismiss(st, *id));
    was
}

/// One that is only worth a look: it goes away and is in no list.
pub fn post_passing(app_name: &str, summary: &str, body: &str) -> u32 {
    post(Post {
        app_name: app_name.into(),
        summary: summary.into(),
        body: body.into(),
        local: true,
        transient: true,
        ..Default::default()
    })
}

/// A warning from the bar itself (low battery): shown even with do not disturb.
pub fn post_urgent(app_name: &str, summary: &str, body: &str, icon: Option<&str>) -> u32 {
    post(Post {
        app_name: app_name.into(),
        summary: summary.into(),
        body: body.into(),
        image_path: icon.map(str::to_string),
        urgency: Urgency::Critical,
        local: true,
        urgent: true,
        ..Default::default()
    })
}

struct Server;

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Server {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        expire_timeout: i32,
    ) -> u32 {
        let default_action = actions.iter().step_by(2).any(|k| k == "default");
        let actions = actions
            .chunks(2)
            .filter(|c| c.len() == 2)
            .map(|c| (c[0].clone(), c[1].clone()))
            .collect();
        let hint_str = |k: &str| {
            hints
                .get(k)
                .and_then(|v| <&str>::try_from(&**v).ok())
                .map(str::to_string)
        };
        let image_path = hint_str("image-path").or_else(|| hint_str("image_path"));
        let image_data = ["image-data", "image_data", "icon_data"]
            .iter()
            .filter_map(|k| hints.get(*k))
            .collect();
        let urgency = match hints.get("urgency").and_then(|v| u8::try_from(&**v).ok()) {
            Some(0) => Urgency::Low,
            Some(2) => Urgency::Critical,
            _ => Urgency::Normal,
        };
        let mut p = Post {
            app_name,
            replaces_id,
            app_icon,
            summary,
            body,
            actions,
            image_data,
            image_path,
            expire_timeout,
            urgency,
            default_action,
            ..Default::default()
        };
        if full() {
            let on = |k: &str| hints.get(k).is_some_and(|v| bool::try_from(&**v).unwrap_or(false));
            p.summary = gnome::one_line(&p.summary);
            p.body = gnome::plain(&p.body);
            // A click on it is its own action; it needs no button.
            p.actions.retain(|(key, _)| key != "default");
            p.resident = on("resident");
            p.transient = on("transient");
            p.app_id = hint_str("desktop-entry").filter(|e| !e.is_empty()).map(|e| format!("{}.desktop", e.trim_end_matches(".desktop"))).unwrap_or_default();
            p.sender = header.sender().map(|s| (s.to_string(), pid_of(s)));
            p.sound = hint_str("sound-file").or_else(|| hint_str("sound-name")).filter(|_| !on("suppress-sound"));
        }
        post(p)
    }

    fn close_notification(&self, id: u32) {
        if with_state(|st| remove(st, id)) {
            emit(Signal::Closed(id, 3));
        }
    }

    fn get_capabilities(&self) -> Vec<String> {
        // (`plain` takes the markup out, as GNOME's banners do.)
        let more: &[&str] = if full() { &["body-markup", "sound"] } else { &[] };
        ["actions", "body", "icon-static", "persistence"]
            .iter()
            .chain(more)
            .map(|s| s.to_string())
            .collect()
    }

    fn get_server_information(&self) -> (String, String, String, String) {
        (
            "nosbar".into(),
            "nosbar".into(),
            env!("CARGO_PKG_VERSION").into(),
            "1.2".into(),
        )
    }
}

/// Asks the bus, over a connection of its own: the server's is busy with the
/// very call this is for. 0: it is gone.
fn pid_of(name: &zbus::names::UniqueName<'_>) -> u32 {
    static BUS: OnceLock<Option<zbus::blocking::Connection>> = OnceLock::new();
    let bus = BUS.get_or_init(|| zbus::blocking::Connection::session().ok());
    let ask = |c| zbus::blocking::fdo::DBusProxy::new(c).ok()?.get_connection_unix_process_id(name.clone().into()).ok();
    bus.as_ref().and_then(ask).unwrap_or(0)
}

/// What the rest of Hyprland's half tells the notifications.
fn follow_desktop() {
    super::gnome::subscribe("privacidad", |v| {
        crate::bus::publish("privacy", &gnome::privacy(v));
        set_shared(v["pantalla"] == true);
    });
    super::gnome::subscribe("bloqueada", |v| {
        let on = v == true;
        with_state(|st| lock(st, on));
        wake();
    });
    let gone = || -> zbus::Result<()> {
        let bus = zbus::blocking::Connection::session()?;
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender("org.freedesktop.DBus")?
            .member("NameOwnerChanged")?
            // Nobody has it now.
            .arg(2, "")?
            .build();
        for m in zbus::blocking::MessageIterator::for_match_rule(rule, &bus, None)?.flatten() {
            let Ok((name, ..)) = m.body().deserialize::<(String, String, String)>() else { continue };
            // Most of the ones that go sent nothing.
            let its = |n: &Notification| n.sender.as_ref().is_some_and(|s| s.0 == name);
            let sent = STATE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|st| st.list.iter().any(its));
            if sent {
                with_state(|st| orphan(st, &name));
            }
        }
        Ok(())
    };
    let _ = thread::Builder::new().name("notify-gone".into()).spawn(move || {
        if let Err(e) = gone() {
            eprintln!("nosbar: notifications: {e}");
        }
    });
}

pub fn start() {
    with_state(|_| ());
    let (wake, schedule) = channel::<()>();
    if SCHEDULE.set(Mutex::new(wake)).is_ok() {
        let _ = thread::Builder::new()
            .name("notify-dnd".into())
            .spawn(move || schedule_loop(schedule));
    }
    if crate::session::is_gnome() {
        return gnome::start();
    }
    if full() {
        follow_desktop();
    }
    let (tx, rx) = channel::<Signal>();
    let _ = SIGNALS.set(Mutex::new(tx));
    thread::spawn(move || {
        let conn = loop {
            match zbus::blocking::connection::Builder::session()
                .and_then(|b| b.name(IFACE))
                .and_then(|b| b.serve_at(PATH, Server))
                .and_then(|b| b.build())
            {
                Ok(c) => break c,
                Err(e) => {
                    eprintln!(
                        "nosbar: notifications: {e} (is another notification daemon running?)"
                    );
                    thread::sleep(Duration::from_secs(10));
                }
            }
        };
        for sig in rx {
            let r = match sig {
                Signal::Closed(id, reason) => {
                    conn.emit_signal(None::<()>, PATH, IFACE, "NotificationClosed", &(id, reason))
                }
                Signal::Action(id, key, pid) => tell(&conn, id, &key, pid),
                Signal::Open(id, origin) => {
                    let r = tell(&conn, id, "default", origin.pid);
                    thread::spawn(move || bring(&origin, true));
                    r
                }
            };
            if let Err(e) = r {
                eprintln!("nosbar: notifications: {e}");
            }
        }
    });
}

/// The app hears that one of its actions was chosen. Before it, what it needs
/// to ask for its window (`xdg-activation`).
fn tell(conn: &zbus::blocking::Connection, id: u32, key: &str, pid: u32) -> zbus::Result<()> {
    if let Some(token) = full().then(|| super::hypr::avisos::token_for(pid)).flatten() {
        conn.emit_signal(None::<()>, PATH, IFACE, "ActivationToken", &(id, token))?;
    }
    conn.emit_signal(None::<()>, PATH, IFACE, "ActionInvoked", &(id, key))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What answers to something that was just asked for does not wait, and
    /// nothing else passes with it; what is silenced stays so.
    #[test]
    fn an_answer_passes_do_not_disturb() {
        let cfg = |mute: bool| policy::Config {
            auto_sharing: true,
            rules: if mute { vec![("Recorder".into(), Rule::Mute)] } else { Vec::new() },
            ..Default::default()
        };
        let sharing = Context { fullscreen: false, sharing: true };
        for (dnd, ctx) in [(true, Context::default()), (false, sharing), (true, sharing)] {
            let st = State { dnd, ctx, cfg: cfg(false), ..Default::default() };
            assert!(admits(&st, "Recorder", true) && !admits(&st, "Recorder", false) && !admits(&st, "Telegram", false));
            assert!(!admits(&State { dnd, ctx, cfg: cfg(true), ..Default::default() }, "Recorder", true));
        }
        assert!(admits(&State::default(), "Recorder", false));
        // It leaves the screen for the video, and says if it was there.
        let mut st = State { dnd: true, ..Default::default() };
        st.list = [1, 2].map(|id| Notification { id, ..Default::default() }).into();
        show(&mut st, 1, Duration::from_secs(5));
        assert!(!put_out(&mut st, &[2]) && st.popups.len() == 1);
        assert!(put_out(&mut st, &[1, 2]) && st.popups.is_empty() && st.list.len() == 2);
        assert!(!put_out(&mut st, &[1, 2]));
    }

    /// Behind the lock screen nobody sees a popup: the last ones come out
    /// when it goes, and what was closed meanwhile does not.
    #[test]
    fn what_comes_with_the_screen_locked_waits() {
        let mut st = State { cfg: policy::Config { stack: 3, ..Default::default() }, ..Default::default() };
        st.list = (1..=5).map(|id| Notification { id, ..Default::default() }).collect();
        lock(&mut st, true);
        st.waiting = (1..=5).map(|id| (id, Duration::from_secs(5))).collect();
        remove(&mut st, 4);
        lock(&mut st, false);
        assert_eq!(st.popups.iter().map(|p| p.id).collect::<Vec<_>>(), [3, 5]);
        assert!(st.waiting.is_empty() && !st.locked);
    }

    /// An app that quit answers nobody: what it sent stays without buttons.
    /// A script's, whose app is not known, stays as it was.
    #[test]
    fn an_app_that_quits_leaves_its_history() {
        let sent = |id, app_id: &str, by: &str| Notification {
            id,
            app_id: app_id.into(),
            sender: Some((by.into(), 7)),
            default_action: true,
            actions: vec![Action { id: "a".into(), label: "A".into(), index: 0 }],
            ..Default::default()
        };
        let mut st = State { list: vec![sent(1, "zen.desktop", ":1.5"), sent(2, "zen.desktop", ":1.6"), sent(3, "", ":1.5")], ..Default::default() };
        orphan(&mut st, ":1.5");
        assert!(st.list[0].actions.is_empty() && !st.list[0].default_action && st.list[0].sender.is_none());
        assert!(st.list[1..].iter().all(|n| n.actions.len() == 1 && n.default_action));
    }

    #[test]
    fn a_sound_is_a_name_of_the_theme() {
        assert_eq!(sound_file("../../../../etc/passwd"), None);
        assert_eq!(sound_file("no-such-sound"), None);
    }

    #[test]
    fn clip_and_own_images() {
        assert_eq!(clip("añb".into(), 2), "a");
        assert_eq!(clip("abc".into(), 9), "abc");
        let dir = image_dir();
        assert!(own_image(&dir.join("12.png").to_string_lossy()));
        assert!(!own_image(&dir.join("../12.png").to_string_lossy()));
        assert!(!own_image(&dir.join("x/12.png").to_string_lossy()));
        assert!(!own_image(&format!("{}/../../.bashrc", dir.display())));
        assert!(!own_image(&dir.join("notes.txt").to_string_lossy()));
        assert!(!own_image("/usr/share/icons/x.png"));
    }
}
