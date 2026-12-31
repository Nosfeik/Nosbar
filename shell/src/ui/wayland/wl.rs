//! Wayland connection, globals and surfaces for the Wayland backend.
//!
//! The `Dispatch` impls only record what arrived (`Ev`); the engine reads
//! them after each dispatch, like the X11 event loop reads X events.

use std::cell::{Cell, RefCell};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use wayland_client::backend::ObjectId;
use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_region, wl_registry, wl_seat,
    wl_shm, wl_shm_pool, wl_subcompositor, wl_subsurface, wl_surface,
};
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::cursor_shape::v1::client::{wp_cursor_shape_device_v1, wp_cursor_shape_manager_v1};
use wayland_protocols::wp::fractional_scale::v1::client::{wp_fractional_scale_manager_v1, wp_fractional_scale_v1};
use wayland_protocols::wp::presentation_time::client::wp_presentation;
use wayland_protocols::wp::alpha_modifier::v1::client::{wp_alpha_modifier_surface_v1, wp_alpha_modifier_v1};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};
use wayland_protocols::xdg::xdg_output::zv1::client::{zxdg_output_manager_v1, zxdg_output_v1};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};

use zwlr_layer_shell_v1::Layer;
use zwlr_layer_surface_v1::{Anchor, KeyboardInteractivity};

pub(super) use super::super::element::Cursor as CursorShape;
use super::super::{crew, scale::Scale, Edge, Rect, WindowKind, WindowState};

pub(super) type R<T> = Result<T, String>;

/// `app_id` of the bars and popups on GNOME.
const APP_ID: &str = "dev.nosfeik.Nosbar";

/// Name of the tooltip's window.
pub(super) const TOOLTIP: &str = "nosbar-tooltip";

/// Namespaces of our layers: one for each kind of surface, not one for each
/// window. The rules of the compositor's config go by them, so a new window
/// gets one of these (`of`) and a name here never changes.
pub mod namespace {
    use super::WindowKind;

    /// The bar, on whichever side, with the shadow under it.
    pub const BAR: &str = "nosbar-bar";
    /// The notch by itself, over the windows, while the bar is at a side.
    pub const LIVE: &str = "nosbar-live";
    pub const DOCK: &str = "nosbar-dock";
    /// The notch open: its pages, and the tabs that go with them.
    pub const NOTCH: &str = "nosbar-notch";
    /// What hangs from a pill, and the popups of the bars without a notch.
    pub const POPUP: &str = "nosbar-popup";
    /// Settings, the power menu: with a dimmer over the output, if any.
    pub const DIALOG: &str = "nosbar-dialog";
    /// The workspaces on Super+Tab: services/hypr/espacios.rs looks for it.
    pub const SWITCHER: &str = "nosbar-switcher";
    pub const NOTIFICATION: &str = "nosbar-notification";
    pub const OSD: &str = "nosbar-osd";
    /// The capture bar and its menu.
    pub const CAPTURE: &str = "nosbar-capture";
    /// The controls of a recording, and oneself in the camera.
    pub const RECORDER: &str = "nosbar-recorder";
    pub const CAMERA: &str = "nosbar-camera";
    /// What the pointer carries.
    pub const DRAG: &str = "nosbar-drag";
    pub const TOOLTIP: &str = super::TOOLTIP;
    /// Takes the clicks outside a popup, on the other outputs.
    pub const CATCHER: &str = "nosbar-catcher";
    /// One clear pixel that keeps the windows off a bar (`Wl::room`).
    pub const ROOM: &str = "nosbar-room";

    /// The one of the window `name`.
    pub fn of(name: &str, kind: &WindowKind) -> &'static str {
        match name {
            "dock" => DOCK,
            "notch_live" => LIVE,
            "notch" => NOTCH,
            "notch_note" | "notifications_popup" => NOTIFICATION,
            "notch_osd" | "osd" | "lock_osd" => OSD,
            "switcher" => SWITCHER,
            "snip" => CAPTURE,
            "notch_rec" => RECORDER,
            "notch_cam" => CAMERA,
            "notch_carry" => DRAG,
            super::TOOLTIP => TOOLTIP,
            _ => match kind {
                WindowKind::Dock { .. } => BAR,
                WindowKind::Dialog { .. } => DIALOG,
                _ => POPUP,
            },
        }
    }
}

/// A box in logical pixels: x, y, width, height.
pub(super) type Area = (i32, i32, i32, i32);

pub(super) fn e<E: std::fmt::Display>(err: E) -> String {
    err.to_string()
}

/// What arrived from the compositor, in order.
#[derive(Debug)]
pub(super) enum Ev {
    /// A layer surface or toplevel was configured (logical size, 0 = ours).
    Configure { surface: ObjectId, w: u32, h: u32 },
    /// The compositor closed a layer surface, or the user a toplevel.
    Closed { surface: ObjectId },
    Frame { surface: ObjectId },
    PointerEnter { surface: ObjectId, x: f64, y: f64 },
    PointerLeave { surface: ObjectId },
    PointerMotion { x: f64, y: f64 },
    /// X-style button number (1 left, 2 middle, 3 right).
    Button { button: u8, pressed: bool },
    /// Whole scroll steps, positive = down.
    Scroll { steps: i32 },
    /// Fingers on a touchpad (`Wl::smooth`), in logical pixels.
    Pan { dx: f64, dy: f64 },
    /// The same over anything else, down or up; `steps`: what it is for what
    /// goes in steps.
    Fingers { dy: f64, steps: i32 },
    /// They let go.
    Lifted,
    /// A touchpad pinch: its size changed by `factor`.
    Pinch { factor: f64 },
    /// Comes before the `Configure` it belongs to.
    State { surface: ObjectId, state: WindowState },
    /// The most a normal window should take, logical.
    Bounds { surface: ObjectId, w: u32, h: u32 },
    DragOver { surface: ObjectId, over: bool },
    Dropped { surface: ObjectId },
    /// `wp_fractional_scale_v1.preferred_scale` of a surface.
    PreferredScale { surface: ObjectId, scale: f32 },
    KeyEnter { surface: ObjectId },
    KeyLeave { surface: ObjectId },
    /// The seat has no keyboard any more (the last one was unplugged, or a
    /// virtual one like wtype's went away): not a focus change.
    KeyboardGone,
    /// xkb keycode (evdev + 8).
    Key { code: u32, pressed: bool },
    Keymap(String),
    Mods { depressed: u32, latched: u32, locked: u32, group: u32 },
    /// Keys per second and delay in ms.
    Repeat { rate: i32, delay: i32 },
    OutputsChanged,
}

/// GNOME: what the helper extension says about our windows, for the engine
/// (docs/GNOME.md, "Ventanas"). `listen` once, `drain` in the loop.
pub(super) mod shell {
    use std::sync::Mutex;

    #[derive(Debug, PartialEq)]
    pub enum Say {
        /// A click outside the open popup, or something else took over.
        Outside,
        /// The user chose another primary monitor.
        Primary,
        /// A key typed before the popup had the keyboard: keysym, text and
        /// core modifier mask.
        Key { sym: u32, text: String, mods: u16 },
        /// The pointer over the window `name` of output `out` while GNOME
        /// holds the input (the overview): logical, from the output's corner.
        Pointer { name: String, out: String, at: Option<(f64, f64)>, what: What },
    }

    #[derive(Debug, PartialEq)]
    pub enum What {
        Motion,
        Leave,
        Button { button: u8, pressed: bool },
        Scroll(i32),
    }

    static SAID: Mutex<Vec<Say>> = Mutex::new(Vec::new());

    pub fn parse(v: &serde_json::Value) -> Option<Say> {
        let what = match v["que"].as_str()? {
            "fuera" => return Some(Say::Outside),
            "tecla" => {
                return Some(Say::Key {
                    sym: v["sym"].as_u64()? as u32,
                    text: v["txt"].as_str().unwrap_or("").to_owned(),
                    mods: v["mods"].as_u64().unwrap_or(0) as u16,
                })
            }
            "mueve" => What::Motion,
            "sale" => What::Leave,
            "boton" => What::Button { button: v["boton"].as_u64()? as u8, pressed: v["abajo"].as_bool()? },
            "rueda" => What::Scroll(v["pasos"].as_i64()? as i32),
            _ => return None,
        };
        let word = |k: &str| v[k].as_str().unwrap_or("").to_owned();
        let at = v["x"].as_f64().zip(v["y"].as_f64());
        Some(Say::Pointer { name: word("name"), out: word("out"), at, what })
    }

    pub fn listen() {
        let push = |say| {
            SAID.lock().unwrap_or_else(|e| e.into_inner()).push(say);
            crate::bus::wake_ui();
        };
        crate::services::gnome::subscribe("ventana", move |v| {
            if let Some(say) = parse(v) {
                push(say);
            }
        });
        crate::services::gnome::subscribe("primario", move |_| push(Say::Primary));
    }

