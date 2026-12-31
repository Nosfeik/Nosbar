//! The VPN's tunnel and the pinned target, for the bar's `vpn` piece.
//!
//! Topic `tunnel`: `{links: [{name, address}], target}`.
//! - `links`: the tunnels that are up with an IPv4 address, `tun0` first.
//! - `target`: the machine being looked at, an IP or a host name, or null.
//!
//! Whoever made the tunnel (openvpn, NetworkManager, wg-quick), the kernel
//! says it the same way: the thread sleeps on rtnetlink and only looks again
//! when an address comes or goes, or an interface goes up or down. What kind
//! of interface it is, sysfs knows.
//!
//! The target is state, not a preference: one line in
//! `$XDG_STATE_HOME/nosbar/target`. It is only ever text; nothing runs it.

use serde_json::{json, Value};
use std::net::{IpAddr, Ipv4Addr};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use super::{clipboard, notifications, unsaved, util};
use crate::settings::tr;

pub const TOPIC: &str = "tunnel";

// ---------------------------------------------------------------- the target

/// An IP or a host name, as it is kept. None: neither, and nobody pins it.
pub fn valid(text: &str) -> Option<String> {
    let text = text.trim();
    if text.parse::<IpAddr>().is_ok() {
        return Some(text.to_owned());
    }
    let name = text.strip_suffix('.').unwrap_or(text);
    let label = |l: &str| {
        let edge = |c: Option<char>| c.is_some_and(|c| c != '-');
        (1..=63).contains(&l.len())
            && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            && edge(l.chars().next())
            && edge(l.chars().last())
    };
    // Digits at the end are an address, and this one is not one.
    let number = name.rsplit('.').next().is_some_and(|l| l.chars().all(|c| c.is_ascii_digit()));
    (name.len() <= 253 && !number && name.split('.').all(label)).then(|| name.to_owned())
}

fn file() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| util::home().join(".local/state"))
        .join("nosbar/target")
}
/// What a file has, if it is still something one can pin.
fn load(file: &Path) -> Option<String> {
    valid(std::fs::read_to_string(file).ok()?.lines().next()?)
}
fn save(file: &Path, target: Option<&str>) -> Result<(), String> {
    match target {
        Some(t) => crate::settings::write_atomic(file, format!("{t}\n")),
        None => match std::fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", file.display())),
            _ => Ok(()),
        },
    }
}

fn pin(target: Option<String>) {
    let res = save(&file(), target.as_deref());
    unsaved::check(("Target", "Target"), &res);
    with(|s| s.target = target);
}

// ---------------------------------------------------------------- the tunnels

#[derive(Clone, Debug, PartialEq)]
struct Link {
    name: String,
    address: Ipv4Addr,
}

/// What sysfs says of an interface.
#[derive(Clone, Copy, Debug, Default)]
struct Facts {
    /// `type`: ARPHRD_*.
    arp: u32,
    /// `tun_flags`, of the ones a program holds.
    tun: Option<u32>,
    /// It has a device under it.
    hardware: bool,
    /// It is a port of a bridge.
    port: bool,
}

const ARPHRD_PPP: u32 = 512;
/// Nothing under IP: tun, WireGuard, IPsec.
const ARPHRD_NONE: u32 = 0xfffe;
const IFF_TAP: u32 = 2;

/// How far from being the VPN one wants to see: None is not one.
fn rank(name: &str, f: Facts) -> Option<u8> {
    // A network that is always there is not a VPN one connects.
    let mesh = ["tailscale", "zt"].iter().any(|n| name.starts_with(n));
    // The other end of a virtual machine.
    if mesh || f.port || f.hardware || name.starts_with("vnet") {
        return None;
    }
    let tap = f.tun.is_some_and(|t| t & IFF_TAP != 0);
    match f.arp {
        ARPHRD_NONE if name == "tun0" => Some(0),
        ARPHRD_NONE if name.starts_with("tun") => Some(1),
        _ if tap => Some(2),
        ARPHRD_NONE => Some(3),
        ARPHRD_PPP => Some(4),
        _ => None,
    }
}

