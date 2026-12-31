//! System batteries only; USB-C supplies and peripheral batteries are excluded.
use serde_json::{json, Value};
use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn field(path: &Path, name: &str) -> Option<String> {
    Some(fs::read_to_string(path.join(name)).ok()?.trim().to_owned())
}

fn number(path: &Path, name: &str) -> Option<f64> {
    let n: f64 = field(path, name)?.parse().ok()?;
    (n.is_finite() && n >= 0.0).then_some(n)
}

/// A guest without a system battery needs neither repeated sysfs scans nor
/// wakeups for unrelated kernel uevents. Probe hardware once at startup.
/// A battery with present=0 or unreadable capacity remains monitored.
pub(super) struct Monitor {
    root: PathBuf,
    enabled: bool,
    /// On AC, and when it was read.
    ac: Cell<Option<(bool, Instant)>>,
}

/// `online` asks the firmware (most of a millisecond of CPU), and a plug
/// sends an event: reading it now and then is only a safety net.
const AC_EVERY: Duration = Duration::from_secs(60);

impl Monitor {
    pub(super) fn new(root: &Path) -> Self {
        let enabled = fs::read_dir(root).is_ok_and(|entries| {
            entries.flatten().any(|entry| {
                let path = entry.path();
                field(&path, "type").as_deref() == Some("Battery")
                    && field(&path, "scope").as_deref() != Some("Device")
            })
        });
        Self {
            root: root.to_owned(),
            enabled,
            ac: Cell::new(None),
        }
    }

    pub(super) fn read(&self) -> Value {
        if self.enabled {
            let known = self.ac.get().filter(|(_, at)| at.elapsed() < AC_EVERY);
            let ac = known.unwrap_or_else(|| (on_ac(&self.root), Instant::now()));
            self.ac.set(Some(ac));
            read_with(&self.root, ac.0)
        } else {
            Value::Null
        }
    }

    /// There is a battery: its events are worth hearing.
    pub(super) fn enabled(&self) -> bool {
        self.enabled
    }

    /// A power supply changed, or nobody would tell: ask for AC again.
    pub(super) fn changed(&self) {
        self.ac.set(None);
    }
}

pub(super) fn read(root: &Path) -> Value {
    read_with(root, on_ac(root))
}

fn on_ac(root: &Path) -> bool {
    fs::read_dir(root).is_ok_and(|entries| {
        entries.flatten().map(|e| e.path()).any(|p| field(&p, "type").as_deref() == Some("Mains") && number(&p, "online") == Some(1.0))
    })
}