    pub fn drain() -> Vec<Say> {
        std::mem::take(&mut SAID.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// Smallest step in physical pixels that is also whole logical ones at
/// `scale` (5 at 1.25, 3 at 1.5): a surface placed and sized in these steps
/// is shown pixel for pixel. 1 when there is no short one.
fn pixel_step(scale: f32) -> i32 {
    let near = |q: i32| {
        let p = scale * q as f32;
        ((p - p.round()).abs() < 0.01).then_some(p.round() as i32)
    };
    (1..=16).find_map(near).unwrap_or(1).max(1)
}

/// `r` grown to whole `step`s.
fn grown(r: Rect, step: i32) -> Rect {
    let down = |v: i32| v.div_euclid(step) * step;
    let up = |v: i32| (v + step - 1).div_euclid(step) * step;
    let (x, y) = (down(r.x), down(r.y));
    Rect { x, y, w: (up(r.x + r.w as i32) - x) as u32, h: (up(r.y + r.h as i32) - y) as u32 }
}

#[derive(Default)]
pub(super) struct Output {
    pub global: u32,
    pub wl: Option<wl_output::WlOutput>,
    pub xdg: Option<zxdg_output_v1::ZxdgOutputV1>,
    pub name: String,
    pub mode: (i32, i32),
    /// Millihertz (0 = unknown).
    pub refresh: i32,
    pub logical: Option<(i32, i32)>,
    /// Top-left corner in the compositor's logical layout.
    pub pos: (i32, i32),
    pub int_scale: i32,
    /// Its first `wl_output.done` came: size and scale are known.
    pub ready: bool,
}

impl Output {
    /// Current mode in the orientation of the logical size (a rotated
    /// output reports its mode unrotated).
    fn mode_oriented(&self) -> (i32, i32) {
        let (w, h) = self.mode;
        match self.logical {
            Some((lw, lh)) if (lw > lh) != (w > h) && lw != lh && w != h => (h, w),
            _ => (w, h),
        }
    }

    /// Physical over logical size: the fractional scale of this output.
    pub fn scale(&self) -> f32 {
        match self.logical {
            Some((lw, _)) if lw > 0 && self.mode.0 > 0 => self.mode_oriented().0 as f32 / lw as f32,
            _ => self.int_scale.max(1) as f32,
        }
    }

    /// Physical size (the monitor rect the engine lays out in).
    pub fn rect(&self) -> Rect {
        let (w, h) = if self.mode.0 > 0 {
            self.mode_oriented()
        } else if let Some((lw, lh)) = self.logical {
            let s = self.scale();
            ((lw as f32 * s).round() as i32, (lh as f32 * s).round() as i32)
        } else {
            (1920, 1080)
        };
        Rect { x: 0, y: 0, w: w.max(1) as u32, h: h.max(1) as u32 }
    }
}

pub(super) struct Wl {
    pub conn: Connection,
    pub qh: QueueHandle<Wl>,
    pub events: Vec<Ev>,
    pub compositor: Option<wl_compositor::WlCompositor>,
    pub subcompositor: Option<wl_subcompositor::WlSubcompositor>,
    pub shm: Option<wl_shm::WlShm>,
    /// Buffers are RGBA like the canvas, not BGRA: nothing to convert here,
    /// and NVIDIA uploads them ten times cheaper.
    pub rgba: bool,
    pub seat: Option<wl_seat::WlSeat>,
    /// The bound seat's global and the seats announced meanwhile (name,
    /// version), to take over when the bound one is removed.
    seat_name: Option<u32>,
    spare_seats: Vec<(u32, u32)>,
    pub pointer: Option<wl_pointer::WlPointer>,
    pub keyboard: Option<wl_keyboard::WlKeyboard>,
    pub layer_shell: Option<zwlr_layer_shell_v1::ZwlrLayerShellV1>,
    pub wm_base: Option<xdg_wm_base::XdgWmBase>,
    pub xdg_output: Option<zxdg_output_manager_v1::ZxdgOutputManagerV1>,
    pub viewporter: Option<wp_viewporter::WpViewporter>,
    pub alpha: Option<wp_alpha_modifier_v1::WpAlphaModifierV1>,
    pub fractional: Option<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1>,
    pub presentation: Option<wp_presentation::WpPresentation>,
    /// When the last frame of any window was handed over.
    pub sent: std::cell::Cell<std::time::Instant>,
    pub cursor_shape: Option<wp_cursor_shape_manager_v1::WpCursorShapeManagerV1>,
    pub cursor_device: Option<wp_cursor_shape_device_v1::WpCursorShapeDeviceV1>,
    pub outputs: Vec<Output>,
    /// Global name of the output the windows go to (see `pick_output`).
    pub output: u32,
    /// Scratch for the engine's uploads (`x11::upload_regions`).
    pub upload_row: Vec<[u8; 4]>,
    pub upload_rects: Vec<super::super::x11::IRect>,
    pub monitor: Rect,
    /// Scroll of the current pointer frame.
    scroll_value: f64,
    scroll_discrete: i32,
    scroll_carry: f64,
    /// Serial of the last pointer enter (cursor shape).
    pub enter_serial: u32,
    /// Shape asked for since that enter.
    pub cursor_shown: Option<CursorShape>,
    /// A toplevel's size from `xdg_toplevel.configure`, until the
    /// `xdg_surface.configure` that ends the sequence is acked.
    toplevel_size: Vec<(ObjectId, (u32, u32))>,
    toplevel_state: Vec<(ObjectId, WindowState)>,
    /// Serial of the last button or key pressed (moving, resizing, copying).
    pub input_serial: u32,
    /// The pointer is over something that pans: touchpad scroll comes as
    /// `Ev::Pan`, not in steps.
    pub smooth: bool,
    pan: (f64, f64),
    fingers: bool,
    lifted: bool,
    pub data: super::data::Data,
    pub normal: super::normal::Globals,
    pub blur: super::blur::Global,
}

/// Bind `name` at `version` capped to what we speak.
fn bind<I, U>(reg: &wl_registry::WlRegistry, qh: &QueueHandle<Wl>, name: u32, have: u32, want: u32, data: U) -> I
where
    I: Proxy + 'static,
    U: Send + Sync + 'static,
    Wl: Dispatch<I, U>,
{
    reg.bind::<I, U, Wl>(name, have.min(want), qh, data)
}

impl Wl {
    /// The UI's connection: the one GNOME Shell handed over, if it did.
    pub fn connect_ui() -> R<(Wl, EventQueue<Wl>)> {
        match crate::services::gnome::take_display() {
            Some(s) => Self::connect_on(Connection::from_socket(s).map_err(e)?),
            None => Self::connect(),
        }
    }

    pub fn connect() -> R<(Wl, EventQueue<Wl>)> {
        Self::connect_on(Connection::connect_to_env().map_err(e)?)
    }

    fn connect_on(conn: Connection) -> R<(Wl, EventQueue<Wl>)> {
        let mut queue = conn.new_event_queue::<Wl>();
        let qh = queue.handle();
        conn.display().get_registry(&qh, ());
        let mut wl = Wl {
            conn,
            qh,
            events: Vec::new(),
            compositor: None,
            subcompositor: None,
            shm: None,
            rgba: false,
            seat: None,
            seat_name: None,
            spare_seats: Vec::new(),
            pointer: None,
            keyboard: None,
            layer_shell: None,
            wm_base: None,
            xdg_output: None,
            viewporter: None,
            alpha: None,
            fractional: None,
            presentation: None,
            sent: std::cell::Cell::new(std::time::Instant::now()),
            cursor_shape: None,
            cursor_device: None,
            outputs: Vec::new(),
            output: 0,
            upload_row: Vec::new(),
            upload_rects: Vec::new(),
            monitor: Rect { x: 0, y: 0, w: 1920, h: 1080 },
            scroll_value: 0.0,
            scroll_discrete: 0,
            scroll_carry: 0.0,
            enter_serial: 0,
            cursor_shown: None,
            toplevel_size: Vec::new(),
            toplevel_state: Vec::new(),
            input_serial: 0,
            smooth: false,
            pan: (0.0, 0.0),
            fingers: false,
            lifted: false,
            data: Default::default(),
            normal: Default::default(),
            blur: Default::default(),
        };
        // Globals, then the outputs' details (xdg_output), then seat capabilities.
        for _ in 0..3 {
            queue.roundtrip(&mut wl).map_err(e)?;
        }
        if wl.compositor.is_none() || wl.shm.is_none() {
            return Err("wayland: no wl_compositor (v4 or newer) or wl_shm".into());
        }
        // GNOME has none: `Role::Bar` and `Role::Hosted` stand in for it.
        if wl.layer_shell.is_none() && !crate::session::is_gnome() {
            return Err("wayland: the compositor has no zwlr_layer_shell_v1".into());
        }
        wl.pick_output();
        // The outputs are handled; the keyboard's map, repeat rate and
        // modifiers are not, and the compositor sends them only once.
        wl.events.retain(|e| matches!(e, Ev::Keymap(_) | Ev::Repeat { .. } | Ev::Mods { .. }));
        Ok((wl, queue))
    }

    /// The primary output (notifications, OSD, the scale views see):
    /// `NOSBAR_OUTPUT` by name, else GNOME's primary, else `places::main_of`
    /// (Wayland has no primary output), else the first one the compositor
    /// announced.
    /// True if the choice or its size changed.
    pub fn pick_output(&mut self) -> bool {
        let gnome = || crate::services::gnome::last("primario")?.as_str().map(str::to_owned);
        let wanted = wanted_output().or_else(gnome);
        let mut order: Vec<usize> = (0..self.outputs.len()).collect();
        order.sort_by_key(|&i| self.outputs[i].global);
        let pick = wanted
            .and_then(|n| order.iter().copied().find(|&i| self.outputs[i].name == n))
            .or_else(|| {
                let main = crate::services::places::main_of(self.outputs.iter().map(|o| o.name.as_str()))?;
                order.iter().copied().find(|&i| self.outputs[i].name == main)
            })
            .or_else(|| order.first().copied());
        let monitor = pick.map_or(Rect { x: 0, y: 0, w: 1920, h: 1080 }, |i| self.outputs[i].rect());
        let pick = pick.map_or(0, |i| self.outputs[i].global);
        let changed = pick != self.output || monitor != self.monitor;
        self.output = pick;
        self.monitor = monitor;
        changed
    }

    /// Outputs that get a bar: every known one, or only `NOSBAR_OUTPUT` when
    /// it names one. Sorted by global name; the primary alone while none is
    /// known yet.
    pub fn dock_outputs(&self) -> Vec<u32> {
        // Mutter announces every monitor of a mirrored set, all in the same
        // place: one bar for them.
        let twin = |i: usize| {
            let o = &self.outputs[i];
            let same = |p: &Output| p.ready && (p.pos, p.logical) == (o.pos, o.logical);
            crate::session::is_gnome() && o.logical.is_some() && self.outputs[..i].iter().any(same)
        };
        let ready = (0..self.outputs.len()).filter(|&i| self.outputs[i].ready && !twin(i));
        let mut all: Vec<u32> = ready.map(|i| self.outputs[i].global).collect();
        all.sort_unstable();
        if let Some(o) = wanted_output().and_then(|n| self.outputs.iter().find(|o| o.ready && o.name == n)) {
            return vec![o.global];
        }
        // On GNOME a bar carries the name of its output: it waits for it.
        if all.is_empty() && !crate::session::is_gnome() {
            return vec![self.output];
        }
        all
    }

    /// Every output that is set up, bar or not (`NOSBAR_OUTPUT` limits the
    /// bars, not where a click outside a popup lands).
    pub fn active_outputs(&self) -> Vec<u32> {
        let mut all: Vec<u32> = self.outputs.iter().filter(|o| o.ready).map(|o| o.global).collect();
        all.sort_unstable();
        if all.is_empty() {
            all.push(self.output);
        }
        all
    }

    pub fn has_output(&self, global: u32) -> bool {
        self.outputs.iter().any(|o| o.global == global)
    }

    pub fn output_named(&self, name: &str) -> Option<u32> {
        self.outputs.iter().find(|o| o.name == name).map(|o| o.global)
    }

    pub fn output_name(&self, global: u32) -> Option<&str> {
        self.outputs.iter().find(|o| o.global == global && !o.name.is_empty()).map(|o| o.name.as_str())
    }

    /// Fractional scale of an output (the primary's when it is unknown).
    pub fn output_scale_of(&self, global: u32) -> Option<f32> {
        self.outputs.iter().find(|o| o.global == global && o.ready).map(Output::scale)
    }

    /// Top-left of an output in the compositor's logical layout.
    /// Time between two frames of an output.
    pub fn refresh_of(&self, global: u32) -> std::time::Duration {
        let mhz = self.outputs.iter().find(|o| o.global == global).map_or(0, |o| o.refresh);
        std::time::Duration::from_secs_f64(1000.0 / f64::from(if mhz > 0 { mhz.max(24_000) } else { 60_000 }))
    }

    pub fn output_pos(&self, global: u32) -> (i32, i32) {
        self.outputs.iter().find(|o| o.global == global).map_or((0, 0), |o| o.pos)
    }

    pub fn output_proxy(&self, global: u32) -> Option<&wl_output::WlOutput> {
        self.outputs.iter().find(|o| o.global == global).and_then(|o| o.wl.as_ref())
    }

    /// Logical size of an output.
    pub fn output_logical(&self, global: u32) -> (u32, u32) {
        let o = self.outputs.iter().find(|o| o.global == global);
        match o.and_then(|o| o.logical) {
            Some((w, h)) if w > 0 && h > 0 => (w as u32, h as u32),
            _ => {
                let (r, s) = (self.output_rect(global), o.map_or(1.0, Output::scale));
                ((r.w as f32 / s).round() as u32, (r.h as f32 / s).round() as u32)
            }
        }
    }

    /// Physical rect of an output (the chosen one's if it is gone).
    pub fn output_rect(&self, global: u32) -> Rect {
        self.outputs.iter().find(|o| o.global == global).map_or(self.monitor, Output::rect)
    }

    /// Release seat devices on a capability change.
    fn seat_caps(&mut self, seat: &wl_seat::WlSeat, caps: wl_seat::Capability) {
        let qh = self.qh.clone();
        if caps.contains(wl_seat::Capability::Pointer) {
            if self.pointer.is_none() {
                let p = seat.get_pointer(&qh, ());
                if let Some(m) = &self.cursor_shape {
                    self.cursor_device = Some(m.get_pointer(&p, &qh, ()));
                }
                self.pointer = Some(p);
                self.watch_pinch();
            }
        } else if let Some(p) = self.pointer.take() {
            if let Some(d) = self.cursor_device.take() {
                d.destroy();
            }
            if p.version() >= 3 {
                p.release();
            }
        }
        if caps.contains(wl_seat::Capability::Keyboard) {
            if self.keyboard.is_none() {
                self.keyboard = Some(seat.get_keyboard(&qh, ()));
            }
            self.watch_data();
        } else if let Some(k) = self.keyboard.take() {
            if k.version() >= 3 {
                k.release();
            }
            self.events.push(Ev::KeyboardGone);
        }
        if caps.is_empty() {
            self.forget_data();
        }
    }
}

fn wanted_output() -> Option<String> {
    std::env::var("NOSBAR_OUTPUT").ok().filter(|s| !s.is_empty())
}

/// Scale of the output the bar goes to, without keeping the connection
/// (`scale::global` asks once, before the UI starts).
pub(in crate::ui) fn output_scale() -> Option<f32> {
    let (wl, _queue) = Wl::connect().ok()?;
    wl.outputs.iter().find(|o| o.global == wl.output).map(Output::scale)
}

// ---------------------------------------------------------------- buffers

/// A window on its way to other colors, and how far.
pub(super) struct Fade<'a> {
    pub of: &'a super::super::recolor::Recolor,
    pub share: u16,
    pub now: std::time::Instant,
    /// It is over the box of a panel, that goes with it.
    pub over: bool,
}

/// A wl_shm buffer in its own memfd, premultiplied, in the order of `Wl::rgba`.
pub(super) struct ShmBuffer {
    pub buffer: wl_buffer::WlBuffer,
    pool: wl_shm_pool::WlShmPool,
    ptr: *mut u8,
    len: usize,
    pub w: u32,
    pub h: u32,
    pub busy: Arc<AtomicBool>,
    /// Rectangles that changed since it was last filled (None = all).
    stale: Option<Vec<(usize, usize, usize, usize)>>,
    _fd: OwnedFd,
}

impl ShmBuffer {
    pub fn new(wl: &Wl, w: u32, h: u32) -> R<ShmBuffer> {
        let shm = wl.shm.as_ref().ok_or("no wl_shm")?;
        let len = w as usize * h as usize * 4;
        // SAFETY: plain memfd/ftruncate/mmap calls; the mapping is owned by the result.
        let (fd, ptr) = unsafe {
            let raw = libc::memfd_create(c"nosbar".as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING);
            if raw < 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let fd = <OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(raw);
            if libc::ftruncate(raw, len as libc::off_t) != 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let ptr = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, raw, 0);
            if ptr == libc::MAP_FAILED {
                return Err(std::io::Error::last_os_error().to_string());
            }
            (fd, ptr as *mut u8)
        };
        let pool = shm.create_pool(fd.as_fd(), len as i32, &wl.qh, ());
        let busy = Arc::new(AtomicBool::new(false));
        let format = if wl.rgba { wl_shm::Format::Abgr8888 } else { wl_shm::Format::Argb8888 };
        let buffer = pool.create_buffer(0, w as i32, h as i32, (w * 4) as i32, format, &wl.qh, busy.clone());
        Ok(ShmBuffer { buffer, pool, ptr, len, w, h, busy, stale: None, _fd: fd })
    }

    pub fn bytes(&mut self) -> &mut [u8] {
        // SAFETY: ptr/len come from a live mmap owned by this buffer.
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }

    /// Finds the memory of it, for another thread: who paints in it first has not to.
    pub fn finds(&self) -> impl FnOnce() + Send + 'static {
        let (at, len) = (self.ptr as usize, self.len);
        move || {
            // SAFETY: it changes nothing of what is there, and if it is gone by then (and even if
            // something else is in its place) it only makes sure that there is memory for it.
            unsafe { libc::madvise(at as *mut libc::c_void, len, libc::MADV_POPULATE_WRITE) };
        }
    }

