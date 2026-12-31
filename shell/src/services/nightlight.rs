//! Ajustes → Pantalla → Luz nocturna: warmer colors through RandR gamma
//! ramps, from Rust (no redshift). Off, on, or on a daily schedule.
//!
//! The original ramps of every CRTC are kept before the first tint and put
//! back when the light turns off and when the bar exits (SIGTERM hook). They
//! are also written to `$XDG_RUNTIME_DIR/nosbar-gamma` while tinted, so
//! a crash doesn't leave the screen orange: the next start restores from it
//! instead of taking the tinted ramps as the originals.

pub mod gnome;
mod wayland;

use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Off,
    On,
    Schedule,
    /// Sunset to sunrise: GNOME knows where we are, elsewhere the city of
    /// the weather (`by_sun`).
    Auto,
}

impl Mode {
    pub fn parse(s: &str) -> Self {
        match s {
            "on" => Self::On,
            "schedule" => Self::Schedule,
            "auto" if crate::services::gnome::offers("luz.poner") => Self::Auto,
            _ => Self::Off,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::On => "on",
            Self::Schedule => "schedule",
            Self::Auto => "auto",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    pub mode: Mode,
    /// Kelvin, 6500 = neutral.
    pub temp: u32,
    /// Minutes after midnight.
    pub start: u32,
    pub end: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self { mode: Mode::Off, temp: 4000, start: 20 * 60, end: 7 * 60 }
    }
}

/// Is the light on at `now` (minutes after midnight)?
pub fn active(c: &Config, now: u32) -> bool {
    match c.mode {
        Mode::Off | Mode::Auto => false,
        Mode::On => true,
        Mode::Schedule => {
            let (s, e) = (c.start % 1440, c.end % 1440);
            if s == e {
                false
            } else if s < e {
                (s..e).contains(&now)
            } else {
                now >= s || now < e
            }
        }
    }
}

/// "With the sun" as the schedule it is today. The rest as they are.
fn today(c: &Config) -> Config {
    if c.mode != Mode::Auto {
        return *c;
    }
    use chrono::{Datelike, Offset};
    let w: serde_json::Value = crate::bus::last("weather").and_then(|w| serde_json::from_str(&w).ok()).unwrap_or_default();
    // The built-in city before the weather loads, as the automatic theme.
    let place = w["lat"].as_f64().zip(w["lon"].as_f64()).unwrap_or_else(|| {
        let p = super::weather::Place::builtin();
        (p.lat, p.lon)
    });
    let now = chrono::Local::now();
    by_sun(c, place, now.ordinal(), i64::from(now.offset().fix().local_minus_utc() / 60))
}

/// From sunset to sunrise at `place`; the hours of the schedule where the
/// sun doesn't set or doesn't rise that day.
fn by_sun(c: &Config, (lat, lon): (f64, f64), day: u32, offset_min: i64) -> Config {
    let (start, end) = crate::settings::sun_times(lat, lon, day, offset_min).map_or((c.start, c.end), |(rise, set)| (set as u32, rise as u32));
    Config { mode: Mode::Schedule, start, end, ..*c }
}

/// Minutes until the schedule may flip (for sleeping), at least 1.
pub fn minutes_to_next_edge(c: &Config, now: u32) -> u32 {
    let until = |t: u32| (t % 1440 + 1440 - now) % 1440;
    let d = [until(c.start), until(c.end)].into_iter().filter(|d| *d > 0).min();
    d.unwrap_or(1440).max(1)
}

/// RGB multipliers for a color temperature, normalized so 6500 K is white
/// (Tanner Helland's blackbody fit).
pub fn whitepoint(kelvin: u32) -> [f64; 3] {
    fn raw(k: f64) -> [f64; 3] {
        let t = k / 100.0;
        let r = if t <= 66.0 { 255.0 } else { 329.698727446 * (t - 60.0).powf(-0.1332047592) };
        let g = if t <= 66.0 {
            99.4708025861 * t.ln() - 161.1195681661
        } else {
            288.1221695283 * (t - 60.0).powf(-0.0755148492)
        };
        let b = if t >= 66.0 {
            255.0
        } else if t <= 19.0 {
            0.0
        } else {
            138.5177312231 * (t - 10.0).ln() - 305.0447927307
        };
        [r, g, b].map(|v| v.clamp(0.0, 255.0))
    }
    let k = f64::from(kelvin.clamp(1000, 6500));
    let (v, w) = (raw(k), raw(6500.0));
    [0, 1, 2].map(|i| if w[i] > 0.0 { (v[i] / w[i]).clamp(0.0, 1.0) } else { 1.0 })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ramp {
    pub red: Vec<u16>,
    pub green: Vec<u16>,
    pub blue: Vec<u16>,
}

impl Ramp {
    pub fn tinted(&self, k: [f64; 3]) -> Ramp {
        let f = |v: &Vec<u16>, m: f64| v.iter().map(|x| (f64::from(*x) * m).round() as u16).collect();
        Ramp { red: f(&self.red, k[0]), green: f(&self.green, k[1]), blue: f(&self.blue, k[2]) }
    }
}

/// `crtc size\nr r r...\ng...\nb...\n` per CRTC.
pub fn encode(saved: &HashMap<u32, Ramp>) -> String {
    let mut out = String::new();
    let mut keys: Vec<_> = saved.keys().collect();
    keys.sort();
    let join = |v: &[u16]| v.iter().map(u16::to_string).collect::<Vec<_>>().join(" ");
    for k in keys {
        let r = &saved[k];
        out.push_str(&format!("{k} {}\n{}\n{}\n{}\n", r.red.len(), join(&r.red), join(&r.green), join(&r.blue)));
    }
    out
}

pub fn decode(text: &str) -> HashMap<u32, Ramp> {
    let mut out = HashMap::new();
    let mut lines = text.lines();
    while let Some(head) = lines.next() {
        let mut h = head.split_whitespace();
        let (Some(Ok(crtc)), Some(Ok(size))) = (h.next().map(str::parse::<u32>), h.next().map(str::parse::<usize>)) else {
            break;
        };
        let mut chan = || -> Option<Vec<u16>> {
            let v: Vec<u16> = lines.next()?.split_whitespace().map(|s| s.parse().ok()).collect::<Option<_>>()?;
            (v.len() == size).then_some(v)
        };
        let (Some(red), Some(green), Some(blue)) = (chan(), chan(), chan()) else {
            break;
        };
        out.insert(crtc, Ramp { red, green, blue });
    }
    out
}

fn marker() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("nosbar-gamma")
}

// ---------------------------------------------------------------- service

enum Cmd {
    Config(Config),
    OutputsChanged,
    Restore(Sender<()>),
}

static TX: OnceLock<Mutex<Sender<Cmd>>> = OnceLock::new();

/// False once it's known that no output takes gamma ramps (a Wayland
/// compositor answering `failed`, X without RandR gamma): the panel and
/// Ajustes then show the night light disabled.
static AVAILABLE: AtomicBool = AtomicBool::new(true);

fn publish(active: bool) {
    crate::bus::publish("nightlight", &json!({"active": active, "available": AVAILABLE.load(Ordering::Relaxed)}));
}

/// Record whether gamma works; true when that changed (log it once).
fn set_available(available: bool) -> bool {
    let changed = AVAILABLE.swap(available, Ordering::Relaxed) != available;
    if changed && !available {
        eprintln!("nosbar: nightlight: no output takes gamma ramps");
    }
    changed
}

fn send(c: Cmd) {
    if let Some(tx) = TX.get() {
        let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(c);
        wayland::WAKE.signal();
    }
}

pub fn configure(c: Config) {
    if crate::session::is_gnome() {
        return gnome::configure(c);
    }
    send(Cmd::Config(c));
}

pub fn outputs_changed() {
    send(Cmd::OutputsChanged);
}

/// Exit hook: put the original ramps back (waits up to 1 s).
pub fn restore_now() {
    if TX.get().is_none() {
        return;
    }
    let (tx, rx) = channel();
    send(Cmd::Restore(tx));
    let _ = rx.recv_timeout(Duration::from_secs(1));
}

struct Gamma {
    conn: x11rb::rust_connection::RustConnection,
    root: u32,
    /// Originals of the CRTCs we tinted.
    saved: HashMap<u32, Ramp>,
    tinted: bool,
}

impl Gamma {
    fn connect() -> Option<Gamma> {
        let (conn, screen) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots[screen].root;
        conn.randr_query_version(1, 3).ok()?.reply().ok()?;
        let saved = std::fs::read_to_string(marker()).map(|t| decode(&t)).unwrap_or_default();
        Some(Gamma { conn, root, saved, tinted: false })
    }

