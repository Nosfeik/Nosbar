//! The next combination, for a shortcut (`atajos.capturar`): a clear surface
//! over every monitor that takes the keyboard, with the shortcuts of Hyprland
//! held back while it is there (`zwp_keyboard_shortcuts_inhibit`). Nothing of
//! what is pressed goes through the event socket, which anybody can read.
//!
//! Escape or a click leave it as it was, and Backspace without keys. It goes
//! away by itself after a while, as GNOME's.

use std::os::fd::{AsFd, AsRawFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use wayland_client::protocol::{wl_buffer, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_region, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface};
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, QueueHandle, WEnum};
use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::client::{
    zwp_keyboard_shortcuts_inhibit_manager_v1 as inhibit, zwp_keyboard_shortcuts_inhibitor_v1 as inhibitor,
};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1 as shell, zwlr_layer_surface_v1 as layer};
use xkbcommon::xkb;

use super::super::super::wl;

const WAITS: Duration = Duration::from_secs(10);

static TURN: AtomicU64 = AtomicU64::new(0);

/// Whoever is reading lets go.
pub fn stop() {
    TURN.fetch_add(1, Ordering::Relaxed);
}

#[derive(Default)]
struct State {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    shell: Option<shell::ZwlrLayerShellV1>,
    inhibit: Option<inhibit::ZwpKeyboardShortcutsInhibitManagerV1>,
    viewporter: Option<wp_viewporter::WpViewporter>,
    seat: Option<wl_seat::WlSeat>,
    outputs: Vec<wl_output::WlOutput>,
    panes: Vec<Pane>,
    keymap: Option<xkb::Keymap>,
    /// Shift, Control, Alt, Super: held now.
    mods: [bool; 4],
    /// None: still waiting. Some(None): leave it as it was.
    said: Option<Option<String>>,
}

struct Pane {
    surface: wl_surface::WlSurface,
    layer: layer::ZwlrLayerSurfaceV1,
    viewport: wp_viewport::WpViewport,
}

/// GNOME's name of what was pressed; empty: none. None: nothing changes.
pub fn read() -> Result<Option<String>, String> {
    let turn = TURN.load(Ordering::Relaxed);
    let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let mut queue = conn.new_event_queue::<State>();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());
    let mut st = State::default();
    let round = |queue: &mut EventQueue<State>, st: &mut State| queue.roundtrip(st).map(drop).map_err(|e| e.to_string());
    round(&mut queue, &mut st)?;
    let missing = |what: &str| format!("no {what}");
    let compositor = st.compositor.clone().ok_or_else(|| missing("wl_compositor"))?;
    let layers = st.shell.clone().ok_or_else(|| missing("layer shell"))?;
    let viewporter = st.viewporter.clone().ok_or_else(|| missing("viewporter"))?;
    let seat = st.seat.clone().ok_or_else(|| missing("seat"))?;
    let shm = st.shm.clone().ok_or_else(|| missing("shm"))?;
    let _keyboard = seat.get_keyboard(&qh, ());
    let _pointer = seat.get_pointer(&qh, ());
    // One clear pixel, as big as each monitor.
    let pixel = wl::memfd(&[0; 4]).map_err(|e| e.to_string())?;
    let pool = shm.create_pool(pixel.as_fd(), 4, &qh, ());
    let buffer = pool.create_buffer(0, 1, 1, 4, wl_shm::Format::Argb8888, &qh, ());
    let outputs: Vec<Option<wl_output::WlOutput>> = if st.outputs.is_empty() { vec![None] } else { st.outputs.iter().cloned().map(Some).collect() };
    for output in outputs {
        let surface = compositor.create_surface(&qh, ());
        let layer = layers.get_layer_surface(&surface, output.as_ref(), shell::Layer::Overlay, "nosbar-keys".into(), &qh, st.panes.len());
        layer.set_anchor(layer::Anchor::all());
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(layer::KeyboardInteractivity::Exclusive);
        if let Some(i) = &st.inhibit {
            i.inhibit_shortcuts(&surface, &seat, &qh, ());
        }
        let viewport = viewporter.get_viewport(&surface, &qh, ());
        surface.commit();
        st.panes.push(Pane { surface, layer, viewport });
    }
    st.pixel(&buffer);
    let end = Instant::now() + WAITS;
    while st.said.is_none() && Instant::now() < end && TURN.load(Ordering::Relaxed) == turn {
        // `stop` has no descriptor: it is looked at now and then, and only
        // while the user is choosing a key.
        wl::wait(&queue, pixel.as_raw_fd(), 60).or_else(|e| if e.contains("closed") { Err(e) } else { Ok(false) })?;
        queue.dispatch_pending(&mut st).map_err(|e| e.to_string())?;
        st.pixel(&buffer);
    }
    for p in st.panes.drain(..) {
        p.viewport.destroy();
        p.layer.destroy();
        p.surface.destroy();
    }
    let _ = conn.flush();
    Ok(st.said.flatten())
}