    /// What there is in it.
    pub fn seen(&self) -> &[u8] {
        // SAFETY: as in `bytes`; the compositor only reads it.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }

    /// The window's pixels changed there (None = everywhere).
    pub fn missed(&mut self, damage: Option<&[(usize, usize, usize, usize)]>) {
        match (self.stale.as_mut(), damage) {
            (Some(s), Some(d)) if s.len() + d.len() <= 64 => {
                for r in d {
                    // The same place every frame, until it is its turn.
                    if !s.contains(r) {
                        s.push(*r);
                    }
                }
            }
            _ => self.stale = None,
        }
    }

    /// Bring it up to the mix of `fade`, with `content` around it.
    fn fill_mixed(&mut self, content: &[u8], fade: &Fade) {
        let w = self.w as usize;
        if fade.of.flows() {
            // Its content, and where the two themes are not the same what there is
            // of each: only in the rows it missed.
            let (ax, ay, aw, ah) = fade.of.area();
            let parts = self.take_stale().unwrap_or_else(|| vec![(0, 0, w, content.len() / (w * 4).max(1))]);
            for (x, y, wide, rows) in parts {
                let (x0, y0, x1, y1) = (x.max(ax), y.max(ay), (x + wide).min(ax + aw), (y + rows).min(ay + ah));
                let whole = (x0, y0, x1.max(x0), y1.max(y0)) == (x, y, x + wide, y + rows);
                if !whole {
                    self.stale = Some(vec![(x, y, wide, rows)]);
                    self.fill_from(content);
                }
                if x0 < x1 && y0 < y1 {
                    fade.of.draw_in((x0, y0, x1 - x0, y1 - y0), content, fade.share, Some(fade.now), fade.over, self.bytes(), w, (0, 0));
                }
            }
            return;
        }
        let area = fade.of.area();
        if let Some(s) = &mut self.stale {
            s.retain(|r| *r != area);
        }
        self.fill_from(content);
        fade.of.draw(content, fade.share, self.bytes(), w, (0, 0));
        // That is not its content.
        self.missed(Some(&[area]));
    }

    /// What it missed; from now on it has it (None = everything).
    pub fn take_stale(&mut self) -> Option<Vec<(usize, usize, usize, usize)>> {
        self.stale.replace(Vec::new())
    }

    /// Bring it up to `content` (as many pixels): only what it missed.
    fn fill_from(&mut self, content: &[u8]) {
        let (stride, stale) = (self.w as usize * 4, self.take_stale());
        let (bytes, h) = (self.bytes(), content.len() / stride.max(1));
        let w = stride / 4;
        for (x, y, wide, rows) in stale.unwrap_or_else(|| vec![(0, 0, w, h)]) {
            let (x1, y1) = ((x + wide).min(w), (y + rows).min(h).min(bytes.len() / stride.max(1)));
            if x >= x1 || y >= y1 {
                continue;
            }
            let some = &mut bytes[y * stride..y1 * stride];
            crew::each(crew::bands(some, stride, (x1 - x) * (y1 - y)), |(from, some)| {
                for (i, row) in some.chunks_exact_mut(stride).enumerate() {
                    let at = (y + from + i) * stride;
                    row[x * 4..x1 * 4].copy_from_slice(&content[at + x * 4..at + x1 * 4]);
                }
            });
        }
    }

    /// The same bytes as pixels.
    pub fn pixels(&mut self) -> &mut [u32] {
        // SAFETY: a page-aligned mapping of whole pixels.
        unsafe { std::slice::from_raw_parts_mut(self.ptr as *mut u32, self.len / 4) }
    }

    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::Acquire)
    }
}

impl Drop for ShmBuffer {
    fn drop(&mut self) {
        self.buffer.destroy();
        self.pool.destroy();
        // SAFETY: the mapping is not used after this.
        unsafe { libc::munmap(self.ptr as *mut libc::c_void, self.len) };
    }
}

/// Copy `src` of size `sw`x`sh` into `dst` (`dw`x`dh`) at `pad`,
/// transparent around it.
fn copy_into(dst: &mut [u8], (dw, dh): (u32, u32), src: &[u8], (sw, sh): (u32, u32), pad: (i32, i32)) {
    if (dw, dh) == (sw, sh) {
        let n = dst.len().min(src.len());
        return dst[..n].copy_from_slice(&src[..n]);
    }
    let (to, from) = (dw as usize * 4, sw as usize * 4);
    let (left, top) = (pad.0 as usize * 4, pad.1 as usize);
    for (y, row) in dst.chunks_exact_mut(to).enumerate() {
        match y.checked_sub(top).filter(|y| *y < sh as usize).and_then(|y| src.get(y * from..(y + 1) * from)) {
            Some(line) => {
                row[..left].fill(0);
                row[left..left + from].copy_from_slice(line);
                row[left + from..].fill(0);
            }
            None => row.fill(0),
        }
    }
}

// ---------------------------------------------------------------- surfaces

/// The role a surface has.
pub(super) enum Role {
    Layer(zwlr_layer_surface_v1::ZwlrLayerSurfaceV1),
    Toplevel(xdg_surface::XdgSurface, xdg_toplevel::XdgToplevel),
    /// GNOME: a bar or a tooltip, a toplevel the helper extension puts in
    /// its place.
    Bar(Placed),
    /// GNOME and Hyprland: any other layer. The surface is a subsurface that
    /// moves freely over `host`, one transparent pixel (`Base`). The two show
    /// in the same frame, which moving a toplevel or a layer can't promise.
    Hosted(Box<Host>),
    /// A tooltip over a normal window, inside it.
    Tip(wl_subsurface::WlSubsurface),
}

