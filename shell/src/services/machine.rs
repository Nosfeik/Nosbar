//! What this machine has, in one place: a desktop PC has no battery and maybe
//! no radios, most laptops have no asusd, and nobody has every program. A
//! view asks here before it offers something (`has`, `lacks`), so a page, a
//! row or a button is there only while its thing is.
//!
//! Who already watches a thing tells of it with its own topic (`told`): asusd
//! `rog`, the battery `sys`, the radios `wifi` and `bluetooth`… What nobody
//! watches is looked at here and goes in the topic `machine`:
//!
//! `{cameras: number, radios: {wifi: bool, bluetooth: bool},
//!   programs: {[name]: bool}}` (`radios`: the kernel has one, whether or not
//! NetworkManager and BlueZ are there to use it; `programs`: `PROGRAMS`).
//!
//! One thread, asleep until a device or a program comes or goes: nothing is
//! read on a clock and no device is opened.

use std::cell::Cell;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};

pub const TOPIC: &str = "machine";

/// Something a machine may not have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thing {
    /// asusd answers.
    Asus,
    /// It takes a limit for the charge.
    ChargeLimit,
    Battery,
    /// A screen whose brightness can be set.
    Backlight,
    /// NetworkManager has a Wi-Fi card.
    Wifi,
    /// The kernel has one, whoever drives it.
    WifiRadio,
    /// NetworkManager is running.
    Networks,
    /// BlueZ has an adapter, on or not.
    Bluetooth,
    BluetoothRadio,
    /// Somewhere to sound, and something that hears.
    Speaker,
    Microphone,
    Camera,
    Touchpad,
    /// More than one monitor, each showing its own.
    Monitors,
    /// power-profiles-daemon.
    Profiles,
    /// A package manager that says what is new.
    Packages,
    // The programs, as in `PROGRAMS`.
    Recorder,
    Ffmpeg,
    Reader,
    Pactl,
    Curl,
    Nvidia,
}

use Thing::*;

/// What is only there if its package is, and its name for whoever installs it.
pub const PROGRAMS: [(Thing, &str); 6] = [
    (Recorder, crate::services::screenshot::record::PROGRAM),
    (Ffmpeg, "ffmpeg"),
    (Reader, crate::services::screenshot::reader::OCR),
    (Pactl, "pactl"),
    (Curl, "curl"),
    (Nvidia, "nvidia-smi"),
];

/// What is known of each thing: a bit for having been told, and its answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Known {
    told: u32,
    there: u32,
}

impl Known {
    fn set(&mut self, t: Thing, there: bool) {
        let bit = 1 << t as u32;
        self.told |= bit;
        self.there = if there { self.there | bit } else { self.there & !bit };
    }
    fn get(self, t: Thing) -> Option<bool> {
        let bit = 1 << t as u32;
        (self.told & bit != 0).then_some(self.there & bit != 0)
    }
}

/// What a topic says of the machine.
fn told(topic: &str, v: &Value) -> Vec<(Thing, bool)> {
    match topic {
        "rog" => vec![(Asus, v["available"] == true), (ChargeLimit, v["charge_limit"].is_i64())],
        "sys" => vec![(Battery, v["battery"].is_object())],
        "brightness" => vec![(Backlight, v["level"].is_number())],
        "wifi" => {
            let own = (Wifi, v["available"] == true);
            // Its field came later: without it the card says it.
            vec![own, (Networks, v["manager"].as_bool().unwrap_or(own.1))]
        }
        // Blocked by GNOME's switch, some adapters leave the bus.
        "bluetooth" => vec![(Bluetooth, v["available"] == true || v["blocked"] == true)],
        "volume" => vec![(Speaker, v["output"].is_object()), (Microphone, v["mute"]["level"].is_number())],
        "input" => vec![(Touchpad, v["touchpad"].is_object())],
        "outputs" => {
            let own = |o: &&Value| o["enabled"] == true && o["mirrored"] != true;
            vec![(Monitors, v["outputs"].as_array().is_some_and(|all| all.iter().filter(own).count() > 1))]
        }
        "power" => vec![(Profiles, v["available"] == true)],
        "updates" => vec![(Packages, v.is_object())],
        TOPIC => {
            let mut all = vec![
                (Camera, v["cameras"].as_u64().is_some_and(|n| n > 0)),
                (WifiRadio, v["radios"]["wifi"] == true),
                (BluetoothRadio, v["radios"]["bluetooth"] == true),
            ];
            all.extend(PROGRAMS.iter().filter_map(|(t, name)| Some((*t, v["programs"][name].as_bool()?))));
            all
        }
        _ => Vec::new(),
    }
}

