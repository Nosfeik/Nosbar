//! Ajustes → Bluetooth and the Bluetooth menu: power, scan, pair, connect,
//! forget and the battery of the devices that report it (`org.bluez.Battery1`),
//! through BlueZ's D-Bus API (zbus, already used by the tray and media
//! services).
//!
//! The device list is only read while one of them is open (`watch`): right away
//! after a BlueZ `PropertiesChanged` / `InterfacesAdded` / `InterfacesRemoved`
//! that matters (connected, paired, trusted, name...), and as a fallback every
//! 2 s while scanning and every 5 s otherwise. Discovery belongs to its own
//! D-Bus connection, kept until the scan stops (30 s, or the page closes).
//!
//! Lists: "paired" = `Paired` or `Bonded`. Not paired but remembered by BlueZ
//! (trusted, or stored from before: no RSSI and not found by our scan) =
//! "known"; found by the scan = "available". Both go under "Available devices"
//! with a Pair button.
//!
//! Pairing agent (`org.bluez.Agent1`, `KeyboardDisplay`), registered for as
//! long as the bar runs, on the same connection as the rest: BlueZ asks it
//! about what is paired from here. What other devices start goes to the
//! *default* agent, and there is one: ours, unless blueman's applet runs.
//! Then it is ours only while a menu is open, something pairs or the computer
//! was made visible from here (`wants_default`), and blueman's again after.
//! Its method calls are read by one thread and handled in order by a
//! worker; the reply is sent when the user answers in the dialog
//! (`request` in the topic), BlueZ cancels, or after 30 s. Nothing here ever
//! waits on the UI thread, and the UI never waits on D-Bus.
//!
//! Errors: the raw BlueZ string goes to the log; the topic carries a short
//! code (`error_code`) that the view turns into a sentence in both languages.
//! It clears on the next action or after 10 s.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use zbus::blocking::{Connection, MessageIterator, Proxy};
use zbus::message::Message;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue};
use zbus::MatchRule;

const BLUEZ: &str = "org.bluez";
const SCAN_SECS: u64 = 30;
/// Where our `org.bluez.Agent1` lives on our connection.
const AGENT_PATH: &str = "/org/nosbar/bluetooth_agent";
/// Show a code, confirm it, or type one: every pairing method works.
const AGENT_CAPABILITY: &str = "KeyboardDisplay";
/// A pairing question nobody answers is cancelled after this.
pub const AGENT_TIMEOUT: Duration = Duration::from_secs(30);
/// An error line goes away by itself after this.
const ERROR_SECS: u64 = 10;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Device {
    pub path: String,
    pub address: String,
    pub name: String,
    pub icon: String,
    pub paired: bool,
    pub bonded: bool,
    pub connected: bool,
    pub trusted: bool,
    /// Only while a discovery is running (BlueZ drops it when it stops).
    pub rssi: Option<i16>,
    /// `org.bluez.Battery1.Percentage`, when BlueZ reports it.
    pub battery: Option<u8>,
}

/// Which list a device goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    /// `Paired` or `Bonded`: "Paired devices".
    Paired,
    /// Not paired, but BlueZ remembers it (trusted, or stored from before).
    Known,
    /// Found by the running scan.
    Available,
}

impl Class {
    pub fn as_str(self) -> &'static str {
        match self {
            Class::Paired => "paired",
            Class::Known => "known",
            Class::Available => "available",
        }
    }
}

/// `seen_in_scan`: we saw it with an RSSI during one of our scans. After a
/// scan BlueZ drops the RSSI and keeps new devices ~30 s more; those stay
/// "available" instead of turning "known".
pub fn classify(d: &Device, seen_in_scan: bool) -> Class {
    if d.paired || d.bonded {
        Class::Paired
    } else if d.trusted || (d.rssi.is_none() && !seen_in_scan) {
        Class::Known
    } else {
        Class::Available
    }
}

type Props = HashMap<String, OwnedValue>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Props>>;

fn prop_bool(p: &Props, k: &str) -> bool {
    p.get(k).and_then(|v| bool::try_from(v).ok()).unwrap_or(false)
}

/// `Percentage` of a device's `org.bluez.Battery1` interface (0..=100).
pub fn battery_from(p: &Props) -> Option<u8> {
    p.get("Percentage")
        .and_then(|v| u8::try_from(v).ok())
        .filter(|b| *b <= 100)
}

fn prop_str(p: &Props, k: &str) -> String {
    p.get(k)
        .and_then(|v| <&str>::try_from(v).ok())
        .unwrap_or("")
        .to_string()
}

pub fn device_from(path: &str, p: &Props) -> Device {
    let address = prop_str(p, "Address");
    let name = [prop_str(p, "Alias"), prop_str(p, "Name")]
        .into_iter()
        .find(|n| !n.is_empty())
        .unwrap_or_else(|| address.clone());
    Device {
        path: path.to_string(),
        name,
        icon: prop_str(p, "Icon"),
        paired: prop_bool(p, "Paired"),
        bonded: prop_bool(p, "Bonded"),
        connected: prop_bool(p, "Connected"),
        trusted: prop_bool(p, "Trusted"),
        rssi: p.get("RSSI").and_then(|v| i16::try_from(v).ok()),
        battery: None,
        address,
    }
}

fn unnamed(d: &Device) -> bool {
    d.name == d.address.replace(':', "-") || d.name == d.address
}

/// Address → the last signal one of our scans had of it.
type Seen = HashMap<String, i16>;

/// Connected, then paired, known and available, then by name; what a scan
/// found by signal, the closest first. Unnamed new devices (alias = address)
/// go last in their group.
pub fn sort_devices(d: &mut [Device], seen: &Seen) {
    let class = |d: &Device| classify(d, seen.contains_key(&d.address));
    let signal = |d: &Device| match class(d) {
        Class::Available => -i32::from(d.rssi.or_else(|| seen.get(&d.address).copied()).unwrap_or(i16::MIN)),
        _ => 0,
    };
    d.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then(class(a).cmp(&class(b)))
            .then(unnamed(a).cmp(&unnamed(b)))
            .then(signal(a).cmp(&signal(b)))
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

// ---------------------------------------------------------------- errors

/// Short code for a raw BlueZ / D-Bus error; the view has the sentence.
pub fn error_code(raw: &str) -> &'static str {
    const MAP: &[(&str, &str)] = &[
        ("connection-key-missing", "key_missing"),
        ("AuthenticationCanceled", "auth_canceled"),
        ("AuthenticationFailed", "auth_failed"),
        ("AuthenticationRejected", "auth_failed"),
        ("AuthenticationTimeout", "timeout"),
        ("ConnectionAttemptFailed", "attempt_failed"),
        ("page-timeout", "page_timeout"),
        ("connection-timeout", "page_timeout"),
        ("connection-refused", "refused"),
        ("profile-unavailable", "refused"),
        ("InProgress", "in_progress"),
        ("connection-busy", "in_progress"),
        ("AlreadyConnected", "already_connected"),
        ("already-connected", "already_connected"),
        ("AlreadyExists", "already_paired"),
        ("NotReady", "not_ready"),
        ("adapter-not-powered", "not_ready"),
        ("Error.Blocked", "blocked"),
        ("NoReply", "timeout"),
    ];
    MAP.iter().find(|(k, _)| raw.contains(k)).map_or("failed", |(_, c)| c)
}

#[derive(Clone, Debug, PartialEq)]
struct BtError {
    code: &'static str,
    address: Option<String>,
    name: Option<String>,
}

// ---------------------------------------------------------------- pairing agent (pure part)

/// What BlueZ asks the agent.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// `RequestConfirmation`: does the other side show this 6-digit code?
    Confirm(u32),
    /// `RequestAuthorization`: incoming pairing without a code ("just works").
    Authorize,
    /// `AuthorizeService` for a device that isn't paired and trusted (UUID).
    Service(String),
    /// `RequestPasskey`: type the 6 digits the device shows.
    Passkey,
    /// `RequestPinCode`: type the PIN (old devices; often 0000).
    Pin,
    /// `DisplayPasskey(passkey, entered)`: type this on the device.
    ShowPasskey(u32, u16),
    /// `DisplayPinCode`.
    ShowPin(String),
}

impl Ask {
    pub fn kind(&self) -> &'static str {
        match self {
            Ask::Confirm(_) => "confirm",
            Ask::Authorize => "authorize",
            Ask::Service(_) => "service",
            Ask::Passkey => "passkey",
            Ask::Pin => "pin",
            Ask::ShowPasskey(..) => "show_passkey",
            Ask::ShowPin(_) => "show_pin",
        }
    }

    /// Display-only: BlueZ already got its (empty) reply.
    pub fn shows_only(&self) -> bool {
        matches!(self, Ask::ShowPasskey(..) | Ask::ShowPin(_))
    }
}