/// A toplevel whose place the helper extension reads from its title
/// (docs/GNOME.md, "Ventanas").
pub(super) struct Placed {
    xdg: xdg_surface::XdgSurface,
    top: xdg_toplevel::XdgToplevel,
    name: String,
    out: String,
    title: RefCell<String>,
}

impl Placed {
    /// Tell the extension where the window goes, if that changed.
    fn describe(&self, role: &str, rect: (i32, i32, u32, u32), keyboard: bool, extra: serde_json::Value) {
        let mut t = serde_json::json!({
            "name": self.name, "role": role, "out": self.out, "kbd": keyboard,
            "x": rect.0, "y": rect.1, "w": rect.2, "h": rect.3,
        });
        if let (Some(t), serde_json::Value::Object(extra)) = (t.as_object_mut(), extra) {
            t.extend(extra);
        }
        let t = t.to_string();
        if *self.title.borrow() != t {
            self.top.set_title(t.clone());
            *self.title.borrow_mut() = t;
        }
    }

    fn destroy(&self) {
        self.top.destroy();
        self.xdg.destroy();
    }
}

/// What the pixel under a hosted window is to the compositor.
enum Base {
    /// GNOME: a toplevel in the corner of the output, that the helper
    /// extension puts in its place. The clicks go through it.
    Shell(Placed),
    /// A layer stretched over all of the output: what is in it can be
    /// anywhere, and the clicks outside land on it (`Wl::set_holes`).
    Layer(zwlr_layer_surface_v1::ZwlrLayerSurfaceV1),
}

pub(super) struct Host {
    base: Base,
    pub wl: wl_surface::WlSurface,
    viewport: Option<wp_viewport::WpViewport>,
    sub: wl_subsurface::WlSubsurface,
    /// Global name of its output.
    output: u32,
    /// Closes with a click outside it: the extension watches for them, or
    /// they land on it.
    catches: bool,
    catching: Cell<bool>,
    /// Its pixel (premultiplied ARGB) and size: the output's for a dimmer.
    shown: Cell<Option<(u32, (u32, u32))>>,
    pixel: RefCell<Option<ShmBuffer>>,
}

impl Host {
    fn describe(&self, wl: &Wl, keyboard: bool) {
        match &self.base {
            Base::Shell(p) => {
                let (w, h) = wl.output_logical(self.output);
                p.describe("layer", (0, 0, w, h), keyboard, serde_json::json!({"caza": self.catching.get()}));
            }
            Base::Layer(ls) => ls.set_keyboard_interactivity(interactivity(keyboard)),
        }
    }
}

/// All of the keyboard or nothing: Hyprland moves the focus of a layer that
/// takes it "on demand" with the pointer, and a popup that loses it closes.
fn interactivity(keyboard: bool) -> KeyboardInteractivity {
    if keyboard { KeyboardInteractivity::Exclusive } else { KeyboardInteractivity::None }
}

/// One wl_surface with its role and its buffers. The engine keeps the
/// pixels (`content`) and the damage; `commit` hands them over.
pub(super) struct Surf {
    pub wl: wl_surface::WlSurface,
    pub role: Role,
    pub viewport: Option<wp_viewport::WpViewport>,
    pub frac: Option<wp_fractional_scale_v1::WpFractionalScaleV1>,
    pub configured: bool,
    /// Logical size from the last configure (0 = the client chooses).
    pub conf_size: (u32, u32),
    pub frame_pending: bool,
    pub buffers: Vec<ShmBuffer>,
    /// Placement committed last: (logical x, y, w, h).
    pub placed: Option<(i32, i32, u32, u32)>,
    /// The content inside a surface grown to whole logical pixels
    /// (`pixel_step`): offset, and the surface's size.
    pub pad: (i32, i32),
    pub frame: Option<(u32, u32)>,
    /// Input region committed last (None = whole surface).
    pub input: Option<Option<Vec<(i32, i32, i32, i32)>>>,
    pub keyboard: Option<bool>,
    /// What a catcher leaves to others, as committed last (`Wl::set_holes`;
    /// Some(None): it catches nothing).
    pub holes: Option<Option<Vec<Area>>>,
    pub up: Up,
}

impl Surf {
    /// The name of a normal window.
    pub fn set_title(&self, title: &str) {
        if let Role::Toplevel(_, top) = &self.role {
            top.set_title(title.to_string());
        }
    }
}

impl Host {
    /// The pixel it shows, premultiplied.
    pub fn fill(&self) -> Option<u32> {
        self.shown.get().map(|(argb, _)| argb)
    }
    /// Where the content goes, logical (with the host's next commit).
    pub fn place_content(&self, (x, y): (i32, i32)) {
        self.sub.set_position(x, y);
    }
}

impl Surf {
    pub fn id(&self) -> ObjectId {
        self.wl.id()
    }

    /// The surface behind the content, which catches the clicks outside it
    /// and holds its keyboard focus.
    pub fn host_id(&self) -> Option<ObjectId> {
        match &self.role {
            Role::Hosted(h) => Some(h.wl.id()),
            _ => None,
        }
    }

    /// Its host is a layer.
    pub fn on_layer(&self) -> bool {
        matches!(&self.role, Role::Hosted(h) if matches!(h.base, Base::Layer(_)))
    }

    /// Attach again what it shows, with nothing changed in it. Hyprland (0.57)
    /// takes the size of a viewport only from a commit that has a buffer: the
    /// content of a panel stayed as the one pixel it waits in.
    pub fn attach_again(&self) {
        // (Not any that has them: one of the colors to come may be ready already, of another size.)
        if let Some(b) = self.buffers.iter().find(|b| self.up.px.as_ref().is_some_and(|(up, _)| *up == b.buffer)) {
            b.busy.store(true, Ordering::Release);
            self.wl.attach(Some(&b.buffer), 0, 0);
        }
    }

    /// Commit state without new pixels. A subsurface's goes with its parent's.
    pub fn commit_state(&self) {
        self.wl.commit();
        if let Role::Hosted(h) = &self.role {
            h.wl.commit();
        }
    }

    /// Two free ones, each with `content` in it: what is about to be drawn
    /// frame after frame doesn't wait for the memory.
    pub fn get_ready(&mut self, wl: &Wl, content: &[u8], w: u32, h: u32) -> R<bool> {
        if self.frame.is_some_and(|f| f != (w, h)) || self.buffers.iter().filter(|b| !b.is_busy() && (b.w, b.h) == (w, h)).count() >= 2 {
            return Ok(false);
        }
        let mut b = ShmBuffer::new(wl, w, h)?;
        b.fill_from(content);
        self.buffers.push(b);
        Ok(true)
    }

    /// A buffer of `w`x`h` the compositor is not reading.
    pub fn free_buffer(&mut self, wl: &Wl, w: u32, h: u32) -> R<&mut ShmBuffer> {
        self.buffers.retain(|b| (b.w, b.h) == (w, h) || b.is_busy());
        let i = match self.buffers.iter().position(|b| !b.is_busy() && (b.w, b.h) == (w, h)) {
            Some(i) => i,
            None => {
                self.buffers.push(ShmBuffer::new(wl, w, h)?);
                self.buffers.len() - 1
            }
        };
        Ok(&mut self.buffers[i])
    }

    pub fn destroy(self) {
        if let Some(v) = &self.viewport {
            v.destroy();
        }
        if let Some(f) = &self.frac {
            f.destroy();
        }
        match &self.role {
            Role::Layer(l) => l.destroy(),
            Role::Toplevel(s, t) => {
                t.destroy();
                s.destroy();
            }
            Role::Bar(p) => p.destroy(),
            Role::Tip(s) => s.destroy(),
            Role::Hosted(h) => {
                // The host first: everything goes away in one frame.
                match &h.base {
                    Base::Shell(p) => p.destroy(),
                    Base::Layer(ls) => ls.destroy(),
                }
                if let Some(v) = &h.viewport {
                    v.destroy();
                }
                h.sub.destroy();
                h.wl.destroy();
            }
        }
        self.wl.destroy();
        drop(self.buffers);
    }
}

/// A part of some pixels: x, y, width, height.
pub type Piece = (f64, f64, f64, f64);

/// `part` of pixels that are `px` big, inside of them whatever it is: past their end the
/// compositor ends whoever asks, and so it does for a part of no size.
pub fn within((wide, high): (u32, u32), (x, y, w, h): Piece) -> Piece {
    /// What the protocol counts in.
    const STEP: f64 = 1.0 / 256.0;
    let axis = |from: f64, long: f64, most: u32| {
        let most = f64::from(most.max(1));
        let q = |v: f64| (v / STEP).floor() * STEP;
        // (What is no number is none of these.)
        let from = if from > 0.0 { q(from.min(most - STEP)) } else { 0.0 };
        let long = if long > STEP { q(long.min(most - from)) } else { STEP };
        (from, long)
    };
    let ((x, w), (y, h)) = (axis(x, w, wide), axis(y, h, high));
    (x, y, w, h)
}
/// The only way to have a viewport show a part of its pixels, that are `px` big: that part and
/// no more than there is, `size` logical pixels big. Its window may have another size already
/// (another scale, another page, a monitor that went) and its pixels still be the ones before.
pub fn cut(v: &wp_viewport::WpViewport, px: (u32, u32), part: Piece, size: (i32, i32)) {
    let (x, y, w, h) = within(px, part);
    v.set_source(x, y, w, h);
    v.set_destination(size.0.max(1), size.1.max(1));
}

/// What a surface shows.
#[derive(Default)]
pub struct Up {
    /// The pixels that were attached last, and their size.
    px: Option<(wl_buffer::WlBuffer, (u32, u32))>,
    /// It was told to show a part of them.
    parted: Cell<bool>,
}
impl Up {
    /// All of that part is in them.
    pub fn has(&self, part: Piece) -> bool {
        self.px.as_ref().is_none_or(|(_, px)| within(*px, part) == part)
    }
    /// That part of them from the next commit on.
    pub fn cut(&self, v: &wp_viewport::WpViewport, part: Piece, size: (i32, i32)) {
        self.parted.set(true);
        cut(v, self.px.as_ref().map_or((1, 1), |(_, px)| *px), part, size);
    }
}

/// How a window kind maps to a layer surface.
pub(super) struct LayerSpec {
    pub layer: Layer,
    pub keyboard: bool,
}

