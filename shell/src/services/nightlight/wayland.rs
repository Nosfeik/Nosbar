//! Hold a gamma control per output only for the active part of the schedule.
use super::{Cmd, Config, Mode, Ramp};
use crate::services::wl;
use std::{
    collections::HashMap,
    os::fd::AsFd,
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};
use wayland_client::{
    delegate_noop,
    protocol::{wl_output, wl_registry},
    Connection, Dispatch, Proxy, QueueHandle,
};
use wayland_protocols_wlr::gamma_control::v1::client::{
    zwlr_gamma_control_manager_v1::ZwlrGammaControlManagerV1 as Manager,
    zwlr_gamma_control_v1::{self as gamma, ZwlrGammaControlV1 as Control},
};

pub(super) static WAKE: wl::Wake = wl::Wake::new();

fn table(size: u32, temp: u32) -> Option<Vec<u8>> {
    if !(2..=65536).contains(&size) {
        return None;
    }
    let linear: Vec<u16> = (0..size).map(|i| (i * 65535 / (size - 1)) as u16).collect();
    let ramp = Ramp {
        red: linear.clone(),
        green: linear.clone(),
        blue: linear,
    }
    .tinted(super::whitepoint(temp));
    Some(
        [ramp.red, ramp.green, ramp.blue]
            .into_iter()
            .flatten()
            .flat_map(u16::to_ne_bytes)
            .collect(),
    )
}

struct Output {
    output: wl_output::WlOutput,
    control: Option<Control>,
    size: u32,
    applied: Option<u32>,
    /// The compositor answered `failed`: no gamma on this output.
    failed: bool,
}

#[derive(Default)]
struct State {
    manager: Option<Manager>,
    outputs: HashMap<u32, Output>,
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
            } if interface == "wl_output" => {
                let output = r.bind(name, version.min(3), q, ());
                s.outputs.insert(
                    name,
                    Output {
                        output,
                        control: None,
                        size: 0,
                        applied: None,
                        failed: false,
                    },
                );
            }
            wl_registry::Event::Global {
                name, interface, ..
            } if interface == "zwlr_gamma_control_manager_v1" => {
                s.manager = Some(r.bind(name, 1, q, ()));
            }
            wl_registry::Event::GlobalRemove { name } => {
                if let Some(o) = s.outputs.remove(&name) {
                    if let Some(c) = o.control.filter(Proxy::is_alive) {
                        c.destroy();
                    }
                    if o.output.version() >= 3 {
                        o.output.release();
                    }
                }
            }
            _ => (),
        }
        if let Some(m) = &s.manager {
            for (&id, o) in &mut s.outputs {
                if o.control.is_none() {
                    o.control = Some(m.get_gamma_control(&o.output, q, id));
                }
            }
        }
    }
}

impl Dispatch<Control, u32> for State {
    fn event(
        s: &mut Self,
        control: &Control,
        event: gamma::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(o) = s.outputs.get_mut(id) else {
            return;
        };
        match event {
            gamma::Event::GammaSize { size } => o.size = size,
            gamma::Event::Failed => {
                eprintln!("nosbar: gamma unavailable on output {id}");
                control.destroy();
                // Keep the failed slot until unplug or the next activation.
                o.size = 0;
                o.applied = None;
                o.failed = true;
            }
            _ => (),
        }
    }
}
delegate_noop!(State: ignore Manager);
delegate_noop!(State: ignore wl_output::WlOutput);

fn publish(on: bool) {
    super::publish(on);
}

/// Gamma works somewhere: the manager is there and not every output failed.
/// None while an output still waits for its answer (size or `failed`).
fn available(s: &State) -> Option<bool> {
    if s.manager.is_none() {
        return Some(false);
    }
    if s.outputs.values().any(|o| o.size == 0 && !o.failed) {
        return None;
    }
    Some(s.outputs.is_empty() || s.outputs.values().any(|o| !o.failed))
}

/// Whether any output takes gamma ramps, without changing them: a control
/// per output, its first answer (size or `failed`), and gone again.
fn probe(conn: &Connection) -> Result<bool, Box<dyn std::error::Error>> {
    let mut queue = conn.new_event_queue();
    let mut s = State::default();
    conn.display().get_registry(&queue.handle(), ());
    // Globals (and the controls asked for), then their first events.
    queue.roundtrip(&mut s)?;
    queue.roundtrip(&mut s)?;
    let ok = available(&s).unwrap_or(true);
    for control in s.outputs.values().filter_map(|o| o.control.as_ref()).filter(|c| c.is_alive()) {
        control.destroy();
    }
    queue.roundtrip(&mut s)?;
    Ok(ok)
}

