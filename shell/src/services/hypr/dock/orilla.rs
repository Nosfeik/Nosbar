//! The edge the dock is on, apart from its window: the room it takes from the
//! windows while it is pinned, monitor by monitor, and a strip of one clear
//! pixel that feels the pointer push against the edge while it is hidden.
//!
//! The strip takes the pointer, so what it does past the edge still comes
//! (`relative-pointer`): that is a push, and resting there is not. As with
//! Dash to Dock's pressure, it has to go `PUSH` px towards the edge in
//! `WITHIN`. Without a push (`dock.push` off) staying `WITHIN` is enough.
//! Then the UI hears `dock push OUTPUT`.
//!
//! Where another monitor is past that edge there is nothing to push against,
//! the pointer goes on to it: there the strip is `WIDE` and staying on it is
//! enough. Going by is not staying.
//!
//! A client of its own because it is not the UI's to do: nothing here is
//! drawn, and it only lives while there is a dock.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use wayland_client::protocol::{wl_buffer, wl_compositor, wl_output, wl_pointer, wl_region, wl_registry, wl_seat, wl_surface};
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::relative_pointer::zv1::client::{zwp_relative_pointer_manager_v1 as relatives, zwp_relative_pointer_v1 as relative};
use wayland_protocols::wp::single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1 as pixels;
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1 as shell, zwlr_layer_surface_v1 as layer};

use super::super::super::wl;
use super::lock;
use crate::ui::Side;

/// The threshold, close to Dash to Dock's, and how long it has to get there.
const PUSH: f64 = 30.0;
const WITHIN: Duration = Duration::from_millis(250);
/// px of the strip where the edge is not an end for the pointer.
const WIDE: u32 = 3;

/// What the dock needs of its edge.
#[derive(Clone, Debug, PartialEq)]
pub struct Want {
    pub edge: Side,
    /// px it keeps the windows off, by output.
    pub room: BTreeMap<String, u32>,
    /// Where it waits to be called.
    pub feel: BTreeSet<String>,
    /// Of those, the ones with another monitor past the edge.
    pub open: BTreeSet<String>,
    /// It has to be pushed for.
    pub push: bool,
}

impl Default for Want {
    fn default() -> Self {
        Self { edge: Side::Bottom, room: BTreeMap::new(), feel: BTreeSet::new(), open: BTreeSet::new(), push: true }
    }
}

struct Hands {
    want: Want,
    /// The thread is there, and wakes up with this.
    wake: Option<UnixStream>,
}
static HANDS: Mutex<Option<Hands>> = Mutex::new(None);

/// From now on. Cheap when nothing changed.
pub fn set(want: Want) {
    let mut h = lock(&HANDS);
    let h = h.get_or_insert_with(|| Hands { want: Want::default(), wake: None });
    if h.want == want {
        return;
    }
    let nothing = want.room.is_empty() && want.feel.is_empty();
    h.want = want;
    if let Some(w) = h.wake.as_mut() {
        let _ = w.write(&[1]);
    } else if !nothing && !cfg!(test) {
        match UnixStream::pair() {
            Ok((ours, theirs)) => {
                h.wake = Some(ours);
                let run = move || {
                    if let Err(e) = work(theirs) {
                        eprintln!("nosbar: dock: edge: {e}");
                    }
                    if let Some(h) = lock(&HANDS).as_mut() {
                        h.wake = None;
                    }
                };
                let _ = std::thread::Builder::new().name("dock edge".into()).spawn(run);
            }
            Err(e) => eprintln!("nosbar: dock: edge: {e}"),
        }
    }
}

fn want() -> Want {
    lock(&HANDS).as_ref().map_or_else(Want::default, |h| h.want.clone())
}

// ---------------------------------------------------------------- pushing

/// What the pointer pushed lately.
#[derive(Default)]
struct Push {
    all: VecDeque<(Instant, f64)>,
}

impl Push {
    /// It moved `by` towards the edge (and `along` it): that is enough.
    fn more(&mut self, by: f64, along: f64, now: Instant) -> bool {
        // Going along the edge is not pushing, nor is leaving it.
        if by > 0.0 && along.abs() <= by {
            self.all.push_back((now, by));
        } else if by < 0.0 {
            self.all.clear();
        }
        self.all.retain(|(t, _)| now.saturating_duration_since(*t) <= WITHIN);
        self.all.iter().map(|(_, by)| by).sum::<f64>() >= PUSH
    }
}

/// How much of a movement goes towards `edge`, and along it.
fn towards(edge: Side, (dx, dy): (f64, f64)) -> (f64, f64) {
    match edge {
        Side::Top => (-dy, dx),
        Side::Bottom => (dy, dx),
        Side::Left => (-dx, dy),
        Side::Right => (dx, dy),
    }
}

