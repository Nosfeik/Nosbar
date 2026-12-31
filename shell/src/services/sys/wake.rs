//! What the sys thread sleeps on: the next minute, a power supply or the
//! routes changing, and someone opening what it feeds. One poll for all.
use std::mem::zeroed;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Woke {
    /// The timeout.
    Time,
    /// A new minute, or the clock was set (a resume counts).
    Minute,
    Power,
    Route,
    Asked,
}

pub(super) struct Wake {
    power: Option<OwnedFd>,
    route: Option<OwnedFd>,
    minute: Option<OwnedFd>,
}

/// Written by `ask` from any thread.
static ASK: OnceLock<OwnedFd> = OnceLock::new();

/// The clock's timer ends on its own when the time is set or after a sleep.
const TFD_TIMER_CANCEL_ON_SET: libc::c_int = 1 << 1;
const RTMGRP_IPV4_ROUTE: u32 = 0x40;

fn own(fd: i32) -> Option<OwnedFd> {
    (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) })
}

fn netlink(protocol: i32, groups: u32) -> Option<OwnedFd> {
    let fd = own(unsafe { libc::socket(libc::AF_NETLINK, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK, protocol) })?;
    let mut addr: libc::sockaddr_nl = unsafe { zeroed() };
    addr.nl_family = libc::AF_NETLINK as u16;
    addr.nl_groups = groups;
    let len = std::mem::size_of_val(&addr) as libc::socklen_t;
    (unsafe { libc::bind(fd.as_raw_fd(), (&raw const addr).cast(), len) } == 0).then_some(fd)
}

/// Something to read each time the routes change.
pub(in crate::services) fn route_events() -> Option<OwnedFd> {
    netlink(libc::NETLINK_ROUTE, RTMGRP_IPV4_ROUTE)
}

/// Sample now instead of at the next minute.
pub(super) fn ask() {
    if let Some(fd) = ASK.get() {
        let one = 1u64;
        unsafe { libc::write(fd.as_raw_fd(), (&raw const one).cast(), 8) };
    }
}

impl Wake {
    pub(super) fn new(battery: bool) -> Self {
        if let Some(fd) = own(unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) }) {
            let _ = ASK.set(fd);
        }
        let new = Self {
            power: battery.then(|| netlink(libc::NETLINK_KOBJECT_UEVENT, 1)).flatten(),
            route: route_events(),
            minute: own(unsafe { libc::timerfd_create(libc::CLOCK_REALTIME, libc::TFD_CLOEXEC | libc::TFD_NONBLOCK) }),
        };
        new.next_minute();
        new
    }

    /// Everything the thread waits for tells when it happens.
    pub(super) fn complete(&self, battery: bool) -> bool {
        self.minute.is_some() && self.route.is_some() && ASK.get().is_some() && (self.power.is_some() || !battery)
    }

    fn next_minute(&self) {
        let Some(fd) = &self.minute else { return };
        let mut now: libc::timespec = unsafe { zeroed() };
        unsafe { libc::clock_gettime(libc::CLOCK_REALTIME, &mut now) };
        let mut at: libc::itimerspec = unsafe { zeroed() };
        at.it_value.tv_sec = (now.tv_sec / 60 + 1) * 60;
        unsafe { libc::timerfd_settime(fd.as_raw_fd(), libc::TFD_TIMER_ABSTIME | TFD_TIMER_CANCEL_ON_SET, &at, std::ptr::null_mut()) };
    }

    /// Until something happens or `timeout` passes.
    pub(super) fn wait(&self, timeout: Option<Duration>) -> Woke {
        let deadline = timeout.map(|t| Instant::now() + t);
        let fd = |fd: Option<&OwnedFd>| libc::pollfd { fd: fd.map_or(-1, |f| f.as_raw_fd()), events: libc::POLLIN, revents: 0 };
        let mut fds = [fd(ASK.get()), fd(self.minute.as_ref()), fd(self.power.as_ref()), fd(self.route.as_ref())];
        loop {
            let left = deadline.map(|d| d.saturating_duration_since(Instant::now()));
            if left.is_some_and(|l| l.is_zero()) {
                return Woke::Time;
            }
            let ms = left.map_or(-1, |l| l.as_millis().max(1) as i32);
            let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, ms) };
            if n < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                std::thread::sleep(Duration::from_secs(2));
                return Woke::Time;
            }
            if n <= 0 {
                continue;
            }
            for (i, woke) in [Woke::Asked, Woke::Minute, Woke::Power, Woke::Route].into_iter().enumerate() {
                let f = &mut fds[i];
                if f.revents == 0 {
                    continue;
                }
                // A broken one would wake the poll for good.
                if f.revents & libc::POLLIN == 0 {
                    f.fd = -1;
                    continue;
                }
                let heard = drain(f.fd, |m| woke != Woke::Power || is_power_event(m));
                if woke == Woke::Minute {
                    self.next_minute();
                }
                // Set clocks make the timer fail with nothing to read.
                if heard || woke == Woke::Minute {
                    return woke;
                }
            }
        }
    }
}

/// Empty `fd`; whether anything in it counts.
pub(in crate::services) fn drain(fd: i32, counts: impl Fn(&[u8]) -> bool) -> bool {
    let mut buf = [0u8; 8192];
    let mut heard = false;
    loop {
        let len = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if len <= 0 {
            return heard;
        }
        heard |= counts(&buf[..len as usize]);
        // Timers and events hold one number, read whole.
        if len == 8 {
            return heard;
        }
    }
}

fn is_power_event(bytes: &[u8]) -> bool {
    bytes.split(|b| *b == 0).any(|v| v == b"SUBSYSTEM=power_supply")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixDatagram;

    fn power() -> (Wake, UnixDatagram) {
        let (reader, writer) = UnixDatagram::pair().unwrap();
        reader.set_nonblocking(true).unwrap();
        (Wake { power: Some(reader.into()), route: None, minute: None }, writer)
    }

    #[test]
    fn power_event_wakes_before_the_timeout() {
        let (wake, writer) = power();
        writer.send(b"SUBSYSTEM=usb\0").unwrap();
        writer.send(b"SUBSYSTEM=power_supply\0").unwrap();
        assert_eq!(wake.wait(Some(Duration::from_secs(2))), Woke::Power);
        // Only other people's events: the whole wait.
        writer.send(b"SUBSYSTEM=usb\0").unwrap();
        let start = Instant::now();
        assert_eq!(wake.wait(Some(Duration::from_millis(20))), Woke::Time);
        assert!(start.elapsed() >= Duration::from_millis(20));
    }

    #[test]
    fn filters_uevent_subsystem() {
        assert!(is_power_event(b"change@/devices/BAT1\0SUBSYSTEM=power_supply\0"));
        assert!(!is_power_event(b"SUBSYSTEM=usb\0POWER_SUPPLY_NAME=BAT1\0"));
    }

    #[test]
    fn the_minute_timer_is_armed_for_the_next_one() {
        let fd = own(unsafe { libc::timerfd_create(libc::CLOCK_REALTIME, libc::TFD_CLOEXEC | libc::TFD_NONBLOCK) });
        let wake = Wake { power: None, route: None, minute: fd };
        wake.next_minute();
        let mut left: libc::itimerspec = unsafe { zeroed() };
        unsafe { libc::timerfd_gettime(wake.minute.as_ref().unwrap().as_raw_fd(), &mut left) };
        assert!(left.it_value.tv_sec < 60 && (left.it_value.tv_sec > 0 || left.it_value.tv_nsec > 0));
    }
}
