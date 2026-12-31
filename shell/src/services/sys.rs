//! CPU / RAM / disk / uptime / network from /proc and /sys, plus the clock,
//! published together as the `sys` topic: every two seconds while something
//! that moves with it is on screen (`watch`), once a minute otherwise. A
//! charger or a new connection is told by the kernel and shows right away.

mod battery;
pub(super) mod wake;

use super::util::human_bytes;
use serde_json::json;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};
use wake::{Wake, Woke};

const INTERVAL: Duration = Duration::from_secs(2);
/// After a charger or a connection comes or goes: its other figures (time
/// left, signal) arrive a little later.
const SETTLE: Duration = Duration::from_secs(12);
/// Processor and memory for the dashboard's graph while nobody looks.
const HISTORY: Duration = Duration::from_secs(5);
/// What the graph can show (`views/notch/metrics.rs`).
const KEPT: Duration = Duration::from_secs(630);

pub fn start() {
    let _ = thread::Builder::new().name("sys".into()).spawn(sys_loop);
}

/// Who shows figures that move.
pub const PANELS: u8 = 1;
pub const NETWORK_TIP: u8 = 2;
pub const BATTERY_TIP: u8 = 4;
pub const BATTERY: u8 = 8;
pub const METRICS: u8 = 16;
/// Not on screen: the dashboard will want the last minutes.
pub const GRAPH: u8 = 128;

static WATCHERS: AtomicU8 = AtomicU8::new(0);

/// `who` came on screen or left.
pub fn watch(who: u8, on: bool) {
    let before = if on { WATCHERS.fetch_or(who, Ordering::SeqCst) } else { WATCHERS.fetch_and(!who, Ordering::SeqCst) };
    if on && before & who == 0 {
        wake::ask();
    }
}

/// Percent of processor and memory, and when.
pub type Load = (Instant, f32, f32);
static LOADS: Mutex<Vec<Load>> = Mutex::new(Vec::new());

/// The last minutes, oldest first. They stay for the next time.
pub fn loads() -> Vec<Load> {
    LOADS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn keep(cpu: f64, ram: f64) {
    let mut list = LOADS.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    let old = list.partition_point(|(at, ..)| now.duration_since(*at) > KEPT);
    list.drain(..old);
    list.push((now, cpu as f32, ram as f32));
}

/// The system battery right now (null without one), for the lockscreen.
pub fn battery_now() -> serde_json::Value {
    battery::read(Path::new("/sys/class/power_supply"))
}

// ---------------------------------------------------------------- clock

fn clock() -> serde_json::Value {
    let now = chrono::Local::now();
    json!({
        "hour": now.format("%H").to_string(),
        "minutes": now.format("%M").to_string(),
        "date": now.format("%b. %d. %A").to_string(),
        "panel": now.format("%H:%M  |  %b. %d. %A").to_string(),
    })
}

// ---------------------------------------------------------------- system

#[derive(Default, Clone, Copy)]
struct CpuSample {
    idle: u64,
    total: u64,
}

fn read_cpu() -> Option<CpuSample> {
    let stat = fs::read_to_string("/proc/stat").ok()?;
    let line = stat.lines().next()?;
    let mut vals = [0u64; 8];
    let mut count = 0;
    for (dst, word) in vals.iter_mut().zip(line.split_whitespace().skip(1)) {
        *dst = word.parse().ok()?;
        count += 1;
    }
    if count < 4 {
        return None;
    }
    // user nice system idle iowait irq softirq steal (guest is already in user)
    let idle = vals[3] + vals[4];
    let total = vals.iter().take(8).sum();
    Some(CpuSample { idle, total })
}

fn read_mem() -> (f64, u64, u64) {
    let info = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let field = |name: &str| -> u64 {
        info.lines()
            .find(|l| l.starts_with(name))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
    };
    let total = field("MemTotal:") * 1024;
    let avail = field("MemAvailable:") * 1024;
    let used = total.saturating_sub(avail);
    let pct = if total > 0 {
        used as f64 * 100.0 / total as f64
    } else {
        0.0
    };
    (pct, used, total)
}

fn read_disk(path: &str) -> (f64, u64, u64) {
    let cpath = std::ffi::CString::new(path).unwrap_or_default();
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(cpath.as_ptr(), &mut st) } != 0 {
        return (0.0, 0, 0);
    }
    let frsize = st.f_frsize as u64;
    let total = st.f_blocks as u64 * frsize;
    let used = total.saturating_sub(st.f_bfree as u64 * frsize);
    // same formula as df: used / (used + available to unprivileged users)
    let denom = used + st.f_bavail as u64 * frsize;
    let pct = if denom > 0 {
        used as f64 * 100.0 / denom as f64
    } else {
        0.0
    };
    (pct, used, total)
}

