//! Ajustes → Red and the Wi-Fi menu: Wi-Fi, NetworkManager VPNs and the speed
//! graph.
//!
//! What the connection goes by and its signal stay in `sys.rs`. The lists are
//! kept fresh while the Red page (`watch`) or the menu (`watch_menu`) is open;
//! with neither, on GNOME they are read again only when NetworkManager says
//! that the radio, a connection or a VPN changed (`start`), without a scan.
//! They are read with `nmcli -t` on a service thread, every action runs on its
//! own short-lived thread and refreshes the lists when it ends. Nothing here
//! runs on the UI thread.
//!
//! Wi-Fi passwords never touch a command line or the log: a new secured
//! network is added and activated through NetworkManager's D-Bus API
//! (`AddAndActivateConnection`, with the PSK inside the settings dict). If it
//! doesn't come up, that new profile is deleted so a wrong password isn't
//! kept. Saved and open networks use `nmcli connection up` / `device wifi
//! connect`, which need no secret.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------- nmcli parsing

/// Split one `nmcli -t` line: `:` separates fields, `\:` and `\\` are escapes.
pub fn split_terse(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    out.last_mut().unwrap().push(n);
                }
            }
            ':' => out.push(String::new()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ap {
    pub ssid: String,
    pub signal: i64,
    pub security: String,
    pub active: bool,
}

impl Ap {
    pub fn secure(&self) -> bool {
        !matches!(self.security.trim(), "" | "--")
    }
}

/// `nmcli -t -f IN-USE,SSID,SIGNAL,SECURITY dev wifi list`: one row per SSID
/// (strongest access point), hidden networks dropped, strongest first.
pub fn parse_wifi_list(text: &str) -> Vec<Ap> {
    let mut out: Vec<Ap> = Vec::new();
    for line in text.lines() {
        let f = split_terse(line);
        if f.len() < 4 || f[1].is_empty() {
            continue;
        }
        let ap = Ap {
            active: f[0].trim() == "*",
            ssid: f[1].clone(),
            signal: f[2].trim().parse().unwrap_or(0),
            security: f[3].clone(),
        };
        match out.iter_mut().find(|a| a.ssid == ap.ssid) {
            Some(a) => {
                a.active |= ap.active;
                if ap.signal > a.signal {
                    a.signal = ap.signal;
                    a.security = ap.security;
                }
            }
            None => out.push(ap),
        }
    }
    out.sort_by(|a, b| b.active.cmp(&a.active).then(b.signal.cmp(&a.signal)));
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct Conn {
    pub name: String,
    pub uuid: String,
    pub kind: String,
    pub active: bool,
    /// NetworkManager connects it by itself.
    pub auto: bool,
    /// The network of a Wi-Fi profile, which may be called something else.
    pub ssid: String,
}

/// `nmcli -t -f NAME,UUID,TYPE,ACTIVE,AUTOCONNECT,STATE connection show`.
/// One that is still coming up is not active yet.
pub fn parse_connections(text: &str) -> Vec<Conn> {
    text.lines()
        .filter_map(|line| {
            let f = split_terse(line);
            (f.len() >= 4 && !f[1].is_empty()).then(|| Conn {
                name: f[0].clone(),
                uuid: f[1].clone(),
                kind: f[2].clone(),
                active: f[3] == "yes" && f.get(5).is_none_or(|s| s != "activating"),
                auto: f.get(4).is_none_or(|a| a == "yes"),
                ssid: f[0].clone(),
            })
        })
        .collect()
}

/// `nmcli -t -f connection.uuid,802-11-wireless.ssid connection show uuid …`:
/// a pair of lines per profile.
pub fn read_ssids(text: &str, conns: &mut [Conn]) {
    let mut uuid = String::new();
    for line in text.lines() {
        match split_terse(line).as_slice() {
            [k, v] if k == "connection.uuid" => uuid = v.clone(),
            [k, v] if k == "802-11-wireless.ssid" && !v.is_empty() => {
                if let Some(c) = conns.iter_mut().find(|c| c.uuid == uuid) {
                    c.ssid = v.clone();
                }
            }
            _ => {}
        }
    }
}

pub fn is_wifi(c: &Conn) -> bool {
    c.kind == "802-11-wireless" || c.kind == "wifi"
}

pub fn is_vpn(c: &Conn) -> bool {
    c.kind == "vpn" || c.kind == "wireguard"
}

/// First Wi-Fi device of `nmcli -t -f DEVICE,TYPE,STATE device`, and whether
/// it is on its way to a network.
pub fn parse_wifi_device(text: &str) -> Option<(String, bool)> {
    text.lines().find_map(|l| {
        let f = split_terse(l);
        (f.len() >= 2 && f[1] == "wifi").then(|| (f[0].clone(), f.get(2).is_some_and(|s| s.starts_with("connecting"))))
    })
}

/// nmcli's error text without the noise (a hint may follow it), for the page.
pub fn short_error(stderr: &str) -> String {
    let lines = || stderr.lines().map(str::trim).rev();
    let line = lines().find(|l| l.starts_with("Error: ")).or_else(|| lines().find(|l| !l.is_empty())).unwrap_or("error");
    line.trim_start_matches("Error: ").chars().take(160).collect()
}

/// The saved profile for an SSID: of several, the one in use.
pub fn saved_for<'a>(saved: &'a [Conn], ssid: &str) -> Option<&'a Conn> {
    let of = |c: &&Conn| is_wifi(c) && c.ssid == ssid;
    saved.iter().filter(of).find(|c| c.active).or_else(|| saved.iter().find(of))
}