impl State {
    /// The surfaces that know their size and have nothing on them yet.
    fn pixel(&mut self, buffer: &wl_buffer::WlBuffer) {
        for i in SIZES.with(|s| std::mem::take(&mut *s.borrow_mut())) {
            let Some(p) = self.panes.get(i.0) else { continue };
            p.viewport.set_destination(i.1.max(1) as i32, i.2.max(1) as i32);
            p.surface.attach(Some(buffer), 0, 0);
            p.surface.damage_buffer(0, 0, 1, 1);
            p.surface.commit();
        }
    }
}

thread_local! {
    /// (pane, width, height) as the compositor gave them.
    static SIZES: std::cell::RefCell<Vec<(usize, u32, u32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// What a key means here. `mods`: Shift, Control, Alt, Super.
fn meaning(name: &str, mods: [bool; 4]) -> Option<Option<String>> {
    let modifier = |n: &str| {
        let side = n.strip_suffix("_L").or_else(|| n.strip_suffix("_R")).unwrap_or("");
        matches!(side, "Shift" | "Control" | "Alt" | "Meta" | "Super" | "Hyper")
            || n.starts_with("ISO_")
            || matches!(n, "Caps_Lock" | "Num_Lock" | "Scroll_Lock" | "Mode_switch" | "NoSymbol" | "")
            // Ctrl+Alt+F3 is the system's.
            || n.contains("Switch_VT_")
    };
    let name = if name == "ISO_Left_Tab" { "Tab" } else { name };
    if modifier(name) {
        return None;
    }
    let any = mods.iter().any(|m| *m);
    if !any && name == "Escape" {
        return Some(None);
    }
    if !any && name == "BackSpace" {
        return Some(Some(String::new()));
    }
    // Alone, or with Shift, only the ones that write nothing.
    let alone = name.strip_prefix('F').is_some_and(|n| n.parse::<u8>().is_ok()) || name.starts_with("XF86") || matches!(name, "Print" | "Pause" | "Menu");
    if !(mods[1] || mods[2] || mods[3] || alone) {
        return None;
    }
    let held = ["<Shift>", "<Control>", "<Alt>", "<Super>"].into_iter().zip(mods).filter(|(_, on)| *on).map(|(m, _)| m);
    Some(Some(held.chain([name]).collect()))
}

fn keymap(file: &std::fs::File, size: u32) -> Option<xkb::Keymap> {
    use std::os::unix::fs::FileExt;
    let mut text = vec![0; size.min(1 << 24) as usize];
    file.read_exact_at(&mut text, 0).ok()?;
    text.truncate(text.iter().position(|b| *b == 0).unwrap_or(text.len()));
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    xkb::Keymap::new_from_string(&context, String::from_utf8(text).ok()?, xkb::KEYMAP_FORMAT_TEXT_V1, xkb::KEYMAP_COMPILE_NO_FLAGS)
}

/// The key over Tab, by its place: it writes something else in each layout.
const ABOVE_TAB: u32 = 49;

impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
    fn event(st: &mut Self, _: &wl_keyboard::WlKeyboard, event: wl_keyboard::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_keyboard::Event::Keymap { format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1), fd, size } => {
                st.keymap = keymap(&fd.into(), size);
            }
            wl_keyboard::Event::Modifiers { mods_depressed, .. } => {
                let Some(map) = &st.keymap else { return };
                let on = |name: &str| {
                    let i = map.mod_get_index(name);
                    i < 32 && mods_depressed & 1 << i != 0
                };
                st.mods = [on(xkb::MOD_NAME_SHIFT), on(xkb::MOD_NAME_CTRL), on(xkb::MOD_NAME_ALT), on(xkb::MOD_NAME_LOGO)];
            }
            wl_keyboard::Event::Key { key, state: WEnum::Value(wl_keyboard::KeyState::Pressed), .. } if st.said.is_none() => {
                let code = key + 8;
                let Some(map) = &st.keymap else { return };
                // What it writes with nothing held, in the first layout: that is
                // where Hyprland looks for the key of a bind.
                let sym = map.key_get_syms_by_level(xkb::Keycode::new(code), 0, 0).first().copied();
                let name = if code == ABOVE_TAB { "Above_Tab".to_owned() } else { sym.map(xkb::keysym_get_name).unwrap_or_default() };
                st.said = meaning(&name, st.mods);
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for State {
    fn event(st: &mut Self, _: &wl_pointer::WlPointer, event: wl_pointer::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        // Once it is up: a press comes with its release, and nothing under
        // it sees either.
        if matches!(event, wl_pointer::Event::Button { state: WEnum::Value(wl_pointer::ButtonState::Released), .. }) && st.said.is_none() {
            st.said = Some(None);
        }
    }
}

impl Dispatch<layer::ZwlrLayerSurfaceV1, usize> for State {
    fn event(st: &mut Self, surface: &layer::ZwlrLayerSurfaceV1, event: layer::Event, pane: &usize, _: &Connection, _: &QueueHandle<Self>) {
        match event {
            layer::Event::Configure { serial, width, height } => {
                surface.ack_configure(serial);
                SIZES.with(|s| s.borrow_mut().push((*pane, width, height)));
            }
            layer::Event::Closed => st.said = Some(None),
            _ => {}
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(st: &mut Self, registry: &wl_registry::WlRegistry, event: wl_registry::Event, (): &(), _: &Connection, qh: &QueueHandle<Self>) {
        let wl_registry::Event::Global { name, interface, version } = event else { return };
        match interface.as_str() {
            "wl_compositor" => st.compositor = Some(registry.bind(name, version.min(4), qh, ())),
            "wl_shm" => st.shm = Some(registry.bind(name, 1, qh, ())),
            "zwlr_layer_shell_v1" => st.shell = Some(registry.bind(name, 1, qh, ())),
            "zwp_keyboard_shortcuts_inhibit_manager_v1" => st.inhibit = Some(registry.bind(name, 1, qh, ())),
            "wp_viewporter" => st.viewporter = Some(registry.bind(name, 1, qh, ())),
            "wl_seat" if st.seat.is_none() => st.seat = Some(registry.bind(name, version.min(5), qh, ())),
            "wl_output" => st.outputs.push(registry.bind(name, 1, qh, ())),
            _ => {}
        }
    }
}

delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore wl_region::WlRegion);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: ignore wl_output::WlOutput);
delegate_noop!(State: ignore shell::ZwlrLayerShellV1);
delegate_noop!(State: ignore inhibit::ZwpKeyboardShortcutsInhibitManagerV1);
delegate_noop!(State: ignore inhibitor::ZwpKeyboardShortcutsInhibitorV1);
delegate_noop!(State: ignore wp_viewporter::WpViewporter);
delegate_noop!(State: ignore wp_viewport::WpViewport);

#[cfg(test)]
mod tests {
    use super::meaning;

    #[test]
    fn a_combination_is_written_as_gnome_does() {
        let (none, shift, sup) = ([false; 4], [true, false, false, false], [false, false, false, true]);
        assert_eq!(meaning("d", sup), Some(Some("<Super>d".into())));
        assert_eq!(meaning("1", [true, true, true, true]), Some(Some("<Shift><Control><Alt><Super>1".into())));
        assert_eq!(meaning("ISO_Left_Tab", [true, false, true, false]), Some(Some("<Shift><Alt>Tab".into())));
        // Still being pressed, or what writes.
        for (name, mods) in [("Super_L", sup), ("Shift_R", shift), ("d", none), ("d", shift), ("Caps_Lock", none), ("XF86Switch_VT_3", [false, true, true, false]), ("", sup)] {
            assert_eq!(meaning(name, mods), None, "{name}");
        }
        assert_eq!(meaning("Print", none), Some(Some("Print".into())));
        assert_eq!(meaning("F9", shift), Some(Some("<Shift>F9".into())));
        // As it was, and none.
        assert_eq!(meaning("Escape", none), Some(None));
        assert_eq!(meaning("BackSpace", none), Some(Some(String::new())));
        assert_eq!(meaning("Escape", sup), Some(Some("<Super>Escape".into())));
    }
}