// ---------------------------------------------------------------- the client

struct Layer {
    surface: wl_surface::WlSurface,
    role: layer::ZwlrLayerSurfaceV1,
    view: Option<wp_viewport::WpViewport>,
    output: String,
    edge: Side,
    /// px it takes; None: it is the strip.
    zone: Option<u32>,
    /// `WIDE`: the pointer can go on past the edge.
    wide: bool,
    feels: bool,
}

impl Layer {
    fn destroy(&self) {
        if let Some(v) = &self.view {
            v.destroy();
        }
        self.role.destroy();
        self.surface.destroy();
    }
}

#[derive(Default)]
struct State {
    compositor: Option<wl_compositor::WlCompositor>,
    shell: Option<shell::ZwlrLayerShellV1>,
    pixels: Option<pixels::WpSinglePixelBufferManagerV1>,
    viewporter: Option<wp_viewporter::WpViewporter>,
    relatives: Option<relatives::ZwpRelativePointerManagerV1>,
    pixel: Option<wl_buffer::WlBuffer>,
    /// The seat's pointer and what it does past the edges.
    pointer: Option<(wl_pointer::WlPointer, Option<relative::ZwpRelativePointerV1>)>,
    outputs: HashMap<u32, (wl_output::WlOutput, String)>,
    layers: Vec<Layer>,
    /// The strip under the pointer, since when.
    on: Option<(String, Edge)>,
    push: Push,
    /// Outputs where it was pushed.
    called: Vec<String>,
}

#[derive(Clone, Copy)]
struct Edge {
    side: Side,
    since: Instant,
}

fn work(mut wake: UnixStream) -> Result<(), String> {
    wake.set_nonblocking(true).map_err(|e| e.to_string())?;
    let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let mut queue: EventQueue<State> = conn.new_event_queue();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());
    let mut st = State::default();
    for _ in 0..2 {
        queue.roundtrip(&mut st).map_err(|e| e.to_string())?;
    }
    st.pixel = st.pixels.as_ref().map(|p| p.create_u32_rgba_buffer(0, 0, 0, 0, &qh, ()));
    if st.shell.is_none() || st.pixel.is_none() || st.viewporter.is_none() {
        return Err("no layer shell".into());
    }
    let mut had = Want::default();
    loop {
        let now = want();
        st.follow(&now, &qh);
        had.clone_from(&now);
        // Until something comes; or, resting on the strip, until it is enough.
        let stays = |o: &String| !had.push || st.relatives.is_none() || had.open.contains(o);
        let rests = st.on.as_ref().filter(|(o, _)| stays(o)).map(|(_, e)| WITHIN.saturating_sub(e.since.elapsed()));
        let ms = rests.map_or(-1, |t| t.as_millis() as i32 + 1);
        wl::wait(&queue, wake.as_raw_fd(), ms)?;
        queue.dispatch_pending(&mut st).map_err(|e| e.to_string())?;
        let mut dump = [0u8; 64];
        while wake.read(&mut dump).is_ok_and(|n| n == dump.len()) {}
        if rests.is_some() && st.on.as_ref().is_some_and(|(_, e)| e.since.elapsed() >= WITHIN) {
            if let Some((o, _)) = st.on.take() {
                st.called.push(o);
            }
        }
        for o in std::mem::take(&mut st.called) {
            // Its answer is the next `want`.
            let (tx, _) = std::sync::mpsc::channel();
            crate::bus::command(vec!["dock".into(), "push".into(), o], tx);
        }
    }
}

