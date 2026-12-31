//! The painter's process: its own connection to the compositor and a surface
//! over the still wallpaper of each monitor that changes, drawn by the GPU.
//!
//! The first frame is what was there, with both pictures already on the GPU
//! and the shader made: once the compositor has shown it, the time runs. From
//! there each frame is drawn when the compositor asks for the next one, and
//! nothing else wakes this up.

use std::collections::HashMap;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::time::{Duration, Instant};

use serde_json::json;
use wayland_client::protocol::{wl_buffer, wl_callback, wl_compositor, wl_output, wl_region, wl_registry, wl_surface};
use wayland_client::{delegate_noop, Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{zwp_linux_buffer_params_v1 as params, zwp_linux_dmabuf_feedback_v1 as feedback, zwp_linux_dmabuf_v1 as dmabuf};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};

use super::super::super::wl;
use super::gl::{self, Gl, Moment, Target, Texture};
use super::shaders::{self, Kind};
use super::{receive, send, Order, NAMESPACE};

/// The most it goes on from a frame to the next: after a stall it continues
/// where it was instead of jumping.
const JERK: Duration = Duration::from_millis(34);
/// A frame that nobody asks for in this long isn't seen: the screen is off or
/// something covers it all.
const UNSEEN: Duration = Duration::from_millis(400);
/// One that waits for somebody else (`Order::holds`) goes after this much of its first frame.
const HOLDS: Duration = Duration::from_millis(260);
/// Without an order, or a goodbye after the last one.
const ALONE: Duration = Duration::from_secs(10);
/// While something moves, the most that goes to the GPU before looking at it
/// again; and in one go.
const SLICE: Duration = Duration::from_millis(3);
const BYTES: usize = 1 << 20;
/// One on screen, one waiting, one to draw in.
const TARGETS: usize = 3;

/// The time of one monitor, in whole frames of it: the moment a frame is
/// asked for varies more than the moment it is shown.
struct Clock {
    period: f64,
    last: Option<Instant>,
    gone: f64,
    shown: f64,
}

impl Clock {
    fn new(period: Duration) -> Self {
        Self { period: period.as_secs_f64(), last: None, gone: 0.0, shown: 0.0 }
    }

    /// How long it has been going, for the frame that is drawn now. The first
    /// one already moves.
    fn frame(&mut self, now: Instant) -> Duration {
        let step = self.last.map_or(self.period, |l| (now - l).as_secs_f64().min(JERK.as_secs_f64()));
        self.last = Some(now);
        self.gone += step;
        // About a frame is a frame, and a little of what it was not: it stays
        // together with the time that goes by.
        let (due, period) = (self.gone - self.shown, self.period);
        self.shown += if (due - period).abs() < 0.75 * period { period + 0.1 * (due - period) } else { due.max(0.0) };
        Duration::from_secs_f64(self.shown)
    }
}

/// What it took, for the log (`NOSBAR_WALL_TRACE`).
#[derive(Default)]
struct Took {
    draws: Vec<f64>,
    gaps: Vec<f64>,
    last: Option<Instant>,
}

impl Took {
    fn say(&self, what: &str) {
        let sorted = |v: &[f64]| {
            let mut v = v.to_vec();
            v.sort_by(f64::total_cmp);
            v
        };
        let line = |v: &[f64]| match v.len() {
            0 => "-".to_owned(),
            n => format!("mean {:.2} p95 {:.2} max {:.2}", v.iter().sum::<f64>() / n as f64, v[n * 95 / 100], v[n - 1]),
        };
        eprintln!("wl transition {what}: {} frames; draw ms {}; between ms {}", self.draws.len(), line(&sorted(&self.draws)), line(&sorted(&self.gaps)));
    }
}

struct Buffer {
    target: Target,
    wl: wl_buffer::WlBuffer,
    /// The compositor has it.
    busy: bool,
}

