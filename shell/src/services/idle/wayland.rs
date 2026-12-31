//! Inhibitor-aware idle notifications and per-output power management.
use super::{Action, Cmd, Config};
use crate::services::wl;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::time::Instant;
use wayland_client::{
    delegate_noop,
    protocol::{wl_output, wl_registry, wl_seat},
    Connection, Dispatch, Proxy, QueueHandle, WEnum,
};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{self as notification, ExtIdleNotificationV1 as Notification},
    ext_idle_notifier_v1::ExtIdleNotifierV1 as Notifier,
};
use wayland_protocols_wlr::output_power_management::v1::client::{
    zwlr_output_power_manager_v1::ZwlrOutputPowerManagerV1 as Manager,
    zwlr_output_power_v1::{self as power, ZwlrOutputPowerV1 as Power},
};

pub(super) static WAKE: wl::Wake = wl::Wake::new();

/// hypridle runs in this session (not in another session of the user): it
/// does the idle work and the lock before sleep then, and the bar's own
/// timers and sleep lock stand by. Logged when it changes.
pub(super) fn external() -> bool {
    static LAST: AtomicBool = AtomicBool::new(false);
    let active = super::running_here(&["hypridle"]);
    if LAST.swap(active, Ordering::Relaxed) != active {
        eprintln!(
            "nosbar: idle: hypridle {} in this session",
            if active { "running" } else { "gone" }
        );
    }
    active
}

/// The same lock as every lock button (`idle::lock_shell`'s, each locker
/// with its own connection to this session): it still runs after the
/// binary was reinstalled under the bar.
fn lock() {
    super::lock();
}

fn timers(cfg: Config, playing: bool) -> Vec<(u32, Action)> {
    [
        (cfg.lock_after, Action::Lock),
        (cfg.screen_off_after, Action::ScreenOff),
    ]
    .into_iter()
    .filter(|(m, _)| !playing && *m > 0)
    .map(|(m, a)| (m.saturating_mul(60000), a))
    .collect()
}

struct Output {
    output: wl_output::WlOutput,
    power: Option<Power>,
    on: bool,
    blanked: bool,
}

#[derive(Default)]
struct State {
    notifier: Option<Notifier>,
    manager: Option<Manager>,
    seat: Option<wl_seat::WlSeat>,
    /// The bound seat's global and seats announced meanwhile: a seat the
    /// compositor replaces takes the timers along (`seat_changed`: the
    /// notifications, made per seat, are made again).
    seat_name: Option<u32>,
    spare_seats: Vec<u32>,
    seat_changed: bool,
    outputs: HashMap<u32, Output>,
    power_enabled: bool,
    notifications: Vec<Notification>,
    events: Vec<(Action, bool)>,
}

impl State {
    // Some compositors grant exclusive access. Release the controls when
    // there is no blanking timer, including during media playback.
    fn sync_power(&mut self, q: &QueueHandle<Self>) {
        let Some(manager) = self.manager.as_ref() else {
            return;
        };
        for (&id, o) in &mut self.outputs {
            if self.power_enabled {
                o.power
                    .get_or_insert_with(|| manager.get_output_power(&o.output, q, id));
            } else if let Some(p) = o.power.take().filter(Proxy::is_alive) {
                p.destroy();
            }
        }
    }

