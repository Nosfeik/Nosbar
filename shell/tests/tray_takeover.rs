//! Another tray (GNOME's AppIndicator extension) has the watcher when we
//! start and leaves later: the icons of the programs that were already
//! running must be ours then. On a private bus.
#[path = "../examples/tray_support/mod.rs"]
mod fake;
use nosbar::{bus, services::tray};
use std::io::BufRead;
use std::time::{Duration, Instant};

fn wait(what: &str, mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !predicate() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}
fn items() -> usize {
    let v: serde_json::Value = bus::last("tray").and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    v["items"].as_array().map_or(0, Vec::len)
}
struct Bus(std::process::Child, std::path::PathBuf);
impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

#[test]
fn takes_over_from_another_tray() {
    let cache = std::env::temp_dir().join(format!("nosbar-tray-takeover-{}", std::process::id()));
    std::fs::create_dir_all(&cache).unwrap();
    let mut child = std::process::Command::new("dbus-daemon")
        .env("XDG_RUNTIME_DIR", &cache)
        .args(["--session", "--nofork", "--print-address=1"])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("dbus-daemon required for tray integration test");
    let mut address = String::new();
    std::io::BufReader::new(child.stdout.take().unwrap()).read_line(&mut address).unwrap();
    std::env::set_var("DBUS_SESSION_BUS_ADDRESS", address.trim());
    std::env::set_var("XDG_CACHE_HOME", &cache);
    let _bus = Bus(child, cache);

    let other = zbus::blocking::Connection::session().unwrap();
    other.request_name("org.kde.StatusNotifierWatcher").unwrap();
    // It registered with the other one and will not do it again.
    let (app, ..) = fake::connect().unwrap();
    app.request_name("org.kde.StatusNotifierItem-1-1").unwrap();

    tray::start();
    wait("the tray", || bus::last("tray").is_some());
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(items(), 0);

    drop(other);
    wait("its item", || items() == 1);
    // Ours from now on.
    let (late, ..) = fake::connect().unwrap();
    fake::register(&late).unwrap();
    wait("a new one", || items() == 2);
    drop(app);
    wait("one left", || items() == 1);
}