/// What the user did in the dialog.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Accept,
    Reject,
    Passkey(u32),
    Pin(String),
}

/// What goes back to BlueZ.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Unit,
    Passkey(u32),
    Pin(String),
    /// `org.bluez.Error.Rejected`
    Rejected,
    /// `org.bluez.Error.Canceled`
    Canceled,
}

/// BlueZ accepts 1..=16 characters; keep it to printable ASCII.
pub fn valid_pin(s: &str) -> bool {
    (1..=16).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_graphic())
}

pub fn reply_for(ask: &Ask, a: &Answer) -> Reply {
    match (ask, a) {
        (_, Answer::Reject) => Reply::Rejected,
        (Ask::Confirm(_) | Ask::Authorize | Ask::Service(_), Answer::Accept) => Reply::Unit,
        (Ask::Passkey, Answer::Passkey(n)) if *n <= 999_999 => Reply::Passkey(*n),
        (Ask::Pin, Answer::Pin(p)) if valid_pin(p) => Reply::Pin(p.clone()),
        (Ask::ShowPasskey(..) | Ask::ShowPin(_), _) => Reply::Unit,
        _ => Reply::Rejected,
    }
}

/// `AuthorizeService` goes through without asking only for a device that is
/// both paired and trusted (BlueZ normally doesn't even ask for those).
pub fn service_allowed(paired: bool, trusted: bool) -> bool {
    paired && trusted
}

/// Friendly name of a profile UUID for the "allow this service?" dialog.
pub fn service_name(uuid: &str) -> String {
    let short = uuid.get(4..8).filter(|_| uuid.len() == 36 && uuid.starts_with("0000")).unwrap_or("");
    let name = match short.to_ascii_lowercase().as_str() {
        "110a" | "110b" | "110d" => "A2DP",
        "110c" | "110e" | "110f" => "AVRCP",
        "111e" | "111f" => "HFP",
        "1108" | "1112" => "HSP",
        "1124" | "1812" => "HID",
        "1105" | "1106" => "OBEX",
        "112f" | "1130" => "PBAP",
        "1132" | "1133" | "1134" => "MAP",
        "1115" | "1116" | "1117" => "PAN",
        _ => return uuid.to_string(),
    };
    name.to_string()
}

#[derive(Clone, Debug, PartialEq)]
pub struct DevInfo {
    pub path: String,
    pub address: String,
    pub name: String,
}

#[derive(Debug)]
pub struct Pending<T> {
    pub id: u64,
    pub ask: Ask,
    pub dev: DevInfo,
    /// The method call to answer; `None` for the display-only ones.
    pub token: Option<T>,
    pub since: Instant,
}

/// One question at a time. `T` is the D-Bus call to answer (a `Message`);
/// tests use plain numbers.
#[derive(Debug)]
pub struct Agent<T> {
    pub pending: Option<Pending<T>>,
    next_id: u64,
}

impl<T> Default for Agent<T> {
    fn default() -> Self {
        Agent { pending: None, next_id: 0 }
    }
}

impl<T> Agent<T> {
    /// A new question from BlueZ. Returns the calls to answer right away:
    /// while one that BlueZ waits on is open, a newcomer is refused (no dialog
    /// is swapped under the user). A display-only one is replaced, or updated
    /// in place (same id) when it's the same device and kind.
    pub fn ask(&mut self, ask: Ask, dev: DevInfo, token: Option<T>, now: Instant) -> Vec<(T, Reply)> {
        if let Some(p) = &mut self.pending {
            if p.token.is_some() {
                return token.map(|t| vec![(t, Reply::Rejected)]).unwrap_or_default();
            }
            if token.is_none() && p.dev.path == dev.path && p.ask.kind() == ask.kind() {
                p.ask = ask;
                return Vec::new();
            }
        }
        self.next_id += 1;
        self.pending = Some(Pending { id: self.next_id, ask, dev, token, since: now });
        Vec::new()
    }

    /// The user answered question `id`. `None` if it's no longer open.
    pub fn answer(&mut self, id: u64, a: &Answer) -> Option<(Pending<T>, Reply)> {
        if self.pending.as_ref().map(|p| p.id) != Some(id) {
            return None;
        }
        let p = self.pending.take()?;
        let r = reply_for(&p.ask, a);
        Some((p, r))
    }

    /// Question `id` still open after `timeout`: cancel it.
    pub fn expire(&mut self, id: u64, now: Instant, timeout: Duration) -> Option<(Pending<T>, Reply)> {
        match &self.pending {
            Some(p) if p.id == id && now.duration_since(p.since) >= timeout => {
                self.pending.take().map(|p| (p, Reply::Canceled))
            }
            _ => None,
        }
    }

    /// BlueZ's `Cancel`, or the pairing of `path` ended: drop the question
    /// without answering (BlueZ isn't waiting anymore).
    pub fn drop_open(&mut self, path: Option<&str>) -> Option<Pending<T>> {
        if path.is_some_and(|p| self.pending.as_ref().is_some_and(|q| q.dev.path != p)) {
            return None;
        }
        self.pending.take()
    }
}

/// `request` of the topic for the dialog.
fn request_json<T>(p: &Pending<T>) -> Value {
    let code = match &p.ask {
        Ask::Confirm(n) | Ask::ShowPasskey(n, _) => format!("{n:06}"),
        Ask::ShowPin(s) => s.clone(),
        _ => String::new(),
    };
    json!({
        "id": p.id,
        "kind": p.ask.kind(),
        "address": p.dev.address,
        "name": p.dev.name,
        "code": code,
        "entered": match p.ask { Ask::ShowPasskey(_, e) => Some(e), _ => None },
        "service": match &p.ask { Ask::Service(u) => Some(service_name(u)), _ => None },
    })
}

// ---------------------------------------------------------------- state

#[derive(Default)]
struct BtState {
    adapter: Option<String>,
    powered: bool,
    /// rfkill holds the radio (GNOME's own switch, airplane mode).
    blocked: bool,
    discovering: bool,
    /// Others can find this computer, under this name.
    discoverable: bool,
    alias: String,
    devices: Vec<Device>,
    /// The address (or "power", "scan") something is being done to, and what.
    busy: Option<(String, &'static str)>,
    error: Option<BtError>,
    request: Option<Value>,
}

static STATE: Mutex<Option<BtState>> = Mutex::new(None);
/// Who shows the list: `PAGE` (Ajustes → Bluetooth) and `MENU` (the bar's).
static WATCH: AtomicU8 = AtomicU8::new(0);
const PAGE: u8 = 1;
const MENU: u8 = 2;
/// Bumped by every `watch(true)`: an older loop still sleeping exits
/// instead of running next to the new one.
static WATCH_GEN: AtomicU64 = AtomicU64::new(0);
/// A BlueZ signal changed something on screen: the watch loop reads again.
static DIRTY: AtomicBool = AtomicBool::new(false);
/// Bumped whenever the error changes, so an old 10 s timer doesn't clear a newer one.
static ERROR_GEN: AtomicU64 = AtomicU64::new(0);
/// Connection that owns the running discovery, and when it stops.
static SCAN: Mutex<Option<(Connection, Instant)>> = Mutex::new(None);
/// What our scans found with an RSSI (see `classify`).
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
/// Pairings started from here that are not over.
static PAIRING: AtomicU8 = AtomicU8::new(0);
/// This computer was made visible from here, and still is.
static VISIBLE: AtomicBool = AtomicBool::new(false);
/// The agent worker's queue (set by `start`).
static JOBS: OnceLock<mpsc::Sender<Job>> = OnceLock::new();

fn with<R>(f: impl FnOnce(&mut BtState) -> R) -> R {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(BtState::default))
}

fn seen<R>(f: impl FnOnce(&mut Seen) -> R) -> R {
    let mut g = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(HashMap::new))
}

fn watched() -> bool {
    WATCH.load(Ordering::SeqCst) != 0
}

fn system() -> Result<Connection, String> {
    static CONN: Mutex<Option<Connection>> = Mutex::new(None);
    let mut g = CONN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = g.as_ref() {
        return Ok(c.clone());
    }
    let c = Connection::system().map_err(|e| e.to_string())?;
    *g = Some(c.clone());
    Ok(c)
}

fn objects(c: &Connection) -> Result<Objects, String> {
    let p = Proxy::new(c, BLUEZ, "/", "org.freedesktop.DBus.ObjectManager").map_err(|e| e.to_string())?;
    p.call("GetManagedObjects", &()).map_err(|e| e.to_string())
}