fn read_uptime() -> String {
    let secs = fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| {
            s.split_whitespace()
                .next()
                .and_then(|v| v.parse::<f64>().ok())
        })
        .unwrap_or(0.0) as u64;
    let (days, hours, mins) = (secs / 86400, secs % 86400 / 3600, secs % 3600 / 60);
    match (days, hours) {
        (0, 0) => format!("{mins} min"),
        (0, h) => format!("{h}:{mins:02}"),
        (d, h) => format!("{d}d {h}:{mins:02}"),
    }
}

/// Interface of the default route, from /proc/net/route.
pub(crate) fn default_iface() -> Option<String> {
    let routes = fs::read_to_string("/proc/net/route").ok()?;
    pick_iface(&routes, |i| Path::new(&format!("/sys/class/net/{i}/device")).exists())
}

/// A VPN's tunnel goes first when it takes all the traffic; the network is
/// still the one under it.
fn pick_iface(routes: &str, physical: impl Fn(&str) -> bool) -> Option<String> {
    let all: Vec<&str> = routes
        .lines()
        .skip(1)
        .filter_map(|l| {
            let cols: Vec<&str> = l.split_whitespace().collect();
            let flags = u32::from_str_radix(cols.get(3)?, 16).ok()?;
            (cols[1] == "00000000" && flags & 1 == 1).then_some(cols[0])
        })
        .collect();
    all.iter().find(|i| physical(i)).or(all.first()).map(|i| (*i).to_owned())
}

fn read_counter(iface: &str, name: &str) -> u64 {
    fs::read_to_string(format!("/sys/class/net/{iface}/statistics/{name}"))
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0)
}

/// Wi-Fi link quality in percent.
#[derive(Default)]
struct WifiCache {
    iface: String,
    at: Option<Instant>,
    quality: Option<f64>,
    ssid: String,
}
impl WifiCache {
    /// Name and signal of the network, from one `iw` for both.
    fn refresh(&mut self, iface: &str) {
        if self.iface == iface && self.at.is_some_and(|t| t.elapsed() < Duration::from_secs(10)) {
            return;
        }
        match crate::services::util::command("iw").args(["dev", iface, "link"]).output() {
            Ok(out) => {
                let text = String::from_utf8_lossy(&out.stdout);
                self.ssid = parse_iw_ssid(&text);
                self.quality = parse_iw_signal(&text);
            }
            // It is not installed: what NetworkManager said last.
            Err(_) => {
                let wifi = crate::bus::last("wifi").and_then(|w| serde_json::from_str(&w).ok()).unwrap_or_default();
                (self.ssid, self.quality) = in_use(&wifi);
            }
        }
        self.iface = iface.to_owned();
        self.at = Some(Instant::now());
    }

    /// Newer drivers (mt7925, ath12k...) leave /proc/net/wireless empty: then
    /// it is nl80211's, through `iw`. dBm mapped like NetworkManager:
    /// -100 dBm = 0 %, -50 dBm = 100 %.
    fn quality(&self, iface: &str) -> Option<f64> {
        proc_wireless_quality(iface).or(self.quality)
    }
}

/// Name and signal of the network in use, in the topic `wifi`.
fn in_use(wifi: &serde_json::Value) -> (String, Option<f64>) {
    let all = wifi["networks"].as_array().map(Vec::as_slice).unwrap_or_default();
    all.iter().find(|n| n["active"] == true).map_or_else(Default::default, |n| (n["ssid"].as_str().unwrap_or("").to_owned(), n["signal"].as_f64()))
}