pub(super) fn layer_spec(kind: &WindowKind) -> LayerSpec {
    match kind {
        WindowKind::Dock { .. } => LayerSpec { layer: Layer::Top, keyboard: false },
        WindowKind::Overlay { close_on_outside, .. } => LayerSpec { layer: Layer::Overlay, keyboard: *close_on_outside },
        WindowKind::Dialog { .. } => LayerSpec { layer: Layer::Overlay, keyboard: true },
        WindowKind::Normal { .. } => LayerSpec { layer: Layer::Top, keyboard: false },
    }
}

/// All of its output, whatever others reserve.
fn cover(ls: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1) {
    ls.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
    ls.set_exclusive_zone(-1);
    ls.set_size(0, 0);
}

fn anchor_of(edge: Edge) -> Anchor {
    match edge {
        Edge::Left => Anchor::Left | Anchor::Top | Anchor::Bottom,
        Edge::Right => Anchor::Right | Anchor::Top | Anchor::Bottom,
        Edge::Top => Anchor::Top | Anchor::Left | Anchor::Right,
        Edge::Bottom => Anchor::Bottom | Anchor::Left | Anchor::Right,
    }
}

impl Wl {
    pub fn surface_extras(&self, s: &wl_surface::WlSurface) -> (Option<wp_viewport::WpViewport>, Option<wp_fractional_scale_v1::WpFractionalScaleV1>) {
        let viewport = self.viewporter.as_ref().map(|v| v.get_viewport(s, &self.qh, ()));
        let frac = self.fractional.as_ref().map(|f| f.get_fractional_scale(s, &self.qh, s.id()));
        (viewport, frac)
    }

    /// A layer surface on `output`; the first commit (no buffer) asks for
    /// its configure.
    pub fn layer_surface(&self, output: u32, layer: Layer, namespace: &str, keyboard: bool) -> R<Surf> {
        let compositor = self.compositor.as_ref().ok_or("no compositor")?;
        let shell = self.layer_shell.as_ref().ok_or("no layer shell")?;
        let wl = compositor.create_surface(&self.qh, ());
        let (viewport, frac) = self.surface_extras(&wl);
        let ls = shell.get_layer_surface(&wl, self.output_proxy(output), layer, namespace.to_string(), &self.qh, wl.id());
        ls.set_keyboard_interactivity(interactivity(keyboard));
        Ok(Surf {
            wl,
            role: Role::Layer(ls),
            viewport,
            frac,
            configured: false,
            conf_size: (0, 0),
            frame_pending: false,
            buffers: Vec::new(),
            placed: None,
            pad: (0, 0),
            frame: None,
            input: None,
            keyboard: Some(keyboard),
            holes: None,
            up: Up::default(),
        })
    }

    fn placed(&self, xdg: xdg_surface::XdgSurface, content: &ObjectId, name: &str, output: u32) -> Placed {
        let top = xdg.get_toplevel(&self.qh, content.clone());
        top.set_app_id(APP_ID.into());
        Placed {
            xdg,
            top,
            name: name.into(),
            out: self.output_name(output).unwrap_or_default().into(),
            title: RefCell::default(),
        }
    }

    /// Whether popups go in a hosted surface, which is what panels need: on
    /// GNOME all do, for want of layers; on Hyprland with what it takes to
    /// stretch and stack surfaces. `NOSBAR_PANELS=0` has them painted in a
    /// layer of their own there, as in any other compositor.
    pub fn hosts(&self) -> bool {
        match crate::session::wm() {
            crate::session::Wm::Gnome => true,
            crate::session::Wm::Hyprland => {
                self.subcompositor.is_some() && self.viewporter.is_some() && std::env::var_os("NOSBAR_PANELS").is_none_or(|v| v != "0")
            }
            _ => false,
        }
    }

    /// GNOME has no layer-shell: the stand-in for `layer_surface`, placed
    /// and stacked by the helper extension.
    pub fn gnome_surface(&self, output: u32, kind: &WindowKind, name: &str, keyboard: bool) -> R<Surf> {
        let compositor = self.compositor.as_ref().ok_or("no compositor")?;
        let base = self.wm_base.as_ref().ok_or("no xdg_wm_base")?;
        if !matches!(kind, WindowKind::Dock { .. }) && name != TOOLTIP {
            return self.hosted(output, kind, keyboard, |host, id| {
                let xdg = base.get_xdg_surface(host, &self.qh, id.clone());
                Ok(Base::Shell(self.placed(xdg, id, name, output)))
            });
        }
        let wl = compositor.create_surface(&self.qh, ());
        let (viewport, frac) = self.surface_extras(&wl);
        let xdg = base.get_xdg_surface(&wl, &self.qh, wl.id());
        let role = Role::Bar(self.placed(xdg, &wl.id(), name, output));
        Ok(Surf {
            wl,
            role,
            viewport,
            frac,
            configured: false,
            conf_size: (0, 0),
            frame_pending: false,
            buffers: Vec::new(),
            placed: None,
            pad: (0, 0),
            frame: None,
            input: None,
            keyboard: Some(keyboard),
            holes: None,
            up: Up::default(),
        })
    }

    /// A popup on a layer-shell with `hosts`: its base covers `output`.
    /// `under`: below the ones of its kind that are there already, and above the bars. (In a layer
    /// the last one to come is over the rest.)
    pub fn hosted_layer(&self, output: u32, kind: &WindowKind, under: bool, name: &str, keyboard: bool) -> R<Surf> {
        let shell = self.layer_shell.as_ref().ok_or("no layer shell")?;
        let layer = if under { Layer::Top } else { layer_spec(kind).layer };
        self.hosted(output, kind, keyboard, |host, id| {
            let ls = shell.get_layer_surface(host, self.output_proxy(output), layer, namespace::of(name, kind).into(), &self.qh, id.clone());
            cover(&ls);
            Ok(Base::Layer(ls))
        })
    }

    /// The content and its host, with the base that `base` makes of it.
    fn hosted(&self, output: u32, kind: &WindowKind, keyboard: bool, base: impl FnOnce(&wl_surface::WlSurface, &ObjectId) -> R<Base>) -> R<Surf> {
        let compositor = self.compositor.as_ref().ok_or("no compositor")?;
        let subs = self.subcompositor.as_ref().ok_or("no wl_subcompositor")?;
        let wl = compositor.create_surface(&self.qh, ());
        let (viewport, frac) = self.surface_extras(&wl);
        let host = compositor.create_surface(&self.qh, ());
        // Its events are the content's: the engine knows one surface.
        let base = base(&host, &wl.id())?;
        // GNOME: the clicks outside go to whatever is there; the extension
        // tells when one closes the popup. A layer takes them (`set_holes`).
        let none = compositor.create_region(&self.qh, ());
        host.set_input_region(Some(&none));
        none.destroy();
        let sub = subs.get_subsurface(&wl, &host, &self.qh, ());
        let catches = matches!(kind, WindowKind::Dialog { .. } | WindowKind::Overlay { close_on_outside: true, .. });
        let host = Host {
            base,
            viewport: self.viewporter.as_ref().map(|v| v.get_viewport(&host, &self.qh, ())),
            wl: host,
            sub,
            output,
            catches,
            catching: Cell::new(catches),
            shown: Cell::default(),
            pixel: RefCell::default(),
        };
        host.describe(self, keyboard);
        Ok(Surf {
            wl,
            role: Role::Hosted(Box::new(host)),
            viewport,
            frac,
            configured: false,
            conf_size: (0, 0),
            frame_pending: false,
            buffers: Vec::new(),
            placed: None,
            pad: (0, 0),
            frame: None,
            input: None,
            keyboard: Some(keyboard),
            holes: None,
            up: Up::default(),
        })
    }

    /// Whether a click outside a popup closes it (not while its closing
    /// transition plays). Sent with `set_keyboard`.
    pub fn set_catching(&self, s: &mut Surf, on: bool) {
        let Role::Hosted(h) = &s.role else { return };
        h.catching.set(on && h.catches);
        h.describe(self, s.keyboard.unwrap_or(false));
        if !on {
            self.set_holes(s, &[]);
        }
    }

    /// The clicks a catcher takes, or the layer under a popup: all of its
    /// output but `holes`, which are of others.
    pub fn set_holes(&self, s: &mut Surf, holes: &[Area]) {
        let (wl, on) = match &s.role {
            Role::Hosted(h) if matches!(h.base, Base::Layer(_)) => (&h.wl, h.catching.get()),
            Role::Layer(_) => (&s.wl, true),
            _ => return,
        };
        let same = match &s.holes {
            Some(Some(had)) => on && had == holes,
            Some(None) => !on,
            None => false,
        };
        let Some(c) = self.compositor.as_ref().filter(|_| !same) else { return };
        let region = c.create_region(&self.qh, ());
        if on {
            region.add(0, 0, 1 << 20, 1 << 20);
            for &(x, y, w, h) in holes {
                region.subtract(x, y, w, h);
            }
        }
        wl.set_input_region(Some(&region));
        region.destroy();
        wl.commit();
        s.holes = Some(on.then(|| holes.to_vec()));
    }

    /// A premultiplied `argb` as a pixel of our buffers.
    fn bytes_of(&self, argb: u32) -> [u8; 4] {
        let [b, g, r, a] = argb.to_le_bytes();
        if self.rgba { [r, g, b, a] } else { [b, g, r, a] }
    }

    /// The color behind a hosted surface's content (a dialog's dimmer).
    /// Shown with its next commit.
    pub fn host_fill(&self, s: &Surf, argb: u32) -> R<()> {
        let Role::Hosted(h) = &s.role else { return Ok(()) };
        let argb = if argb == 0 && self.blurs_behind(&h.wl) { super::blur::HARDLY } else { argb };
        let size = match &h.base {
            Base::Shell(_) if argb >> 24 == 0 => (1, 1),
            Base::Layer(_) if s.conf_size.0 > 0 && s.conf_size.1 > 0 => s.conf_size,
            _ => self.output_logical(h.output),
        };
        // Of an output that went nothing is known, and a size of nothing ends the bar.
        let size = (size.0.max(1), size.1.max(1));
        if h.shown.get() == Some((argb, size)) {
            return Ok(());
        }
        let (w, hh) = if h.viewport.is_some() { (1, 1) } else { size };
        let mut buf = ShmBuffer::new(self, w, hh)?;
        for p in buf.bytes().chunks_exact_mut(4) {
            p.copy_from_slice(&self.bytes_of(argb));
        }
        h.wl.attach(Some(&buf.buffer), 0, 0);
        h.wl.damage_buffer(0, 0, i32::MAX, i32::MAX);
        if let Base::Shell(p) = &h.base {
            // The window is the corner pixel, whatever the content covers.
            p.xdg.set_window_geometry(0, 0, 1, 1);
        }
        if let Some(v) = &h.viewport {
            v.set_destination(size.0 as i32, size.1 as i32);
        }
        h.shown.set(Some((argb, size)));
        *h.pixel.borrow_mut() = Some(buf);
        Ok(())
    }