/// A monitor that changes.
struct Scene {
    id: u32,
    output: String,
    wl: wl_surface::WlSurface,
    layer: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    viewport: wp_viewport::WpViewport,
    /// In logical pixels, once the compositor says it.
    logical: Option<(u32, u32)>,
    size: (u32, u32),
    old: Texture,
    new: Texture,
    centre: Option<(f32, f32)>,
    buffers: Vec<Buffer>,
    clock: Clock,
    /// The last moment that was drawn, 0 to 1 and with its curve.
    p: f32,
    /// The first frame of this order is drawn; the last one is.
    begun: bool,
    ended: bool,
    /// When the frame that is waiting was sent.
    asked: Option<Instant>,
    took: Took,
}

impl Scene {
    fn moment(&self, order: &Order, p: f32) -> Moment {
        let (w, h) = self.logical.map_or((self.size.0 as f32, self.size.1 as f32), |(w, h)| (w as f32, h as f32));
        Moment { p, seed: order.seed, size: (w, h), dir: order.dir, centre: self.centre.unwrap_or((w / 2.0, h / 2.0)) }
    }

    fn destroy(self, gl: &Gl) {
        self.viewport.destroy();
        self.layer.destroy();
        self.wl.destroy();
        for b in self.buffers {
            b.wl.destroy();
            gl.drop_target(b.target);
        }
        gl.drop_texture(self.old);
        gl.drop_texture(self.new);
    }
}

/// An order whose pictures are on their way to the GPU.
struct Coming {
    order: Order,
    kind: &'static Kind,
    loads: Vec<Load>,
    since: Instant,
}

struct Load {
    output: String,
    /// What it will show; or what it shows.
    new: bool,
    texture: Texture,
    width: u32,
    bytes: Map,
    /// How many are there.
    done: usize,
}

struct Screen {
    wl: wl_output::WlOutput,
    name: String,
    period: Duration,
}

#[derive(Default)]
struct State {
    compositor: Option<wl_compositor::WlCompositor>,
    layer_shell: Option<zwlr_layer_shell_v1::ZwlrLayerShellV1>,
    viewporter: Option<wp_viewporter::WpViewporter>,
    dmabuf: Option<dmabuf::ZwpLinuxDmabufV1>,
    /// Which GPU the compositor draws with, and how it takes our pixels.
    device: Option<u64>,
    table: Vec<(u32, u64)>,
    modifiers: Vec<u64>,
    screens: HashMap<u32, Screen>,
    coming: Option<Coming>,
    scenes: Vec<Scene>,
    next_id: u32,
    order: Option<(Order, &'static Kind)>,
    /// All of them have shown their first frame.
    going: bool,
    /// It was said that it is there.
    told: bool,
    /// It was said that they set off.
    said: bool,
    /// Since when they could, and the order that was told to.
    held: Option<Instant>,
    free_to_go: u64,
    trace: bool,
}

pub fn run(first: &str, sock: &OwnedFd) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let mut queue = conn.new_event_queue::<State>();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());
    let mut st = State { trace: std::env::var_os("NOSBAR_WALL_TRACE").is_some(), ..State::default() };
    // The globals, and then what they say of themselves.
    for _ in 0..2 {
        queue.roundtrip(&mut st).map_err(|e| e.to_string())?;
    }
    let since = Instant::now();
    let mut gl = Gl::new(st.device.ok_or("the compositor takes no buffers of the GPU")?)?;
    let who = gl.renderer();
    if ["llvmpipe", "softpipe", "swrast"].iter().any(|n| who.contains(n)) {
        return Err(format!("{who} is not a GPU"));
    }
    if let Some(kind) = shaders::kind(first) {
        gl.prepare(kind)?;
    }
    if st.trace {
        eprintln!("wl transition: {who} ready in {:.0} ms", since.elapsed().as_secs_f64() * 1e3);
    }
    let mut alone = Instant::now();
    loop {
        if st.step(&gl, &qh)? {
            alone = Instant::now();
            let seq = st.order.as_ref().map_or(0, |o| o.0.seq);
            send(sock, &json!({"there": seq}), &[]).map_err(|e| e.to_string())?;
        }
        if st.going && !std::mem::replace(&mut st.said, true) {
            let seq = st.order.as_ref().map_or(0, |o| o.0.seq);
            send(sock, &json!({"begins": seq}), &[]).map_err(|e| e.to_string())?;
        }
        let loading = st.load(&mut gl, &qh)?;
        let until = st.scenes.iter().filter_map(|s| s.asked.map(|a| a + UNSEEN)).min();
        // Nobody to wait for: the bar speaks next.
        let until = until.unwrap_or(alone + ALONE);
        let until = st.held.filter(|_| !st.going).map_or(until, |t| until.min(t + HOLDS));
        let wait = if loading { 0 } else { until.saturating_duration_since(Instant::now()).as_millis() as i32 + 1 };
        if wl::wait(&queue, sock.as_raw_fd(), wait)? {
            // The bar is done with it, or isn't there any more.
            let Some((words, pictures)) = receive(sock).map_err(|e| e.to_string())? else { break };
            if let Some(order) = Order::parse(&words) {
                st.begin(&gl, order, pictures)?;
                alone = Instant::now();
            } else if let Some(seq) = words["go"].as_u64() {
                st.free_to_go = seq;
            }
        } else if !loading && st.scenes.iter().all(|s| s.asked.is_none()) && alone.elapsed() > ALONE {
            return Err("nobody answers".into());
        }
        queue.dispatch_pending(&mut st).map_err(|e| e.to_string())?;
    }
    for s in std::mem::take(&mut st.scenes) {
        st.say(&s);
        s.destroy(&gl);
    }
    queue.roundtrip(&mut st).map_err(|e| e.to_string())?;
    Ok(())
}