    /// Some CRTC takes gamma ramps.
    fn works(&self) -> bool {
        self.crtcs().into_iter().any(|c| self.get(c).is_some())
    }

    fn crtcs(&self) -> Vec<u32> {
        self.conn
            .randr_get_screen_resources_current(self.root)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.crtcs)
            .unwrap_or_default()
    }

    fn get(&self, crtc: u32) -> Option<Ramp> {
        let g = self.conn.randr_get_crtc_gamma(crtc).ok()?.reply().ok()?;
        (!g.red.is_empty()).then_some(Ramp { red: g.red, green: g.green, blue: g.blue })
    }

    fn set(&self, crtc: u32, r: &Ramp) {
        let _ = self.conn.randr_set_crtc_gamma(crtc, &r.red, &r.green, &r.blue);
    }

    fn tint(&mut self, kelvin: u32) {
        let k = whitepoint(kelvin);
        let mut todo = Vec::new();
        for crtc in self.crtcs() {
            let orig = match self.saved.get(&crtc) {
                Some(o) if self.get(crtc).is_some_and(|cur| cur.red.len() == o.red.len()) => o.clone(),
                _ => {
                    let Some(cur) = self.get(crtc) else { continue };
                    self.saved.insert(crtc, cur.clone());
                    cur
                }
            };
            todo.push((crtc, orig.tinted(k)));
        }
        // Marker first: a SIGKILL right after tinting still finds the originals.
        if let Err(e) = crate::settings::write_atomic(&marker(), encode(&self.saved)) {
            eprintln!("nosbar: nightlight: {e}");
        }
        for (crtc, r) in &todo {
            self.set(*crtc, r);
        }
        let _ = self.conn.flush();
        self.tinted = true;
    }