    /// A full-output layer surface under the popups that takes the clicks
    /// outside them (the X11 InputOnly catcher) and shows a dialog's dimmer.
    /// Where popups have a host that does it, only for the other outputs: over
    /// a full screen window too.
    pub fn catcher(&self, output: u32) -> R<Surf> {
        let layer = if self.hosts() { Layer::Overlay } else { Layer::Top };
        let s = self.layer_surface(output, layer, namespace::CATCHER, false)?;
        if let Role::Layer(ls) = &s.role {
            cover(ls);
        }
        s.wl.commit();
        Ok(s)
    }

    /// What a bar takes from the windows (`zone` logical pixels at `edge`), as
    /// a layer apart. One that reserves is laid out in what the ones before it
    /// left: a dock would cut a bar at a side short, or the other way around.
    /// And its zone changes without the bar noticing.
    pub fn room(&self, output: u32, edge: Edge, zone: u32) -> R<Surf> {
        let mut s = self.layer_surface(output, Layer::Bottom, namespace::ROOM, false)?;
        if let Role::Layer(ls) = &s.role {
            ls.set_anchor(match edge {
                Edge::Left => Anchor::Left,
                Edge::Right => Anchor::Right,
                Edge::Top => Anchor::Top,
                Edge::Bottom => Anchor::Bottom,
            });
            ls.set_size(1, 1);
        }
        self.set_input(&mut s, Some(Vec::new()), 1.0);
        self.set_room(&s, zone);
        Ok(s)
    }

    pub fn set_room(&self, s: &Surf, zone: u32) {
        if let Role::Layer(ls) = &s.role {
            ls.set_exclusive_zone(zone as i32);
            s.wl.commit();
        }
    }

    pub fn toplevel(&self, app_id: &str, title: &str, min: (u32, u32)) -> R<Surf> {
        let compositor = self.compositor.as_ref().ok_or("no compositor")?;
        let base = self.wm_base.as_ref().ok_or("no xdg_wm_base")?;
        let wl = compositor.create_surface(&self.qh, ());
        let (viewport, frac) = self.surface_extras(&wl);
        let xs = base.get_xdg_surface(&wl, &self.qh, wl.id());
        let tl = xs.get_toplevel(&self.qh, wl.id());
        tl.set_app_id(app_id.to_string());
        tl.set_title(title.to_string());
        tl.set_min_size(min.0 as i32, min.1 as i32);
        wl.commit();
        Ok(Surf {
            wl,
            role: Role::Toplevel(xs, tl),
            viewport,
            frac,
            configured: false,
            conf_size: (0, 0),
            frame_pending: false,
            buffers: Vec::new(),
            placed: None,
            pad: (0, 0),
            frame: None,
            input: None,
            keyboard: None,
            holes: None,
            up: Up::default(),
        })
    }

    /// Put a layer surface at physical `geom` (monitor-relative) for `kind`.
    /// Docks are anchored to their edge, all along it (`room` has their zone).
    pub fn place(&self, s: &mut Surf, kind: &WindowKind, geom: Rect, own: Scale) {
        if matches!(s.role, Role::Toplevel(..) | Role::Tip(_)) {
            return;
        }
        let scale = own.surface();
        // A fraction of a pixel off, the compositor would blur it.
        let geom = {
            let g = grown(geom, pixel_step(scale));
            s.pad = (geom.x - g.x, geom.y - g.y);
            s.frame = Some((g.w, g.h));
            g
        };
        let lg = |v: f32| (v / scale).round();
        let (x, y) = (lg(geom.x as f32) as i32, lg(geom.y as f32) as i32);
        let (w, h) = (lg(geom.w as f32).max(1.0) as u32, lg(geom.h as f32).max(1.0) as u32);
        if s.placed == Some((x, y, w, h)) {
            return;
        }
        s.placed = Some((x, y, w, h));
        let ls = match (&s.role, kind) {
            (Role::Layer(ls), _) => ls,
            (Role::Hosted(host), _) => return host.sub.set_position(x, y),
            (Role::Bar(p), WindowKind::Dock { edge, zone, .. }) => {
                let edge = match edge {
                    Edge::Left => "left",
                    Edge::Right => "right",
                    Edge::Top => "top",
                    Edge::Bottom => "bottom",
                };
                return p.describe("bar", (x, y, w, h), false, serde_json::json!({"edge": edge, "zone": own.told(*zone)}));
            }
            (Role::Bar(p), _) => return p.describe("tip", (x, y, w, h), false, serde_json::json!({})),
            _ => return,
        };
        match kind {
            WindowKind::Dock { edge, .. } => {
                ls.set_anchor(anchor_of(*edge));
                ls.set_exclusive_zone(-1);
                match edge {
                    Edge::Left | Edge::Right => ls.set_size(w, 0),
                    Edge::Top | Edge::Bottom => ls.set_size(0, h),
                }
            }
            _ => {
                ls.set_anchor(Anchor::Top | Anchor::Left);
                ls.set_exclusive_zone(-1);
                ls.set_margin(y, 0, 0, x);
                ls.set_size(w, h);
            }
        }
    }

    pub fn set_keyboard(&self, s: &mut Surf, on: bool) {
        if s.keyboard.is_none() || s.keyboard == Some(on) {
            return;
        }
        s.keyboard = Some(on);
        match &s.role {
            Role::Layer(ls) => ls.set_keyboard_interactivity(interactivity(on)),
            Role::Hosted(h) => h.describe(self, on),
            _ => return,
        }
        s.commit_state();
    }

    /// Input region in physical pixels relative to the surface (None = all).
    pub fn set_input(&self, s: &mut Surf, rects: Option<Vec<(i32, i32, i32, i32)>>, scale: f32) {
        if s.input.as_ref() == Some(&rects) {
            return;
        }
        match &rects {
            None => s.wl.set_input_region(None),
            Some(list) => {
                let Some(c) = &self.compositor else { return };
                let region = c.create_region(&self.qh, ());
                for &(x, y, w, h) in list {
                    let (x, y) = (x + s.pad.0, y + s.pad.1);
                    let x0 = (x as f32 / scale).floor() as i32;
                    let y0 = (y as f32 / scale).floor() as i32;
                    let x1 = ((x + w) as f32 / scale).ceil() as i32;
                    let y1 = ((y + h) as f32 / scale).ceil() as i32;
                    region.add(x0, y0, x1 - x0, y1 - y0);
                }
                s.wl.set_input_region(Some(&region));
                region.destroy();
            }
        }
        s.input = Some(rects);
    }

    /// Commit a hosted window whole, with a frame callback.
    pub fn commit_host(&self, s: &mut Surf) {
        if let Role::Hosted(h) = &s.role {
            h.wl.frame(&self.qh, s.wl.id());
            self.ask_shown(&h.wl);
            self.sent.set(std::time::Instant::now());
            s.frame_pending = true;
            h.wl.commit();
        }
    }

    /// Attach `content` (`w`x`h` physical) with `damage` (physical
    /// rects, None = all) and commit, with a frame callback.
    pub fn attach(
        &self,
        s: &mut Surf,
        content: &[u8],
        w: u32,
        h: u32,
        damage: Option<&[(usize, usize, usize, usize)]>,
        fade: Option<Fade>,
        scale: f32,
    ) -> R<()> {
        let frame = s.frame.unwrap_or((w, h));
        self.pixels(s, content, w, h, damage, fade)?;
        self.scale_surface(s, frame.0, frame.1, scale);
        s.wl.frame(&self.qh, s.wl.id());
        self.ask_shown(&s.wl);
        self.sent.set(std::time::Instant::now());
        s.frame_pending = true;
        s.commit_state();
        Ok(())
    }

    /// The new pixels of a surface, to go with its next commit.
    pub fn pixels(&self, s: &mut Surf, content: &[u8], w: u32, h: u32, damage: Option<&[(usize, usize, usize, usize)]>, fade: Option<Fade>) -> R<()> {
        let (pad, frame) = (s.pad, s.frame.unwrap_or((w, h)));
        // Inside a bigger frame the buffer is always written whole.
        let whole = frame == (w, h);
        let mixed = fade.as_ref().map(|f| if whole { f.of.changes(f.now) } else { vec![f.of.area()] });
        for b in &mut s.buffers {
            b.missed(damage.filter(|_| whole));
            if let Some(area) = &mixed {
                b.missed(Some(area));
            }
        }
        let buf = s.free_buffer(self, frame.0, frame.1)?;
        match &fade {
            Some(f) if whole => buf.fill_mixed(content, f),
            None if whole => buf.fill_from(content),
            _ => {
                copy_into(buf.bytes(), frame, content, (w, h), pad);
                if let Some(f) = &fade {
                    f.of.draw_in(f.of.area(), content, f.share, Some(f.now), f.over, buf.bytes(), frame.0 as usize, (pad.0 as usize, pad.1 as usize));
                }
            }
        }
        buf.busy.store(true, Ordering::Release);
        let buffer = buf.buffer.clone();
        s.wl.attach(Some(&buffer), 0, 0);
        s.up.px = Some((buffer, frame));
        if let Some(v) = s.viewport.as_ref().filter(|_| s.up.parted.get()) {
            // What it showed may be past the end of these. Who has a part of them to show says it
            // after this, and if they don't get to (an error) they go out with one that is right.
            s.up.cut(v, (0.0, 0.0, 1.0, 1.0), (1, 1));
        }
        match damage {
            Some(rects) => {
                for &(x, y, dw, dh) in rects.iter().chain(mixed.iter().flatten()) {
                    s.wl.damage_buffer(x as i32 + pad.0, y as i32 + pad.1, dw as i32, dh as i32);
                }
            }
            None => s.wl.damage_buffer(0, 0, frame.0 as i32, frame.1 as i32),
        }
        Ok(())
    }

    /// Map the buffer's physical pixels onto the logical surface size.
    fn scale_surface(&self, s: &Surf, w: u32, h: u32, scale: f32) {
        if let Some(v) = &s.viewport {
            if scale != 1.0 {
                let lw = ((w as f32 / scale).round() as i32).max(1);
                let lh = ((h as f32 / scale).round() as i32).max(1);
                v.set_destination(lw, lh);
            } else {
                v.set_destination(-1, -1);
            }
        } else if scale.fract() == 0.0 {
            s.wl.set_buffer_scale(scale as i32);
        }
    }

    /// A catcher: one pixel of `argb` (premultiplied) stretched over the output.
    pub fn present_fill(&self, s: &mut Surf, argb: u32) -> R<()> {
        let (lw, lh) = s.conf_size;
        if lw == 0 || lh == 0 {
            return Ok(());
        }
        let (w, h) = if s.viewport.is_some() { (1, 1) } else { (lw, lh) };
        let buf = s.free_buffer(self, w, h)?;
        let px = self.bytes_of(argb);
        for p in buf.bytes().chunks_exact_mut(4) {
            p.copy_from_slice(&px);
        }
        buf.busy.store(true, Ordering::Release);
        let buffer = buf.buffer.clone();
        s.wl.attach(Some(&buffer), 0, 0);
        s.wl.damage_buffer(0, 0, i32::MAX, i32::MAX);
        if let Some(v) = &s.viewport {
            v.set_destination(lw as i32, lh as i32);
        }
        s.wl.commit();
        Ok(())
    }