impl State {
    fn say(&self, s: &Scene) {
        if let (true, Some((o, _))) = (self.trace, &self.order) {
            s.took.say(&format!("{} {} {}x{}", o.kind, s.output, s.size.0, s.size.1));
        }
    }

    /// Another change: its pictures start to go to the GPU, and what is on
    /// goes on until they are there.
    fn begin(&mut self, gl: &Gl, order: Order, pictures: Vec<OwnedFd>) -> Result<(), String> {
        let kind = shaders::kind(&order.kind).ok_or("no such transition")?;
        if pictures.len() != order.places.len() * 2 {
            return Err("pictures are missing".into());
        }
        // One that didn't get to start.
        for l in self.coming.take().into_iter().flat_map(|c| c.loads) {
            gl.drop_texture(l.texture);
        }
        let mut loads = Vec::new();
        for (place, two) in order.places.iter().zip(pictures.chunks(2)) {
            for (new, fd) in [(false, &two[0]), (true, &two[1])] {
                if new || !self.scenes.iter().any(|s| s.output == place.output && s.size == place.size) {
                    let bytes = Map::of(fd, place.size)?;
                    loads.push(Load { output: place.output.clone(), new, texture: gl.texture(place.size, true), width: place.size.0, bytes, done: 0 });
                }
            }
        }
        self.coming = Some(Coming { order, kind, loads, since: Instant::now() });
        Ok(())
    }

    /// Some more of the pictures. True while there is more to do.
    fn load(&mut self, gl: &mut Gl, qh: &QueueHandle<Self>) -> Result<bool, String> {
        let Some(mut c) = self.coming.take() else { return Ok(false) };
        let since = Instant::now();
        while let Some(l) = c.loads.iter_mut().find(|l| l.done < l.bytes.bytes().len()) {
            let row = l.width as usize * 4;
            let to = (l.done + (BYTES / row).max(1) * row).min(l.bytes.bytes().len());
            gl.rows(&l.texture, l.width, (l.done / row) as u32, &l.bytes.bytes()[l.done..to]);
            l.done = to;
            if self.going && since.elapsed() > SLICE {
                self.coming = Some(c);
                return Ok(true);
            }
        }
        self.enter(gl, qh, c)?;
        Ok(true)
    }