thread_local! {
    /// The UI thread's: views ask it many times for each picture.
    static KNOWN: Cell<Known> = const { Cell::new(Known { told: 0, there: 0 }) };
}

/// A topic came to the UI thread. True: the machine has something more, or
/// less, than before.
pub fn heard(topic: &str, v: &Value) -> bool {
    let before = KNOWN.get();
    let mut now = before;
    told(topic, v).into_iter().for_each(|(t, there)| now.set(t, there));
    KNOWN.set(now);
    now != before
}

/// It is there, for sure.
pub fn has(t: Thing) -> bool {
    KNOWN.get().get(t) == Some(true)
}
/// It is not, for sure: until its service speaks nothing is taken away, or
/// everything would come in piece by piece as the session starts.
pub fn lacks(t: Thing) -> bool {
    KNOWN.get().get(t) == Some(false)
}

/// Nothing to say of Bluetooth: neither BlueZ nor the kernel has an adapter.
pub fn no_bluetooth() -> bool {
    lacks(Bluetooth) && !has(BluetoothRadio)
}
pub fn no_wifi() -> bool {
    lacks(Wifi) && !has(WifiRadio)
}
/// Nothing changes the power profile, neither asusd nor the other one.
pub fn no_profiles() -> bool {
    lacks(Asus) && lacks(Profiles)
}

/// The program somebody has to install for `t`, if it is not there.
pub fn missing(t: Thing) -> Option<&'static str> {
    lacks(t).then(|| PROGRAMS.iter().find(|(o, _)| *o == t).map(|(_, name)| *name)).flatten()
}

/// A page of Ajustes with nothing of this machine in it.
pub fn no_page(section: &str) -> bool {
    section == "bluetooth" && no_bluetooth()
}

/// A piece of the bar that would never show here.
pub fn no_piece(piece: &str) -> bool {
    match piece {
        "battery" => lacks(Battery),
        "updates" => lacks(Packages),
        _ => false,
    }
}

/// A row of Ajustes that would do nothing here.
pub fn no_row(id: &str) -> bool {
    match id {
        "bt_adapter" | "bt_paired" | "bt_available" => no_bluetooth(),
        "net_wifi" => no_wifi(),
        "net_saved" => lacks(Wifi),
        "net_vpn" => lacks(Networks),
        "disp_brightness" => lacks(Backlight),
        "disp_bar" | "disp_dock" => !has(Monitors),
        "p_profile" => lacks(Profiles),
        "p_auto" | "p_auto_ac" | "p_auto_battery" => lacks(Battery) || no_profiles(),
        "p_charge" => lacks(ChargeLimit),
        "p_low" | "anim_battery" | "mod_battery" | "battery_percent" => lacks(Battery),
        "snd_input" => lacks(Microphone),
        "rec_mic" | "rec_mic_device" | "rec_mic_gain" | "rec_level" | "rec_denoise" | "rec_denoise_model" => lacks(Microphone),
        // The camera itself has its rows while one is wanted (`settings_rec`).
        "rec_halo" | "rec_camera_zoom" | "rec_person_model" => lacks(Camera),
        "k_tap" | "k_natural" | "k_speed" => lacks(Touchpad),
        _ => false,
    }
}

// ---------------------------------------------------------------- looking

/// Is `program` (a name in PATH, or a file) there to be run? Reads the disk:
/// not on the UI thread.
pub fn installed(program: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let runs = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if program.contains('/') {
        return runs(Path::new(program));
    }
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|d| runs(&d.join(program))))
}

/// `v4l2` gives a webcam several nodes; the first is the one that films.
fn cameras(sys: &Path) -> usize {
    let first = |d: &Path| std::fs::read_to_string(d.join("index")).is_ok_and(|n| n.trim() == "0");
    folder(&sys.join("class/video4linux")).iter().filter(|d| first(d)).count()
}

fn folder(at: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(at).into_iter().flatten().flatten().map(|e| e.path()).collect()
}

