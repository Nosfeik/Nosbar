//! Energy (Ajustes → Energía): power-profiles-daemon on the system bus (the
//! same calls `powerprofilesctl` makes), the automatic profile on AC or
//! battery and the low battery warning. ASUS profiles and the charge limit
//! stay in `rog.rs` (asusd); with asusd the automatic switch is asusd's own
//! (`ChangePlatformProfileOnAc/OnBattery`), so this one only runs without it.
//!
//! Topic `power`: `{available:false}` or
//! `{available:true, profile, profiles:[string], degraded:string}`.
//! Reads follow PropertiesChanged (no polling); writes run on IPC threads.

use crate::i18n::{tr, with};
use serde_json::{json, Value};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;
use zbus::blocking::{Connection, MessageIterator, Proxy};
use zbus::proxy::CacheProperties;

/// (bus name, object path, interface): new name first, then the old one.
const DAEMONS: &[(&str, &str, &str)] = &[
    ("org.freedesktop.UPower.PowerProfiles", "/org/freedesktop/UPower/PowerProfiles", "org.freedesktop.UPower.PowerProfiles"),
    ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles", "net.hadess.PowerProfiles"),
];

/// Profiles power-profiles-daemon knows, in the order the UI shows them.
pub const PROFILES: &[&str] = &["power-saver", "balanced", "performance"];

pub fn profile_label(id: &str) -> &'static str {
    match id {
        "power-saver" => tr("Ahorro", "Power saver"),
        "balanced" => tr("Equilibrado", "Balanced"),
        "performance" => tr("Rendimiento", "Performance"),
        _ => "?",
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// Switch power-profiles-daemon's profile when AC comes and goes.
    /// The UI turns it off when asusd does the switching.
    pub auto: bool,
    pub profile_ac: String,
    pub profile_battery: String,
    /// Warn at or below this percent while discharging; 0 = never.
    pub low_battery: u8,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            auto: false,
            profile_ac: "balanced".into(),
            profile_battery: "power-saver".into(),
            low_battery: 0,
        }
    }
}

/// One warning per discharge; re-armed by charging or 3 % above the threshold
/// (so 20 % ↔ 21 % doesn't nag).
#[derive(Debug, Default)]
pub struct LowBattery {
    warned: bool,
}

impl LowBattery {
    pub fn step(&mut self, percent: f64, discharging: bool, threshold: u8) -> bool {
        if threshold == 0 || !discharging || percent > f64::from(threshold) + 3.0 {
            self.warned = false;
            return false;
        }
        if self.warned || percent > f64::from(threshold) {
            return false;
        }
        self.warned = true;
        true
    }
}

/// The profile for an AC state, if auto is on and it's a known profile.
pub fn auto_target(cfg: &Config, on_ac: bool) -> Option<&str> {
    if !cfg.auto {
        return None;
    }
    let p = if on_ac { &cfg.profile_ac } else { &cfg.profile_battery };
    PROFILES.contains(&p.as_str()).then_some(p.as_str())
}

struct Watch {
    cfg: Config,
    low: LowBattery,
    /// Last AC state seen (None before the first battery sample).
    on_ac: Option<bool>,
}

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

fn with_watch<R>(f: impl FnOnce(&mut Watch) -> R) -> R {
    let mut g = WATCH.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(|| Watch { cfg: Config::default(), low: LowBattery::default(), on_ac: None }))
}

/// Settings changed (UI thread). Turning auto on applies it right away.
pub fn configure(cfg: Config) {
    let target = with_watch(|w| {
        let turned_on = cfg.auto && (!w.cfg.auto || w.cfg.profile_ac != cfg.profile_ac || w.cfg.profile_battery != cfg.profile_battery);
        w.cfg = cfg;
        w.on_ac
            .filter(|_| turned_on)
            .and_then(|ac| auto_target(&w.cfg, ac).map(str::to_owned))
    });
    if let Some(p) = target {
        set_later(p);
    }
}