/// NetworkManager key-mgmt for a scan's SECURITY column; None = not supported
/// by the password dialog (enterprise / WEP).
pub fn key_mgmt(security: &str) -> Option<&'static str> {
    let s = security.to_ascii_uppercase();
    if s.contains("802.1X") || s.contains("WEP") {
        None
    } else if s.contains("WPA3") && !s.contains("WPA2") && !s.contains("WPA1") {
        Some("sae")
    } else {
        Some("wpa-psk")
    }
}

// ---------------------------------------------------------------- /proc/net/dev

/// (rx, tx) bytes of `iface` (or of every interface but lo when None).
pub fn parse_net_dev(text: &str, iface: Option<&str>) -> Option<(u64, u64)> {
    let mut total: Option<(u64, u64)> = None;
    for line in text.lines().skip(2) {
        let Some((name, rest)) = line.split_once(':') else { continue };
        let name = name.trim();
        if iface.map_or(name == "lo", |i| i != name) {
            continue;
        }
        let cols: Vec<u64> = rest.split_whitespace().filter_map(|c| c.parse().ok()).collect();
        if cols.len() < 9 {
            continue;
        }
        let t = total.get_or_insert((0, 0));
        t.0 += cols[0];
        t.1 += cols[8];
    }
    total
}

pub fn rate_text(bytes_per_sec: f64) -> String {
    format!("{}/s", super::util::human_bytes(bytes_per_sec.max(0.0)))
}

// ---------------------------------------------------------------- service

#[derive(Default)]
struct NetState {
    /// NetworkManager answers.
    manager: bool,
    device: Option<String>,
    /// Somebody is connecting it: this bar, GNOME or NetworkManager itself.
    connecting: bool,
    enabled: bool,
    aps: Vec<Ap>,
    conns: Vec<Conn>,
    /// SSID / UUID being worked on.
    busy: Option<String>,
    error: Option<String>,
    /// SSID / UUID whose action failed with `error`.
    failed: Option<String>,
    /// SSID whose password the page must ask for.
    need_password: Option<String>,
    scanning: bool,
}

static STATE: Mutex<Option<NetState>> = Mutex::new(None);
/// Who wants the lists fresh: `PAGE` (Ajustes → Red) and `MENU` (the Wi-Fi
/// list of quick settings). The service works while any of them is set.
static WATCHERS: AtomicU8 = AtomicU8::new(0);
const PAGE: u8 = 1;
const MENU: u8 = 2;
/// Bumped by every `watch(true)`: an older loop still sleeping exits
/// instead of running next to the new one.
static WATCH_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static REFRESHING: AtomicBool = AtomicBool::new(false);
static AGAIN: AtomicBool = AtomicBool::new(false);
/// A scan of the radio is running (it takes about 8 s).
static SCANNING: AtomicBool = AtomicBool::new(false);

fn with<R>(f: impl FnOnce(&mut NetState) -> R) -> R {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(NetState::default))
}