fn read() {
    let r = system().and_then(|c| objects(&c));
    let objs = match r {
        Ok(o) => o,
        Err(_) => {
            with(|s| {
                s.adapter = None;
                s.devices.clear();
            });
            publish();
            return;
        }
    };
    let mut adapter = None;
    let (mut powered, mut blocked, mut discovering, mut discoverable) = (false, false, false, false);
    let mut alias = String::new();
    let mut devices = Vec::new();
    let mut paths: Vec<_> = objs.keys().collect();
    paths.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    for path in paths {
        let ifaces = &objs[path];
        if let Some(a) = ifaces.get("org.bluez.Adapter1") {
            if adapter.is_none() {
                adapter = Some(path.to_string());
                powered = prop_bool(a, "Powered");
                blocked = !powered && prop_str(a, "PowerState") == "off-blocked";
                discovering = prop_bool(a, "Discovering");
                discoverable = prop_bool(a, "Discoverable");
                alias = prop_str(a, "Alias");
            }
        }
        if let Some(d) = ifaces.get("org.bluez.Device1") {
            let mut dev = device_from(path.as_str(), d);
            dev.battery = ifaces.get("org.bluez.Battery1").and_then(battery_from);
            devices.push(dev);
        }
    }
    let scanning = SCAN.lock().unwrap_or_else(|e| e.into_inner()).is_some();
    let seen = seen(|s| {
        if scanning {
            s.extend(devices.iter().filter_map(|d| Some((d.address.clone(), d.rssi?))));
        }
        s.clone()
    });
    sort_devices(&mut devices, &seen);
    devices.truncate(40);
    // Some radios leave the bus while they are blocked.
    let blocked = blocked || adapter.is_none() && rfkill_blocked();
    with(|s| {
        s.adapter = adapter;
        s.powered = powered;
        s.blocked = blocked;
        s.discovering = discovering;
        s.discoverable = discoverable;
        s.alias = alias;
        s.devices = devices;
    });
    publish();
}

/// The kernel's switch of a Bluetooth radio is off.
fn rfkill_blocked() -> bool {
    if super::guard::active() {
        return false; // the machine's radio, not the harness's
    }
    let read = |f: std::path::PathBuf| std::fs::read_to_string(f).unwrap_or_default().trim().to_owned();
    std::fs::read_dir("/sys/class/rfkill").into_iter().flatten().flatten().any(|e| {
        let d = e.path();
        read(d.join("type")) == "bluetooth" && (read(d.join("soft")) == "1" || read(d.join("hard")) == "1")
    })
}

fn publish() {
    let seen = seen(|s| s.clone());
    let v = with(|s| {
        json!({
            "available": s.adapter.is_some(),
            "powered": s.powered,
            "blocked": s.blocked,
            "discovering": s.discovering,
            "discoverable": s.discoverable,
            "alias": s.alias,
            "devices": s.devices.iter().map(|d| {
                let class = classify(d, seen.contains_key(&d.address));
                json!({
                    "address": d.address, "name": d.name, "icon": d.icon,
                    "paired": class == Class::Paired, "connected": d.connected,
                    "trusted": d.trusted, "class": class.as_str(), "battery": d.battery,
                    "unnamed": unnamed(d),
                })
            }).collect::<Vec<Value>>(),
            "busy": s.busy.as_ref().map(|b| &b.0),
            "doing": s.busy.as_ref().map(|b| b.1),
            "error": s.error.as_ref().map(|e| json!({"code": e.code, "address": e.address, "name": e.name})),
            "request": s.request,
        })
    });
    crate::bus::publish("bluetooth", &v);
}

/// Replace the error (or clear it) and arm its 10 s timer.
fn set_error(e: Option<BtError>) {
    let has = e.is_some();
    with(|s| s.error = e);
    let gen = ERROR_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    if has {
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(ERROR_SECS));
            if ERROR_GEN.load(Ordering::SeqCst) == gen {
                with(|s| s.error = None);
                publish();
            }
        });
    }
}

fn device_path(address: &str) -> Result<String, String> {
    with(|s| s.devices.iter().find(|d| d.address == address).map(|d| d.path.clone()))
        .ok_or_else(|| format!("bluetooth: unknown device {address}"))
}

fn adapter_path() -> Result<String, String> {
    with(|s| s.adapter.clone()).ok_or_else(|| "bluetooth: no adapter".into())
}

fn call(path: &str, iface: &str, method: &str) -> Result<(), String> {
    if !super::guard::system_bus_allowed(&format!("dbus bluez {path} {method}")) {
        return Ok(());
    }
    let c = system()?;
    let p = Proxy::new(&c, BLUEZ, path, iface).map_err(|e| e.to_string())?;
    p.call::<_, _, ()>(method, &()).map_err(|e| e.to_string())
}

fn set_bool(path: &str, iface: &str, prop: &str, v: bool) -> Result<(), String> {
    if !super::guard::system_bus_allowed(&format!("dbus bluez {path} {prop}={v}")) {
        return Ok(());
    }
    let c = system()?;
    let p = Proxy::new(&c, BLUEZ, path, iface).map_err(|e| e.to_string())?;
    p.set_property(prop, v).map_err(|e| e.to_string())
}

/// Run `f` on a worker thread. `what` names it in the log; `device` is the
/// address the error is about (the view offers Pair for some errors).
fn action(busy: String, what: &'static str, device: Option<String>, f: impl FnOnce() -> Result<(), String> + Send + 'static) {
    let mine = Some((busy, what));
    with(|s| s.busy.clone_from(&mine));
    set_error(None);
    publish();
    thread::spawn(move || {
        let r = f();
        // Another one may have started meanwhile.
        with(|s| s.busy.take_if(|b| Some(&*b) == mine.as_ref()));
        if let Err(raw) = r {
            eprintln!("nosbar: bluetooth {what}{}: {raw}", device.as_deref().map(|a| format!(" {a}")).unwrap_or_default());
            let name = device
                .as_deref()
                .and_then(|a| with(|s| s.devices.iter().find(|d| d.address == a).map(|d| d.name.clone())));
            set_error(Some(BtError { code: error_code(&raw), address: device, name }));
        }
        read();
    });
}

/// Pair, trust and connect. BlueZ answers `Pair` once the user did.
fn pair(addr: &str, path: &str) -> Result<(), String> {
    let _ = scan(false);
    let r = call(path, "org.bluez.Device1", "Pair");
    send(Job::PairDone(path.to_owned()));
    r?;
    if let Err(e) = set_bool(path, "org.bluez.Device1", "Trusted", true) {
        eprintln!("nosbar: bluetooth: trust {addr}: {e}");
    }
    // Paired is what was asked; a device with nothing to connect
    // (some phones) stays paired and the log says why.
    if let Err(e) = call(path, "org.bluez.Device1", "Connect") {
        eprintln!("nosbar: bluetooth: connect after pairing {addr}: {e}");
    }
    Ok(())
}

fn scan(on: bool) -> Result<(), String> {
    let adapter = adapter_path()?;
    let mut g = SCAN.lock().unwrap_or_else(|e| e.into_inner());
    if on {
        if g.is_none() {
            if !super::guard::system_bus_allowed(&format!("dbus bluez {adapter} StartDiscovery")) {
                return Ok(());
            }
            // Own connection: discovery stops by itself if it goes away.
            let c = Connection::system().map_err(|e| e.to_string())?;
            let p = Proxy::new(&c, BLUEZ, adapter.as_str(), "org.bluez.Adapter1").map_err(|e| e.to_string())?;
            p.call::<_, _, ()>("StartDiscovery", &()).map_err(|e| e.to_string())?;
            *g = Some((c, Instant::now() + Duration::from_secs(SCAN_SECS)));
        } else if let Some((_, until)) = g.as_mut() {
            *until = Instant::now() + Duration::from_secs(SCAN_SECS);
        }
    } else if let Some((c, _)) = g.take() {
        if let Ok(p) = Proxy::new(&c, BLUEZ, adapter.as_str(), "org.bluez.Adapter1") {
            let _ = p.call::<_, _, ()>("StopDiscovery", &());
        }
    }
    Ok(())
}

/// Ajustes → Bluetooth opened or closed. With nobody left a scan stops.
pub fn watch(on: bool) {
    watch_as(PAGE, on);
}

/// The same for the menu of the bar.
pub fn watch_menu(on: bool) {
    watch_as(MENU, on);
}