    /// Ask for a cursor shape (`wp_cursor_shape_v1`) for the surface the
    /// pointer entered last. Without the protocol the compositor's stays.
    pub fn set_cursor(&mut self, shape: CursorShape) {
        if self.cursor_shown == Some(shape) {
            return;
        }
        if let Some(d) = &self.cursor_device {
            let s = match shape {
                CursorShape::Default => wp_cursor_shape_device_v1::Shape::Default,
                CursorShape::Pointer => wp_cursor_shape_device_v1::Shape::Pointer,
                CursorShape::Text => wp_cursor_shape_device_v1::Shape::Text,
                CursorShape::Crosshair => wp_cursor_shape_device_v1::Shape::Crosshair,
                CursorShape::Move => wp_cursor_shape_device_v1::Shape::Move,
                CursorShape::Grab => wp_cursor_shape_device_v1::Shape::Grab,
                CursorShape::Grabbing => wp_cursor_shape_device_v1::Shape::Grabbing,
                CursorShape::Ns => wp_cursor_shape_device_v1::Shape::NsResize,
                CursorShape::Ew => wp_cursor_shape_device_v1::Shape::EwResize,
                CursorShape::Nwse => wp_cursor_shape_device_v1::Shape::NwseResize,
                CursorShape::Nesw => wp_cursor_shape_device_v1::Shape::NeswResize,
            };
            d.set_shape(self.enter_serial, s);
            self.cursor_shown = Some(shape);
        }
    }

    pub fn flush(&self) -> R<()> {
        self.conn.flush().map_err(e)
    }

    pub fn fd(&self) -> i32 {
        self.conn.as_fd().as_raw_fd()
    }
}

// ---------------------------------------------------------------- dispatch