/// The tunnels among `all`, the first one first. One that is waiting for its
/// address has none, or one it gave itself.
fn tunnels(all: Vec<(Link, Facts)>) -> Vec<Link> {
    let mut out: Vec<(u8, Link)> = all
        .into_iter()
        .filter(|(l, _)| !l.address.is_link_local() && !l.address.is_unspecified())
        .filter_map(|(l, f)| Some((rank(&l.name, f)?, l)))
        .collect();
    out.sort_by(|(a, x), (b, y)| (a, x.name.len(), &x.name).cmp(&(b, y.name.len(), &y.name)));
    out.dedup_by(|(_, b), (_, a)| a.name == b.name);
    out.into_iter().map(|(_, l)| l).collect()
}

fn facts(name: &str) -> Facts {
    let dir = Path::new("/sys/class/net").join(name);
    let read = |f: &str| std::fs::read_to_string(dir.join(f)).ok();
    Facts {
        arp: read("type").and_then(|t| t.trim().parse().ok()).unwrap_or(0),
        tun: read("tun_flags").and_then(|t| u32::from_str_radix(t.trim().trim_start_matches("0x"), 16).ok()),
        hardware: dir.join("device").exists(),
        port: dir.join("master").exists(),
    }
}

/// Every interface that is up with an IPv4 address.
fn addresses() -> Vec<Link> {
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut list) } != 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut at = list;
    while let Some(i) = unsafe { at.as_ref() } {
        at = i.ifa_next;
        let family = unsafe { i.ifa_addr.as_ref() }.map(|a| i32::from(a.sa_family));
        if family != Some(libc::AF_INET) || i.ifa_flags & libc::IFF_UP as u32 == 0 {
            continue;
        }
        let address = unsafe { i.ifa_addr.cast::<libc::sockaddr_in>().read_unaligned() }.sin_addr.s_addr;
        let name = unsafe { std::ffi::CStr::from_ptr(i.ifa_name) }.to_string_lossy().into_owned();
        out.push(Link { name, address: Ipv4Addr::from(u32::from_be(address)) });
    }
    unsafe { libc::freeifaddrs(list) };
    out
}

/// The interfaces of a test session (`scripts/dev/gnome/falsos`): a line each,
/// `name address type [tap]`.
fn parse_fake(text: &str) -> Vec<(Link, Facts)> {
    text.lines()
        .filter_map(|l| {
            let w: Vec<&str> = l.split_whitespace().collect();
            let link = Link { name: (*w.first()?).to_owned(), address: w.get(1)?.parse().ok()? };
            Some((link, Facts { arp: w.get(2)?.parse().ok()?, tun: (w.get(3) == Some(&"tap")).then_some(IFF_TAP), ..Facts::default() }))
        })
        .collect()
}

// ---------------------------------------------------------------- the service

/// What says that something changed.
enum Feed {
    Kernel(OwnedFd),
    /// The file of a test session, and who watches it.
    Fake(PathBuf, OwnedFd),
}

impl Feed {
    fn open() -> std::io::Result<Self> {
        let own = |fd: i32| if fd < 0 { Err(std::io::Error::last_os_error()) } else { Ok(unsafe { OwnedFd::from_raw_fd(fd) }) };
        if let Some(path) = std::env::var_os("NOSBAR_ENLACES").map(PathBuf::from) {
            use std::os::unix::ffi::OsStrExt;
            let fd = own(unsafe { libc::inotify_init1(libc::IN_CLOEXEC) })?;
            let name = std::ffi::CString::new(path.as_os_str().as_bytes())?;
            if unsafe { libc::inotify_add_watch(fd.as_raw_fd(), name.as_ptr(), libc::IN_CLOSE_WRITE) } < 0 {
                return Err(std::io::Error::last_os_error());
            }
            return Ok(Self::Fake(path, fd));
        }
        let fd = own(unsafe { libc::socket(libc::AF_NETLINK, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, libc::NETLINK_ROUTE) })?;
        let mut addr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
        addr.nl_family = libc::AF_NETLINK as u16;
        addr.nl_groups = (libc::RTMGRP_LINK | libc::RTMGRP_IPV4_IFADDR) as u32;
        let len = std::mem::size_of_val(&addr) as libc::socklen_t;
        if unsafe { libc::bind(fd.as_raw_fd(), (&raw const addr).cast(), len) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self::Kernel(fd))
    }