fn watch_as(who: u8, on: bool) {
    let before = if on { WATCH.fetch_or(who, Ordering::SeqCst) } else { WATCH.fetch_and(!who, Ordering::SeqCst) };
    let now = if on { before | who } else { before & !who };
    if (before != 0) == (now != 0) {
        return;
    }
    send(Job::Default);
    if !on {
        thread::spawn(|| {
            let was = SCAN.lock().unwrap_or_else(|e| e.into_inner()).is_some();
            let _ = scan(false);
            if was {
                // Nobody reads any more: without this it says "searching" forever.
                read();
            }
        });
        return;
    }
    let gen = WATCH_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    thread::spawn(move || {
        let mut last = Instant::now() - Duration::from_secs(60);
        while watched() && WATCH_GEN.load(Ordering::SeqCst) == gen {
            let scan_end = SCAN
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .map(|(_, t)| *t);
            if scan_end.is_some_and(|t| Instant::now() >= t) {
                let _ = scan(false);
            }
            let every = if scan_end.is_some() { 2 } else { 5 };
            if DIRTY.swap(false, Ordering::SeqCst) || last.elapsed() >= Duration::from_secs(every) {
                last = Instant::now();
                read();
            }
            thread::sleep(Duration::from_millis(250));
        }
    });
}

// ---------------------------------------------------------------- pairing agent (D-Bus side)

enum Job {
    /// A method call on `AGENT_PATH`.
    Call(Message),
    /// The user answered question `id` in the dialog.
    Answer(u64, Answer),
    /// 30 s timer of question `id`.
    Expire(u64),
    /// Our `Pair` of this device path returned.
    PairDone(String),
    /// BlueZ says this device is now paired.
    Paired(String),
    /// bluetoothd (re)appeared: register the agent again.
    Register,
    /// What `wants_default` looks at changed.
    Default,
}

fn send(job: Job) {
    if let Some(tx) = JOBS.get() {
        let _ = tx.send(job);
    }
}

/// From the dialog (UI thread, or a command thread): never blocks.
pub fn answer(id: u64, a: Answer) {
    send(Job::Answer(id, a));
}

/// Start the agent and the signal listener (daemon only). Without a system
/// bus or BlueZ it logs once and the Bluetooth page says so.
pub fn start() {
    let (tx, rx) = mpsc::channel();
    if JOBS.set(tx).is_err() {
        return;
    }
    let spawned = thread::Builder::new()
        .name("bluetooth".into())
        .spawn(move || {
            let c = match system() {
                Ok(c) => c,
                Err(e) => return eprintln!("nosbar: bluetooth: no system bus: {e}"),
            };
            // Both streams exist before the agent is registered, so no call is missed.
            // Their threads never block on D-Bus: a full stream would stall the
            // connection's reader (and with it every reply).
            match agent_calls(&c) {
                Ok(it) => {
                    let _ = thread::Builder::new().name("bt-agent-calls".into()).spawn(move || {
                        for m in it.flatten() {
                            send(Job::Call(m));
                        }
                    });
                }
                Err(e) => return eprintln!("nosbar: bluetooth: agent: {e}"),
            }
            match bluez_signals(&c) {
                Ok(it) => {
                    let _ = thread::Builder::new().name("bt-signals".into()).spawn(move || {
                        for m in it.flatten() {
                            on_signal(&m);
                        }
                    });
                }
                Err(e) => eprintln!("nosbar: bluetooth: signals: {e}"),
            }
            send(Job::Register);
            follow_unwatched();
            worker(&c, rx);
        });
    if let Err(e) = spawned {
        eprintln!("nosbar: bluetooth: {e}");
    }
}

/// The dashboard and the bar say whether the radio is on and what is
/// connected with no Bluetooth page open: on a full desktop it is read once
/// and again when one of those changes (`on_signal`).
fn follow_unwatched() {
    if crate::session::full() {
        thread::spawn(read);
    }
}

/// A change `follow_unwatched` cares about; a scan's noise is not.
fn wakes_unwatched(iface: &str, changed: &[&str]) -> bool {
    matches!(iface, "org.bluez.Adapter1" | "org.bluez.Device1" | "org.bluez.Battery1")
        && changed.iter().any(|k| matches!(*k, "Powered" | "PowerState" | "Connected" | "Percentage"))
}

fn agent_calls(c: &Connection) -> Result<MessageIterator, String> {
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::MethodCall)
        .path(AGENT_PATH)
        .map_err(|e| e.to_string())?
        .build();
    MessageIterator::for_match_rule(rule, c, Some(32)).map_err(|e| e.to_string())
}

fn bluez_signals(c: &Connection) -> Result<MessageIterator, String> {
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(BLUEZ)
        .map_err(|e| e.to_string())?
        .build();
    MessageIterator::for_match_rule(rule, c, Some(256)).map_err(|e| e.to_string())
}

/// Properties that change what the page shows. RSSI only counts when it goes
/// away (the scan ended: "available" may turn "known").
pub fn relevant_change(iface: &str, changed: &[&str], invalidated: &[&str]) -> bool {
    const SHOWN: &[&str] = &[
        "Connected", "Paired", "Bonded", "Trusted", "Alias", "Name", "Icon", "Blocked", "Powered", "PowerState", "Discovering",
        "Discoverable", "Percentage",
    ];
    matches!(iface, "org.bluez.Device1" | "org.bluez.Adapter1" | "org.bluez.Battery1")
        && (changed.iter().any(|k| SHOWN.contains(k)) || invalidated.iter().any(|k| SHOWN.contains(k) || *k == "RSSI"))
}

/// Cheap work only (see `start`).
fn on_signal(m: &Message) {
    let h = m.header();
    let member = h.member().map(|s| s.as_str().to_owned()).unwrap_or_default();
    match member.as_str() {
        "PropertiesChanged" => {
            let Ok((iface, changed, invalidated)) = m.body().deserialize::<(String, Props, Vec<String>)>() else {
                return;
            };
            let keys: Vec<&str> = changed.keys().map(String::as_str).collect();
            let inval: Vec<&str> = invalidated.iter().map(String::as_str).collect();
            if relevant_change(&iface, &keys, &inval) {
                DIRTY.store(true, Ordering::SeqCst);
            }
            if !watched() && wakes_unwatched(&iface, &keys) {
                follow_unwatched();
            }
            if iface == "org.bluez.Adapter1" && changed.contains_key("Discoverable") && !prop_bool(&changed, "Discoverable") {
                VISIBLE.store(false, Ordering::SeqCst);
                send(Job::Default);
            }
            if iface == "org.bluez.Device1" && (prop_bool(&changed, "Paired") || prop_bool(&changed, "Bonded")) {
                if let Some(p) = h.path() {
                    send(Job::Paired(p.to_string()));
                }
            }
        }
        "InterfacesAdded" => {
            DIRTY.store(true, Ordering::SeqCst);
            if let Ok((_, ifaces)) = m.body().deserialize::<(OwnedObjectPath, HashMap<String, Props>)>() {
                if ifaces.contains_key("org.bluez.AgentManager1") || ifaces.contains_key("org.bluez.Adapter1") {
                    send(Job::Register);
                    follow_unwatched();
                } else if !watched() && ifaces.contains_key("org.bluez.Battery1") {
                    // It comes a moment after its device connects.
                    follow_unwatched();
                }
            }
        }
        "InterfacesRemoved" => {
            DIRTY.store(true, Ordering::SeqCst);
            let gone = m.body().deserialize::<(OwnedObjectPath, Vec<String>)>().map(|b| b.1).unwrap_or_default();
            if !watched() && gone.iter().any(|i| i == "org.bluez.Adapter1") {
                follow_unwatched();
            }
        }
        _ => {}
    }
}

/// One call to BlueZ's list of agents.
fn agents<B: serde::Serialize + zbus::zvariant::DynamicType>(c: &Connection, method: &str, body: &B) -> Result<(), String> {
    // BlueZ is shared with the user's real bar: a test bar must not take its
    // pairing questions.
    if !super::guard::system_bus_allowed(&format!("dbus bluez {method}")) {
        return Err("headless test".into());
    }
    let p = Proxy::new(c, BLUEZ, "/org/bluez", "org.bluez.AgentManager1").map_err(|e| e.to_string())?;
    p.call::<_, _, ()>(method, body).map_err(|e| e.to_string())
}

fn register(c: &Connection) -> bool {
    match agents(c, "RegisterAgent", &(ObjectPath::from_static_str_unchecked(AGENT_PATH), AGENT_CAPABILITY)) {
        // No BlueZ here, or not yet: it is told when it comes.
        Err(e) if e.contains("ServiceUnknown") => false,
        Err(e) if !e.contains("AlreadyExists") => {
            eprintln!("nosbar: bluetooth: pairing agent not registered: {e}");
            false
        }
        _ => true,
    }
}