    /// It starts: from the pictures it brought, or from what is on screen if
    /// this is in the middle of another one.
    fn enter(&mut self, gl: &mut Gl, qh: &QueueHandle<Self>, coming: Coming) -> Result<(), String> {
        let Coming { order, kind, mut loads, since } = coming;
        let loaded = since.elapsed();
        let before = std::mem::take(&mut self.scenes);
        let mut scenes = Vec::new();
        let (stay, go): (Vec<_>, Vec<_>) =
            before.into_iter().partition(|s| order.places.iter().any(|p| p.output == s.output && p.size == s.size));
        for s in go {
            s.destroy(gl);
        }
        // With the shader it had.
        for mut s in stay {
            if let (Some((last, _)), true) = (&self.order, s.p > 0.0) {
                let now = gl.keep(s.size, &s.old, &s.new, &s.moment(last, s.p))?;
                gl.drop_texture(std::mem::replace(&mut s.old, now));
            }
            scenes.push(s);
        }
        gl.prepare(kind)?;
        for place in &order.places {
            let mut take = |new: bool| {
                let i = loads.iter().position(|l| l.new == new && l.output == place.output)?;
                Some(loads.swap_remove(i).texture)
            };
            let (old, Some(new)) = (take(false), take(true)) else { continue };
            if let Some(s) = scenes.iter_mut().find(|s| s.output == place.output) {
                gl.drop_texture(std::mem::replace(&mut s.new, new));
                (s.centre, s.p, s.begun, s.ended) = (place.centre, 0.0, false, false);
                s.clock = Clock::new(Duration::from_secs_f64(s.clock.period));
                continue;
            }
            // It was not seen, and it is over by now.
            let Some(old) = old else {
                gl.drop_texture(new);
                continue;
            };
            match self.scene(qh, place, old, new) {
                Ok(s) => scenes.push(s),
                // Unplugged meanwhile.
                Err((old, new)) => {
                    gl.drop_texture(old);
                    gl.drop_texture(new);
                }
            }
        }
        for l in loads {
            gl.drop_texture(l.texture);
        }
        if self.trace {
            let ms = |d: Duration| d.as_secs_f64() * 1e3;
            eprintln!("wl transition {}: pictures there in {:.1} ms, begins {:.1} later", kind.name, ms(loaded), ms(since.elapsed() - loaded));
        }
        (self.scenes, self.going, self.told, self.said, self.held) = (scenes, false, false, false, None);
        self.order = Some((order, kind));
        Ok(())
    }

    fn scene(&mut self, qh: &QueueHandle<Self>, place: &super::Place, old: Texture, new: Texture) -> Result<Scene, (Texture, Texture)> {
        let screen = self.screens.values().find(|s| s.name == place.output);
        let (Some(screen), Some(compositor), Some(shell), Some(viewporter)) = (screen, &self.compositor, &self.layer_shell, &self.viewporter) else {
            return Err((old, new));
        };
        let id = self.next_id;
        self.next_id += 1;
        let wl = compositor.create_surface(qh, ());
        let layer = shell.get_layer_surface(&wl, Some(&screen.wl), zwlr_layer_shell_v1::Layer::Background, NAMESPACE.into(), qh, id);
        use zwlr_layer_surface_v1::Anchor;
        layer.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(zwlr_layer_surface_v1::KeyboardInteractivity::None);
        // Clicks on the desktop go to the compositor, and it hides what is
        // behind.
        let nothing = compositor.create_region(qh, ());
        wl.set_input_region(Some(&nothing));
        nothing.destroy();
        let all = compositor.create_region(qh, ());
        all.add(0, 0, i32::MAX, i32::MAX);
        wl.set_opaque_region(Some(&all));
        all.destroy();
        let viewport = viewporter.get_viewport(&wl, qh, ());
        wl.commit();
        Ok(Scene {
            id,
            output: place.output.clone(),
            wl,
            layer,
            viewport,
            logical: None,
            size: place.size,
            old,
            new,
            centre: place.centre,
            buffers: Vec::new(),
            clock: Clock::new(screen.period),
            p: 0.0,
            begun: false,
            ended: false,
            // Its size comes at once, or it isn't seen either.
            asked: Some(Instant::now()),
            took: Took::default(),
        })
    }