    fn read(&self) -> Vec<Link> {
        tunnels(match self {
            Self::Kernel(_) => addresses().into_iter().map(|l| (facts(&l.name), l)).map(|(f, l)| (l, f)).collect(),
            Self::Fake(path, _) => parse_fake(&std::fs::read_to_string(path).unwrap_or_default()),
        })
    }

    /// Sleep until something that counts happens.
    fn wait(&self) -> std::io::Result<()> {
        let mut buf = [0u8; 16384];
        let (fd, kernel) = match self {
            Self::Kernel(fd) => (fd, true),
            Self::Fake(_, fd) => (fd, false),
        };
        loop {
            let n = unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
            if n < 0 {
                let e = std::io::Error::last_os_error();
                match e.raw_os_error() {
                    Some(libc::EINTR) => continue,
                    // So much happened that some of it was lost.
                    Some(libc::ENOBUFS) => return Ok(()),
                    _ => return Err(e),
                }
            }
            if !kernel || counts(&buf[..n as usize]) {
                return Ok(());
            }
        }
    }
}

/// An address came or went, or an interface went up, down or away. The Wi-Fi
/// says things of its own all the time, and none of them changes that.
fn counts(mut bytes: &[u8]) -> bool {
    // nlmsghdr: length, type... and the ifinfomsg after it, its last word
    // the flags that changed.
    const HEAD: usize = 16;
    let word = |b: &[u8], at: usize| b.get(at..at + 4).map(|w| u32::from_ne_bytes([w[0], w[1], w[2], w[3]]));
    while let Some(len) = word(bytes, 0).map(|l| l as usize).filter(|l| (HEAD..=bytes.len()).contains(l)) {
        let kind = u16::from_ne_bytes([bytes[4], bytes[5]]);
        let counts = match kind {
            libc::RTM_NEWADDR | libc::RTM_DELADDR | libc::RTM_DELLINK => true,
            libc::RTM_NEWLINK => word(&bytes[..len], HEAD + 12).is_some_and(|changed| changed & libc::IFF_UP as u32 != 0),
            _ => false,
        };
        if counts {
            return true;
        }
        bytes = bytes.get(len.next_multiple_of(4)..).unwrap_or_default();
    }
    false
}

#[derive(Default)]
struct State {
    links: Vec<Link>,
    target: Option<String>,
}
static STATE: Mutex<State> = Mutex::new(State { links: Vec::new(), target: None });

/// Change what there is and publish it.
fn with(f: impl FnOnce(&mut State)) {
    let v = {
        let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut s);
        topic(&s)
    };
    crate::bus::publish(TOPIC, &v);
}
fn topic(s: &State) -> Value {
    json!({
        "links": s.links.iter().map(|l| json!({"name": l.name, "address": l.address.to_string()})).collect::<Vec<_>>(),
        "target": s.target,
    })
}

pub fn start() {
    let target = load(&file());
    with(|s| s.target = target);
    let run = || {
        let feed = Feed::open()?;
        loop {
            let links = feed.read();
            with(|s| s.links = links);
            feed.wait()?;
            // An interface comes up in several steps.
            std::thread::sleep(Duration::from_millis(80));
        }
    };
    let _ = std::thread::Builder::new().name("tunnel".into()).spawn(move || {
        let end: std::io::Result<()> = run();
        if let Err(e) = end {
            eprintln!("nosbar: tunnel: {e}");
        }
    });
}

// ---------------------------------------------------------------- commands

/// To the clipboard, and a notice with what was copied, as the color picker.
/// It is done many times a day: this one doesn't pile up in the list.
fn copy(app: &str, text: &str) -> Result<(), String> {
    clipboard::command(&["copy-text", text])?;
    notifications::post_passing(app, text, tr("Copiado", "Copied"));
    Ok(())
}