/// Each `sys` sample (sys thread): `battery` is the topic's battery value.
pub fn battery_sample(battery: &Value) {
    let Some(percent) = battery["percent"].as_f64() else { return };
    let on_ac = battery["on_ac"].as_bool().unwrap_or(false);
    let discharging = battery["status"] == "Discharging" && !on_ac;
    let (warn, target) = with_watch(|w| {
        let threshold = w.cfg.low_battery;
        let warn = w.low.step(percent, discharging, threshold);
        let changed = w.on_ac != Some(on_ac);
        w.on_ac = Some(on_ac);
        let target = changed.then(|| auto_target(&w.cfg, on_ac).map(str::to_owned)).flatten();
        (warn, target)
    });
    if warn {
        let body = with(tr("Queda {} %. Conecta el cargador.", "{}% left. Plug in the charger."), &percent.round());
        super::notifications::post_urgent(tr("Batería", "Battery"), tr("Batería baja", "Low battery"), &body, Some("battery-caution"));
    }
    if let Some(p) = target {
        set_later(p);
    }
}

/// Set a profile off the calling thread (sys or UI thread). Game mode has
/// its own until it ends.
fn set_later(profile: String) {
    if super::game::on() {
        return;
    }
    let _ = thread::Builder::new().name("power-set".into()).spawn(move || {
        if let Err(e) = set_profile(&profile) {
            eprintln!("nosbar: power: {e}");
        }
    });
}