/// What other devices start is asked here and not by blueman's applet.
fn wants_default() -> bool {
    watched() || PAIRING.load(Ordering::SeqCst) > 0 || VISIBLE.load(Ordering::SeqCst)
}

/// blueman's applet is running: it has an agent of its own.
fn blueman() -> bool {
    let owned = || -> zbus::Result<bool> {
        let c = Connection::session()?;
        Ok(zbus::blocking::fdo::DBusProxy::new(&c)?.name_has_owner("org.blueman.Applet".try_into()?)?)
    };
    owned().unwrap_or(false)
}

/// Take the default agent, or give it back to the one that had it: BlueZ
/// keeps them in line, and ours leaves it by registering again.
fn settle_default(c: &Connection, ours: &mut bool) {
    let want = wants_default();
    if want == *ours {
        return;
    }
    if !want && !blueman() {
        // Nobody to give it to; when it starts it takes it by itself.
        *ours = false;
        return;
    }
    let path = ObjectPath::from_static_str_unchecked(AGENT_PATH);
    let r = if want {
        agents(c, "RequestDefaultAgent", &(&path,))
    } else {
        agents(c, "UnregisterAgent", &(&path,)).map(|()| {
            register(c);
        })
    };
    match r {
        Ok(()) => *ours = want,
        Err(e) => eprintln!("nosbar: bluetooth: default agent: {e}"),
    }
}

/// Address and name of a device for the dialog, plus (paired, trusted).
fn dev_info(c: &Connection, path: &str) -> (DevInfo, bool, bool) {
    let props: Option<Props> = Proxy::new(c, BLUEZ, path, "org.freedesktop.DBus.Properties")
        .ok()
        .and_then(|p| p.call("GetAll", &("org.bluez.Device1",)).ok());
    let d = match props {
        Some(p) => device_from(path, &p),
        None => {
            // dev_AA_BB_CC_DD_EE_FF
            let address = path.rsplit('/').next().unwrap_or("").trim_start_matches("dev_").replace('_', ":");
            Device { path: path.into(), name: address.clone(), address, ..Default::default() }
        }
    };
    let info = DevInfo { path: d.path.clone(), address: d.address.clone(), name: d.name.clone() };
    (info, d.paired || d.bonded, d.trusted)
}

fn send_reply(c: &Connection, call: &Message, r: &Reply) {
    let res = match r {
        Reply::Unit => c.reply(call, &()),
        Reply::Passkey(n) => c.reply(call, n),
        Reply::Pin(p) => c.reply(call, p),
        Reply::Rejected => c.reply_error(call, "org.bluez.Error.Rejected", &"Rejected"),
        Reply::Canceled => c.reply_error(call, "org.bluez.Error.Canceled", &"Canceled"),
    };
    if let Err(e) = res {
        eprintln!("nosbar: bluetooth: agent reply: {e}");
    }
}

fn set_request(agent: &Agent<Message>) {
    let v = agent.pending.as_ref().map(request_json);
    with(|s| s.request = v);
    publish();
}

/// Cancel a pairing in progress (the user closed a display-only dialog, or it timed out).
fn cancel_pairing(path: &str) {
    if let Err(e) = call(path, "org.bluez.Device1", "CancelPairing") {
        eprintln!("nosbar: bluetooth: cancel pairing: {e}");
    }
}

/// Every agent call, answer and timer, in order, off the UI thread.
fn worker(c: &Connection, rx: mpsc::Receiver<Job>) {
    let mut agent: Agent<Message> = Agent::default();
    // Devices whose pairing the user accepted here: trusted once paired.
    let mut accepted: HashMap<String, Instant> = HashMap::new();
    let (mut registered, mut default) = (false, false);
    for job in rx {
        match job {
            Job::Register => {
                registered = register(c);
                // With no other agent around it is the default one.
                default = registered && !blueman() && agents(c, "RequestDefaultAgent", &(ObjectPath::from_static_str_unchecked(AGENT_PATH),)).is_ok();
            }
            Job::Default => {}
            Job::Call(m) => on_call(c, &mut agent, m),
            Job::Answer(id, a) => {
                if let Some((p, r)) = agent.answer(id, &a) {
                    match (&p.token, &r) {
                        (Some(t), _) => send_reply(c, t, &r),
                        (None, Reply::Rejected) => cancel_pairing(&p.dev.path),
                        (None, _) => {}
                    }
                    // A pairing accepted here (not just a service): trust it once paired.
                    if !matches!(r, Reply::Rejected | Reply::Canceled) && !matches!(p.ask, Ask::Service(_)) {
                        accepted.insert(p.dev.path.clone(), Instant::now());
                    }
                    set_request(&agent);
                }
            }
            Job::Expire(id) => {
                if let Some((p, r)) = agent.expire(id, Instant::now(), AGENT_TIMEOUT) {
                    eprintln!("nosbar: bluetooth: nobody answered {} for {}: cancelled", p.ask.kind(), p.dev.address);
                    match &p.token {
                        Some(t) => send_reply(c, t, &r),
                        None => cancel_pairing(&p.dev.path),
                    }
                    set_request(&agent);
                }
            }
            Job::PairDone(path) => {
                if agent.drop_open(Some(&path)).is_some() {
                    set_request(&agent);
                }
            }
            Job::Paired(path) => {
                accepted.retain(|_, t| t.elapsed() < Duration::from_secs(120));
                if accepted.remove(&path).is_some() {
                    if let Err(e) = set_bool(&path, "org.bluez.Device1", "Trusted", true) {
                        eprintln!("nosbar: bluetooth: trust {path}: {e}");
                    }
                }
                // A display-only dialog is done once the device is paired.
                if agent.pending.as_ref().is_some_and(|p| p.dev.path == path && p.ask.shows_only()) {
                    agent.drop_open(Some(&path));
                    set_request(&agent);
                }
            }
        }
        // Not with a question open: BlueZ would cancel it.
        if registered && agent.pending.is_none() {
            settle_default(c, &mut default);
        }
    }
}

fn on_call(c: &Connection, agent: &mut Agent<Message>, m: Message) {
    let h = m.header();
    let iface = h.interface().map(|s| s.as_str().to_owned()).unwrap_or_default();
    let member = h.member().map(|s| s.as_str().to_owned()).unwrap_or_default();
    let body = m.body();
    if iface != "org.bluez.Agent1" {
        let _ = c.reply_error(&m, "org.freedesktop.DBus.Error.UnknownMethod", &"Unknown method");
        return;
    }
    let path_of = |p: OwnedObjectPath| p.as_str().to_owned();
    let (ask, path) = match member.as_str() {
        "Release" => return send_reply(c, &m, &Reply::Unit),
        "Cancel" => {
            if agent.drop_open(None).is_some() {
                set_request(agent);
            }
            return send_reply(c, &m, &Reply::Unit);
        }
        "RequestConfirmation" => match body.deserialize::<(OwnedObjectPath, u32)>() {
            Ok((p, n)) => (Ask::Confirm(n), path_of(p)),
            Err(_) => return send_reply(c, &m, &Reply::Rejected),
        },
        "RequestAuthorization" | "RequestPasskey" | "RequestPinCode" => match body.deserialize::<(OwnedObjectPath,)>() {
            Ok((p,)) => (
                match member.as_str() {
                    "RequestAuthorization" => Ask::Authorize,
                    "RequestPasskey" => Ask::Passkey,
                    _ => Ask::Pin,
                },
                path_of(p),
            ),
            Err(_) => return send_reply(c, &m, &Reply::Rejected),
        },
        "AuthorizeService" => match body.deserialize::<(OwnedObjectPath, String)>() {
            Ok((p, uuid)) => (Ask::Service(uuid), path_of(p)),
            Err(_) => return send_reply(c, &m, &Reply::Rejected),
        },
        "DisplayPasskey" => match body.deserialize::<(OwnedObjectPath, u32, u16)>() {
            Ok((p, n, entered)) => (Ask::ShowPasskey(n, entered), path_of(p)),
            Err(_) => return send_reply(c, &m, &Reply::Unit),
        },
        "DisplayPinCode" => match body.deserialize::<(OwnedObjectPath, String)>() {
            Ok((p, pin)) => (Ask::ShowPin(pin), path_of(p)),
            Err(_) => return send_reply(c, &m, &Reply::Rejected),
        },
        _ => {
            let _ = c.reply_error(&m, "org.freedesktop.DBus.Error.UnknownMethod", &"Unknown method");
            return;
        }
    };
    let (dev, paired, trusted) = dev_info(c, &path);
    if let Ask::Service(uuid) = &ask {
        if service_allowed(paired, trusted) {
            return send_reply(c, &m, &Reply::Unit);
        }
        eprintln!("nosbar: bluetooth: {} asks for {} ({uuid}); asking the user", dev.address, service_name(uuid));
    }
    let token = if ask.shows_only() {
        // BlueZ only waits for "shown".
        send_reply(c, &m, &Reply::Unit);
        None
    } else {
        Some(m.clone())
    };
    let before = agent.pending.as_ref().map(|p| p.id);
    for (t, r) in agent.ask(ask, dev, token, Instant::now()) {
        eprintln!("nosbar: bluetooth: another pairing question is open; refused {member}");
        send_reply(c, &t, &r);
    }
    if let Some(id) = agent.pending.as_ref().map(|p| p.id).filter(|id| Some(*id) != before) {
        thread::spawn(move || {
            thread::sleep(AGENT_TIMEOUT);
            send(Job::Expire(id));
        });
    }
    set_request(agent);
}