/// `vpn copy [INTERFACE]`: the address of the tunnel.
pub fn copy_address(name: Option<&str>) -> Result<(), String> {
    let address = {
        let s = STATE.lock().unwrap_or_else(|e| e.into_inner());
        s.links.iter().find(|l| name.is_none_or(|n| l.name == n)).map(|l| l.address.to_string())
    };
    copy("VPN", &address.ok_or("vpn: no tunnel")?)
}

/// `target set IP|HOST|clear|copy`.
pub fn command(args: &[&str]) -> Result<(), String> {
    match args {
        ["set", text] => pin(Some(valid(text).ok_or_else(|| format!("target: not an IP or a host name: {text}"))?)),
        ["clear"] => pin(None),
        ["copy"] => {
            let target = STATE.lock().unwrap_or_else(|e| e.into_inner()).target.clone();
            copy("Target", &target.ok_or("target: none pinned")?)?;
        }
        _ => return Err("target: expected set IP|HOST, clear or copy".into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(text: &str) -> Vec<String> {
        tunnels(parse_fake(text)).into_iter().map(|l| format!("{} {}", l.name, l.address)).collect()
    }

    #[test]
    fn only_tunnels_are_tunnels_and_tun0_goes_first() {
        let machine = "lo 127.0.0.1 772\ndocker0 172.17.0.1 1\nbr-12ab 172.18.0.1 1\nveth1 10.0.0.1 1\nwlan0 192.168.1.20 1\n";
        assert!(seen(machine).is_empty());
        assert_eq!(seen(&format!("{machine}tun0 10.10.14.7 65534")), ["tun0 10.10.14.7"]);
        let many = "ppp0 10.9.0.2 512\nwg0 10.8.0.2 65534\ntap0 10.7.0.2 1 tap\ntun10 10.6.0.2 65534\ntun2 10.5.0.2 65534\ntun0 10.10.14.7 65534";
        let names: Vec<String> = seen(many).iter().map(|l| l.split(' ').next().unwrap().to_owned()).collect();
        assert_eq!(names, ["tun0", "tun2", "tun10", "tap0", "wg0", "ppp0"]);
        // A second address of the same one, and those that have none yet.
        assert_eq!(seen("tun0 10.10.14.7 65534\ntun0 10.10.14.8 65534"), ["tun0 10.10.14.7"]);
        assert!(seen("tap0 169.254.3.4 1 tap\ntun0 65534\nnothing").is_empty());
        // Always there, and not a VPN one connects.
        assert!(seen("tailscale0 100.90.1.2 65534\nztabc 10.147.1.2 1 tap\nvnet0 10.1.1.1 1 tap").is_empty());
    }

    #[test]
    fn a_modem_and_the_port_of_a_bridge_are_not_tunnels() {
        let tun = Facts { arp: ARPHRD_NONE, ..Facts::default() };
        assert_eq!(rank("CloudflareWARP", tun), Some(3));
        assert_eq!(rank("wwan0", Facts { hardware: true, ..tun }), None);
        assert_eq!(rank("tap3", Facts { arp: 1, tun: Some(0x1002), port: true, ..Facts::default() }), None);
        assert_eq!(rank("tap3", Facts { arp: 1, tun: Some(0x1002), ..Facts::default() }), Some(2));
        assert_eq!(rank("eth0", Facts { arp: 1, ..Facts::default() }), None);
    }

    /// What this machine has is read and none of it is a mistake: `lo` is up
    /// and is no tunnel.
    #[test]
    fn the_real_interfaces_are_read() {
        let all = addresses();
        assert!(all.iter().any(|l| l.name == "lo" && l.address.is_loopback()), "{all:?}");
        assert_eq!(facts("lo").arp, 772);
        assert_eq!(rank("lo", facts("lo")), None);
    }

    /// Asked for its addresses, the kernel answers in the same socket and with
    /// the same messages as when one comes up.
    #[test]
    fn what_the_kernel_says_wakes_the_service() {
        let feed = Feed::open().unwrap();
        let Feed::Kernel(fd) = &feed else { panic!("this is a test session") };
        let mut ask = 24u32.to_ne_bytes().to_vec();
        ask.extend(libc::RTM_GETADDR.to_ne_bytes());
        ask.extend(((libc::NLM_F_REQUEST | libc::NLM_F_DUMP) as u16).to_ne_bytes());
        ask.extend([0; 8]);
        ask.extend([libc::AF_INET as u8, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(ask.len(), 24);
        assert_eq!(unsafe { libc::send(fd.as_raw_fd(), ask.as_ptr().cast(), ask.len(), 0) }, 24);
        feed.wait().unwrap();
        assert!(feed.read().iter().all(|l| rank(&l.name, facts(&l.name)).is_some()));
    }

    fn message(kind: u16, changed: u32) -> Vec<u8> {
        let mut m = 32u32.to_ne_bytes().to_vec();
        m.extend(kind.to_ne_bytes());
        m.extend([0; 10 + 12]);
        m.extend(changed.to_ne_bytes());
        assert_eq!(m.len(), 32);
        m
    }

    #[test]
    fn the_chatter_of_the_wifi_does_not_wake_anybody() {
        let (up, other) = (libc::IFF_UP as u32, libc::IFF_PROMISC as u32);
        let chatter = message(libc::RTM_NEWLINK, 0);
        assert!(!counts(&chatter) && !counts(&message(libc::RTM_NEWLINK, other)));
        assert!(counts(&message(libc::RTM_NEWLINK, up)));
        for kind in [libc::RTM_NEWADDR, libc::RTM_DELADDR, libc::RTM_DELLINK] {
            assert!(counts(&message(kind, 0)));
            // Behind something that doesn't.
            assert!(counts(&[chatter.clone(), message(kind, 0)].concat()));
        }
        // Cut short, or no message at all.
        assert!(!counts(&chatter[..20]) && !counts(&[]) && !counts(&[0; 40]) && !counts(&[255; 7]));
    }

    #[test]
    fn only_an_ip_or_a_host_name_is_a_target() {
        for ok in ["10.10.11.5", " 10.10.11.5\n", "dead:beef::1", "box.htb", "dc-01", "_dc.corp.example.com", "1.example.com", "xn--espaa-rta.com"] {
            assert_eq!(valid(ok).as_deref(), Some(ok.trim()), "{ok}");
        }
        assert_eq!(valid("box.htb.").as_deref(), Some("box.htb"));
        let long = format!("{}.htb", "a".repeat(64));
        for bad in ["", " ", "10.10.11", "10.10.11.256", "10.10.11.0/24", "http://box.htb/", "box htb", "-rf", "a.-b.c", "$(id)", "box;id", "a..b", "ñ.com", "box.htb\nx", &long] {
            assert_eq!(valid(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_target_outlives_the_bar() {
        let dir = std::env::temp_dir().join(format!("nosbar-target-{}", std::process::id()));
        let file = dir.join("nosbar/target");
        assert_eq!(load(&file), None);
        save(&file, None).unwrap();
        save(&file, Some("box.htb")).unwrap();
        assert_eq!(load(&file).as_deref(), Some("box.htb"));
        // Somebody else wrote it.
        std::fs::write(&file, "$(reboot)\n").unwrap();
        assert_eq!(load(&file), None);
        save(&file, None).unwrap();
        assert!(!file.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_topic_and_what_the_commands_refuse() {
        let link = |name: &str, a: [u8; 4]| Link { name: name.into(), address: a.into() };
        let s = State { links: vec![link("tun0", [10, 10, 14, 7])], target: Some("box.htb".into()) };
        assert_eq!(topic(&s), json!({"links": [{"name": "tun0", "address": "10.10.14.7"}], "target": "box.htb"}));
        assert_eq!(topic(&State::default()), json!({"links": [], "target": null}));
        for bad in [&["set", "a b"][..], &["set"], &[], &["pin", "box.htb"], &["copy"]] {
            assert!(command(bad).unwrap_err().starts_with("target: "), "{bad:?}");
        }
        assert_eq!(copy_address(None).unwrap_err(), "vpn: no tunnel");
    }
}