fn timeout(c: &Config) -> i32 {
    let c = &super::today(c);
    if c.mode != Mode::Schedule {
        return -1;
    }
    let minutes = super::minutes_to_next_edge(c, super::now_minutes()).min(10);
    ((minutes * 60 - super::chrono_secs()) * 1000) as i32
}

fn active_session(
    rx: &Receiver<Cmd>,
    cfg: &mut Config,
) -> Result<Option<std::sync::mpsc::Sender<()>>, Box<dyn std::error::Error>> {
    session(Connection::connect_to_env()?, rx, cfg)
}

fn session(
    conn: Connection,
    rx: &Receiver<Cmd>,
    cfg: &mut Config,
) -> Result<Option<std::sync::mpsc::Sender<()>>, Box<dyn std::error::Error>> {
    let mut queue = conn.new_event_queue();
    let mut s = State::default();
    conn.display().get_registry(&queue.handle(), ());
    queue.roundtrip(&mut s)?;
    if s.manager.is_none() {
        super::set_available(false);
        return Err("gamma control unavailable".into());
    }
    let mut published = false;
    let done = 'session: loop {
        queue.dispatch_pending(&mut s)?;
        while let Ok(cmd) = rx.try_recv() {
            match cmd {
                Cmd::Config(c) => *cfg = c,
                Cmd::Restore(done) => break 'session Some(done),
                Cmd::OutputsChanged => (),
            }
        }
        if !super::active(&super::today(cfg), super::now_minutes()) {
            break None;
        }
        for o in s
            .outputs
            .values_mut()
            .filter(|o| o.size > 0 && o.applied != Some(cfg.temp))
        {
            if let (Some(control), Some(bytes)) = (&o.control, table(o.size, cfg.temp)) {
                control.set_gamma(wl::memfd(&bytes)?.as_fd());
                o.applied = Some(cfg.temp);
            }
        }
        let on = s.outputs.values().any(|o| o.applied.is_some());
        if available(&s).is_some_and(super::set_available) || on != published {
            publish(on);
            published = on;
        }
        WAKE.wait(&queue, timeout(cfg))?;
    };
    // Make restoration visible before acknowledging shutdown. A broken
    // connection also releases all controls in the compositor.
    for control in s
        .outputs
        .values()
        .filter_map(|o| o.control.as_ref())
        .filter(|c| c.is_alive())
    {
        control.destroy();
    }
    let _ = conn.roundtrip();
    Ok(done)
}

/// Probe on a connection of its own and record the answer; true when it
/// changed.
fn reprobe() -> bool {
    match Connection::connect_to_env().map_err(Into::into).and_then(|c| probe(&c)) {
        Ok(ok) => super::set_available(ok),
        Err(e) => {
            eprintln!("nosbar: nightlight: {e}");
            false
        }
    }
}

/// Outputs come with a burst of events (the global, then `done` for each
/// change): one probe after they settle.
const PROBE_SETTLE: Duration = Duration::from_millis(250);