    /// Idle notifications for `desired` on the current seat, the old ones
    /// (and what they reported) gone. None without a seat: they're made when
    /// one comes (`seat_changed`).
    fn arm(&mut self, desired: &[(u32, Action)], q: &QueueHandle<Self>) -> Result<(), &'static str> {
        self.events.clear();
        for n in self.notifications.drain(..) {
            n.destroy();
        }
        let Some(seat) = self.seat.as_ref() else {
            return Ok(());
        };
        let notifier = self.notifier.as_ref().ok_or("no idle notifier")?;
        for &(ms, action) in desired {
            self.notifications.push(notifier.get_idle_notification(ms, seat, q, action));
        }
        Ok(())
    }

    fn restore(&mut self) {
        for o in self.outputs.values_mut().filter(|o| o.blanked) {
            if let Some(p) = &o.power {
                p.set_mode(power::Mode::On);
            }
            o.blanked = false;
        }
    }
    fn blank(&mut self) {
        for o in self.outputs.values_mut().filter(|o| o.on && !o.blanked) {
            if let Some(p) = &o.power {
                p.set_mode(power::Mode::Off);
                o.blanked = true;
            }
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        s: &mut Self,
        r: &wl_registry::WlRegistry,
        e: wl_registry::Event,
        _: &(),
        _: &Connection,
        q: &QueueHandle<Self>,
    ) {
        match e {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => match interface.as_str() {
                "wl_seat" if s.seat.is_none() => {
                    s.seat = Some(r.bind(name, 1, q, ()));
                    s.seat_name = Some(name);
                    s.seat_changed = true;
                }
                "wl_seat" => s.spare_seats.push(name),
                "ext_idle_notifier_v1" => s.notifier = Some(r.bind(name, 1, q, ())),
                "zwlr_output_power_manager_v1" => s.manager = Some(r.bind(name, 1, q, ())),
                "wl_output" => {
                    s.outputs.insert(
                        name,
                        Output {
                            output: r.bind(name, version.min(3), q, ()),
                            power: None,
                            on: false,
                            blanked: false,
                        },
                    );
                }
                _ => (),
            },
            wl_registry::Event::GlobalRemove { name } if s.seat_name == Some(name) => {
                // Bound at version 1: nothing to release.
                s.seat_name = s.spare_seats.pop();
                s.seat = s.seat_name.map(|n| r.bind(n, 1, q, ()));
                s.seat_changed = true;
            }
            wl_registry::Event::GlobalRemove { name } => {
                s.spare_seats.retain(|&n| n != name);
                if let Some(o) = s.outputs.remove(&name) {
                    if let Some(p) = o.power.filter(Proxy::is_alive) {
                        p.destroy();
                    }
                    if o.output.version() >= 3 {
                        o.output.release();
                    }
                }
            }
            _ => (),
        }
        s.sync_power(q);
    }
}
impl Dispatch<Power, u32> for State {
    fn event(
        s: &mut Self,
        p: &Power,
        e: power::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(o) = s.outputs.get_mut(id) else {
            return;
        };
        if o.power.as_ref() != Some(p) {
            return;
        }
        match e {
            power::Event::Mode { mode } => o.on = mode == WEnum::Value(power::Mode::On),
            power::Event::Failed => {
                o.on = false;
                o.blanked = false;
                p.destroy();
                eprintln!("nosbar: idle: output {id} does not support power control");
            }
            _ => (),
        }
    }
}
impl Dispatch<Notification, Action> for State {
    fn event(
        s: &mut Self,
        n: &Notification,
        e: notification::Event,
        a: &Action,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if !s.notifications.contains(n) {
            return;
        }
        match e {
            notification::Event::Idled => s.events.push((*a, true)),
            notification::Event::Resumed => s.events.push((*a, false)),
            _ => (),
        }
    }
}
delegate_noop!(State: ignore Manager);
delegate_noop!(State: ignore Notifier);
delegate_noop!(State: ignore wl_output::WlOutput);
delegate_noop!(State: ignore wl_seat::WlSeat);