/// Run with a timeout: (success, stdout, stderr).
fn run_out(prog: &str, args: &[&str], timeout: Duration) -> Result<(bool, String, String), String> {
    let mut child = crate::services::util::command(prog)
        .args(args)
        // nmcli translates what is read here.
        .env("LC_ALL", "C.UTF-8")
        .env_remove("LANGUAGE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{prog}: {e}"))?;
    // Drain the pipes while waiting so a chatty child can't block on them.
    let (mut so, mut se) = (child.stdout.take(), child.stderr.take());
    let t_out = thread::spawn(move || {
        let mut s = String::new();
        if let Some(o) = so.as_mut() {
            let _ = std::io::Read::read_to_string(o, &mut s);
        }
        s
    });
    let t_err = thread::spawn(move || {
        let mut s = String::new();
        if let Some(o) = se.as_mut() {
            let _ = std::io::Read::read_to_string(o, &mut s);
        }
        s
    });
    let deadline = Instant::now() + timeout;
    // Most answers of nmcli take 7 ms; a connection, seconds.
    let mut nap = Duration::from_millis(2);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if Instant::now() < deadline => {
                thread::sleep(nap);
                nap = (nap * 2).min(Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let (out, err) = (t_out.join().unwrap_or_default(), t_err.join().unwrap_or_default());
    match status {
        Some(st) => Ok((st.success(), out, err)),
        None => Err(format!("{prog}: timeout")),
    }
}

fn run(prog: &str, args: &[&str], timeout: Duration) -> Result<String, String> {
    match run_out(prog, args, timeout)? {
        (true, out, _) => Ok(out),
        (false, _, err) => Err(err),
    }
}

fn nmcli(args: &[&str]) -> Result<String, String> {
    run("nmcli", args, Duration::from_secs(45))
}

fn publish() {
    let v = with(|s| {
        // Each list shows only its own error.
        let of_vpn = s.failed.as_ref().is_some_and(|f| s.conns.iter().any(|c| is_vpn(c) && c.uuid == *f));
        let saved: Vec<&Conn> = s.conns.iter().filter(|c| is_wifi(c)).collect();
        let networks: Vec<Value> = s
            .aps
            .iter()
            .map(|a| {
                let sv = saved_for(&s.conns, &a.ssid);
                json!({
                    "ssid": a.ssid, "signal": a.signal, "security": a.security,
                    "secure": a.secure(), "active": a.active,
                    "saved": sv.is_some(), "uuid": sv.map(|c| c.uuid.as_str()), "auto": sv.is_some_and(|c| c.auto),
                })
            })
            .collect();
        (
            json!({
                "available": s.device.is_some(),
                "manager": s.manager,
                "device": s.device,
                "enabled": s.enabled,
                "connecting": s.connecting,
                "scanning": s.scanning,
                "networks": networks,
                "saved": saved.iter().map(|c| json!({"name": c.name, "uuid": c.uuid, "active": c.active})).collect::<Vec<_>>(),
                "busy": s.busy,
                "error": s.error.as_ref().filter(|_| !of_vpn),
                "failed": s.failed,
                "need_password": s.need_password,
            }),
            json!({
                "connections": s.conns.iter().filter(|c| is_vpn(c)).map(|c| json!({
                    "name": c.name, "uuid": c.uuid, "type": c.kind, "active": c.active,
                })).collect::<Vec<_>>(),
                "busy": s.busy,
                "error": s.error.as_ref().filter(|_| of_vpn),
            }),
        )
    });
    crate::bus::publish("wifi", &v.0);
    crate::bus::publish("vpn", &v.1);
}

type Nmcli = dyn Fn(&[&str]) -> Result<String, String>;

/// Publish what NetworkManager knows right now, then again after a scan
/// (forced with `rescan`, else only when its list is old). Runs on the
/// calling thread, which waits for the scan; nobody else does.
fn refresh_now(rescan: bool) {
    refresh_with(rescan, &nmcli);
}

fn refresh_with(rescan: bool, nmcli: &Nmcli) {
    if rescan {
        with(|s| s.scanning = true);
    }
    read_now(nmcli);
    if !with(|s| s.device.is_some() && s.enabled) {
        if with(|s| std::mem::take(&mut s.scanning)) {
            publish();
        }
        return;
    }
    if SCANNING.swap(true, Ordering::SeqCst) {
        return; // the one running publishes its end for both
    }
    // One that was ending meanwhile may have taken the mark away.
    if rescan && !with(|s| std::mem::replace(&mut s.scanning, true)) {
        publish();
    }
    let how = if rescan { "yes" } else { "auto" };
    let _ = nmcli(&["-t", "-f", "SSID", "device", "wifi", "list", "--rescan", how]);
    SCANNING.store(false, Ordering::SeqCst);
    with(|s| s.scanning = false);
    read_now(nmcli);
}

/// Read and publish; while somebody else is at it, they do it once more.
fn read_now(nmcli: &Nmcli) {
    if REFRESHING.swap(true, Ordering::SeqCst) {
        AGAIN.store(true, Ordering::SeqCst);
        return;
    }
    loop {
        read_once(nmcli);
        REFRESHING.store(false, Ordering::SeqCst);
        if !AGAIN.swap(false, Ordering::SeqCst) || REFRESHING.swap(true, Ordering::SeqCst) {
            break;
        }
    }
}

fn read_once(nmcli: &Nmcli) {
    let said = nmcli(&["-t", "-f", "DEVICE,TYPE,STATE", "device"]).ok();
    let manager = said.is_some();
    let device = said.and_then(|t| parse_wifi_device(&t));
    if !manager {
        // Nor will it say anything else.
        with(|s| *s = NetState { busy: s.busy.take(), error: s.error.take(), failed: s.failed.take(), scanning: s.scanning, ..NetState::default() });
        return publish();
    }
    let (device, connecting) = device.map_or((None, false), |(d, c)| (Some(d), c));
    let enabled = nmcli(&["-t", "radio", "wifi"]).is_ok_and(|t| t.trim() == "enabled");
    let aps = if device.is_some() && enabled {
        nmcli(&["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "device", "wifi", "list", "--rescan", "no"])
            .map(|t| parse_wifi_list(&t))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut conns = nmcli(&["-t", "-f", "NAME,UUID,TYPE,ACTIVE,AUTOCONNECT,STATE", "connection", "show"])
        .map(|t| parse_connections(&t))
        .unwrap_or_default();
    let wifi: Vec<String> = conns.iter().filter(|c| is_wifi(c)).map(|c| c.uuid.clone()).collect();
    if !wifi.is_empty() {
        let mut args = vec!["-t", "-f", "connection.uuid,802-11-wireless.ssid", "connection", "show"];
        args.extend(wifi.iter().flat_map(|u| ["uuid", u.as_str()]));
        read_ssids(&nmcli(&args).unwrap_or_default(), &mut conns);
    }
    with(|s| {
        s.manager = manager;
        s.device = device;
        s.connecting = connecting;
        s.enabled = enabled;
        s.aps = aps;
        s.conns = conns;
    });
    publish();
}

fn refresh(rescan: bool) {
    thread::spawn(move || refresh_now(rescan));
}

/// Run `f` as one action: busy while it runs, its error shown after.
fn action(busy: String, f: impl FnOnce() -> Result<(), String> + Send + 'static) {
    with(|s| {
        s.busy = Some(busy.clone());
        s.error = None;
        s.failed = None;
    });
    publish();
    thread::spawn(move || {
        let r = f();
        with(|s| {
            s.busy = None;
            if let Err(e) = &r {
                s.error = Some(e.clone());
                s.failed = Some(busy);
            }
        });
        refresh_now(false);
    });
}

/// The bar's icon tells the radio, the connection and the VPN with no list
/// open: read again when NetworkManager says one of them changed.
pub fn start() {
    if !crate::session::full() {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let _ = thread::Builder::new().name("network".into()).spawn(move || {
        while rx.recv().is_ok() {
            // They come in bunches.
            thread::sleep(Duration::from_millis(200));
            while rx.try_recv().is_ok() {}
            read_now(&nmcli);
        }
    });
    let _ = tx.send(());
    let _ = thread::Builder::new().name("network-signals".into()).spawn(move || {
        let heard = nm_signals(|m| {
            let Ok((iface, changed, _)) = m.body().deserialize::<Changed>() else { return };
            if tells(&iface, changed.keys().map(String::as_str)) {
                let _ = tx.send(());
            }
        });
        if let Err(e) = heard {
            eprintln!("nosbar: network: {e}");
        }
    });
}

type Changed = (String, HashMap<String, zbus::zvariant::OwnedValue>, Vec<String>);

const NM: &str = "org.freedesktop.NetworkManager";
/// A connection in use: a VPN that gets there says so only here.
const NM_ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";

/// A change that the icon shows.
fn tells<'a>(iface: &str, mut changed: impl Iterator<Item = &'a str>) -> bool {
    match iface {
        NM => changed.any(|k| matches!(k, "WirelessEnabled" | "ActiveConnections" | "PrimaryConnection" | "State" | "Devices")),
        NM_ACTIVE => changed.any(|k| k == "State"),
        _ => false,
    }
}

fn nm_signals(mut f: impl FnMut(&zbus::message::Message)) -> zbus::Result<()> {
    let c = zbus::blocking::Connection::system()?;
    let bus = zbus::blocking::fdo::DBusProxy::new(&c)?;
    // Not all of its objects: the signal of the networks around never stops.
    for iface in [NM, NM_ACTIVE] {
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(NM)?
            .interface("org.freedesktop.DBus.Properties")?
            .member("PropertiesChanged")?
            .arg(0, iface)?
            .build();
        bus.add_match_rule(rule)?;
    }
    for m in zbus::blocking::MessageIterator::from(&c).flatten() {
        if m.message_type() == zbus::message::Type::Signal {
            f(&m);
        }
    }
    Ok(())
}

/// The Red page opened (true) or closed (false). While open, lists refresh
/// every 15 s and the speed sampler runs.
pub fn watch(on: bool) {
    watch_as(PAGE, on);
}

/// The Wi-Fi list of quick settings opened or closed: lists refresh every
/// 15 s (no speed samples, only the Red page shows them).
pub fn watch_menu(on: bool) {
    watch_as(MENU, on);
}

/// What one watcher coming (`on`) or going does, given the watchers before.
#[derive(Debug, PartialEq)]
enum WatchStep {
    /// It was already in that state.
    Same,
    /// First watcher: start the refresh loop.
    Start,
    /// The loop already runs for the other one: just refresh now.
    Refresh,
    /// Gone: drop a pending password prompt (the loop ends with the last one).
    Leave,
}

fn watch_step(before: u8, who: u8, on: bool) -> WatchStep {
    match (before & who != 0, on) {
        (was, now) if was == now => WatchStep::Same,
        (_, false) => WatchStep::Leave,
        _ if before != 0 => WatchStep::Refresh,
        _ => WatchStep::Start,
    }
}

fn watch_as(who: u8, on: bool) {
    let before = if on {
        WATCHERS.fetch_or(who, Ordering::SeqCst)
    } else {
        WATCHERS.fetch_and(!who, Ordering::SeqCst)
    };
    match watch_step(before, who, on) {
        WatchStep::Same => return,
        WatchStep::Leave => {
            // A pending password prompt doesn't survive the page or list closing.
            if with(|s| s.need_password.take()).is_some() {
                publish();
            }
            return;
        }
        WatchStep::Refresh => {
            refresh(false);
            return;
        }
        WatchStep::Start => {}
    }
    let gen = WATCH_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    thread::spawn(move || {
        let mut last_list = Instant::now() - Duration::from_secs(60);
        let mut speed = Speed::default();
        loop {
            let who = WATCHERS.load(Ordering::SeqCst);
            if who == 0 || WATCH_GEN.load(Ordering::SeqCst) != gen {
                break;
            }
            // The radio was just turned on: its first networks take a moment.
            let waiting = with(|s| s.enabled && s.device.is_some() && s.aps.is_empty());
            if last_list.elapsed() >= Duration::from_secs(if waiting { 3 } else { 15 }) {
                last_list = Instant::now();
                refresh(false);
            }
            if who & PAGE != 0 {
                speed.sample();
            } else {
                speed = Speed::default();
            }
            thread::sleep(Duration::from_secs(1));
        }
    });
}

#[derive(Default)]
struct Speed {
    last: Option<(Instant, String, u64, u64)>,
    rx: Vec<f64>,
    tx: Vec<f64>,
}

const HISTORY: usize = 60;

impl Speed {
    fn sample(&mut self) {
        let iface = super::sys::default_iface();
        let Some((rx, tx)) = std::fs::read_to_string("/proc/net/dev")
            .ok()
            .and_then(|t| parse_net_dev(&t, iface.as_deref()))
        else {
            return;
        };
        let name = iface.unwrap_or_default();
        let now = Instant::now();
        if let Some((t, n, prx, ptx)) = &self.last {
            let dt = now.duration_since(*t).as_secs_f64().max(0.001);
            let (r, x) = if *n == name {
                (rx.saturating_sub(*prx) as f64 / dt, tx.saturating_sub(*ptx) as f64 / dt)
            } else {
                (0.0, 0.0)
            };
            for (h, v) in [(&mut self.rx, r), (&mut self.tx, x)] {
                h.push(v);
                if h.len() > HISTORY {
                    h.remove(0);
                }
            }
            crate::bus::publish(
                "netspeed",
                &json!({
                    "iface": name,
                    "rx_bps": r, "tx_bps": x,
                    "rx": rate_text(r), "tx": rate_text(x),
                    "hist_rx": self.rx, "hist_tx": self.tx,
                    "total_rx": super::util::human_bytes(rx as f64),
                    "total_tx": super::util::human_bytes(tx as f64),
                }),
            );
        }
        self.last = Some((now, name, rx, tx));
    }
}

fn wifi_connect(ssid: String) {
    let (saved, ap) = with(|s| {
        (
            saved_for(&s.conns, &ssid).map(|c| c.uuid.clone()),
            s.aps.iter().find(|a| a.ssid == ssid).cloned(),
        )
    });
    if saved.is_none() && ap.as_ref().is_some_and(Ap::secure) {
        if ap.is_some_and(|a| key_mgmt(&a.security).is_none()) {
            return action(ssid.clone(), move || elsewhere(&ssid));
        }
        with(|s| s.need_password = Some(ssid));
        publish();
        return;
    }
    let ssid2 = ssid.clone();
    action(ssid, move || {
        let r = match &saved {
            Some(uuid) => nmcli(&["-w", "30", "connection", "up", "uuid", uuid]),
            None => nmcli(&["-w", "30", "device", "wifi", "connect", &ssid2]),
        };
        match r {
            Ok(_) => Ok(()),
            Err(e) if e.to_ascii_lowercase().contains("secrets were required") => {
                with(|s| s.need_password = Some(ssid2));
                Ok(())
            }
            Err(e) => Err(short_error(&e)),
        }
    });
}

fn unsupported() -> String {
    crate::settings::tr(
        "Esta red usa un tipo de seguridad que no está soportado aquí",
        "This network's security type isn't supported here",
    )
    .into()
}

/// A company's network wants a user and certificates: GNOME's dialog asks for
/// them, opened like its own Shell does. On Hyprland, the one of
/// NetworkManager's applet, if it is there.
fn elsewhere(ssid: &str) -> Result<(), String> {
    if crate::session::is_hyprland() {
        super::util::spawn("nm-connection-editor", &["--create", "--type=802-11-wireless"]).map_err(|_| unsupported())?;
        // The menu it came from has the keyboard.
        return crate::ipc::dispatch(&["close-all".into()]).map(drop);
    }
    if !crate::session::is_gnome() {
        return Err(unsupported());
    }
    let list = nmcli(&["-t", "-f", "SSID,SECURITY,DBUS-PATH", "device", "wifi", "list", "--rescan", "no"])?;
    let ap = list.lines().map(split_terse).find(|f| f.len() == 3 && f[0] == ssid && f[1].contains("802.1X"));
    let name = with(|s| s.device.clone()).unwrap_or_default();
    let device = nmcli(&["-g", "GENERAL.DBUS-PATH", "device", "show", &name])?;
    let ap = ap.ok_or_else(unsupported)?;
    super::util::spawn("gnome-control-center", &["wifi", "connect-8021x-wifi", device.trim(), &ap[2]])
}

/// Connect to a secured network with a password typed in the bar's dialog.
/// The password goes only into the D-Bus message and is wiped afterwards.
pub fn connect_with_password(ssid: String, mut password: String) {
    with(|s| s.need_password = None);
    let (security, device, old) = with(|s| {
        (
            s.aps.iter().find(|a| a.ssid == ssid).map(|a| a.security.clone()).unwrap_or_default(),
            s.device.clone(),
            s.conns
                .iter()
                .filter(|c| is_wifi(c) && c.ssid == ssid)
                .map(|c| c.uuid.clone())
                .collect::<Vec<_>>(),
        )
    });
    let ssid2 = ssid.clone();
    action(ssid, move || {
        let r = (|| {
            let km = key_mgmt(&security).ok_or_else(unsupported)?;
            if password.chars().count() < 8 {
                return Err(crate::settings::tr(
                    "La contraseña debe tener al menos 8 caracteres",
                    "The password needs at least 8 characters",
                )
                .into());
            }
            let device = device.ok_or("no Wi-Fi device")?;
            // A saved profile with a wrong password would win over the new one.
            for uuid in &old {
                let _ = nmcli(&["connection", "delete", "uuid", uuid]);
            }
            nm_add_and_activate(&device, &ssid2, km, &password)
        })();
        wipe(&mut password);
        r
    });
}

fn wipe(s: &mut String) {
    // SAFETY: zero bytes are valid UTF-8.
    unsafe { s.as_bytes_mut().fill(0) };
    s.clear();
}

fn nm_add_and_activate(device: &str, ssid: &str, km: &str, password: &str) -> Result<(), String> {
    if !super::guard::system_bus_allowed("dbus NetworkManager AddAndActivateConnection") {
        return Ok(());
    }
    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::{OwnedObjectPath, Value as Z};
    let e = |e: zbus::Error| e.to_string();
    let conn = Connection::system().map_err(e)?;
    let nm = Proxy::new(
        &conn,
        "org.freedesktop.NetworkManager",
        "/org/freedesktop/NetworkManager",
        "org.freedesktop.NetworkManager",
    )
    .map_err(e)?;
    let dev: OwnedObjectPath = nm.call("GetDeviceByIpIface", &(device,)).map_err(e)?;
    let mut settings: HashMap<&str, HashMap<&str, Z>> = HashMap::new();
    settings.insert(
        "connection",
        HashMap::from([("id", Z::from(ssid)), ("type", Z::from("802-11-wireless"))]),
    );
    settings.insert(
        "802-11-wireless",
        HashMap::from([
            ("ssid", Z::from(ssid.as_bytes().to_vec())),
            ("mode", Z::from("infrastructure")),
        ]),
    );
    settings.insert(
        "802-11-wireless-security",
        HashMap::from([("key-mgmt", Z::from(km)), ("psk", Z::from(password))]),
    );
    let root = zbus::zvariant::ObjectPath::try_from("/").map_err(|e| e.to_string())?;
    let (profile, active): (OwnedObjectPath, OwnedObjectPath) = nm
        .call("AddAndActivateConnection", &(settings, &dev, &root))
        .map_err(e)?;
    // NMActiveConnectionState: 2 activated, 3 deactivating, 4 deactivated.
    let deadline = Instant::now() + Duration::from_secs(45);
    let ok = loop {
        let state: Option<u32> = Proxy::new(
            &conn,
            "org.freedesktop.NetworkManager",
            active.as_str(),
            "org.freedesktop.NetworkManager.Connection.Active",
        )
        .ok()
        .and_then(|p| p.get_property("State").ok());
        match state {
            Some(2) => break true,
            Some(3 | 4) | None => break false,
            _ if Instant::now() >= deadline => break false,
            _ => thread::sleep(Duration::from_millis(500)),
        }
    };
    if ok {
        return Ok(());
    }
    // Don't keep a profile with a wrong password.
    if let Ok(p) = Proxy::new(
        &conn,
        "org.freedesktop.NetworkManager",
        profile.as_str(),
        "org.freedesktop.NetworkManager.Settings.Connection",
    ) {
        let _: Result<(), _> = p.call("Delete", &());
    }
    Err(crate::settings::tr(
        "No se pudo conectar. ¿La contraseña es correcta?",
        "Couldn't connect. Is the password right?",
    )
    .into())
}

/// `wifi refresh|scan|on|off|toggle|connect SSID|disconnect UUID|autoconnect UUID on|off|forget UUID|cancel`,
/// `vpn up UUID|down UUID`.
pub fn command(args: &[&str]) -> Result<(), String> {
    match args {
        ["wifi", "refresh"] | ["vpn", "refresh"] => refresh(false),
        ["wifi", "scan"] => refresh(true),
        ["wifi", on @ ("on" | "off")] => {
            let on = on.to_string();
            action("radio".into(), move || nmcli(&["radio", "wifi", &on]).map(|_| ()).map_err(|e| short_error(&e)));
        }
        // The bar's network icon and the «Red» tile (right click): whatever
        // NetworkManager says now, the other way round.
        ["wifi", "toggle"] => {
            action("radio".into(), || {
                let on = nmcli(&["-t", "radio", "wifi"]).is_ok_and(|t| t.trim() == "enabled");
                nmcli(&["radio", "wifi", if on { "off" } else { "on" }]).map(|_| ()).map_err(|e| short_error(&e))
            });
        }
        ["wifi", "connect", ssid] => wifi_connect(ssid.to_string()),
        ["wifi", "cancel"] => {
            with(|s| s.need_password = None);
            publish();
        }
        ["wifi", "disconnect", uuid] | ["vpn", "down", uuid] => {
            let uuid = uuid.to_string();
            action(uuid.clone(), move || {
                nmcli(&["connection", "down", "uuid", &uuid]).map(|_| ()).map_err(|e| short_error(&e))
            });
        }
        ["wifi", "autoconnect", uuid, on @ ("on" | "off")] => {
            let (uuid, on) = (uuid.to_string(), if *on == "on" { "yes" } else { "no" });
            action(uuid.clone(), move || {
                let set = ["connection", "modify", "uuid", &uuid, "connection.autoconnect", on];
                nmcli(&set).map(|_| ()).map_err(|e| short_error(&e))
            });
        }
        ["wifi", "forget", uuid] => {
            let uuid = uuid.to_string();
            action(uuid.clone(), move || {
                nmcli(&["connection", "delete", "uuid", &uuid]).map(|_| ()).map_err(|e| short_error(&e))
            });
        }
        ["vpn", "up", uuid] => {
            let uuid = uuid.to_string();
            action(uuid.clone(), move || {
                nmcli(&["-w", "30", "connection", "up", "uuid", &uuid]).map(|_| ()).map_err(|e| short_error(&e))
            });
        }
        _ => {
            return Err("network: expected wifi refresh|scan|on|off|toggle|connect SSID|disconnect UUID|autoconnect UUID on|off|forget UUID|cancel, vpn up|down UUID".into())
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIFI: &str = " ::87:WPA2\n\
                        *:Casa:68:WPA2\n\
                        \u{20}:Casa:82:WPA2\n\
                        \u{20}:Cafe\\: libre:40:\n\
                        \u{20}:Oficina 5G:55:WPA2 802.1X\n\
                        \u{20}:Nuevo:30:WPA3\n";

    #[test]
    fn terse_lines_unescape() {
        assert_eq!(split_terse("a\\:b:c\\\\d:"), vec!["a:b", "c\\d", ""]);
        assert_eq!(split_terse(""), vec![""]);
    }

    #[test]
    fn wifi_list_groups_by_ssid() {
        let l = parse_wifi_list(WIFI);
        let names: Vec<_> = l.iter().map(|a| a.ssid.as_str()).collect();
        assert_eq!(names, ["Casa", "Oficina 5G", "Cafe: libre", "Nuevo"]);
        assert!(l[0].active && l[0].signal == 82);
        assert!(!l[2].secure() && l[1].secure());
        assert_eq!(key_mgmt(&l[0].security), Some("wpa-psk"));
        assert_eq!(key_mgmt(&l[1].security), None);
        assert_eq!(key_mgmt(&l[3].security), Some("sae"));
        assert_eq!(key_mgmt("WPA2 WPA3"), Some("wpa-psk"));
        assert_eq!(key_mgmt("WEP"), None);
    }

    #[test]
    fn connections_split_wifi_and_vpn() {
        let c = parse_connections(
            "Casa:0d2f-1:802-11-wireless:yes\n\
             tun0:aa-2:tun:yes\n\
             Trabajo:bb-3:vpn:no\n\
             wg0:cc-4:wireguard:no\n\
             Cafe\\: libre:dd-5:802-11-wireless:no\n",
        );
        assert_eq!(c.len(), 5);
        assert_eq!(c.iter().filter(|c| is_vpn(c)).count(), 2);
        assert_eq!(saved_for(&c, "Cafe: libre").map(|c| c.uuid.as_str()), Some("dd-5"));
        assert!(saved_for(&c, "Trabajo").is_none());
        assert!(c[0].active && !c[2].active);
        let c = parse_connections("a:u1:vpn:yes:no:activating\nb:u2:vpn:yes:yes:activated\nc:u3:vpn:no:yes:\n");
        assert_eq!(c.iter().map(|c| (c.active, c.auto)).collect::<Vec<_>>(), [(false, false), (true, true), (false, true)]);
    }

    #[test]
    fn a_saved_network_is_found_by_its_ssid() {
        let mut c = parse_connections(
            "Casa:u1:802-11-wireless:no\n\
             Casa 1:u2:802-11-wireless:yes\n\
             Mi celular:u3:802-11-wireless:no\n",
        );
        read_ssids(
            "connection.uuid:u1\n802-11-wireless.ssid:Casa\n\n\
             connection.uuid:u2\n802-11-wireless.ssid:Casa\n\n\
             connection.uuid:u3\n802-11-wireless.ssid:Phone\\: 5\n",
            &mut c,
        );
        let uuid = |ssid| saved_for(&c, ssid).map(|c| c.uuid.as_str());
        assert_eq!(uuid("Casa"), Some("u2"), "the one in use");
        assert_eq!(uuid("Phone: 5"), Some("u3"));
        assert_eq!(uuid("Mi celular"), None);
    }

    #[test]
    fn the_icon_wakes_for_connections_and_not_for_signals() {
        assert!(tells(NM, ["Metered", "ActiveConnections"].into_iter()));
        assert!(tells(NM_ACTIVE, ["StateFlags", "State"].into_iter()));
        assert!(!tells(NM_ACTIVE, ["StateFlags"].into_iter()));
        assert!(!tells("org.freedesktop.NetworkManager.AccessPoint", ["Strength"].into_iter()));
    }

    #[test]
    fn wifi_device_and_errors() {
        let d = "wlp99s0:wifi:connected\np2p-dev-wlp99s0:wifi-p2p:disconnected\nlo:loopback:connected (externally)\n";
        assert_eq!(parse_wifi_device(d), Some(("wlp99s0".into(), false)));
        assert_eq!(parse_wifi_device("wlan0:wifi:connecting (need authentication)\n"), Some(("wlan0".into(), true)));
        assert_eq!(parse_wifi_device("eth0:ethernet:connected\n"), None);
        assert_eq!(
            short_error("Warning: x\nError: Connection activation failed: Secrets were required, but not provided.\nHint: use 'journalctl'\n"),
            "Connection activation failed: Secrets were required, but not provided."
        );
    }

    #[test]
    fn net_dev_counts_one_iface_or_all_but_lo() {
        let t = "Inter-|   Receive                                                |  Transmit\n \
                 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n    \
                 lo: 1000 10 0 0 0 0 0 0 1000 10 0 0 0 0 0 0\n\
                 wlp99s0: 5000 50 0 0 0 0 0 0 700 7 0 0 0 0 0 0\n\
                 docker0: 10 1 0 0 0 0 0 0 20 2 0 0 0 0 0 0\n";
        assert_eq!(parse_net_dev(t, Some("wlp99s0")), Some((5000, 700)));
        assert_eq!(parse_net_dev(t, None), Some((5010, 720)));
        assert_eq!(parse_net_dev(t, Some("eth9")), None);
        assert_eq!(rate_text(1536.0), "1.5K/s");
    }

    #[test]
    fn nothing_calls_tailscale() {
        assert!(command(&["tailscale", "up"]).is_err());
        assert!(command(&["tailscale", "down"]).is_err());
    }

    #[test]
    fn page_and_menu_share_one_watch_loop() {
        use WatchStep::*;
        assert_eq!(watch_step(0, MENU, true), Start);
        assert_eq!(watch_step(MENU, MENU, true), Same);
        assert_eq!(watch_step(MENU, PAGE, true), Refresh);
        assert_eq!(watch_step(MENU | PAGE, MENU, false), Leave);
        assert_eq!(watch_step(PAGE, MENU, false), Same);
        assert_eq!(watch_step(PAGE, PAGE, false), Leave);
        assert_eq!(watch_step(0, PAGE, false), Same);
    }

    #[test]
    fn known_networks_show_before_the_scan_ends() {
        use std::sync::mpsc::channel;
        let (started, scan_started) = channel();
        let (finish, may_finish) = channel::<()>();
        let scan = Mutex::new((started, may_finish));
        let fake = move |a: &[&str]| -> Result<String, String> {
            Ok(match a {
                [.., "device"] => "wlan0:wifi:connected\n".into(),
                ["-t", "radio", "wifi"] => "enabled\n".into(),
                [.., "--rescan", "no"] => WIFI.into(),
                [.., "--rescan", how] => {
                    let g = scan.lock().unwrap();
                    g.0.send(how.to_string()).unwrap();
                    g.1.recv().unwrap();
                    String::new()
                }
                _ => "Casa:u1:802-11-wireless:yes\n".into(),
            })
        };
        let now = || with(|s| (s.aps.len(), s.scanning));
        let fake = std::sync::Arc::new(fake);
        let first = { let f = fake.clone(); thread::spawn(move || refresh_with(true, &*f)) };
        assert_eq!(scan_started.recv_timeout(Duration::from_secs(5)).unwrap(), "yes");
        assert_eq!(now(), (4, true));
        // Meanwhile an action refreshes without waiting for the scan.
        with(|s| s.aps.clear());
        refresh_with(false, &*fake);
        assert_eq!(now(), (4, true));
        finish.send(()).unwrap();
        first.join().unwrap();
        assert_eq!(now(), (4, false));
    }

    #[test]
    fn password_is_wiped() {
        let mut p = String::from("hunter22");
        wipe(&mut p);
        assert!(p.is_empty());
    }

    #[test]
    fn garbage_of_nmcli() {
        for text in crate::garbage::texts_like(WIFI, 400) {
            parse_wifi_list(&text);
            parse_connections(&text);
        }
    }
}