    fn restore(&mut self) {
        if self.saved.is_empty() && !self.tinted {
            return;
        }
        for (crtc, r) in &self.saved {
            if self.get(*crtc).is_some_and(|cur| cur.red.len() == r.red.len()) {
                self.set(*crtc, r);
            }
        }
        let _ = self.conn.flush();
        // Round trip so the requests are done before we exit.
        let _ = x11rb::protocol::xproto::ConnectionExt::get_input_focus(&self.conn).map(|c| c.reply());
        self.saved.clear();
        self.tinted = false;
        let _ = std::fs::remove_file(marker());
    }
}

fn now_minutes() -> u32 {
    use chrono::Timelike;
    let t = chrono::Local::now();
    t.hour() * 60 + t.minute()
}

pub fn start() {
    if crate::session::is_gnome() {
        return gnome::start();
    }
    let (tx, rx) = channel::<Cmd>();
    if TX.set(Mutex::new(tx)).is_err() {
        return;
    }
    if crate::session::is_wayland() {
        if let Err(e) = wayland::WAKE.init() {
            return eprintln!("nosbar: nightlight: {e}");
        }
        thread::spawn(move || wayland::run(rx));
        return;
    }
    thread::spawn(move || {
        let mut gamma: Option<Gamma> = None;
        let mut cfg = Config::default();
        let mut on = false;
        set_available(Gamma::connect().is_some_and(|g| g.works()));
        publish(false);
        // A leftover marker means a crash while tinted: undo it right away.
        if marker().exists() {
            gamma = Gamma::connect();
            if let Some(g) = &mut gamma {
                g.tinted = true;
                g.restore();
            }
        }
        loop {
            let hours = today(&cfg);
            let want = active(&hours, now_minutes());
            if want != on || (want && gamma.as_ref().is_some_and(|g| !g.tinted)) {
                if gamma.is_none() {
                    gamma = Gamma::connect();
                }
                if let Some(g) = &mut gamma {
                    if want {
                        g.tint(cfg.temp);
                    } else {
                        g.restore();
                    }
                }
                on = want;
                publish(on);
            }
            let wait = match hours.mode {
                Mode::Schedule => {
                    // Re-check at the edge, and every 10 min in case of suspend.
                    let m = minutes_to_next_edge(&hours, now_minutes()).min(10);
                    Duration::from_secs(u64::from(m) * 60 - u64::from(chrono_secs()))
                }
                _ => Duration::from_secs(24 * 3600),
            };
            match rx.recv_timeout(wait.max(Duration::from_secs(1))) {
                Ok(Cmd::Config(c)) => {
                    let temp_changed = c.temp != cfg.temp;
                    cfg = c;
                    if on && temp_changed {
                        if let Some(g) = &mut gamma {
                            g.tint(cfg.temp);
                        }
                    }
                }
                Ok(Cmd::OutputsChanged) => {
                    // A monitor that takes gamma may have come (or the only
                    // one gone): Ajustes follows, tint on or off.
                    if gamma.is_none() {
                        gamma = Gamma::connect();
                    }
                    if set_available(gamma.as_ref().is_some_and(Gamma::works)) {
                        publish(on);
                    }
                    if on {
                        if let Some(g) = &mut gamma {
                            g.tint(cfg.temp);
                        }
                    }
                }
                Ok(Cmd::Restore(done)) => {
                    if let Some(g) = &mut gamma {
                        g.restore();
                    }
                    let _ = done.send(());
                    return;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    });
}

fn chrono_secs() -> u32 {
    use chrono::Timelike;
    chrono::Local::now().second().min(59)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_wraps_midnight() {
        let c = Config { mode: Mode::Schedule, temp: 4000, start: 20 * 60, end: 7 * 60 };
        assert!(active(&c, 20 * 60));
        assert!(active(&c, 23 * 60 + 59));
        assert!(active(&c, 0));
        assert!(active(&c, 6 * 60 + 59));
        assert!(!active(&c, 7 * 60));
        assert!(!active(&c, 12 * 60));
        let day = Config { start: 9 * 60, end: 17 * 60, ..c };
        assert!(active(&day, 9 * 60) && !active(&day, 17 * 60) && !active(&day, 8 * 60));
        assert!(!active(&Config { start: 60, end: 60, ..c }, 60));
        assert!(active(&Config { mode: Mode::On, ..c }, 12 * 60));
        assert!(!active(&Config { mode: Mode::Off, ..c }, 21 * 60));
        assert_eq!(minutes_to_next_edge(&c, 19 * 60 + 30), 30);
        assert_eq!(minutes_to_next_edge(&c, 20 * 60), 11 * 60);
        assert_eq!(minutes_to_next_edge(&c, 23 * 60), 8 * 60);
    }

    #[test]
    fn with_the_sun_is_from_sunset_to_sunrise() {
        let c = Config { mode: Mode::Auto, ..Config::default() };
        // Mexico City on December 26 (UTC-6): 7:07 to 18:06.
        let t = by_sun(&c, (19.43, -99.13), 360, -360);
        assert_eq!((t.mode, t.temp), (Mode::Schedule, c.temp));
        assert!((18 * 60..18 * 60 + 12).contains(&t.start) && (7 * 60..7 * 60 + 12).contains(&t.end), "{t:?}");
        assert!(active(&t, 19 * 60) && active(&t, 6 * 60) && !active(&t, 12 * 60) && !active(&t, 17 * 60 + 45));
        // The sun doesn't rise in Tromsø that day: the hours there are.
        assert_eq!(by_sun(&c, (69.65, 18.96), 360, 60), Config { mode: Mode::Schedule, ..c });
        let on = Config { mode: Mode::On, ..c };
        assert_eq!(today(&on), on);
    }

    #[test]
    fn whitepoint_is_neutral_at_6500_and_warm_below() {
        let w = whitepoint(6500);
        assert!(w.iter().all(|v| (v - 1.0).abs() < 1e-9));
        let k = whitepoint(4000);
        assert!((k[0] - 1.0).abs() < 1e-9);
        assert!(k[1] < 1.0 && k[2] < k[1] && k[2] > 0.3, "{k:?}");
        let k = whitepoint(2500);
        assert!(k[2] < whitepoint(4000)[2]);
        assert_eq!(whitepoint(9000), whitepoint(6500));
    }

    #[test]
    fn ramps_tint_and_survive_the_marker_file() {
        let lin: Vec<u16> = (0..4).map(|i| (i * 21845) as u16).collect();
        let r = Ramp { red: lin.clone(), green: lin.clone(), blue: lin };
        let t = r.tinted([1.0, 0.5, 0.0]);
        assert_eq!(t.red, r.red);
        assert_eq!(t.green, vec![0, 10923, 21845, 32768]);
        assert_eq!(t.blue, vec![0; 4]);
        let mut saved = HashMap::new();
        saved.insert(63, r.clone());
        saved.insert(64, t.clone());
        let back = decode(&encode(&saved));
        assert_eq!(back, saved);
        assert!(decode("63 4\n1 2 3\n").is_empty());
        assert!(decode("garbage").is_empty());
    }
}