pub(super) fn run(rx: Receiver<Cmd>) {
    let mut cfg = Config::default();
    reprobe();
    publish(false);
    let mut probe_at: Option<Instant> = None;
    loop {
        if super::active(&super::today(&cfg), super::now_minutes()) {
            let result = active_session(&rx, &mut cfg);
            publish(false);
            match result {
                Ok(Some(done)) => {
                    let _ = done.send(());
                    return;
                }
                Ok(None) => continue,
                Err(e) => eprintln!("nosbar: nightlight: {e}"),
            }
        }
        let ms = timeout(&cfg);
        let mut wait = if ms < 0 {
            Duration::from_secs(86400)
        } else {
            Duration::from_millis(ms as u64)
        };
        if let Some(at) = probe_at {
            wait = wait.min(at.saturating_duration_since(Instant::now()));
        }
        match rx.recv_timeout(wait) {
            Ok(Cmd::Config(c)) => cfg = c,
            Ok(Cmd::Restore(done)) => {
                let _ = done.send(());
                return;
            }
            // Off, nothing holds the outputs: ask again whether one takes
            // gamma (a session does it with its own registry).
            Ok(Cmd::OutputsChanged) => {
                probe_at.get_or_insert_with(|| Instant::now() + PROBE_SETTLE);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => (),
            Err(_) => return,
        }
        if probe_at.is_some_and(|at| at <= Instant::now()) {
            probe_at = None;
            if reprobe() {
                publish(false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A compositor stand-in: one `wl_output` and wlr-gamma-control with a
    /// ramp of `SIZE` entries, recording what the client sends.
    mod fake {
        use std::{
            fs::File,
            io::Read,
            os::fd::OwnedFd,
            sync::{Arc, Mutex},
        };
        use wayland_backend::protocol::{Argument, Message};
        use wayland_backend::rs::server::{ClientData, ClientId, GlobalHandler, GlobalId, Handle, ObjectData, ObjectId};

        pub const SIZE: u32 = 4;

        #[derive(Debug, PartialEq)]
        pub enum Seen {
            /// set_gamma: red, green and blue, `SIZE` entries each.
            Set(Vec<u16>),
            Destroyed,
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

        pub struct Output;
        impl GlobalHandler<()> for Output {
            fn bind(
                self: Arc<Self>,
                _: &Handle,
                _: &mut (),
                _: ClientId,
                _: GlobalId,
                _: ObjectId,
            ) -> Arc<dyn ObjectData<()>> {
                Arc::new(Ignore)
            }
        }

        /// The log, and whether every output answers `failed` (no gamma).
        pub struct Manager(pub Log, pub bool);
        impl GlobalHandler<()> for Manager {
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
        impl ObjectData<()> for Manager {
            fn request(
                self: Arc<Self>,
                h: &Handle,
                _: &mut (),
                _: ClientId,
                msg: Message<ObjectId, OwnedFd>,
            ) -> Option<Arc<dyn ObjectData<()>>> {
                // get_gamma_control(id, output): announce the ramp size.
                let Some(Argument::NewId(id)) = msg.args.first() else {
                    return None;
                };
                // gamma_size (opcode 0), or failed (1) without gamma.
                let answer = match self.1 {
                    false => Message { sender_id: id.clone(), opcode: 0, args: [Argument::Uint(SIZE)].into_iter().collect() },
                    true => Message { sender_id: id.clone(), opcode: 1, args: Default::default() },
                };
                h.send_event(answer).ok()?;
                Some(Arc::new(Control(self.0.clone())))
            }
            fn destroyed(self: Arc<Self>, _: &Handle, _: &mut (), _: ClientId, _: ObjectId) {}
        }

        struct Control(Log);
        impl ObjectData<()> for Control {
            fn request(
                self: Arc<Self>,
                _: &Handle,
                _: &mut (),
                _: ClientId,
                msg: Message<ObjectId, OwnedFd>,
            ) -> Option<Arc<dyn ObjectData<()>>> {
                let seen = match msg.args.into_iter().next() {
                    Some(Argument::Fd(fd)) => {
                        let mut bytes = Vec::new();
                        File::from(fd).read_to_end(&mut bytes).ok()?;
                        Seen::Set(bytes.chunks_exact(2).map(|c| u16::from_ne_bytes([c[0], c[1]])).collect())
                    }
                    _ => Seen::Destroyed,
                };
                self.0.lock().unwrap().push(seen);
                None
            }
            fn destroyed(self: Arc<Self>, _: &Handle, _: &mut (), _: ClientId, _: ObjectId) {}
        }

        pub struct Client;
        impl ClientData for Client {}
    }

    /// The stand-in compositor on its own thread, stopped on drop.
    struct Served {
        log: fake::Log,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        server: Option<std::thread::JoinHandle<()>>,
    }

    impl Served {
        /// A client connection to a new stand-in (`fail`: no gamma).
        fn start(fail: bool) -> (Connection, Served) {
            use std::os::fd::AsRawFd;
            use std::sync::atomic::{AtomicBool, Ordering};
            use std::sync::{Arc, Mutex};
            use wayland_backend::rs::server::Backend;

            let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
            let log: fake::Log = Arc::new(Mutex::new(Vec::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let server = {
                let (log, stop) = (log.clone(), stop.clone());
                std::thread::spawn(move || {
                    let mut backend = Backend::<()>::new().unwrap();
                    let mut h = backend.handle();
                    h.create_global::<()>(wl_output::WlOutput::interface(), 3, Arc::new(fake::Output));
                    h.create_global::<()>(Manager::interface(), 1, Arc::new(fake::Manager(log, fail)));
                    h.insert_client(theirs, Arc::new(fake::Client)).unwrap();
                    while !stop.load(Ordering::SeqCst) {
                        let mut fd = libc::pollfd { fd: backend.poll_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 };
                        // SAFETY: one valid pollfd.
                        unsafe { libc::poll(&mut fd, 1, 20) };
                        let _ = backend.dispatch_all_clients(&mut ());
                        let _ = backend.flush(None);
                    }
                })
            };
            (Connection::from_socket(ours).unwrap(), Served { log, stop, server: Some(server) })
        }

        /// Wait (5 s at most) until `n` requests were logged.
        fn wait_for(&self, n: usize) {
            let t = std::time::Instant::now();
            while self.log.lock().unwrap().len() < n && t.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    impl Drop for Served {
        fn drop(&mut self) {
            self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
            if let Some(t) = self.server.take() {
                let _ = t.join();
            }
        }
    }

    #[test]
    fn probing_tells_gamma_from_failed_outputs_and_changes_nothing() {
        let (conn, fake) = Served::start(false);
        assert!(probe(&conn).unwrap());
        fake.wait_for(1);
        assert_eq!(*fake.log.lock().unwrap(), [fake::Seen::Destroyed]);
        // The failed control is destroyed too, and no ramp is ever sent.
        let (conn, fake) = Served::start(true);
        assert!(!probe(&conn).unwrap());
        fake.wait_for(1);
        assert_eq!(*fake.log.lock().unwrap(), [fake::Seen::Destroyed]);
    }

    #[test]
    fn ramps_go_on_follow_the_temperature_and_come_off() {
        use fake::{Seen, SIZE};
        use std::sync::mpsc;

        let (conn, fake) = Served::start(false);
        let log = fake.log.clone();
        let wait_for = |n: usize| fake.wait_for(n);

        WAKE.init().unwrap();
        let (tx, rx) = mpsc::channel();
        let client = std::thread::spawn(move || {
            let mut cfg = Config { mode: Mode::On, temp: 3000, ..Config::default() };
            session(conn, &rx, &mut cfg).map(|done| done.is_some()).map_err(|e| e.to_string())
        });
        let ramp = |i: usize| match &log.lock().unwrap()[i] {
            Seen::Set(v) => v.clone(),
            other => panic!("expected set_gamma, got {other:?}"),
        };
        // On: one warm ramp, red untouched, blue lowest.
        wait_for(1);
        let warm = ramp(0);
        let n = SIZE as usize;
        assert_eq!(warm.len(), 3 * n);
        assert_eq!(warm[n - 1], 65535);
        assert!(warm[2 * n - 1] < 65535 && warm[3 * n - 1] < warm[2 * n - 1]);
        // A new temperature while on sends a less warm ramp.
        let _ = tx.send(Cmd::Config(Config { mode: Mode::On, temp: 5000, ..Config::default() }));
        WAKE.signal();
        wait_for(2);
        assert!(ramp(1)[3 * n - 1] > warm[3 * n - 1]);
        // Off: the control goes away, so the compositor puts its ramps back.
        let _ = tx.send(Cmd::Config(Config { mode: Mode::Off, ..Config::default() }));
        WAKE.signal();
        assert_eq!(client.join().unwrap(), Ok(false));
        wait_for(3);
        assert_eq!(log.lock().unwrap().get(2), Some(&Seen::Destroyed));
        assert_eq!(log.lock().unwrap().len(), 3);
    }
    #[test]
    fn contiguous_native_endian_ramps() {
        let bytes = table(3, 6500).unwrap();
        assert_eq!(bytes.len(), 18);
        for channel in bytes.chunks_exact(6) {
            assert_eq!(
                channel,
                [0u16, 32767, 65535]
                    .into_iter()
                    .flat_map(u16::to_ne_bytes)
                    .collect::<Vec<_>>()
            );
        }
        let warm = table(2, 3000).unwrap();
        let last = |i: usize| u16::from_ne_bytes([warm[i], warm[i + 1]]);
        assert!(last(2) > last(6) && last(6) > last(10));
        assert!(table(1, 4000).is_none());
    }
}