fn proxy<'a>(c: &'a Connection, d: (&'a str, &'a str, &'a str)) -> zbus::Result<Proxy<'a>> {
    zbus::blocking::proxy::Builder::new(c)
        .destination(d.0)?
        .path(d.1)?
        .interface(d.2)?
        .cache_properties(CacheProperties::No)
        .build()
}

/// The first daemon name that answers, with its proxy.
fn daemon(c: &Connection) -> Option<(Proxy<'_>, usize)> {
    DAEMONS.iter().enumerate().find_map(|(i, d)| {
        let p = proxy(c, *d).ok()?;
        p.get_property::<String>("ActiveProfile").ok()?;
        Some((p, i))
    })
}

fn names(profiles: Vec<std::collections::HashMap<String, zbus::zvariant::OwnedValue>>) -> Vec<String> {
    profiles
        .iter()
        .filter_map(|m| m.get("Profile").and_then(|v| String::try_from(v.try_clone().ok()?).ok()))
        .collect()
}

fn snapshot(c: &Connection) -> Value {
    let Some((p, _)) = daemon(c) else { return json!({"available": false}) };
    let profile: String = p.get_property("ActiveProfile").unwrap_or_default();
    let profiles = p
        .get_property::<Vec<std::collections::HashMap<String, zbus::zvariant::OwnedValue>>>("Profiles")
        .map(names)
        .unwrap_or_default();
    let degraded: String = p.get_property("PerformanceDegraded").unwrap_or_default();
    json!({"available": true, "profile": profile, "profiles": sorted(profiles), "degraded": degraded})
}

/// Known profiles in UI order, unknown ones after them.
pub fn sorted(mut list: Vec<String>) -> Vec<String> {
    list.sort_by_key(|p| PROFILES.iter().position(|k| k == p).unwrap_or(PROFILES.len()));
    list.dedup();
    list
}

pub fn set_profile(profile: &str) -> Result<(), String> {
    let c = Connection::system().map_err(|e| e.to_string())?;
    let (p, _) = daemon(&c).ok_or_else(|| tr("power-profiles-daemon no está disponible", "power-profiles-daemon isn't available"))?;
    let available = p
        .get_property::<Vec<std::collections::HashMap<String, zbus::zvariant::OwnedValue>>>("Profiles")
        .map(names)
        .unwrap_or_default();
    if !available.iter().any(|a| a == profile) {
        return Err(format!("power: unknown profile {profile}"));
    }
    if p.get_property::<String>("ActiveProfile").ok().as_deref() == Some(profile) {
        return Ok(());
    }
    if super::guard::system_bus_allowed(&format!("dbus power-profiles-daemon ActiveProfile={profile}")) {
        super::rog::asked();
        p.set_property("ActiveProfile", profile).map_err(|e| e.to_string())?;
    }
    crate::bus::publish("power", &snapshot(&c));
    Ok(())
}

fn listen() -> zbus::Result<()> {
    let c = Connection::system()?;
    let messages = MessageIterator::from(&c);
    let dbus = zbus::blocking::fdo::DBusProxy::new(&c)?;
    for (name, path, _) in DAEMONS {
        dbus.add_match_rule(
            zbus::MatchRule::builder()
                .msg_type(zbus::MessageType::Signal)
                .sender(*name)?
                .interface("org.freedesktop.DBus.Properties")?
                .member("PropertiesChanged")?
                .path(*path)?
                .build(),
        )?;
        dbus.add_match_rule(
            zbus::MatchRule::builder()
                .msg_type(zbus::MessageType::Signal)
                .sender("org.freedesktop.DBus")?
                .interface("org.freedesktop.DBus")?
                .member("NameOwnerChanged")?
                .add_arg(*name)?
                .build(),
        )?;
    }
    crate::bus::publish("power", &snapshot(&c));
    for msg in messages {
        let Ok(msg) = msg else { continue };
        let h = msg.header();
        let relevant = h.member().is_some_and(|m| m.as_str() == "PropertiesChanged" || m.as_str() == "NameOwnerChanged");
        if relevant {
            crate::bus::publish("power", &snapshot(&c));
        }
    }
    Ok(())
}

pub fn start() {
    let _ = thread::Builder::new().name("power".into()).spawn(|| {
        let mut said = String::new();
        loop {
            if let Err(e) = listen() {
                // Without a system bus it is the same every time.
                if said != e.to_string() {
                    said = e.to_string();
                    eprintln!("nosbar: power: {e}");
                }
                crate::bus::publish("power", &json!({"available": false}));
            }
            thread::sleep(Duration::from_secs(30));
        }
    });
}

/// `nosbar power profile NAME`, `power lock|suspend|…` (`leave.rs`).
pub fn command(args: &[&str]) -> Result<(), String> {
    match args {
        ["profile", name] => set_profile(name),
        [what] => super::leave::command(what),
        _ => Err("power: expected profile power-saver|balanced|performance or lock|suspend|hibernate|logout|reboot|poweroff".into()),
    }
}

/// power-profiles-daemon's profile now, if there is one.
pub(super) fn profile() -> Option<String> {
    let c = Connection::system().ok()?;
    let (p, _) = daemon(&c)?;
    p.get_property("ActiveProfile").ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_battery_warns_once_per_discharge() {
        let mut l = LowBattery::default();
        assert!(!l.step(50.0, true, 20));
        assert!(l.step(20.0, true, 20));
        assert!(!l.step(19.0, true, 20));
        assert!(!l.step(21.0, true, 20));
        assert!(!l.step(20.0, true, 20)); // still the same discharge
        assert!(!l.step(24.0, true, 20)); // re-armed above 23
        assert!(l.step(18.0, true, 20));
        assert!(!l.step(18.0, false, 20)); // charging re-arms
        assert!(l.step(17.0, true, 20));
        assert!(!l.step(5.0, true, 0)); // off
    }

    #[test]
    fn auto_profile_targets() {
        let mut c = Config::default();
        assert_eq!(auto_target(&c, true), None);
        c.auto = true;
        assert_eq!(auto_target(&c, true), Some("balanced"));
        assert_eq!(auto_target(&c, false), Some("power-saver"));
        c.profile_ac = "turbo".into();
        assert_eq!(auto_target(&c, true), None);
    }

    #[test]
    fn profiles_sort_in_ui_order() {
        let v = sorted(vec!["performance".into(), "custom".into(), "power-saver".into(), "balanced".into()]);
        assert_eq!(v, ["power-saver", "balanced", "performance", "custom"]);
        assert_eq!(profile_label("power-saver"), "Power saver");
        crate::i18n::install(false);
        assert_eq!(profile_label("balanced"), "Equilibrado");
    }
}