impl State {
    /// The layers there have to be.
    fn follow(&mut self, want: &Want, qh: &QueueHandle<Self>) {
        let outputs: Vec<String> = self.outputs.values().map(|(_, n)| n.clone()).collect();
        // One that is on has the width it had: hidden, nobody says it is not.
        let wide = |l: &Layer| l.zone.is_some() || !want.feel.contains(&l.output) || l.wide == want.open.contains(&l.output);
        let there = |l: &Layer| l.edge == want.edge && outputs.contains(&l.output) && wide(l);
        self.layers.retain(|l| {
            let stays = there(l) && (l.zone.is_none() || want.room.get(&l.output).is_some_and(|z| *z > 0));
            if !stays {
                l.destroy();
            }
            stays
        });
        for (name, zone) in want.room.iter().filter(|(n, z)| **z > 0 && outputs.contains(n)) {
            match self.layers.iter_mut().find(|l| l.zone.is_some() && l.output == *name) {
                Some(l) if l.zone == Some(*zone) => {}
                Some(l) => {
                    l.zone = Some(*zone);
                    l.role.set_exclusive_zone(*zone as i32);
                    l.surface.commit();
                }
                None => self.open(name, want.edge, Some(*zone), false, qh),
            }
        }
        for name in &want.feel {
            if outputs.contains(name) && !self.layers.iter().any(|l| l.zone.is_none() && l.output == *name) {
                self.open(name, want.edge, None, want.open.contains(name), qh);
            }
        }
        // The strip stays there, but it lets the pointer through to the dock.
        let Some(c) = &self.compositor else { return };
        for l in self.layers.iter_mut().filter(|l| l.zone.is_none()) {
            let feels = want.feel.contains(&l.output);
            if l.feels != feels {
                l.feels = feels;
                let r = c.create_region(qh, ());
                if feels {
                    r.add(0, 0, i32::MAX, i32::MAX);
                }
                l.surface.set_input_region(Some(&r));
                r.destroy();
                l.surface.commit();
                if self.on.as_ref().is_some_and(|(o, _)| *o == l.output) && !feels {
                    self.on = None;
                }
            }
        }
    }

    fn open(&mut self, name: &str, edge: Side, zone: Option<u32>, wide: bool, qh: &QueueHandle<Self>) {
        use layer::Anchor;
        let (Some(c), Some(shell), Some(views)) = (&self.compositor, &self.shell, &self.viewporter) else { return };
        let Some((output, _)) = self.outputs.values().find(|(_, n)| n == name) else { return };
        let surface = c.create_surface(qh, ());
        let (level, space) = if zone.is_some() { (shell::Layer::Bottom, "nosbar-room") } else { (shell::Layer::Top, "nosbar-dock") };
        let role = shell.get_layer_surface(&surface, Some(output), level, space.into(), qh, surface.id());
        let own = match edge {
            Side::Left => Anchor::Left,
            Side::Right => Anchor::Right,
            Side::Top => Anchor::Top,
            Side::Bottom => Anchor::Bottom,
        };
        let flat = matches!(edge, Side::Top | Side::Bottom);
        let view = Some(views.get_viewport(&surface, qh, ()));
        if let Some(zone) = zone {
            // One pixel in the middle: another layer would find itself short.
            role.set_anchor(own);
            role.set_size(1, 1);
            role.set_exclusive_zone(zone as i32);
            let r = c.create_region(qh, ());
            surface.set_input_region(Some(&r));
            r.destroy();
        } else {
            role.set_anchor(own | if flat { Anchor::Left | Anchor::Right } else { Anchor::Top | Anchor::Bottom });
            let deep = if wide { WIDE } else { 1 };
            role.set_size(if flat { 0 } else { deep }, if flat { deep } else { 0 });
            role.set_exclusive_zone(-1);
        }
        role.set_keyboard_interactivity(layer::KeyboardInteractivity::None);
        surface.commit();
        self.layers.push(Layer { surface, role, view, output: name.to_owned(), edge, zone, wide, feels: true });
    }