    /// Draw what is due. True when it just got to the end on every monitor.
    fn step(&mut self, gl: &Gl, qh: &QueueHandle<Self>) -> Result<bool, String> {
        let Some((order, kind)) = self.order.take() else { return Ok(false) };
        let now = Instant::now();
        let (unseen, seen): (Vec<_>, Vec<_>) = std::mem::take(&mut self.scenes).into_iter().partition(|s| s.asked.is_some_and(|a| now > a + UNSEEN));
        self.scenes = seen;
        for s in unseen {
            if self.trace {
                eprintln!("wl transition: {} is not seen", s.output);
            }
            s.destroy(gl);
        }
        if !self.going && self.scenes.iter().all(|s| s.begun && s.asked.is_none()) {
            let since = *self.held.get_or_insert(now);
            self.going = !order.holds || self.free_to_go == order.seq || now >= since + HOLDS;
        }
        let mut i = 0;
        while i < self.scenes.len() {
            let s = &self.scenes[i];
            i += 1;
            if s.asked.is_some() || s.logical.is_none() || s.ended || (s.begun && !self.going) {
                continue;
            }
            let Some(free) = self.free(gl, qh, i - 1)? else { continue };
            let s = &mut self.scenes[i - 1];
            let t = match s.begun {
                false => 0.0,
                true => s.clock.frame(Instant::now()).as_secs_f64() / f64::from(order.ms.max(1)) * 1e3,
            };
            s.p = kind.curve.at(t) as f32;
            (s.begun, s.ended) = (true, t >= 1.0);
            let since = Instant::now();
            gl.draw(&s.buffers[free].target, &s.old, &s.new, &s.moment(&order, s.p))?;
            if self.trace {
                s.took.draws.push(since.elapsed().as_secs_f64() * 1e3);
            }
            let b = &mut s.buffers[free];
            b.busy = true;
            s.wl.attach(Some(&b.wl), 0, 0);
            s.wl.damage_buffer(0, 0, s.size.0 as i32, s.size.1 as i32);
            s.wl.frame(qh, s.id);
            s.wl.commit();
            s.asked = Some(Instant::now());
        }
        let there = !self.told && self.scenes.iter().all(|s| s.ended && s.asked.is_none());
        self.told |= there;
        self.order = Some((order, kind));
        Ok(there)
    }

    /// A buffer of that scene that the compositor doesn't have.
    fn free(&mut self, gl: &Gl, qh: &QueueHandle<Self>, scene: usize) -> Result<Option<usize>, String> {
        let s = &mut self.scenes[scene];
        if let Some(i) = s.buffers.iter().position(|b| !b.busy) {
            return Ok(Some(i));
        }
        if s.buffers.len() == TARGETS {
            return Ok(None);
        }
        let dmabuf = self.dmabuf.as_ref().ok_or("no dmabuf")?;
        let target = gl.target(s.size, &self.modifiers)?;
        let (modifier, planes) = gl.planes(&target)?;
        let p = dmabuf.create_params(qh, ());
        for (i, plane) in planes.iter().enumerate() {
            p.add(plane.fd.as_fd(), i as u32, plane.offset, plane.stride, (modifier >> 32) as u32, modifier as u32);
        }
        let (w, h) = (s.size.0 as i32, s.size.1 as i32);
        let wl = p.create_immed(w, h, gl::XRGB, params::Flags::empty(), qh, (s.id, s.buffers.len()));
        p.destroy();
        s.buffers.push(Buffer { target, wl, busy: false });
        Ok(Some(s.buffers.len() - 1))
    }

    fn scene_of(&mut self, id: u32) -> Option<&mut Scene> {
        self.scenes.iter_mut().find(|s| s.id == id)
    }
}

/// A picture that came as a file descriptor.
struct Map(*mut libc::c_void, usize);

impl Map {
    fn of(fd: &OwnedFd, (w, h): (u32, u32)) -> Result<Self, String> {
        let len = w as usize * h as usize * 4;
        // SAFETY: only read, and unmapped once. The bar never makes a picture
        // smaller; shorter than it says is not mapped at all.
        unsafe {
            let mut st: libc::stat = std::mem::zeroed();
            if len == 0 || libc::fstat(fd.as_raw_fd(), &mut st) < 0 || (st.st_size as usize) < len {
                return Err("a picture is not whole".into());
            }
            let p = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_SHARED, fd.as_raw_fd(), 0);
            if p == libc::MAP_FAILED {
                return Err(std::io::Error::last_os_error().to_string());
            }
            Ok(Self(p, len))
        }
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: mapped until this is dropped.
        unsafe { std::slice::from_raw_parts(self.0.cast(), self.1) }
    }
}