/// Radio on or off. Turned off by GNOME's own switch it is blocked, and
/// BlueZ alone can't turn it on.
fn power(on: bool) -> Result<(), String> {
    if on && with(|s| s.blocked) {
        unblock()?;
        // Some adapters come back to the bus a moment later.
        let until = Instant::now() + Duration::from_secs(3);
        while with(|s| s.blocked || s.adapter.is_none()) && Instant::now() < until {
            thread::sleep(Duration::from_millis(150));
            read();
        }
    }
    set_bool(&adapter_path()?, "org.bluez.Adapter1", "Powered", on)
}

fn unblock() -> Result<(), String> {
    if !crate::session::is_gnome() {
        return match super::util::command("rfkill").args(["unblock", "bluetooth"]).status() {
            Ok(s) if s.success() => Ok(()),
            _ => Err("org.bluez.Error.Blocked".into()),
        };
    }
    if !super::guard::session_bus_allowed("dbus org.gnome.SettingsDaemon.Rfkill BluetoothAirplaneMode=false") {
        return Ok(());
    }
    let c = Connection::session().map_err(|e| e.to_string())?;
    let name = "org.gnome.SettingsDaemon.Rfkill";
    let p = Proxy::new(&c, name, "/org/gnome/SettingsDaemon/Rfkill", name).map_err(|e| e.to_string())?;
    p.set_property("BluetoothAirplaneMode", false).map_err(|e| e.to_string())
}

/// Connect a paired device. It is not done until `then` is.
pub fn connect(addr: &str, then: impl FnOnce() -> Result<(), String> + Send + 'static) {
    let addr = addr.to_owned();
    action(addr.clone(), "connect", Some(addr.clone()), move || {
        let path = device_path(&addr)?;
        // A radio that searches misses the answer of the device.
        let _ = scan(false);
        call(&path, "org.bluez.Device1", "Connect")?;
        then()
    });
}