impl Dispatch<wl_registry::WlRegistry, ()> for Wl {
    fn event(
        st: &mut Self,
        reg: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global { name, interface, version } => match interface.as_str() {
                // v4 for damage_buffer, used on every surface: an older one
                // counts as none (the error says so at connect).
                "wl_compositor" if version >= 4 => st.compositor = Some(bind(reg, qh, name, version, 4, ())),
                "wl_subcompositor" => st.subcompositor = Some(bind(reg, qh, name, version, 1, ())),
                "wl_shm" => st.shm = Some(bind(reg, qh, name, version, 1, ())),
                "wl_seat" if st.seat.is_none() => {
                    st.seat = Some(bind(reg, qh, name, version, 5, ()));
                    st.seat_name = Some(name);
                }
                "wl_seat" => st.spare_seats.push((name, version)),
                "wl_output" => {
                    let wl: wl_output::WlOutput = bind(reg, qh, name, version, 4, name);
                    let xdg = st.xdg_output.as_ref().map(|m| m.get_xdg_output(&wl, qh, name));
                    st.outputs.push(Output { global: name, wl: Some(wl), xdg, int_scale: 1, ..Default::default() });
                    st.events.push(Ev::OutputsChanged);
                }
                "zwlr_layer_shell_v1" => st.layer_shell = Some(bind(reg, qh, name, version, 4, ())),
                "xdg_wm_base" => st.wm_base = Some(bind(reg, qh, name, version, 5, ())),
                "zxdg_output_manager_v1" => {
                    let m: zxdg_output_manager_v1::ZxdgOutputManagerV1 = bind(reg, qh, name, version, 3, ());
                    for o in &mut st.outputs {
                        if let (None, Some(wl)) = (&o.xdg, &o.wl) {
                            o.xdg = Some(m.get_xdg_output(wl, qh, o.global));
                        }
                    }
                    st.xdg_output = Some(m);
                }
                "wp_alpha_modifier_v1" => st.alpha = Some(bind(reg, qh, name, version, 1, ())),
                "wp_viewporter" => st.viewporter = Some(bind(reg, qh, name, version, 1, ())),
                "wp_fractional_scale_manager_v1" => st.fractional = Some(bind(reg, qh, name, version, 1, ())),
                "wp_presentation" => st.presentation = Some(bind(reg, qh, name, version, 1, ())),
                "wp_cursor_shape_manager_v1" => {
                    let m: wp_cursor_shape_manager_v1::WpCursorShapeManagerV1 = bind(reg, qh, name, version, 1, ());
                    if let Some(p) = &st.pointer {
                        st.cursor_device = Some(m.get_pointer(p, qh, ()));
                    }
                    st.cursor_shape = Some(m);
                }
                "wl_data_device_manager" => st.data.manager = Some(bind(reg, qh, name, version, 3, ())),
                "zwp_pointer_gestures_v1" => {
                    st.normal.gestures = Some(bind(reg, qh, name, version, 1, ()));
                    st.watch_pinch();
                }
                "ext_background_effect_manager_v1" => st.blur.manager = Some(bind(reg, qh, name, version, 1, ())),
                "xdg_activation_v1" => st.normal.activation = Some(bind(reg, qh, name, version, 1, ())),
                "zxdg_exporter_v2" => st.normal.exporter = Some(bind(reg, qh, name, version, 1, ())),
                _ => {}
            },
            wl_registry::Event::GlobalRemove { name } if st.seat_name == Some(name) => {
                // Its devices go (KeyboardGone), then a replacement seat.
                if let Some(seat) = st.seat.take() {
                    st.seat_caps(&seat, wl_seat::Capability::empty());
                    if seat.version() >= 5 {
                        seat.release();
                    }
                }
                st.seat_name = None;
                if let Some((name, version)) = st.spare_seats.pop() {
                    st.seat = Some(bind(reg, qh, name, version, 5, ()));
                    st.seat_name = Some(name);
                }
            }
            wl_registry::Event::GlobalRemove { name } => {
                st.spare_seats.retain(|(n, _)| *n != name);
                if let Some(i) = st.outputs.iter().position(|o| o.global == name) {
                    let o = st.outputs.remove(i);
                    if let Some(x) = o.xdg {
                        x.destroy();
                    }
                    if let Some(w) = o.wl {
                        if w.version() >= 3 {
                            w.release();
                        }
                    }
                    st.events.push(Ev::OutputsChanged);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_shm::WlShm, ()> for Wl {
    fn event(st: &mut Self, _: &wl_shm::WlShm, ev: wl_shm::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_shm::Event::Format { format: WEnum::Value(wl_shm::Format::Abgr8888) } = ev {
            st.rgba = true;
        }
    }
}

impl Dispatch<wl_output::WlOutput, u32> for Wl {
    fn event(st: &mut Self, _: &wl_output::WlOutput, event: wl_output::Event, global: &u32, _: &Connection, _: &QueueHandle<Self>) {
        let Some(o) = st.outputs.iter_mut().find(|o| o.global == *global) else { return };
        match event {
            wl_output::Event::Mode { flags: WEnum::Value(f), width, height, refresh } if f.contains(wl_output::Mode::Current) => {
                o.mode = (width, height);
                o.refresh = refresh;
            }
            wl_output::Event::Scale { factor } => o.int_scale = factor,
            wl_output::Event::Name { name } => o.name = name,
            wl_output::Event::Done => {
                o.ready = true;
                st.events.push(Ev::OutputsChanged);
            }
            _ => {}
        }
    }
}

impl Dispatch<zxdg_output_v1::ZxdgOutputV1, u32> for Wl {
    fn event(st: &mut Self, _: &zxdg_output_v1::ZxdgOutputV1, event: zxdg_output_v1::Event, global: &u32, _: &Connection, _: &QueueHandle<Self>) {
        let Some(o) = st.outputs.iter_mut().find(|o| o.global == *global) else { return };
        match event {
            zxdg_output_v1::Event::LogicalSize { width, height } => o.logical = Some((width, height)),
            zxdg_output_v1::Event::LogicalPosition { x, y } => o.pos = (x, y),
            zxdg_output_v1::Event::Name { name } if o.name.is_empty() => o.name = name,
            _ => {}
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for Wl {
    fn event(st: &mut Self, seat: &wl_seat::WlSeat, event: wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(caps) } = event {
            if st.seat.as_ref() != Some(seat) {
                return;
            }
            st.seat_caps(seat, caps);
        }
    }
}

/// Linux input button codes to X button numbers.
fn x_button(code: u32) -> Option<u8> {
    match code {
        0x110 => Some(1),
        0x112 => Some(2),
        0x111 => Some(3),
        0x113 => Some(8),
        0x114 => Some(9),
        _ => None,
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for Wl {
    fn event(st: &mut Self, p: &wl_pointer::WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use wl_pointer::Event as P;
        match event {
            P::Enter { serial, surface, surface_x, surface_y } => {
                st.enter_serial = serial;
                st.cursor_shown = None;
                st.set_cursor(CursorShape::Default);
                st.events.push(Ev::PointerEnter { surface: surface.id(), x: surface_x, y: surface_y });
            }
            P::Leave { surface, .. } => st.events.push(Ev::PointerLeave { surface: surface.id() }),
            P::Motion { surface_x, surface_y, .. } => st.events.push(Ev::PointerMotion { x: surface_x, y: surface_y }),
            P::Button { serial, button, state, .. } => {
                if let Some(b) = x_button(button) {
                    let pressed = matches!(state, WEnum::Value(wl_pointer::ButtonState::Pressed));
                    if pressed {
                        st.input_serial = serial;
                    }
                    st.events.push(Ev::Button { button: b, pressed });
                }
            }
            P::Axis { axis: WEnum::Value(wl_pointer::Axis::VerticalScroll), value, .. } => {
                st.scroll_value += value;
                st.pan.1 += value;
                if p.version() < 5 {
                    st.flush_scroll();
                }
            }
            P::AxisDiscrete { axis: WEnum::Value(wl_pointer::Axis::VerticalScroll), discrete } => {
                st.scroll_discrete += discrete;
            }
            P::Axis { axis: WEnum::Value(wl_pointer::Axis::HorizontalScroll), value, .. } => st.pan.0 += value,
            P::AxisSource { axis_source: WEnum::Value(source) } => {
                st.fingers = matches!(source, wl_pointer::AxisSource::Finger | wl_pointer::AxisSource::Continuous);
            }
            P::AxisStop { axis: WEnum::Value(wl_pointer::Axis::VerticalScroll), .. } => st.lifted = true,
            P::Frame => {
                st.flush_scroll();
                if std::mem::take(&mut st.lifted) {
                    st.events.push(Ev::Lifted);
                }
            }
            _ => {}
        }
    }
}

impl Wl {
    /// One pointer frame's scroll as whole steps (a wheel notch, or 10
    /// units of smooth scrolling).
    fn flush_scroll(&mut self) {
        let (dx, dy) = std::mem::take(&mut self.pan);
        let fingers = std::mem::take(&mut self.fingers);
        if fingers && self.smooth {
            self.scroll_value = 0.0;
            if (dx, dy) != (0.0, 0.0) {
                self.events.push(Ev::Pan { dx, dy });
            }
            return;
        }
        let steps = if self.scroll_discrete != 0 {
            self.scroll_carry = 0.0;
            self.scroll_discrete
        } else {
            self.scroll_carry += self.scroll_value;
            let steps = (self.scroll_carry / 10.0).trunc();
            self.scroll_carry -= steps * 10.0;
            steps as i32
        };
        self.scroll_value = 0.0;
        self.scroll_discrete = 0;
        if fingers && dy != 0.0 {
            self.events.push(Ev::Fingers { dy, steps });
        } else if steps != 0 {
            self.events.push(Ev::Scroll { steps });
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for Wl {
    fn event(st: &mut Self, _: &wl_keyboard::WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use wl_keyboard::Event as K;
        match event {
            K::Keymap { format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1), fd, size } => {
                let mut text = vec![0u8; size as usize];
                // SAFETY: a read-only private mapping of the keymap fd the compositor sent.
                let ok = unsafe {
                    let ptr = libc::mmap(std::ptr::null_mut(), size as usize, libc::PROT_READ, libc::MAP_PRIVATE, fd.as_raw_fd(), 0);
                    if ptr == libc::MAP_FAILED {
                        false
                    } else {
                        std::ptr::copy_nonoverlapping(ptr as *const u8, text.as_mut_ptr(), size as usize);
                        libc::munmap(ptr, size as usize);
                        true
                    }
                };
                if ok {
                    st.events.push(Ev::Keymap(String::from_utf8_lossy(&text).into_owned()));
                }
            }
            K::Enter { surface, .. } => st.events.push(Ev::KeyEnter { surface: surface.id() }),
            K::Leave { surface, .. } => st.events.push(Ev::KeyLeave { surface: surface.id() }),
            K::Key { serial, key, state, .. } => {
                let pressed = matches!(state, WEnum::Value(wl_keyboard::KeyState::Pressed));
                if pressed {
                    st.input_serial = serial;
                }
                st.events.push(Ev::Key { code: key + 8, pressed });
            }
            K::Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => st.events.push(Ev::Mods {
                depressed: mods_depressed,
                latched: mods_latched,
                locked: mods_locked,
                group,
            }),
            K::RepeatInfo { rate, delay } => st.events.push(Ev::Repeat { rate, delay }),
            _ => {}
        }
    }
}

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, ObjectId> for Wl {
    fn event(
        st: &mut Self,
        ls: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        surface: &ObjectId,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure { serial, width, height } => {
                ls.ack_configure(serial);
                st.events.push(Ev::Configure { surface: surface.clone(), w: width, h: height });
            }
            zwlr_layer_surface_v1::Event::Closed => st.events.push(Ev::Closed { surface: surface.clone() }),
            _ => {}
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for Wl {
    fn event(_: &mut Self, base: &xdg_wm_base::XdgWmBase, event: xdg_wm_base::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            base.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ObjectId> for Wl {
    fn event(st: &mut Self, xs: &xdg_surface::XdgSurface, event: xdg_surface::Event, surface: &ObjectId, _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_surface::Event::Configure { serial } = event {
            // Acked before the engine hears of it: its first buffer can't
            // go out ahead of the ack, even when the toplevel's size came
            // in an earlier read. No size: 0x0, ours.
            xs.ack_configure(serial);
            let i = st.toplevel_size.iter().position(|(s, _)| s == surface);
            let (w, h) = i.map(|i| st.toplevel_size.swap_remove(i).1).unwrap_or((0, 0));
            if let Some(i) = st.toplevel_state.iter().position(|(s, _)| s == surface) {
                let state = st.toplevel_state.swap_remove(i).1;
                st.events.push(Ev::State { surface: surface.clone(), state });
            }
            st.events.push(Ev::Configure { surface: surface.clone(), w, h });
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ObjectId> for Wl {
    fn event(st: &mut Self, _: &xdg_toplevel::XdgToplevel, event: xdg_toplevel::Event, surface: &ObjectId, _: &Connection, _: &QueueHandle<Self>) {
        match event {
            xdg_toplevel::Event::Configure { width, height, states } => {
                st.toplevel_state.retain(|(s, _)| s != surface);
                st.toplevel_state.push((surface.clone(), super::normal::state_of(&states)));
                let size = (width.max(0) as u32, height.max(0) as u32);
                st.toplevel_size.retain(|(s, _)| s != surface);
                st.toplevel_size.push((surface.clone(), size));
            }
            xdg_toplevel::Event::ConfigureBounds { width, height } if width > 0 && height > 0 => {
                st.events.push(Ev::Bounds { surface: surface.clone(), w: width as u32, h: height as u32 });
            }
            xdg_toplevel::Event::Close => st.events.push(Ev::Closed { surface: surface.clone() }),
            _ => {}
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ObjectId> for Wl {
    fn event(st: &mut Self, _: &wl_callback::WlCallback, event: wl_callback::Event, surface: &ObjectId, _: &Connection, _: &QueueHandle<Self>) {
        if let wl_callback::Event::Done { .. } = event {
            st.events.push(Ev::Frame { surface: surface.clone() });
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, Arc<AtomicBool>> for Wl {
    fn event(_: &mut Self, _: &wl_buffer::WlBuffer, event: wl_buffer::Event, busy: &Arc<AtomicBool>, _: &Connection, _: &QueueHandle<Self>) {
        if let wl_buffer::Event::Release = event {
            busy.store(false, Ordering::Release);
        }
    }
}

impl Dispatch<wp_fractional_scale_v1::WpFractionalScaleV1, ObjectId> for Wl {
    fn event(
        st: &mut Self,
        _: &wp_fractional_scale_v1::WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        surface: &ObjectId,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // Each window draws at its own output's scale; the compositor's
        // preference for the surface wins over the one worked out from the
        // output's sizes.
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            st.events.push(Ev::PreferredScale { surface: surface.clone(), scale: scale as f32 / 120.0 });
        }
    }
}

delegate_noop!(Wl: ignore wl_compositor::WlCompositor);
delegate_noop!(Wl: ignore wl_subcompositor::WlSubcompositor);
delegate_noop!(Wl: ignore wl_subsurface::WlSubsurface);
delegate_noop!(Wl: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Wl: ignore wl_surface::WlSurface);
delegate_noop!(Wl: ignore wl_region::WlRegion);
delegate_noop!(Wl: ignore zwlr_layer_shell_v1::ZwlrLayerShellV1);
delegate_noop!(Wl: ignore zxdg_output_manager_v1::ZxdgOutputManagerV1);
delegate_noop!(Wl: ignore wp_viewporter::WpViewporter);
delegate_noop!(Wl: ignore wp_alpha_modifier_v1::WpAlphaModifierV1);
delegate_noop!(Wl: ignore wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1);
delegate_noop!(Wl: ignore wp_viewport::WpViewport);
delegate_noop!(Wl: ignore wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);
delegate_noop!(Wl: ignore wp_cursor_shape_manager_v1::WpCursorShapeManagerV1);
delegate_noop!(Wl: ignore wp_cursor_shape_device_v1::WpCursorShapeDeviceV1);

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn surfaces_grow_to_whole_logical_pixels() {
        assert_eq!([1.0, 2.0, 1.25, 1.5, 5.0 / 3.0, 1.75].map(pixel_step), [1, 2, 5, 3, 5, 7]);
        // 2560 / 2336: no short step, left as it is.
        assert_eq!(pixel_step(2560.0 / 2336.0), 1);
        assert_eq!(grown(Rect { x: 637, y: 0, w: 1001, h: 73 }, 5), Rect { x: 635, y: 0, w: 1005, h: 75 });
        assert_eq!(grown(Rect { x: -3, y: 5, w: 3, h: 10 }, 5), Rect { x: -5, y: 5, w: 5, h: 10 });
    }

    /// The config of the compositor has rules by these names.
    #[test]
    fn each_kind_of_surface_has_its_namespace() {
        use super::namespace::of;
        let dock = WindowKind::Dock { edge: Edge::Top, thickness: 56, zone: 44, start: 0 };
        let popup = WindowKind::Overlay { rect: None, close_on_outside: true, click_through: false };
        let note = WindowKind::Overlay { rect: None, close_on_outside: false, click_through: true };
        let dialog = WindowKind::Dialog { rect: None };
        for (name, kind, is) in [
            ("notch_bar", &dock, "nosbar-bar"),
            ("bar_left", &dock, "nosbar-bar"),
            ("dock", &dock, "nosbar-dock"),
            ("notch_live", &dock, "nosbar-live"),
            ("notch", &dialog, "nosbar-notch"),
            ("notch_pop", &popup, "nosbar-popup"),
            ("calendar", &popup, "nosbar-popup"),
            ("settings", &dialog, "nosbar-dialog"),
            ("notch_note", &note, "nosbar-notification"),
            ("osd", &note, "nosbar-osd"),
            ("snip", &note, "nosbar-capture"),
            ("notch_rec", &note, "nosbar-recorder"),
            ("notch_cam", &note, "nosbar-camera"),
            ("notch_carry", &note, "nosbar-drag"),
            (TOOLTIP, &note, "nosbar-tooltip"),
        ] {
            assert_eq!(of(name, kind), is, "{name}");
        }
    }

    #[test]
    fn content_is_copied_with_clear_margins() {
        let mut dst = vec![9u8; 3 * 3 * 4];
        copy_into(&mut dst, (3, 3), &[1, 1, 1, 1, 2, 2, 2, 2], (1, 2), (1, 1));
        let px: Vec<u8> = dst.chunks_exact(4).map(|p| p[0]).collect();
        assert_eq!(px, [0, 0, 0, 0, 1, 0, 0, 2, 0]);
    }

    #[test]
    fn the_extension_s_words() {
        use shell::{parse, Say, What};
        assert_eq!(parse(&json!({"que": "fuera"})), Some(Say::Outside));
        assert_eq!(
            parse(&json!({"que": "tecla", "sym": 97, "txt": "a", "mods": 1})),
            Some(Say::Key { sym: 97, text: "a".into(), mods: 1 })
        );
        assert_eq!(
            parse(&json!({"que": "boton", "name": "bar_left", "out": "eDP-1", "x": 9.5, "y": 20, "boton": 3, "abajo": true})),
            Some(Say::Pointer {
                name: "bar_left".into(),
                out: "eDP-1".into(),
                at: Some((9.5, 20.0)),
                what: What::Button { button: 3, pressed: true },
            })
        );
        assert_eq!(parse(&json!({"que": "boton", "name": "bar_left"})), None);
        assert_eq!(parse(&json!({"que": "otra"})), None);
    }
}