impl Drop for Map {
    fn drop(&mut self) {
        // SAFETY: what `of` mapped.
        unsafe { libc::munmap(self.0, self.1) };
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(st: &mut Self, reg: &wl_registry::WlRegistry, ev: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        match ev {
            wl_registry::Event::Global { name, interface, version } => match interface.as_str() {
                "wl_compositor" if version >= 4 => st.compositor = Some(reg.bind(name, 4, qh, ())),
                "zwlr_layer_shell_v1" => st.layer_shell = Some(reg.bind(name, version.min(4), qh, ())),
                "wp_viewporter" => st.viewporter = Some(reg.bind(name, 1, qh, ())),
                // v4 says which GPU it is.
                "zwp_linux_dmabuf_v1" if version >= 4 => {
                    let d: dmabuf::ZwpLinuxDmabufV1 = reg.bind(name, 4, qh, ());
                    d.get_default_feedback(qh, ());
                    st.dmabuf = Some(d);
                }
                // v4 says its name.
                "wl_output" if version >= 4 => {
                    let wl = reg.bind(name, 4, qh, name);
                    st.screens.insert(name, Screen { wl, name: String::new(), period: Duration::from_secs_f64(1.0 / 60.0) });
                }
                _ => {}
            },
            wl_registry::Event::GlobalRemove { name } => {
                st.screens.remove(&name);
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, u32> for State {
    fn event(st: &mut Self, _: &wl_output::WlOutput, ev: wl_output::Event, g: &u32, _: &Connection, _: &QueueHandle<Self>) {
        let Some(s) = st.screens.get_mut(g) else { return };
        match ev {
            wl_output::Event::Name { name } => s.name = name,
            wl_output::Event::Mode { flags: WEnum::Value(f), refresh, .. } if f.contains(wl_output::Mode::Current) && refresh > 1000 => {
                s.period = Duration::from_secs_f64(1000.0 / f64::from(refresh));
            }
            _ => {}
        }
    }
}

impl Dispatch<feedback::ZwpLinuxDmabufFeedbackV1, ()> for State {
    fn event(st: &mut Self, _: &feedback::ZwpLinuxDmabufFeedbackV1, ev: feedback::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match ev {
            feedback::Event::FormatTable { fd, size } => {
                let mut bytes = vec![0; size as usize];
                use std::os::unix::fs::FileExt;
                if std::fs::File::from(fd).read_exact_at(&mut bytes, 0).is_ok() {
                    let word = |b: &[u8]| u32::from_ne_bytes([b[0], b[1], b[2], b[3]]);
                    let long = |b: &[u8]| u64::from(word(b)) | u64::from(word(&b[4..])) << 32;
                    st.table = bytes.chunks_exact(16).map(|e| (word(e), long(&e[8..]))).collect();
                }
            }
            feedback::Event::MainDevice { device } => st.device = device.try_into().ok().map(u64::from_ne_bytes),
            feedback::Event::TrancheFormats { indices } => {
                for i in indices.chunks_exact(2).map(|b| u16::from_ne_bytes([b[0], b[1]])) {
                    if let Some((gl::XRGB, m)) = st.table.get(i as usize) {
                        if !st.modifiers.contains(m) {
                            st.modifiers.push(*m);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, u32> for State {
    fn event(st: &mut Self, layer: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, ev: zwlr_layer_surface_v1::Event, id: &u32, _: &Connection, _: &QueueHandle<Self>) {
        match ev {
            zwlr_layer_surface_v1::Event::Configure { serial, width, height } => {
                layer.ack_configure(serial);
                if let Some(s) = st.scene_of(*id).filter(|_| width > 0 && height > 0) {
                    if s.logical.is_none() {
                        s.asked = None;
                    }
                    s.logical = Some((width, height));
                    s.viewport.set_destination(width as i32, height as i32);
                }
            }
            // Its monitor went away: as if nobody saw it.
            zwlr_layer_surface_v1::Event::Closed => {
                if let Some(s) = st.scene_of(*id) {
                    s.asked = Instant::now().checked_sub(2 * UNSEEN);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_callback::WlCallback, u32> for State {
    fn event(st: &mut Self, _: &wl_callback::WlCallback, ev: wl_callback::Event, id: &u32, _: &Connection, _: &QueueHandle<Self>) {
        let (wl_callback::Event::Done { .. }, trace) = (ev, st.trace) else { return };
        if let Some(s) = st.scene_of(*id) {
            s.asked = None;
            if trace {
                let now = Instant::now();
                if let Some(last) = s.took.last.replace(now) {
                    s.took.gaps.push((now - last).as_secs_f64() * 1e3);
                }
            }
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, (u32, usize)> for State {
    fn event(st: &mut Self, _: &wl_buffer::WlBuffer, ev: wl_buffer::Event, (id, i): &(u32, usize), _: &Connection, _: &QueueHandle<Self>) {
        if let (wl_buffer::Event::Release, Some(s)) = (ev, st.scene_of(*id)) {
            if let Some(b) = s.buffers.get_mut(*i) {
                b.busy = false;
            }
        }
    }
}

delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_region::WlRegion);
delegate_noop!(State: ignore zwlr_layer_shell_v1::ZwlrLayerShellV1);
delegate_noop!(State: ignore wp_viewporter::WpViewporter);
delegate_noop!(State: ignore wp_viewport::WpViewport);
delegate_noop!(State: ignore dmabuf::ZwpLinuxDmabufV1);
delegate_noop!(State: ignore params::ZwpLinuxBufferParamsV1);

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Duration = Duration::from_micros(16_667);

    #[test]
    fn frames_go_at_the_pace_of_the_monitor() {
        let mut c = Clock::new(FRAME);
        let start = Instant::now();
        let (mut now, mut last) = (start, c.frame(start));
        assert_eq!(last.as_micros() / 100, 166);
        // Asked for a little sooner or later: about the same step.
        for late in [-3000i64, 4000, 0, 2500, -4000, 1000, 5000, -5000].repeat(20) {
            now += FRAME;
            let at = if late < 0 { now - Duration::from_micros(-late as u64) } else { now + Duration::from_micros(late as u64) };
            let t = c.frame(at);
            assert!((t - last).abs_diff(FRAME) < Duration::from_micros(1200), "{:?}", t - last);
            last = t;
        }
        // And all together, the time that went by.
        assert!(last.abs_diff(now - start + FRAME) < Duration::from_millis(3), "{last:?} in {:?}", now - start);
        // One was lost: two steps.
        now += FRAME;
        last = c.frame(now);
        now += 2 * FRAME;
        let t = c.frame(now);
        assert!((t - last).abs_diff(2 * FRAME) < Duration::from_millis(3), "{:?}", t - last);
        // A stall doesn't count.
        now += Duration::from_secs(2);
        assert!(c.frame(now) - t <= JERK + Duration::from_millis(3));
    }

    #[test]
    fn the_time_never_goes_back_nor_ahead() {
        let mut c = Clock::new(Duration::from_micros(4167));
        let (mut now, mut last, mut gone) = (Instant::now(), Duration::ZERO, Duration::ZERO);
        // Twice as fast as it said, and then much slower.
        for us in std::iter::repeat_n(2000, 200).chain(std::iter::repeat_n(30_000, 20)) {
            let at = c.frame(now);
            assert!(at >= last && at <= gone + 2 * Duration::from_micros(4167), "{at:?} after {last:?}, in {gone:?}");
            last = at;
            now += Duration::from_micros(us);
            gone += Duration::from_micros(us);
        }
        assert!(gone - last < Duration::from_millis(40));
    }

    #[test]
    fn a_picture_is_read_whole_or_not_at_all() {
        let fd: OwnedFd = wl::memfd(&[7; 2 * 3 * 4]).unwrap().into();
        assert_eq!(Map::of(&fd, (2, 3)).unwrap().bytes(), [7; 24]);
        assert!(Map::of(&fd, (2, 4)).is_err() && Map::of(&fd, (0, 4)).is_err());
    }
}