fn look(sys: &Path, installed: impl Fn(&str) -> bool) -> Value {
    let named = |d: &PathBuf, start: &str| d.file_name().is_some_and(|n| n.to_string_lossy().starts_with(start));
    json!({
        "cameras": cameras(sys),
        "radios": {
            "wifi": folder(&sys.join("class/net")).iter().any(|d| d.join("wireless").exists() || d.join("phy80211").exists()),
            "bluetooth": folder(&sys.join("class/bluetooth")).iter().any(|d| named(d, "hci")),
        },
        "programs": PROGRAMS.iter().map(|(_, name)| ((*name).to_owned(), json!(installed(name)))).collect::<serde_json::Map<_, _>>(),
    })
}

fn now() -> Value {
    look(Path::new("/sys"), installed)
}

/// Asleep until something is plugged in or out, or installed. `/sys` tells
/// nobody, but each device has its node, or its number, in `/dev`.
fn watch() -> Option<OwnedFd> {
    // SAFETY: plain syscalls with strings that end.
    unsafe {
        let fd = libc::inotify_init1(libc::IN_CLOEXEC);
        let fd = (fd >= 0).then(|| OwnedFd::from_raw_fd(fd))?;
        let mask = libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVED_TO | libc::IN_MOVED_FROM | libc::IN_ONLYDIR;
        let path = std::env::var_os("PATH").unwrap_or_default();
        let folders = std::env::split_paths(&path).filter(|p| p.is_absolute()).chain([PathBuf::from("/dev")]);
        let there = folders.filter_map(|d| std::ffi::CString::new(d.as_os_str().as_bytes()).ok());
        there.filter(|d| libc::inotify_add_watch(fd.as_raw_fd(), d.as_ptr(), mask) >= 0).count();
        Some(fd)
    }
}