/// Until hypridle shows up in this session (Ok(false), after giving the
/// screens back) or `Restore` (Ok(true)). `cfg` outlives a run.
pub(super) fn run(rx: &Receiver<Cmd>, cfg: &mut Config) -> Result<bool, Box<dyn std::error::Error>> {
    let conn = Connection::connect_to_env()?;
    let mut queue = conn.new_event_queue();
    let q = queue.handle();
    let mut s = State::default();
    conn.display().get_registry(&q, ());
    queue.roundtrip(&mut s)?;
    if s.manager.is_none() {
        eprintln!("nosbar: idle: no output power manager");
    }
    let mut armed = Vec::new();
    // When the lock of this idle period has to cover the session
    // (`super::lock`): locked again if nothing does by then.
    let mut confirm: Option<Instant> = None;
    loop {
        queue.dispatch_pending(&mut s)?;
        while let Ok(c) = rx.try_recv() {
            match c {
                Cmd::Config(c) => *cfg = c,
                Cmd::Restore(done) => {
                    s.restore();
                    conn.roundtrip()?;
                    let _ = done.send(());
                    return Ok(true);
                }
            }
        }
        let desired = timers(*cfg, super::awake());
        if (!s.events.is_empty() || desired != armed) && external() {
            s.restore();
            conn.roundtrip()?;
            return Ok(false);
        }
        let reseat = std::mem::take(&mut s.seat_changed);
        if desired != armed || reseat {
            s.restore();
            s.power_enabled = desired.iter().any(|(_, a)| *a == Action::ScreenOff);
            s.sync_power(&q);
            s.arm(&desired, &q)?;
            armed = desired;
            // The lock notification it was for is gone (the timer turned
            // off, media playing, another seat): no more tries for it. A
            // new one idles again first.
            confirm = None;
        }
        for (action, idle) in std::mem::take(&mut s.events) {
            match (action, idle) {
                (Action::Lock, true) => {
                    lock();
                    confirm = Some(Instant::now() + super::LOCK_CONFIRM);
                }
                (Action::Lock, false) => confirm = None,
                (Action::ScreenOff, true) => s.blank(),
                (Action::ScreenOff, false) => s.restore(),
            }
        }
        if confirm.is_some_and(|t| Instant::now() >= t) {
            confirm = None;
            if !super::locked_here() {
                eprintln!("nosbar: idle: the lock didn't cover this session in time, locking again");
                lock();
                confirm = Some(Instant::now() + super::LOCK_CONFIRM);
            }
        }
        let timeout = confirm.map_or(-1, |t| {
            t.saturating_duration_since(Instant::now()).as_millis().min(i32::MAX as u128 - 1) as i32 + 1
        });
        WAKE.wait(&queue, timeout)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A compositor stand-in with a seat and the idle notifier, recording
    /// which seat object each idle notification is made on.
    mod fake {
        use std::os::fd::OwnedFd;
        use std::sync::{Arc, Mutex};
        use wayland_backend::protocol::{Argument, Message};
        use wayland_backend::rs::server::{ClientData, ClientId, GlobalHandler, GlobalId, Handle, ObjectData, ObjectId};

        #[derive(Debug, PartialEq, Clone)]
        pub enum Seen {
            /// The client bound seat number N as this object.
            Seat(u32, ObjectId),
            /// get_idle_notification on this seat object.
            Notification(ObjectId),
        }
        pub type Log = Arc<Mutex<Vec<Seen>>>;

        struct Ignore;
        impl ObjectData<()> for Ignore {
            fn request(
                self: Arc<Self>,
                _: &Handle,
                _: &mut (),
                _: ClientId,
                _: Message<ObjectId, OwnedFd>,
            ) -> Option<Arc<dyn ObjectData<()>>> {
                None
            }
            fn destroyed(self: Arc<Self>, _: &Handle, _: &mut (), _: ClientId, _: ObjectId) {}
        }

        pub struct Seat(pub Log, pub u32);
        impl GlobalHandler<()> for Seat {
            fn bind(
                self: Arc<Self>,
                _: &Handle,
                _: &mut (),
                _: ClientId,
                _: GlobalId,
                id: ObjectId,
            ) -> Arc<dyn ObjectData<()>> {
                self.0.lock().unwrap().push(Seen::Seat(self.1, id));
                Arc::new(Ignore)
            }
        }

        pub struct Notifier(pub Log);
        impl GlobalHandler<()> for Notifier {
            fn bind(
                self: Arc<Self>,
                _: &Handle,
                _: &mut (),
                _: ClientId,
                _: GlobalId,
                _: ObjectId,
            ) -> Arc<dyn ObjectData<()>> {
                self
            }
        }
        impl ObjectData<()> for Notifier {
            fn request(
                self: Arc<Self>,
                _: &Handle,
                _: &mut (),
                _: ClientId,
                msg: Message<ObjectId, OwnedFd>,
            ) -> Option<Arc<dyn ObjectData<()>>> {
                // get_idle_notification(id, timeout, seat)
                if let (1, Some(Argument::Object(seat))) = (msg.opcode, msg.args.get(2)) {
                    self.0.lock().unwrap().push(Seen::Notification(seat.clone()));
                    return Some(Arc::new(Ignore));
                }
                None
            }
            fn destroyed(self: Arc<Self>, _: &Handle, _: &mut (), _: ClientId, _: ObjectId) {}
        }

        pub struct Client;
        impl ClientData for Client {}
    }

    #[test]
    fn a_replaced_seat_gets_the_timers_again() {
        use fake::Seen;
        use std::os::fd::AsRawFd;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant};
        use wayland_backend::rs::server::Backend;

        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        let log: fake::Log = Arc::new(Mutex::new(Vec::new()));
        let (swap, stop) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let server = {
            let (log, swap, stop) = (log.clone(), swap.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut backend = Backend::<()>::new().unwrap();
                let mut h = backend.handle();
                let first = h.create_global::<()>(wl_seat::WlSeat::interface(), 1, Arc::new(fake::Seat(log.clone(), 1)));
                h.create_global::<()>(Notifier::interface(), 1, Arc::new(fake::Notifier(log.clone())));
                h.insert_client(theirs, Arc::new(fake::Client)).unwrap();
                while !stop.load(Ordering::SeqCst) {
                    if swap.swap(false, Ordering::SeqCst) {
                        // The compositor replaces the seat.
                        h.create_global::<()>(wl_seat::WlSeat::interface(), 1, Arc::new(fake::Seat(log.clone(), 2)));
                        h.disable_global::<()>(first.clone());
                        h.remove_global::<()>(first.clone());
                    }
                    let mut fd = libc::pollfd { fd: backend.poll_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 };
                    // SAFETY: one valid pollfd.
                    unsafe { libc::poll(&mut fd, 1, 20) };
                    let _ = backend.dispatch_all_clients(&mut ());
                    let _ = backend.flush(None);
                }
            })
        };
        let wait_for = |n: usize| {
            let t = Instant::now();
            while log.lock().unwrap().len() < n && t.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(10));
            }
            log.lock().unwrap().clone()
        };

        let conn = Connection::from_socket(ours).unwrap();
        let mut queue = conn.new_event_queue();
        let q = queue.handle();
        let mut s = State::default();
        conn.display().get_registry(&q, ());
        queue.roundtrip(&mut s).unwrap();
        assert!(std::mem::take(&mut s.seat_changed));
        let timers = [(60_000, Action::Lock)];
        s.arm(&timers, &q).unwrap();
        conn.flush().unwrap();
        let seen = wait_for(2);
        let Seen::Seat(1, first) = &seen[0] else { panic!("{seen:?}") };
        assert_eq!(seen[1], Seen::Notification(first.clone()));

        swap.store(true, Ordering::SeqCst);
        let t = Instant::now();
        while !s.seat_changed && t.elapsed() < Duration::from_secs(5) {
            queue.roundtrip(&mut s).unwrap();
        }
        assert!(std::mem::take(&mut s.seat_changed), "the new seat is noticed");
        s.arm(&timers, &q).unwrap();
        conn.flush().unwrap();
        let seen = wait_for(4);
        let Seen::Seat(2, second) = &seen[2] else { panic!("{seen:?}") };
        assert_eq!(seen[3], Seen::Notification(second.clone()), "the timers follow the new seat");
        assert_eq!(s.notifications.len(), 1);

        stop.store(true, Ordering::SeqCst);
        server.join().unwrap();
    }
    #[test]
    fn use_minutes_and_disarm_for_media() {
        let mut cfg = Config {
            lock_after: 3,
            screen_off_after: 3,
        };
        assert_eq!(
            timers(cfg, false),
            [(180000, Action::Lock), (180000, Action::ScreenOff)]
        );
        assert!(timers(cfg, true).is_empty());
        cfg.lock_after = 0;
        assert_eq!(timers(cfg, false), [(180000, Action::ScreenOff)]);
        assert!(timers(Config::default(), false).is_empty());
    }
}