/// `bluetooth refresh|on|off|toggle|scan|scan-stop|discoverable on|off|pair ADDR|connect ADDR|disconnect ADDR|trust ADDR|untrust ADDR|forget ADDR|agent accept|reject ID`
pub fn command(args: &[&str]) -> Result<(), String> {
    match args {
        ["refresh"] => {
            thread::spawn(read);
        }
        [p @ ("on" | "off")] => {
            let on = *p == "on";
            action("power".into(), "power", None, move || power(on));
        }
        ["toggle"] => action("power".into(), "power", None, || power(!with(|s| s.powered))),
        ["discoverable", p @ ("on" | "off")] => {
            let on = *p == "on";
            action("discoverable".into(), "discoverable", None, move || {
                let adapter = adapter_path()?;
                VISIBLE.store(on, Ordering::SeqCst);
                send(Job::Default);
                if on {
                    set_bool(&adapter, "org.bluez.Adapter1", "Pairable", true)?;
                }
                let r = set_bool(&adapter, "org.bluez.Adapter1", "Discoverable", on);
                if r.is_err() {
                    VISIBLE.store(false, Ordering::SeqCst);
                    send(Job::Default);
                }
                r
            });
        }
        ["scan"] => action("scan".into(), "scan", None, || scan(true)),
        ["scan-stop"] => action("scan".into(), "scan", None, || scan(false)),
        ["pair", addr] => {
            let addr = addr.to_string();
            action(addr.clone(), "pair", Some(addr.clone()), move || {
                let path = device_path(&addr)?;
                // Its services are asked about too until it is trusted.
                PAIRING.fetch_add(1, Ordering::SeqCst);
                let r = pair(&addr, &path);
                PAIRING.fetch_sub(1, Ordering::SeqCst);
                send(Job::PairDone(path));
                r
            });
        }
        [op @ ("trust" | "untrust"), addr] => {
            let (addr, on) = (addr.to_string(), *op == "trust");
            action(addr.clone(), "trust", Some(addr.clone()), move || {
                set_bool(&device_path(&addr)?, "org.bluez.Device1", "Trusted", on)
            });
        }
        ["connect", addr] => connect(addr, || Ok(())),
        ["disconnect", addr] => {
            let addr = addr.to_string();
            action(addr.clone(), "disconnect", Some(addr.clone()), move || call(&device_path(&addr)?, "org.bluez.Device1", "Disconnect"));
        }
        ["forget", addr] => {
            let addr = addr.to_string();
            action(addr.clone(), "forget", Some(addr.clone()), move || {
                let path = device_path(&addr)?;
                if !super::guard::system_bus_allowed(&format!("dbus bluez RemoveDevice {path}")) {
                    return Ok(());
                }
                let c = system()?;
                let p = Proxy::new(&c, BLUEZ, adapter_path()?, "org.bluez.Adapter1").map_err(|e| e.to_string())?;
                let obj = ObjectPath::try_from(path.as_str()).map_err(|e| e.to_string())?;
                p.call::<_, _, ()>("RemoveDevice", &(obj,)).map_err(|e| e.to_string())
            });
        }
        ["agent", op @ ("accept" | "reject"), id] => {
            let id = id.parse().map_err(|_| format!("bluetooth: bad request id {id}"))?;
            answer(id, if *op == "accept" { Answer::Accept } else { Answer::Reject });
        }
        _ => {
            return Err(
                "bluetooth: expected refresh|on|off|toggle|scan|scan-stop|discoverable on|off|pair ADDR|connect ADDR|disconnect ADDR|trust ADDR|untrust ADDR|forget ADDR|agent accept|reject ID"
                    .into(),
            )
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    fn props(list: Vec<(&str, Value<'static>)>) -> Props {
        list.into_iter()
            .map(|(k, v)| (k.to_string(), OwnedValue::try_from(v).unwrap()))
            .collect()
    }

    #[test]
    fn only_the_radio_and_connections_wake_a_closed_page() {
        assert!(wakes_unwatched("org.bluez.Adapter1", &["Powered"]));
        assert!(wakes_unwatched("org.bluez.Device1", &["Connected", "ServicesResolved"]));
        assert!(!wakes_unwatched("org.bluez.Device1", &["RSSI", "TxPower"]));
        assert!(wakes_unwatched("org.bluez.Adapter1", &["PowerState"]));
        assert!(!wakes_unwatched("org.bluez.Adapter1", &["Discovering"]));
        assert!(!wakes_unwatched("org.bluez.MediaPlayer1", &["Connected"]));
    }

    #[test]
    fn devices_from_bluez_properties() {
        let d = device_from(
            "/org/bluez/hci0/dev_AA_BB",
            &props(vec![
                ("Address", Value::from("AA:BB:CC:DD:EE:FF")),
                ("Alias", Value::from("WH-1000XM4")),
                ("Icon", Value::from("audio-headset")),
                ("Paired", Value::from(true)),
                ("Connected", Value::from(false)),
                ("RSSI", Value::from(-60i16)),
            ]),
        );
        assert_eq!(d.name, "WH-1000XM4");
        assert!(d.paired && !d.connected && !d.trusted && !d.bonded);
        assert_eq!(d.rssi, Some(-60));
        let anon = device_from("/x", &props(vec![("Address", Value::from("11:22:33:44:55:66"))]));
        assert_eq!(anon.name, "11:22:33:44:55:66");
        assert_eq!((anon.battery, anon.rssi), (None, None));
    }

    #[test]
    fn battery_percentage_from_bluez() {
        assert_eq!(battery_from(&props(vec![("Percentage", Value::from(80u8))])), Some(80));
        assert_eq!(battery_from(&props(vec![("Percentage", Value::from(0u8))])), Some(0));
        // Missing, out of range or the wrong type: no battery shown.
        assert_eq!(battery_from(&props(vec![])), None);
        assert_eq!(battery_from(&props(vec![("Percentage", Value::from(250u8))])), None);
        assert_eq!(battery_from(&props(vec![("Percentage", Value::from("80"))])), None);
    }

    fn dev(name: &str, addr: &str, paired: bool, connected: bool) -> Device {
        Device { name: name.into(), address: addr.into(), paired, connected, rssi: Some(-50), ..Default::default() }
    }

    #[test]
    fn lists_paired_known_and_available() {
        // A phone that is trusted, remembered, but not paired nor bonded.
        let phone = Device { trusted: true, rssi: None, ..dev("Phone", "00", false, false) };
        assert_eq!(classify(&phone, false), Class::Known);
        assert_eq!(classify(&phone, true), Class::Known);
        // Paired or bonded is enough for "paired", connected or not.
        assert_eq!(classify(&dev("Buds", "01", true, false), false), Class::Paired);
        assert_eq!(classify(&Device { bonded: true, ..dev("Mouse", "02", false, false) }, false), Class::Paired);
        // Stored from before (no RSSI, not from our scan) vs found by the scan.
        let stored = Device { rssi: None, ..dev("Speaker", "03", false, false) };
        assert_eq!(classify(&stored, false), Class::Known);
        assert_eq!(classify(&dev("Speaker", "03", false, false), false), Class::Available);
        // Our scan ended (RSSI gone) but BlueZ still lists it for a while.
        assert_eq!(classify(&stored, true), Class::Available);
        // Connected without pairing doesn't make it "paired".
        assert_eq!(classify(&dev("Beacon", "04", false, true), false), Class::Available);
    }

    #[test]
    fn connected_then_paired_known_available_unnamed_last() {
        let mut v = vec![
            dev("11-22-33-44-55-66", "11:22:33:44:55:66", false, false),
            dev("zeta", "02", false, false),
            Device { trusted: true, ..dev("Phone", "06", false, false) },
            dev("Mouse", "03", true, false),
            dev("Buds", "04", true, true),
            dev("alpha", "05", false, false),
        ];
        let names = |v: &[Device]| v.iter().map(|d| d.name.clone()).collect::<Vec<_>>();
        sort_devices(&mut v, &Seen::new());
        assert_eq!(names(&v), ["Buds", "Mouse", "Phone", "alpha", "zeta", "11-22-33-44-55-66"]);
        // The closest one first, also once the scan is over and BlueZ forgets
        // the signals.
        let seen = Seen::from([("02".into(), -40), ("05".into(), -80)]);
        for d in v.iter_mut().filter(|d| !d.paired) {
            d.rssi = None;
        }
        v.pop();
        sort_devices(&mut v, &seen);
        assert_eq!(names(&v), ["Buds", "Mouse", "Phone", "zeta", "alpha"]);
    }

    #[test]
    fn bluez_errors_get_a_code() {
        let cases = [
            ("org.bluez.Error.Failed: br-connection-key-missing", "key_missing"),
            ("org.bluez.Error.Failed: le-connection-key-missing", "key_missing"),
            ("org.bluez.Error.AuthenticationFailed: Authentication Failed", "auth_failed"),
            ("org.bluez.Error.AuthenticationRejected: Authentication Rejected", "auth_failed"),
            ("org.bluez.Error.AuthenticationCanceled: Authentication Canceled", "auth_canceled"),
            ("org.bluez.Error.AuthenticationTimeout: Authentication Timeout", "timeout"),
            ("org.bluez.Error.ConnectionAttemptFailed: Page Timeout", "attempt_failed"),
            ("org.bluez.Error.Failed: br-connection-page-timeout", "page_timeout"),
            ("org.bluez.Error.Failed: page-timeout", "page_timeout"),
            ("org.bluez.Error.Failed: br-connection-refused", "refused"),
            ("org.bluez.Error.Failed: br-connection-profile-unavailable", "refused"),
            ("org.bluez.Error.NotAvailable: profile-unavailable", "refused"),
            ("org.bluez.Error.InProgress: In Progress", "in_progress"),
            ("org.bluez.Error.AlreadyConnected: Already Connected", "already_connected"),
            ("org.bluez.Error.Failed: br-connection-already-connected", "already_connected"),
            ("org.bluez.Error.AlreadyExists: Already Exists", "already_paired"),
            ("org.bluez.Error.NotReady: Resource Not Ready", "not_ready"),
            ("org.freedesktop.DBus.Error.NoReply: Did not receive a reply", "timeout"),
            ("org.bluez.Error.Failed: br-connection-unknown", "failed"),
            ("bluetooth: unknown device AA:BB", "failed"),
        ];
        for (raw, code) in cases {
            assert_eq!(error_code(raw), code, "{raw}");
        }
    }

    fn info(path: &str) -> DevInfo {
        DevInfo { path: path.into(), address: "AA:01".into(), name: "Phone".into() }
    }

    #[test]
    fn agent_replies_to_what_the_user_chose() {
        assert_eq!(reply_for(&Ask::Confirm(123456), &Answer::Accept), Reply::Unit);
        assert_eq!(reply_for(&Ask::Confirm(123456), &Answer::Reject), Reply::Rejected);
        assert_eq!(reply_for(&Ask::Authorize, &Answer::Accept), Reply::Unit);
        assert_eq!(reply_for(&Ask::Service("x".into()), &Answer::Accept), Reply::Unit);
        assert_eq!(reply_for(&Ask::Passkey, &Answer::Passkey(42)), Reply::Passkey(42));
        // Out of range, wrong kind or a bare "accept" for a typed code: refused.
        assert_eq!(reply_for(&Ask::Passkey, &Answer::Passkey(1_000_000)), Reply::Rejected);
        assert_eq!(reply_for(&Ask::Passkey, &Answer::Accept), Reply::Rejected);
        assert_eq!(reply_for(&Ask::Confirm(1), &Answer::Passkey(1)), Reply::Rejected);
        assert_eq!(reply_for(&Ask::Pin, &Answer::Pin("0000".into())), Reply::Pin("0000".into()));
        assert_eq!(reply_for(&Ask::Pin, &Answer::Pin(String::new())), Reply::Rejected);
        assert_eq!(reply_for(&Ask::Pin, &Answer::Pin("x".repeat(17))), Reply::Rejected);
        assert_eq!(reply_for(&Ask::Pin, &Answer::Pin("12 34".into())), Reply::Rejected);
    }

    #[test]
    fn authorize_service_only_skips_the_question_for_paired_and_trusted() {
        assert!(service_allowed(true, true));
        assert!(!service_allowed(true, false));
        assert!(!service_allowed(false, true));
        assert!(!service_allowed(false, false));
        assert_eq!(service_name("0000110b-0000-1000-8000-00805f9b34fb"), "A2DP");
        assert_eq!(service_name("0000111F-0000-1000-8000-00805F9B34FB"), "HFP");
        assert_eq!(service_name("00001124-0000-1000-8000-00805f9b34fb"), "HID");
        assert_eq!(service_name("6e400001-b5a3-f393-e0a9-e50e24dcca9e"), "6e400001-b5a3-f393-e0a9-e50e24dcca9e");
    }

    #[test]
    fn agent_one_question_at_a_time() {
        let t0 = Instant::now();
        let mut a: Agent<u32> = Agent::default();
        assert!(a.ask(Ask::Confirm(1), info("/d1"), Some(10), t0).is_empty());
        let id = a.pending.as_ref().unwrap().id;
        // Another device asks meanwhile: refused at once, the dialog stays.
        assert_eq!(a.ask(Ask::Service("u".into()), info("/d2"), Some(11), t0), vec![(11, Reply::Rejected)]);
        assert_eq!(a.pending.as_ref().unwrap().id, id);
        // A stale or unknown id does nothing.
        assert!(a.answer(id + 1, &Answer::Accept).is_none());
        let (p, r) = a.answer(id, &Answer::Accept).unwrap();
        assert_eq!((p.token, r), (Some(10), Reply::Unit));
        assert!(a.pending.is_none());
        assert!(a.answer(id, &Answer::Accept).is_none());
    }

    #[test]
    fn agent_display_updates_keep_their_dialog() {
        let t0 = Instant::now();
        let mut a: Agent<u32> = Agent::default();
        a.ask(Ask::ShowPasskey(123456, 0), info("/kb"), None, t0);
        let id = a.pending.as_ref().unwrap().id;
        a.ask(Ask::ShowPasskey(123456, 3), info("/kb"), None, t0);
        let p = a.pending.as_ref().unwrap();
        assert_eq!((p.id, &p.ask), (id, &Ask::ShowPasskey(123456, 3)));
        assert_eq!(request_json(p)["code"], "123456");
        assert_eq!(request_json(p)["entered"], 3);
        // A real question replaces a display-only one.
        a.ask(Ask::Confirm(7), info("/ph"), Some(1), t0);
        let p = a.pending.as_ref().unwrap();
        assert!(p.id != id && p.ask == Ask::Confirm(7));
        assert_eq!(request_json(p)["code"], "000007");
        assert_eq!(request_json(p)["kind"], "confirm");
    }

    #[test]
    fn agent_times_out_after_30_s() {
        let t0 = Instant::now();
        let mut a: Agent<u32> = Agent::default();
        a.ask(Ask::Passkey, info("/d"), Some(5), t0);
        let id = a.pending.as_ref().unwrap().id;
        assert!(a.expire(id, t0 + Duration::from_secs(29), AGENT_TIMEOUT).is_none());
        assert!(a.expire(id + 1, t0 + Duration::from_secs(31), AGENT_TIMEOUT).is_none());
        let (p, r) = a.expire(id, t0 + AGENT_TIMEOUT, AGENT_TIMEOUT).unwrap();
        assert_eq!((p.token, r), (Some(5), Reply::Canceled));
        assert!(a.pending.is_none());
        // Answered in time: the timer finds nothing.
        a.ask(Ask::Confirm(1), info("/d"), Some(6), t0);
        let id = a.pending.as_ref().unwrap().id;
        a.answer(id, &Answer::Reject).unwrap();
        assert!(a.expire(id, t0 + Duration::from_secs(60), AGENT_TIMEOUT).is_none());
    }

    #[test]
    fn agent_cancel_and_finished_pairing_close_the_dialog() {
        let t0 = Instant::now();
        let mut a: Agent<u32> = Agent::default();
        a.ask(Ask::Confirm(1), info("/d1"), Some(1), t0);
        // Another device's pairing ended: not ours.
        assert!(a.drop_open(Some("/d2")).is_none());
        assert!(a.drop_open(Some("/d1")).is_some());
        a.ask(Ask::Pin, info("/d1"), Some(2), t0);
        // BlueZ's Cancel: whatever is open.
        assert_eq!(a.drop_open(None).unwrap().token, Some(2));
        assert!(a.pending.is_none());
    }

    #[test]
    fn only_visible_changes_trigger_a_read() {
        assert!(relevant_change("org.bluez.Device1", &["Connected"], &[]));
        assert!(relevant_change("org.bluez.Device1", &["Paired", "RSSI"], &[]));
        assert!(relevant_change("org.bluez.Adapter1", &["Discovering"], &[]));
        assert!(relevant_change("org.bluez.Battery1", &["Percentage"], &[]));
        assert!(relevant_change("org.bluez.Device1", &[], &["RSSI"]));
        assert!(!relevant_change("org.bluez.Device1", &["RSSI"], &[]));
        assert!(!relevant_change("org.bluez.Device1", &["ManufacturerData", "TxPower"], &[]));
        assert!(!relevant_change("org.bluez.MediaTransport1", &["Connected"], &[]));
    }

    /// The agent end to end over a private bus (no BlueZ, no pairing):
    /// `scripts/dev/cargo-prueba test --release --lib agent_over_a_private_bus -- --ignored --nocapture`.
    /// Takes ~35 s (the 30 s timeout is real).
    #[test]
    #[ignore]
    fn agent_over_a_private_bus() {
        use std::io::BufRead;
        let mut daemon = crate::services::util::command("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("dbus-daemon");
        let mut addr = String::new();
        std::io::BufReader::new(daemon.stdout.take().unwrap()).read_line(&mut addr).unwrap();
        let addr = addr.trim().to_string();
        // Only this test process; `system()` connects here instead of the real system bus.
        std::env::set_var("DBUS_SYSTEM_BUS_ADDRESS", &addr);
        start();
        let ours = system().unwrap().unique_name().unwrap().to_string();
        let client = zbus::blocking::connection::Builder::address(addr.as_str()).unwrap().build().unwrap();
        let dev = ObjectPath::try_from("/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF").unwrap();
        let call = |method: &'static str| {
            let (client, ours, dev) = (client.clone(), ours.clone(), dev.clone());
            thread::spawn(move || {
                let to = Some(ours.as_str());
                let agent = Some("org.bluez.Agent1");
                let r = match method {
                    "RequestConfirmation" => client.call_method(to, AGENT_PATH, agent, method, &(dev, 42917u32)),
                    "RequestPasskey" => client.call_method(to, AGENT_PATH, agent, method, &(dev,)),
                    "AuthorizeService" => client.call_method(to, AGENT_PATH, agent, method, &(dev, "0000111f-0000-1000-8000-00805f9b34fb")),
                    "DisplayPasskey" => client.call_method(to, AGENT_PATH, agent, method, &(dev, 318204u32, 2u16)),
                    "Cancel" => client.call_method(to, AGENT_PATH, agent, method, &()),
                    _ => client.call_method(to, AGENT_PATH, Some("org.example.Nope"), method, &()),
                };
                r.map(|m| m.body().deserialize::<u32>().ok()).map_err(|e| e.to_string())
            })
        };
        let request = |want: Option<&str>| -> serde_json::Value {
            for _ in 0..100 {
                let v: serde_json::Value = crate::bus::last("bluetooth").and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
                if v["request"]["kind"].as_str() == want {
                    return v["request"].clone();
                }
                thread::sleep(Duration::from_millis(50));
            }
            panic!("no request {want:?}: {:?}", crate::bus::last("bluetooth"));
        };
        // Confirm: the dialog gets the code and the address; "accept" answers the call.
        let h = call("RequestConfirmation");
        let r = request(Some("confirm"));
        assert_eq!((r["code"].as_str(), r["address"].as_str()), (Some("042917"), Some("AA:BB:CC:DD:EE:FF")));
        // Busy: a second question is refused at once.
        assert!(call("RequestPasskey").join().unwrap().unwrap_err().contains("org.bluez.Error.Rejected"));
        command(&["agent", "accept", &r["id"].to_string()]).unwrap();
        assert_eq!(h.join().unwrap(), Ok(None));
        request(None);
        // Reject.
        let h = call("RequestConfirmation");
        let r = request(Some("confirm"));
        answer(r["id"].as_u64().unwrap(), Answer::Reject);
        assert!(h.join().unwrap().unwrap_err().contains("org.bluez.Error.Rejected"));
        // Passkey typed in the dialog.
        let h = call("RequestPasskey");
        let r = request(Some("passkey"));
        answer(r["id"].as_u64().unwrap(), Answer::Passkey(42917));
        assert_eq!(h.join().unwrap(), Ok(Some(42917)));
        // A service of an unknown (unpaired) device asks the user.
        let h = call("AuthorizeService");
        let r = request(Some("service"));
        assert_eq!(r["service"], "HFP");
        answer(r["id"].as_u64().unwrap(), Answer::Reject);
        assert!(h.join().unwrap().unwrap_err().contains("Rejected"));
        // Display: replied right away, dialog shows the code; BlueZ's Cancel closes it.
        assert_eq!(call("DisplayPasskey").join().unwrap(), Ok(None));
        assert_eq!(request(Some("show_passkey"))["code"], "318204");
        assert_eq!(call("Cancel").join().unwrap(), Ok(None));
        request(None);
        // Not Agent1: an error, not silence.
        assert!(call("Other").join().unwrap().unwrap_err().contains("UnknownMethod"));
        // Nobody answers: Canceled after 30 s.
        let t0 = Instant::now();
        let h = call("RequestConfirmation");
        request(Some("confirm"));
        assert!(h.join().unwrap().unwrap_err().contains("org.bluez.Error.Canceled"));
        assert!(t0.elapsed() >= AGENT_TIMEOUT && t0.elapsed() < AGENT_TIMEOUT + Duration::from_secs(3), "{:?}", t0.elapsed());
        request(None);
        let _ = daemon.kill();
        let _ = daemon.wait();
    }

    #[test]
    fn bad_commands_are_rejected() {
        assert!(command(&["pair"]).is_err());
        assert!(command(&["fly"]).is_err());
        assert!(command(&["agent", "accept", "x"]).is_err());
        // No agent running in tests: answering is a no-op, never a hang.
        assert!(command(&["agent", "reject", "3"]).is_ok());
    }
}