fn read_with(root: &Path, on_ac: bool) -> Value {
    let Ok(entries) = fs::read_dir(root) else {
        return Value::Null;
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if field(&p, "type").as_deref() != Some("Battery")
            || field(&p, "scope").as_deref() == Some("Device")
            || number(&p, "present") == Some(0.0)
        {
            continue;
        }
        let Some(percent) = number(&p, "capacity") else {
            continue;
        };
        let status = field(&p, "status").unwrap_or_else(|| "Unknown".into());
        let mut seconds = None;
        if status == "Charging" || status == "Discharging" {
            for (now, full, rate) in [
                ("energy_now", "energy_full", "power_now"),
                ("charge_now", "charge_full", "current_now"),
            ] {
                if let (Some(amount), Some(rate)) = (number(&p, now), number(&p, rate)) {
                    let remaining = if status == "Charging" {
                        number(&p, full).map(|full| (full - amount).max(0.0))
                    } else {
                        Some(amount)
                    };
                    if rate > 0.0 {
                        seconds = remaining.map(|n| (n / rate * 3600.0).round() as u64);
                        if seconds.is_some() {
                            break;
                        }
                    }
                }
            }
        }
        // What goes in or out now, and how much of the capacity it had new.
        let micro = |name: &str| number(&p, name).map(|n| n / 1e6);
        let watts = micro("power_now").or_else(|| Some(micro("current_now")? * micro("voltage_now")?)).filter(|w| *w >= 0.05);
        let health = [("energy_full", "energy_full_design"), ("charge_full", "charge_full_design")]
            .iter()
            .find_map(|(now, new)| Some(number(&p, now)? / number(&p, new).filter(|n| *n > 0.0)?));
        return json!({"name":p.file_name().unwrap_or_default().to_string_lossy(),
            "percent":percent.clamp(0.0, 100.0), "status":status, "on_ac":on_ac,
            "seconds_remaining":seconds, "watts":watts.map(|w| (w * 10.0).round() / 10.0),
            "health":health.map(|h| (h * 100.0).round().min(100.0))});
    }
    Value::Null
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "VM microbenchmark; run in release with --ignored --nocapture"]
    fn bench_vm_battery() {
        use std::hint::black_box;
        let root = std::env::temp_dir().join(format!("nosbar-vm-battery-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let at = Instant::now();
        let monitor = Monitor::new(&root);
        for _ in 0..10_000 {
            black_box(black_box(&monitor).read());
        }
        println!("VM battery 10000 samples: {:?}", at.elapsed());
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn monitor_probes_hardware_not_current_charge_or_presence() {
        let root = std::env::temp_dir().join(format!("nosbar-battery-probe-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("peripheral")).unwrap();
        fs::write(root.join("peripheral/type"), "Battery").unwrap();
        fs::write(root.join("peripheral/scope"), "Device").unwrap();
        let absent = Monitor::new(&root);
        assert!(!absent.enabled);
        fs::create_dir(root.join("BAT0")).unwrap();
        fs::write(root.join("BAT0/type"), "Battery").unwrap();
        fs::write(root.join("BAT0/present"), "0").unwrap();
        let installed = Monitor::new(&root);
        assert!(installed.enabled);
        assert_eq!(installed.read(), Value::Null);
        fs::write(root.join("BAT0/present"), "1").unwrap();
        fs::write(root.join("BAT0/capacity"), "80").unwrap();
        assert_eq!(installed.read()["percent"], 80.0);
        // No rescans in the disabled VM path, even if a device appears later.
        assert_eq!(absent.read(), Value::Null);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sysfs_batteries_and_estimates() {
        let root = std::env::temp_dir().join(format!("nosbar-battery-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        assert_eq!(read(&root), Value::Null);
        let write = |dev: &str, fields: &[(&str, &str)]| {
            let p = root.join(dev);
            fs::create_dir_all(&p).unwrap();
            for (k, v) in fields {
                fs::write(p.join(k), v).unwrap();
            }
        };
        write(
            "BAT0",
            &[("type", "Battery"), ("scope", "Device"), ("capacity", "90")],
        );
        write("ucsi-source-psy", &[("type", "USB"), ("online", "1")]);
        assert_eq!(read(&root), Value::Null);
        write(
            "BAT1",
            &[
                ("type", "Battery"),
                ("capacity", "80"),
                ("status", "Not charging"),
            ],
        );
        write("ACAD", &[("type", "Mains"), ("online", "1")]);
        let b = read(&root);
        assert_eq!(b["name"], "BAT1");
        assert_eq!(b["on_ac"], true);
        assert_eq!(b["seconds_remaining"], Value::Null);
        write(
            "BAT1",
            &[
                ("status", "Discharging"),
                ("energy_now", "15000000"),
                ("power_now", "10000000"),
            ],
        );
        assert_eq!(read(&root)["seconds_remaining"], 5400);
        write(
            "BAT1",
            &[("status", "Charging"), ("energy_full", "50000000")],
        );
        assert_eq!(read(&root)["seconds_remaining"], 12600);
        assert_eq!(read(&root)["watts"], 10.0);
        assert_eq!(read(&root)["health"], Value::Null);
        write(
            "BAT1",
            &[
                ("power_now", "0"),
                ("charge_now", "2000"),
                ("charge_full", "4000"),
                ("current_now", "1000"),
            ],
        );
        assert_eq!(read(&root)["seconds_remaining"], 7200);
        assert_eq!(read(&root)["watts"], Value::Null);
        write("BAT1", &[("charge_full_design", "5000")]);
        assert_eq!(read(&root)["health"], 80.0);
        write("BAT1", &[("current_now", "0")]);
        assert_eq!(read(&root)["seconds_remaining"], Value::Null);
        fs::remove_dir_all(root.join("BAT0")).unwrap();
        fs::rename(root.join("BAT1"), root.join("BAT0")).unwrap();
        assert_eq!(read(&root)["name"], "BAT0");
        write("BAT0", &[("present", "0")]);
        assert_eq!(read(&root), Value::Null);
        fs::remove_dir_all(root).unwrap();
    }
}