/// Waits for something to change, and for it to be over: an update of the
/// system brings thousands of programs. False: it can't wait.
fn changed(fd: &OwnedFd) -> bool {
    let mut buf = [0u8; 4096];
    // SAFETY: a descriptor and a buffer of ours, and one valid pollfd.
    unsafe {
        if libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) <= 0 {
            return std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted;
        }
        let mut p = libc::pollfd { fd: fd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        while libc::poll(&mut p, 1, SETTLE.as_millis() as i32) > 0 {
            if libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) <= 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    true
}
const SETTLE: Duration = Duration::from_millis(1500);

pub fn start() {
    let _ = std::thread::Builder::new().name("machine".into()).stack_size(256 << 10).spawn(|| {
        let watch = watch();
        let mut last = now();
        crate::bus::publish(TOPIC, &last);
        while watch.as_ref().is_some_and(changed) {
            let new = now();
            if new != last {
                crate::bus::publish(TOPIC, &new);
                // What the kernel has now, others may not have been told of.
                last = new;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tell(all: &[(&str, Value)]) {
        KNOWN.set(Known::default());
        all.iter().for_each(|(t, v)| {
            heard(t, v);
        });
    }

    const ROWS: [&str; 15] = [
        "bt_adapter", "net_wifi", "net_saved", "net_vpn", "disp_brightness", "p_profile", "p_auto", "p_auto_ac", "p_auto_battery", "p_low", "anim_battery",
        "snd_input", "rec_mic", "rec_halo", "k_tap",
    ];

    /// Nothing is taken away before its service speaks.
    #[test]
    fn until_told_everything_is_offered() {
        tell(&[]);
        assert!(ROWS.iter().all(|r| !no_row(r)));
        assert!(!no_page("bluetooth") && !no_piece("battery"));
        assert!(!has(Asus) && !lacks(Asus), "nor is anything there for sure");
        assert_eq!(missing(Recorder), None);
    }

    #[test]
    fn a_desktop_with_nothing() {
        tell(&[
            ("rog", json!({"available": false})),
            ("sys", json!({"cpu": 3, "battery": null})),
            ("brightness", json!({"level": null})),
            ("wifi", json!({"available": false, "manager": false})),
            ("bluetooth", json!({"available": false, "blocked": false})),
            ("volume", json!({"level": 40, "output": {"id": "a"}, "mute": {"level": null}})),
            ("input", json!({"touchpad": null})),
            ("power", json!({"available": false})),
            (TOPIC, look(Path::new("/nowhere"), |_| false)),
        ]);
        assert!(ROWS.iter().all(|r| no_row(r)), "{:?}", ROWS.iter().filter(|r| !no_row(r)).collect::<Vec<_>>());
        assert!(no_page("bluetooth") && !no_page("network") && !no_page("power"));
        assert!(no_piece("battery") && !no_piece("clock"));
        assert!(has(Speaker) && lacks(Camera));
        assert_eq!(missing(Recorder), Some("gpu-screen-recorder"));
        assert_eq!(missing(Battery), None, "no program brings one");
    }

    #[test]
    fn a_plain_laptop() {
        tell(&[
            ("rog", json!({"available": false})),
            ("sys", json!({"battery": {"percent": 64}})),
            ("brightness", json!({"level": 60})),
            ("wifi", json!({"available": true})),
            ("bluetooth", json!({"available": true})),
            ("volume", json!({"output": {"id": "a"}, "mute": {"level": 80}})),
            ("input", json!({"touchpad": {"tap": true}})),
            ("power", json!({"available": true})),
        ]);
        assert!(ROWS.iter().all(|r| !no_row(r)), "{:?}", ROWS.iter().filter(|r| no_row(r)).collect::<Vec<_>>());
        assert!(no_row("p_charge") && lacks(Asus), "only the limit of the charge is asusd's");
    }

    /// Things come and go, and it says so once.
    #[test]
    fn a_dongle_comes_and_goes() {
        tell(&[("bluetooth", json!({"available": false})), (TOPIC, json!({"radios": {"bluetooth": false}}))]);
        assert!(no_page("bluetooth"));
        assert!(heard("bluetooth", &json!({"available": true, "powered": false})));
        assert!(!no_page("bluetooth") && has(Bluetooth));
        assert!(!heard("bluetooth", &json!({"available": true, "powered": true})), "on or off it is there");
        assert!(heard("bluetooth", &json!({"available": false})) && no_page("bluetooth"));
        // GNOME's switch takes it from the bus, and it is still there.
        heard("bluetooth", &json!({"available": false, "blocked": true}));
        assert!(!no_page("bluetooth"));
    }

    /// The card is there and what drives it isn't: the page stays, to say so.
    #[test]
    fn a_radio_without_its_daemon() {
        tell(&[
            ("wifi", json!({"available": false, "manager": false})),
            ("bluetooth", json!({"available": false})),
            (TOPIC, json!({"radios": {"wifi": true, "bluetooth": true}})),
        ]);
        assert!(!no_row("net_wifi") && no_row("net_saved") && no_row("net_vpn"));
        assert!(!no_page("bluetooth"));
    }

    #[test]
    fn asusd_alone_has_profiles() {
        tell(&[("sys", json!({"battery": {}})), ("rog", json!({"available": true, "charge_limit": 80})), ("power", json!({"available": false}))]);
        assert!(!no_row("p_auto") && !no_row("p_charge") && no_row("p_profile"));
        // One that sets no limit has no row for it.
        heard("rog", &json!({"available": true, "charge_limit": null}));
        assert!(no_row("p_charge"));
    }

    #[test]
    fn what_the_kernel_has() {
        let sys = std::env::temp_dir().join(format!("nosbar-machine-{}", std::process::id()));
        let put = |p: &str, v: &str| {
            let at = sys.join(p);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, v).unwrap();
        };
        assert_eq!(look(&sys, |_| true)["cameras"], 0);
        put("class/video4linux/video0/index", "0\n");
        put("class/video4linux/video1/index", "1\n");
        put("class/net/eth0/address", "");
        put("class/bluetooth/hci0/address", "");
        let v = look(&sys, |p| p == "ffmpeg");
        assert_eq!(v["cameras"], 1, "its second node says nothing of pictures");
        assert_eq!(v["radios"], json!({"wifi": false, "bluetooth": true}));
        assert_eq!((&v["programs"]["ffmpeg"], &v["programs"]["tesseract"]), (&json!(true), &json!(false)));
        put("class/net/wlan0/phy80211/name", "phy0");
        assert_eq!(look(&sys, |_| true)["radios"]["wifi"], true);
        std::fs::remove_dir_all(&sys).unwrap();
    }

    /// Each of them has its own bit.
    #[test]
    fn a_bit_each() {
        let mut k = Known::default();
        k.set(Nvidia, true);
        assert_eq!((k.get(Nvidia), k.get(Asus)), (Some(true), None));
        assert!((Nvidia as u32) < 32);
        k.set(Nvidia, false);
        assert_eq!(k.get(Nvidia), Some(false));
    }
}