/// `iw` writes everything but ASCII as `\xc3\xa9`.
fn parse_iw_ssid(text: &str) -> String {
    let name = text.lines().find_map(|line| line.trim().strip_prefix("SSID: ")).unwrap_or("");
    let mut out = Vec::new();
    let mut rest = name.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        let hex = rest.strip_prefix(b"\\x").and_then(|h| std::str::from_utf8(h.get(..2)?).ok());
        if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            out.push(v);
            rest = &rest[4..];
        } else {
            out.push(b);
            rest = tail;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_iw_signal(text: &str) -> Option<f64> {
    let dbm: f64 = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("signal:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    Some((2.0 * (dbm + 100.0)).clamp(0.0, 100.0))
}

fn proc_wireless_quality(iface: &str) -> Option<f64> {
    let data = fs::read_to_string("/proc/net/wireless").ok()?;
    let line = data
        .lines()
        .find(|l| l.trim_start().starts_with(&format!("{iface}:")))?;
    let q: f64 = line
        .split_whitespace()
        .nth(2)?
        .trim_end_matches('.')
        .parse()
        .ok()?;
    Some((q / 70.0 * 100.0).clamp(0.0, 100.0))
}

struct NetState {
    iface: String,
    rx: u64,
    tx: u64,
    at: Instant,
}

fn network(prev: &mut Option<NetState>, wifi: &mut WifiCache) -> serde_json::Value {
    let Some(iface) = default_iface() else {
        *prev = None;
        wifi.iface.clear();
        wifi.at = None;
        return json!({"type": "none", "iface": "", "icon": "󰤮", "style": "none",
                      "label": "Disconnected", "rx": "0B", "tx": "0B"});
    };
    let (rx, tx, now) = (
        read_counter(&iface, "rx_bytes"),
        read_counter(&iface, "tx_bytes"),
        Instant::now(),
    );
    let (rx_rate, tx_rate) = match prev {
        Some(p) if p.iface == iface => {
            let dt = now.duration_since(p.at).as_secs_f64().max(0.1);
            (
                rx.saturating_sub(p.rx) as f64 / dt,
                tx.saturating_sub(p.tx) as f64 / dt,
            )
        }
        _ => (0.0, 0.0),
    };
    *prev = Some(NetState {
        iface: iface.clone(),
        rx,
        tx,
        at: now,
    });

    let wireless = Path::new(&format!("/sys/class/net/{iface}/wireless")).exists();
    if wireless {
        wifi.refresh(&iface);
    }
    let ssid = if wireless { wifi.ssid.clone() } else { String::new() };
    let (kind, icon, style) = if wireless {
        // Nobody says how strong it is, and it works.
        let q = wifi.quality(&iface).unwrap_or(100.0);
        let icons = ["󰤮", "󰤯", "󰤟", "󰤢", "󰤥", "󰤨"];
        let idx = ((q / 20.0).ceil() as usize).min(5);
        let style = match idx {
            0..=2 => "low",
            3 | 4 => "medium",
            _ => "high",
        };
        ("wifi", icons[idx], style)
    } else {
        ("wired", "󰛳", "")
    };
    let (rx_s, tx_s) = (human_bytes(rx_rate), human_bytes(tx_rate));
    json!({
        "type": kind,
        "ssid": ssid,
        "iface": iface,
        "icon": icon,
        "style": style,
        "label": format!("{iface}  {rx_s}/s  {tx_s}/s"),
        "rx": format!("{rx_s}/s"),
        "tx": format!("{tx_s}/s"),
    })
}

/// Processor time since the last call, in percent.
fn cpu_load(prev: &mut CpuSample) -> f64 {
    let cpu = read_cpu().unwrap_or(*prev);
    let (dt, di) = (cpu.total.saturating_sub(prev.total), cpu.idle.saturating_sub(prev.idle));
    *prev = cpu;
    if dt > 0 {
        (dt - di.min(dt)) as f64 * 100.0 / dt as f64
    } else {
        0.0
    }
}

fn sys_loop() {
    let mut prev_cpu = read_cpu().unwrap_or_default();
    let mut prev_net = None;
    let mut wifi = WifiCache::default();
    let battery = battery::Monitor::new(Path::new("/sys/class/power_supply"));
    let wake = Wake::new(battery.enabled());
    let told = wake.complete(battery.enabled());
    let mut settle = Instant::now() + SETTLE;
    let mut first = true;
    loop {
        let cpu = cpu_load(&mut prev_cpu);
        let (ram, ram_used, ram_total) = read_mem();
        let (disk_pct, disk_used, disk_total) = read_disk("/");
        // The very first one has nothing to compare with.
        if WATCHERS.load(Ordering::SeqCst) & GRAPH != 0 && cpu > 0.0 {
            keep(cpu, ram);
        }
        let time = clock();
        let bat = battery.read();
        super::power::battery_sample(&bat);
        crate::bus::publish(
            "sys",
            &json!({
                "cpu": cpu.round(),
                "ram": ram.round(),
                "ram_used": human_bytes(ram_used as f64),
                "ram_total": human_bytes(ram_total as f64),
                "disk": disk_pct.round(),
                "disk_used": human_bytes(disk_used as f64),
                "disk_total": human_bytes(disk_total as f64),
                "uptime": read_uptime(),
                "clock": time,
                "network": network(&mut prev_net, &mut wifi),
                "battery": bat,
            }),
        );
        loop {
            let who = WATCHERS.load(Ordering::SeqCst);
            let live = !told || who & !GRAPH != 0 || Instant::now() < settle;
            let every = match live {
                // The rates of the last minute say little: again soon.
                true if first => Some(Duration::from_secs(1)),
                true => Some(INTERVAL),
                false if who & GRAPH != 0 => Some(HISTORY),
                false => None,
            };
            first = false;
            match wake.wait(every) {
                Woke::Time if live => {}
                Woke::Time => {
                    keep(cpu_load(&mut prev_cpu), read_mem().0);
                    // The time zone can change too.
                    if clock() == time {
                        continue;
                    }
                }
                Woke::Asked => first = !live,
                Woke::Power => {
                    battery.changed();
                    settle = Instant::now() + SETTLE;
                }
                Woke::Route => {
                    wifi.at = None;
                    settle = Instant::now() + SETTLE;
                }
                Woke::Minute => {}
            }
            break;
        }
        if !told {
            battery.changed();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{in_use, parse_iw_signal, parse_iw_ssid, pick_iface};
    use serde_json::json;

    /// Without `iw`, NetworkManager's word; without either, nothing breaks.
    #[test]
    fn a_network_nobody_measures() {
        let wifi = json!({"networks": [{"ssid": "Otra", "signal": 90, "active": false}, {"ssid": "Casa", "signal": 62, "active": true}]});
        assert_eq!(in_use(&wifi), ("Casa".to_owned(), Some(62.0)));
        assert_eq!(in_use(&json!(null)), (String::new(), None));
        assert_eq!(in_use(&json!({"networks": []})), (String::new(), None));
    }

    #[test]
    fn a_vpn_does_not_hide_the_network_under_it() {
        let routes = "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\n\
                      tun0\t00000000\t0100080A\t0003\t0\t0\t50\n\
                      wlp99s0\t00000000\t0101A8C0\t0003\t0\t0\t600\n\
                      docker0\t000011AC\t00000000\t0001\t0\t0\t0\n";
        assert_eq!(pick_iface(routes, |i| i.starts_with("wl")).as_deref(), Some("wlp99s0"));
        assert_eq!(pick_iface(routes, |_| false).as_deref(), Some("tun0"));
        assert_eq!(pick_iface("Iface\n", |_| true), None);
    }

    #[test]
    fn parses_ssid_with_spaces() {
        assert_eq!(parse_iw_ssid("Connected to aa:bb\n\tSSID: Casa principal\n"), "Casa principal");
        assert_eq!(parse_iw_ssid("Not connected.\n"), "");
        assert_eq!(parse_iw_ssid("\tSSID: Caf\\xc3\\xa9 \\xc3\\x91and\\xc3\\xba\\x5c\n"), "Café Ñandú\\");
    }

    #[test]
    fn iw_signal_maps_to_percent() {
        let out = "Connected to aa:bb (on wlp99s0)\n\tSSID: Home\n\tsignal: -58 dBm\n";
        assert_eq!(parse_iw_signal(out), Some(84.0));
        assert_eq!(parse_iw_signal("\tsignal: -30 dBm\n"), Some(100.0));
        assert_eq!(parse_iw_signal("Not connected.\n"), None);
    }
}