    fn name(&mut self, id: u32, name: String) {
        if let Some(o) = self.outputs.get_mut(&id) {
            o.1 = name;
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(st: &mut Self, r: &wl_registry::WlRegistry, e: wl_registry::Event, (): &(), _: &Connection, qh: &QueueHandle<Self>) {
        match e {
            wl_registry::Event::Global { name, interface, version } => match interface.as_str() {
                "wl_compositor" => st.compositor = Some(r.bind(name, version.min(4), qh, ())),
                "zwlr_layer_shell_v1" => st.shell = Some(r.bind(name, version.min(4), qh, ())),
                "wp_single_pixel_buffer_manager_v1" => st.pixels = Some(r.bind(name, 1, qh, ())),
                "wp_viewporter" => st.viewporter = Some(r.bind(name, 1, qh, ())),
                "zwp_relative_pointer_manager_v1" => st.relatives = Some(r.bind(name, 1, qh, ())),
                "wl_seat" => {
                    r.bind::<wl_seat::WlSeat, _, _>(name, version.min(5), qh, ());
                }
                // From 4 on it says its name.
                "wl_output" if version >= 4 => {
                    st.outputs.insert(name, (r.bind(name, 4, qh, name), String::new()));
                }
                _ => {}
            },
            wl_registry::Event::GlobalRemove { name } => {
                if let Some((o, gone)) = st.outputs.remove(&name) {
                    o.release();
                    st.layers.retain(|l| {
                        if l.output == gone {
                            l.destroy();
                        }
                        l.output != gone
                    });
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, u32> for State {
    fn event(st: &mut Self, _: &wl_output::WlOutput, e: wl_output::Event, id: &u32, _: &Connection, _: &QueueHandle<Self>) {
        if let wl_output::Event::Name { name } = e {
            st.name(*id, name);
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(st: &mut Self, seat: &wl_seat::WlSeat, e: wl_seat::Event, (): &(), _: &Connection, qh: &QueueHandle<Self>) {
        let wl_seat::Event::Capabilities { capabilities: WEnum::Value(c) } = e else { return };
        let has = c.contains(wl_seat::Capability::Pointer);
        if has && st.pointer.is_none() {
            let p = seat.get_pointer(qh, ());
            let past = st.relatives.as_ref().map(|m| m.get_relative_pointer(&p, qh, ()));
            st.pointer = Some((p, past));
        } else if !has {
            if let Some((p, past)) = st.pointer.take() {
                if let Some(r) = past {
                    r.destroy();
                }
                p.release();
            }
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for State {
    fn event(st: &mut Self, _: &wl_pointer::WlPointer, e: wl_pointer::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        match e {
            wl_pointer::Event::Enter { surface, .. } => {
                let l = st.layers.iter().find(|l| l.surface == surface && l.zone.is_none());
                st.on = l.map(|l| (l.output.clone(), Edge { side: l.edge, since: Instant::now() }));
                st.push = Push::default();
            }
            wl_pointer::Event::Leave { .. } => st.on = None,
            _ => {}
        }
    }
}

impl Dispatch<relative::ZwpRelativePointerV1, ()> for State {
    fn event(st: &mut Self, _: &relative::ZwpRelativePointerV1, e: relative::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        let relative::Event::RelativeMotion { dx, dy, .. } = e else { return };
        let Some((output, edge)) = st.on.clone() else { return };
        let (by, along) = towards(edge.side, (dx, dy));
        let pushed = |want: Want| want.push && !want.open.contains(&output);
        if st.push.more(by, along, Instant::now()) && pushed(want()) {
            st.on = None;
            st.called.push(output);
        }
    }
}

impl Dispatch<layer::ZwlrLayerSurfaceV1, wayland_client::backend::ObjectId> for State {
    fn event(st: &mut Self, role: &layer::ZwlrLayerSurfaceV1, e: layer::Event, of: &wayland_client::backend::ObjectId, _: &Connection, _: &QueueHandle<Self>) {
        match e {
            layer::Event::Configure { serial, width, height } => {
                role.ack_configure(serial);
                let Some(l) = st.layers.iter_mut().find(|l| l.surface.id() == *of) else { return };
                if let Some(v) = &l.view {
                    v.set_destination(width.max(1) as i32, height.max(1) as i32);
                }
                // A new size only counts with a buffer (Hyprland 0.57).
                l.surface.attach(st.pixel.as_ref(), 0, 0);
                l.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
                l.surface.commit();
            }
            layer::Event::Closed => st.layers.retain(|l| {
                let gone = l.surface.id() == *of;
                if gone {
                    l.destroy();
                }
                !gone
            }),
            _ => {}
        }
    }
}

delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_region::WlRegion);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore shell::ZwlrLayerShellV1);
delegate_noop!(State: ignore pixels::WpSinglePixelBufferManagerV1);
delegate_noop!(State: ignore wp_viewporter::WpViewporter);
delegate_noop!(State: ignore wp_viewport::WpViewport);
delegate_noop!(State: ignore relatives::ZwpRelativePointerManagerV1);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_push_is_towards_the_edge_and_soon() {
        let t = Instant::now();
        let ms = |n| t + Duration::from_millis(n);
        let mut p = Push::default();
        assert!(!p.more(12.0, 0.0, ms(0)) && !p.more(12.0, 3.0, ms(20)) && p.more(12.0, 0.0, ms(40)));
        // Slowly, along the edge, or leaving it meanwhile, it is not one.
        let mut p = Push::default();
        assert!((0..20).all(|i| !p.more(12.0, 0.0, ms(i * 200))));
        let mut p = Push::default();
        assert!((0..20).all(|i| !p.more(4.0, 30.0, ms(i))));
        let mut p = Push::default();
        assert!(!p.more(20.0, 0.0, ms(0)) && !p.more(-2.0, 0.0, ms(5)) && !p.more(20.0, 0.0, ms(10)));
        let moved = (3.0, -7.0);
        assert_eq!([Side::Top, Side::Bottom, Side::Left, Side::Right].map(|e| towards(e, moved).0), [7.0, -7.0, -3.0, 3.0]);
    }
}
