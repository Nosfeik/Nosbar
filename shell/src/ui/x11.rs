//! X11 backend and event loop (x11rb RustConnection).
//!
//! One thread: `poll()` on the X socket and on the bus wake pipe. Each open
//! window keeps its element tree, layout and a BGRA copy of what the server
//! shows (the MIT-SHM segment itself, or a Vec without SHM), so a frame only
//! uploads changed pixel regions, and nothing when the fingerprint of the
//! tree did not change.

use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

use tiny_skia::Pixmap;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::randr::{self, ConnectionExt as _};
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::shm::{self, ConnectionExt as _};
use x11rb::protocol::xfixes::{self, ConnectionExt as _};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::element::{
    Chord, Drag, Element, KeyPress, Kind, MsgFn, Pointer, PointerPhase, ScrollDir, ShortcutKey, ShortcutStep,
};
use super::hash::frame_hash_with_path;
use super::field::{self, Done, Fields};
use super::keys::{Key, Keyboard};
use super::layout::{
    content_rects, element_at, hit_test, knob_len, node_at, Ctx, LNode, Layouter, RectF,
};
use super::paint::{ink_bounds, Painter};
use super::state::{Path, ViewState};
use super::transition::{self, Anim, FrameClock, Snapshot, Transition};
use super::press::{self, Press};
use super::{App, Edge, Effect, Rect, Screen, WindowKind, WindowSpec};

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DOCK,
        _NET_WM_WINDOW_TYPE_DIALOG,
        _NET_WM_WINDOW_TYPE_NORMAL,
        _NET_WM_WINDOW_TYPE_TOOLTIP,
        _NET_WM_STATE,
        _NET_WM_STATE_ABOVE,
        _NET_WM_STATE_STICKY,
        _NET_WM_NAME,
        _NET_WM_PID,
        UTF8_STRING,
        WM_PROTOCOLS,
        WM_DELETE_WINDOW,
        _XKB_RULES_NAMES,
    }
}

type R<T> = Result<T, String>;

fn e<E: std::fmt::Display>(err: E) -> String {
    err.to_string()
}

pub(super) const BLINK: Duration = Duration::from_millis(530);
fn trace_x11() -> bool {
    static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TRACE.get_or_init(|| std::env::var_os("NOSBAR_X11_TRACE").is_some())
}

pub(super) const SCROLL_STEP: f32 = super::rows::STEP;
/// Slack kept between a change taken into a transition and its next frame.
pub(super) const REBUILD_MARGIN: Duration = Duration::from_millis(1);

/// `NOSBAR_RENDER_TIMINGS`: what each frame costs, on stderr.
pub(super) fn timings() -> bool {
    static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *T.get_or_init(|| std::env::var_os("NOSBAR_RENDER_TIMINGS").is_some())
}

/// With `NOSBAR_RENDER_TIMINGS`: a step of the loop or of a transition frame
/// that took 0.2 ms or more, at the clock of `NOSBAR_FRAMETIMES`
/// (`tools/transition_timeline.py` puts both together).
pub(super) fn step_time(step: &str, win: &str, since: Instant) {
    if super::frames::on() {
        super::frames::step(step, win, since);
    }
    if timings() {
        let us = since.elapsed().as_micros();
        if us >= 200 {
            eprintln!("step t={:.3} win={win} {step} us={us}", transition::log_ms(since));
        }
    }
}

/// With `NOSBAR_RENDER_TIMINGS`: something that arrived (input, a topic).
pub(super) fn step_note(what: std::fmt::Arguments) {
    if super::frames::on() {
        super::frames::news(what);
    }
    if timings() {
        eprintln!("step t={:.3} {what}", transition::log_ms(Instant::now()));
    }
}

struct ShmBuf {
    seg: shm::Seg,
    ptr: *mut u8,
    len: usize,
}

enum Buf {
    Shm(ShmBuf),
    Plain(Vec<u8>),
}

impl Buf {
    fn bytes(&mut self) -> &mut [u8] {
        match self {
            // SAFETY: ptr/len come from a live shmat mapping owned by this Buf.
            Buf::Shm(s) => unsafe { std::slice::from_raw_parts_mut(s.ptr, s.len) },
            Buf::Plain(v) => v,
        }
    }
}

/// What the left button holds: a slider, or the handler of an `on_drag`
/// element, where it was pressed.
pub(super) type Held<M> = (Path, Option<MsgFn<M, Drag>>);

struct Win<M> {
    spec: WindowSpec,
    id: Window,
    gc: Gcontext,
    geom: Rect,
    /// Physical monitor the window is laid out on: the primary one, or the
    /// one under the pointer when it opened (dialogs and
    /// `App::on_pointer_monitor`).
    monitor: Rect,
    tree: Option<Element<M>>,
    node: Option<LNode>,
    vs: ViewState,
    need_view: bool,
    need_paint: bool,
    reuse_layout: bool,
    full_upload: bool,
    last_hash: Option<u64>,
    hash_path: Vec<u32>,
    canvas: Option<Pixmap>,
    buf: Option<Buf>,
    bounding_shape: Option<Vec<Rectangle>>,
    input_shape: Option<Vec<(i16, i16, u16, u16)>>,
    pending_input: Option<(super::element::Key, String)>,
    /// Button held.
    press: Option<Press>,
    /// The press is over and still shows, until then.
    seen: Option<Instant>,
    drag: Option<Held<M>>,
    has_focus: bool,
    damage: super::damage::Damage,
    damage_mask: Option<tiny_skia::Mask>,
    origin: (f32, f32),
    catcher: Option<Window>,
    backdrop: Option<Window>,
    backdrop_pixel: Option<u32>,
    mapped: bool,
    surface: Option<(u32, u32, u32)>,
    previous_focus: Option<Window>,
    /// View transition in progress (`ui::transition`).
    anim: Option<Anim>,
    /// Tree and layout on screen before a change that has a transition.
    prev: Option<(Element<M>, LNode)>,
    /// Closing with a transition: keyboard, focus and catcher already given
    /// back, only the picture is still on screen.
    released: bool,
    /// `on_pointer` element holding the pointer while a button is down:
    /// (button, path).
    pointer: Option<(u8, Path)>,
    /// `on_pointer` element under the pointer (no button held).
    pointer_hover: Option<Path>,
    /// A frame of `anim` is due (the frame clock ticked): it goes out before
    /// anything else this turn of the loop.
    frame_due: bool,
    /// What it costs to take a change of the view into `anim` (layout and
    /// pictures), to keep that work from landing on a frame.
    rebuild: Duration,
}

/// Managed by the window manager (`WindowKind::Normal`).
pub(super) fn is_normal(kind: &WindowKind) -> bool {
    matches!(kind, WindowKind::Normal { .. })
}

/// Geometry can change without changing the visual, input policy or XID.
pub(super) fn reusable(a: &WindowSpec, b: &WindowSpec) -> bool {
    a.name == b.name
        && match (&a.kind, &b.kind) {
            (WindowKind::Dock { .. }, WindowKind::Dock { .. })
            | (WindowKind::Dialog { .. }, WindowKind::Dialog { .. }) => true,
            (
                WindowKind::Overlay {
                    close_on_outside: a,
                    click_through: b,
                    ..
                },
                WindowKind::Overlay {
                    close_on_outside: c,
                    click_through: d,
                    ..
                },
            ) => a == c && b == d,
            _ => false,
        }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct IRect {
    pub(super) x0: usize,
    pub(super) y0: usize,
    pub(super) x1: usize,
    pub(super) y1: usize,
}

impl IRect {
    /// `r`, inside `area`, in the pixels of a picture of `area`.
    pub(super) fn of(r: Rect, area: Rect) -> Self {
        let (x0, y0) = ((r.x - area.x) as usize, (r.y - area.y) as usize);
        Self { x0, y0, x1: x0 + r.w as usize, y1: y0 + r.h as usize }
    }

    pub(super) fn pixels(&self) -> u64 {
        ((self.x1 - self.x0) * (self.y1 - self.y0)) as u64
    }

    pub(super) fn union(a: Option<IRect>, b: Option<IRect>) -> Option<IRect> {
        match (a, b) {
            (Some(a), Some(b)) => Some(IRect {
                x0: a.x0.min(b.x0),
                y0: a.y0.min(b.y0),
                x1: a.x1.max(b.x1),
                y1: a.y1.max(b.y1),
            }),
            (a, None) => a,
            (None, b) => b,
        }
    }
}

/// Swizzle u32 pixels into a reusable row (unless `rgba`, the canvas's own
/// order), then compare/copy the entire row.
/// Byte arrays keep this safe even for an unaligned Plain buffer, on either endian.
fn upload_rows(
    src: &[u8],
    dst: &mut [u8],
    width: usize,
    scan: IRect,
    full: bool,
    rgba: bool,
    swizzled: &mut Vec<[u8; 4]>,
) -> Option<IRect> {
    let scan = IRect { x1: scan.x1.min(width), y1: scan.y1.min(src.len() / (width * 4).max(1)), ..scan };
    if scan.x0 >= scan.x1 || scan.y0 >= scan.y1 {
        return None;
    }
    let px = (scan.x1 - scan.x0) * (scan.y1 - scan.y0);
    let rows = &mut dst[scan.y0 * width * 4..scan.y1 * width * 4];
    if px < super::crew::MANY {
        return upload_band(src, rows, width, scan, full, rgba, swizzled);
    }
    let all = std::sync::Mutex::new(None);
    super::crew::each(super::crew::bands(rows, width * 4, px), |(y, rows)| {
        let y0 = scan.y0 + y;
        let here = IRect { y0, y1: y0 + rows.len() / (width * 4), ..scan };
        if let Some(r) = upload_band(src, rows, width, here, full, rgba, &mut Vec::new()) {
            let mut all = all.lock().unwrap();
            *all = IRect::union(*all, Some(r));
        }
    });
    all.into_inner().unwrap()
}

/// The same of the rows of `scan`, which are all there is in `dst`.
fn upload_band(src: &[u8], dst: &mut [u8], width: usize, scan: IRect, full: bool, rgba: bool, swizzled: &mut Vec<[u8; 4]>) -> Option<IRect> {
    if !rgba {
        swizzled.resize(scan.x1 - scan.x0, [0; 4]);
    }
    // Around what changed: only what is out of it is compared pixel by pixel.
    let (mut x0, mut x1, mut rows) = (scan.x1 - scan.x0, 0, None);
    for y in scan.y0..scan.y1 {
        let start = (y * width + scan.x0) * 4;
        let stop = (y * width + scan.x1) * 4;
        let mut row = src[start..stop].as_chunks::<4>().0;
        if !rgba {
            for (out, rgba) in swizzled.iter_mut().zip(row) {
                let p = u32::from_le_bytes(*rgba);
                *out = ((p & 0xff00ff00) | ((p >> 16) & 0xff) | ((p & 0xff) << 16)).to_le_bytes();
            }
            row = swizzled;
        }
        let first = scan.y0 * width * 4;
        let (old, new) = (&mut dst[start - first..stop - first], row.as_flattened());
        if full || *old != *new {
            if full {
                (x0, x1) = (0, row.len());
            }
            if let Some((first, _)) = super::transition::apart(&old[..x0 * 4], &new[..x0 * 4]) {
                x0 = first;
            }
            if let Some((_, last)) = super::transition::apart(&old[x1 * 4..], &new[x1 * 4..]) {
                x1 += last + 1;
            }
            old.copy_from_slice(new);
            rows = Some((rows.map_or(y, |(from, _)| from), y + 1));
        }
    }
    rows.map(|(y0, y1)| IRect { x0: scan.x0 + x0, y0, x1: scan.x0 + x1, y1 })
}

/// Diff in small tiles so sparse glyphs do not upload the empty area between
/// rows/columns. Coalesce only when the extra copied area is cheap.
pub(super) fn upload_regions(
    src: &[u8],
    dst: &mut [u8],
    width: usize,
    scan: IRect,
    full: bool,
    one: bool,
    rgba: bool,
    row: &mut Vec<[u8; 4]>,
    rects: &mut Vec<IRect>,
) {
    rects.clear();
    static BBOX: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let bbox = one || *BBOX.get_or_init(|| std::env::var_os("NOSBAR_UPLOAD_BBOX").is_some());
    static TILE_WIDTH: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let tile_width = *TILE_WIDTH.get_or_init(|| {
        std::env::var("NOSBAR_UPLOAD_TILE_WIDTH")
            .ok()
            .and_then(|s| s.parse().ok())
            .filter(|n| (16..=1024).contains(n))
            .unwrap_or(128)
    });
    if full || bbox {
        if let Some(r) = upload_rows(src, dst, width, scan, full, rgba, row) {
            rects.push(r);
        }
        return;
    }
    for y in (scan.y0..scan.y1).step_by(32) {
        for x in (scan.x0..scan.x1).step_by(tile_width) {
            let tile = IRect {
                x0: x,
                y0: y,
                x1: (x + tile_width).min(scan.x1),
                y1: (y + 32).min(scan.y1),
            };
            if let Some(mut r) = upload_rows(src, dst, width, tile, false, rgba, row) {
                let mut i = 0;
                while i < rects.len() {
                    let a = rects[i];
                    let u = IRect::union(Some(a), Some(r)).unwrap();
                    let area = |r: IRect| (r.x1 - r.x0) * (r.y1 - r.y0);
                    if area(u) <= area(a) + area(r) + 128 {
                        r = u;
                        rects.swap_remove(i);
                        i = 0;
                    } else {
                        i += 1;
                    }
                }
                rects.push(r);
            }
        }
    }
}

/// Fully opaque horizontal runs, merged vertically when consecutive rows agree.
/// Keep the compositor's exact raster (including inset/text/child shadows), but
/// exclude translucent margins: X11 cannot blend them without a compositor.
/// Antialiased boundary pixels also need blending, so they stay outside SHAPE.
fn alpha_region(canvas: &Pixmap) -> Vec<Rectangle> {
    let width = canvas.width() as usize;
    let mut rects: Vec<Rectangle> = Vec::new();
    let mut previous = Vec::<usize>::new();
    for (y, row) in canvas.data().chunks_exact(width * 4).enumerate() {
        let mut current = Vec::new();
        let mut x = 0;
        while x < width {
            if row[x * 4 + 3] != 255 {
                x += 1;
                continue;
            }
            let start = x;
            while x < width && row[x * 4 + 3] == 255 {
                x += 1;
            }
            let length = (x - start) as u16;
            let index = previous
                .iter()
                .copied()
                .find(|&i| rects[i].x == start as i16 && rects[i].width == length);
            let i = if let Some(i) = index {
                rects[i].height += 1;
                i
            } else {
                rects.push(Rectangle {
                    x: start as i16,
                    y: y as i16,
                    width: length,
                    height: 1,
                });
                rects.len() - 1
            };
            current.push(i);
        }
        previous = current;
    }
    rects
}

struct X {
    upload_row: Vec<[u8; 4]>,
    upload_rects: Vec<IRect>,
    put_chunk: Vec<u8>,
    conn: RustConnection,
    root: Window,
    visual: Visualid,
    colormap: Colormap,
    atoms: Atoms,
    shm: bool,
    shape: bool,
    compositor_selection: Atom,
    composited: bool,
    monitor: Rect,
    max_req: usize,
}

/// RandR monitors with a size, the primary one first (empty without RandR).
fn monitors(conn: &RustConnection, root: Window) -> Vec<Rect> {
    if conn
        .extension_information(randr::X11_EXTENSION_NAME)
        .ok()
        .flatten()
        .is_none()
    {
        return Vec::new();
    }
    let Ok(Ok(rep)) = conn.randr_get_monitors(root, true).map(|c| c.reply()) else {
        return Vec::new();
    };
    let mut list: Vec<(bool, Rect)> = rep
        .monitors
        .iter()
        .filter(|m| m.width > 0 && m.height > 0)
        .map(|m| {
            (
                m.primary,
                Rect {
                    x: m.x as i32,
                    y: m.y as i32,
                    w: m.width as u32,
                    h: m.height as u32,
                },
            )
        })
        .collect();
    // Stable: without a primary the first monitor stays first.
    list.sort_by_key(|(primary, _)| !primary);
    list.into_iter().map(|(_, r)| r).collect()
}

fn monitor_geometry(conn: &RustConnection, root: Window, fallback: (u16, u16)) -> Rect {
    monitors(conn, root).first().copied().unwrap_or(Rect {
        x: 0,
        y: 0,
        w: fallback.0 as u32,
        h: fallback.1 as u32,
    })
}

/// The monitor containing (x, y), if any.
fn monitor_at(monitors: &[Rect], x: i32, y: i32) -> Option<Rect> {
    monitors
        .iter()
        .find(|m| x >= m.x && x < m.x + m.w as i32 && y >= m.y && y < m.y + m.h as i32)
        .copied()
}

impl X {
    fn connect() -> R<X> {
        let (conn, screen_num) = x11rb::connect(None).map_err(e)?;
        let screen = conn.setup().roots[screen_num].clone();
        let root = screen.root;
        let visual = screen
            .allowed_depths
            .iter()
            .filter(|d| d.depth == 32)
            .flat_map(|d| d.visuals.iter())
            .find(|v| v.class == VisualClass::TRUE_COLOR)
            .map(|v| v.visual_id)
            .ok_or("no 32-bit TrueColor visual")?;
        let colormap = conn.generate_id().map_err(e)?;
        conn.create_colormap(ColormapAlloc::NONE, colormap, root, visual)
            .map_err(e)?;
        let atoms = Atoms::new(&conn).map_err(e)?.reply().map_err(e)?;
        let shm = conn
            .extension_information(shm::X11_EXTENSION_NAME)
            .ok()
            .flatten()
            .is_some()
            && conn
                .shm_query_version()
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some()
            && std::env::var_os("NOSBAR_NO_SHM").is_none();
        let shape = conn
            .extension_information(shape::X11_EXTENSION_NAME)
            .ok()
            .flatten()
            .is_some();
        // Subscribe before querying the owner: a concurrent start/stop cannot be lost.
        conn.xfixes_query_version(5, 0)
            .map_err(e)?
            .reply()
            .map_err(e)?;
        let compositor_selection = conn
            .intern_atom(false, format!("_NET_WM_CM_S{screen_num}").as_bytes())
            .map_err(e)?
            .reply()
            .map_err(e)?
            .atom;
        conn.xfixes_select_selection_input(
            root,
            compositor_selection,
            xfixes::SelectionEventMask::SET_SELECTION_OWNER
                | xfixes::SelectionEventMask::SELECTION_WINDOW_DESTROY
                | xfixes::SelectionEventMask::SELECTION_CLIENT_CLOSE,
        )
        .map_err(e)?;
        let composited = conn
            .get_selection_owner(compositor_selection)
            .map_err(e)?
            .reply()
            .map_err(e)?
            .owner
            != x11rb::NONE;
        super::set_translucent(composited);
        let monitor = monitor_geometry(
            &conn,
            root,
            (screen.width_in_pixels, screen.height_in_pixels),
        );
        if conn
            .extension_information(randr::X11_EXTENSION_NAME)
            .ok()
            .flatten()
            .is_some()
        {
            // OUTPUT/CRTC too: a new primary (the bar's monitor) may not
            // change the screen size.
            conn.randr_select_input(
                root,
                randr::NotifyMask::SCREEN_CHANGE
                    | randr::NotifyMask::OUTPUT_CHANGE
                    | randr::NotifyMask::CRTC_CHANGE,
            )
            .map_err(e)?;
        }
        conn.change_window_attributes(
            root,
            &ChangeWindowAttributesAux::new()
                .event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY),
        )
        .map_err(e)?;
        let max_req = conn.maximum_request_bytes();
        Ok(X {
            upload_row: Vec::new(),
            upload_rects: Vec::new(),
            put_chunk: Vec::new(),
            conn,
            root,
            visual,
            colormap,
            atoms,
            shm,
            shape,
            compositor_selection,
            composited,
            monitor,
            max_req,
        })
    }

    /// Bound only fully opaque pixels of the unchanged compositor raster. INPUT shapes and the separate
    /// InputOnly outside-click catchers keep their existing policy.
    fn bound<M>(&self, w: &mut Win<M>) -> R<()> {
        if is_normal(&w.spec.kind) {
            return Ok(());
        }
        if !self.shape {
            return Err("SHAPE extension required".into());
        }
        if self.composited {
            if w.bounding_shape.take().is_some() {
                self.conn
                    .shape_mask(shape::SO::SET, shape::SK::BOUNDING, w.id, 0, 0, x11rb::NONE)
                    .map_err(e)?;
            }
        } else if let Some(canvas) = &w.canvas {
            let rects = alpha_region(canvas);
            if !w.bounding_shape.as_ref().is_some_and(|old| {
                old.len() == rects.len()
                    && old.iter().zip(&rects).all(|(a, b)| {
                        (a.x, a.y, a.width, a.height) == (b.x, b.y, b.width, b.height)
                    })
            }) {
                let chunk = ((self.max_req - 32) / 8).max(1);
                if rects.is_empty() {
                    self.conn
                        .shape_rectangles(
                            shape::SO::SET,
                            shape::SK::BOUNDING,
                            ClipOrdering::UNSORTED,
                            w.id,
                            0,
                            0,
                            &[],
                        )
                        .map_err(e)?;
                }
                for (i, part) in rects.chunks(chunk).enumerate() {
                    self.conn
                        .shape_rectangles(
                            if i == 0 {
                                shape::SO::SET
                            } else {
                                shape::SO::UNION
                            },
                            shape::SK::BOUNDING,
                            ClipOrdering::UNSORTED,
                            w.id,
                            0,
                            0,
                            part,
                        )
                        .map_err(e)?;
                }
                w.bounding_shape = Some(rects);
            }
        }
        if let Some(id) = w.backdrop {
            self.conn
                .shape_mask(shape::SO::SET, shape::SK::BOUNDING, id, 0, 0, x11rb::NONE)
                .map_err(e)?;
            if !self.composited {
                self.conn
                    .shape_rectangles(
                        shape::SO::SET,
                        shape::SK::BOUNDING,
                        ClipOrdering::UNSORTED,
                        id,
                        0,
                        0,
                        &[],
                    )
                    .map_err(e)?;
            }
        }
        Ok(())
    }

    fn screen_of(monitor: Rect) -> Screen {
        super::scale::global().screen(Screen {
            width: monitor.w,
            height: monitor.h,
        })
    }

    fn geometry(&self, kind: &WindowKind) -> Rect {
        super::scale::global().geometry(kind, self.monitor)
    }

    /// The monitor under the pointer; the primary one if it can't tell.
    fn pointer_monitor(&self) -> Rect {
        let Ok(Ok(p)) = self.conn.query_pointer(self.root).map(|c| c.reply()) else {
            return self.monitor;
        };
        monitor_at(
            &monitors(&self.conn, self.root),
            i32::from(p.root_x),
            i32::from(p.root_y),
        )
        .unwrap_or(self.monitor)
    }

    /// The RandR monitor called `name`, by its own name or one of its
    /// outputs' (the names i3 and xrandr use).
    fn monitor_named(&self, name: &str) -> Option<Rect> {
        self.conn.extension_information(randr::X11_EXTENSION_NAME).ok().flatten()?;
        let rep = self.conn.randr_get_monitors(self.root, true).ok()?.reply().ok()?;
        let atom = |a: Atom| -> Option<String> {
            let r = self.conn.get_atom_name(a).ok()?.reply().ok()?;
            Some(String::from_utf8_lossy(&r.name).into_owned())
        };
        let output = |o: randr::Output| -> Option<String> {
            let r = self.conn.randr_get_output_info(o, 0).ok()?.reply().ok()?;
            Some(String::from_utf8_lossy(&r.name).into_owned())
        };
        let named = |m: &randr::MonitorInfo| {
            atom(m.name).as_deref() == Some(name) || m.outputs.iter().any(|&o| output(o).as_deref() == Some(name))
        };
        let m = rep.monitors.iter().filter(|m| m.width > 0 && m.height > 0).find(|m| named(m))?;
        Some(Rect { x: i32::from(m.x), y: i32::from(m.y), w: u32::from(m.width), h: u32::from(m.height) })
    }

    /// Lay `w` out on monitor `m`: its outside-click catcher and dimmer follow.
    fn place_on<M>(&self, w: &mut Win<M>, m: Rect) -> R<()> {
        w.monitor = m;
        for id in [w.catcher, w.backdrop].into_iter().flatten() {
            self.conn
                .configure_window(
                    id,
                    &ConfigureWindowAux::new()
                        .x(m.x)
                        .y(m.y)
                        .width(m.w)
                        .height(m.h),
                )
                .map_err(e)?;
        }
        Ok(())
    }

    fn xkb_names(&self) -> Vec<String> {
        let Ok(Ok(rep)) = self
            .conn
            .get_property(
                false,
                self.root,
                self.atoms._XKB_RULES_NAMES,
                AtomEnum::STRING,
                0,
                1024,
            )
            .map(|c| c.reply())
        else {
            return Vec::new();
        };
        rep.value
            .split(|b| *b == 0)
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect()
    }

    fn set_title(&self, id: Window, title: &str) -> R<()> {
        let a = &self.atoms;
        for (name, kind) in [(AtomEnum::WM_NAME.into(), AtomEnum::STRING.into()), (a._NET_WM_NAME, a.UTF8_STRING)] {
            self.conn.change_property8(PropMode::REPLACE, id, name, kind, title.as_bytes()).map_err(e)?;
        }
        Ok(())
    }

    fn create<M>(&self, spec: &WindowSpec) -> R<Win<M>> {
        let mut geom = self.geometry(&spec.kind);
        if matches!(
            spec.kind,
            WindowKind::Dialog { rect: None } | WindowKind::Overlay { rect: None, .. }
        ) {
            geom.w = 1;
            geom.h = 1;
        }
        self.create_at(spec, geom)
    }

    // Tooltips are positioned from the physical pointer and measured layout.
    fn create_at<M>(&self, spec: &WindowSpec, geom: Rect) -> R<Win<M>> {
        let c = &self.conn;
        let id = c.generate_id().map_err(e)?;
        let mut mask = EventMask::EXPOSURE
            | EventMask::STRUCTURE_NOTIFY
            | EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::POINTER_MOTION
            | EventMask::LEAVE_WINDOW
            | EventMask::ENTER_WINDOW;
        mask |= EventMask::KEY_PRESS | EventMask::KEY_RELEASE | EventMask::FOCUS_CHANGE;
        let aux = CreateWindowAux::new()
            .background_pixel(0)
            .border_pixel(0)
            .colormap(self.colormap)
            .override_redirect(u32::from(!is_normal(&spec.kind)))
            .event_mask(mask);
        c.create_window(
            32,
            id,
            self.root,
            geom.x as i16,
            geom.y as i16,
            geom.w as u16,
            geom.h as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            self.visual,
            &aux,
        )
        .map_err(e)?;
        let a = &self.atoms;
        let (class, title) = match &spec.kind {
            WindowKind::Normal { class, title, .. } => (*class, title.as_str()),
            _ => ("nosbar", spec.name.as_str()),
        };
        c.change_property8(
            PropMode::REPLACE,
            id,
            AtomEnum::WM_CLASS,
            AtomEnum::STRING,
            format!("{class}\0{class}\0").as_bytes(),
        )
        .map_err(e)?;
        self.set_title(id, title)?;
        c.change_property32(
            PropMode::REPLACE,
            id,
            a._NET_WM_PID,
            AtomEnum::CARDINAL,
            &[std::process::id()],
        )
        .map_err(e)?;
        match &spec.kind {
            WindowKind::Dock { .. } => {
                c.change_property32(
                    PropMode::REPLACE,
                    id,
                    a._NET_WM_WINDOW_TYPE,
                    AtomEnum::ATOM,
                    &[a._NET_WM_WINDOW_TYPE_DOCK],
                )
                .map_err(e)?;
                c.change_property32(
                    PropMode::REPLACE,
                    id,
                    a._NET_WM_STATE,
                    AtomEnum::ATOM,
                    &[a._NET_WM_STATE_ABOVE, a._NET_WM_STATE_STICKY],
                )
                .map_err(e)?;
            }
            WindowKind::Dialog { .. } => {
                c.change_property32(
                    PropMode::REPLACE,
                    id,
                    a._NET_WM_WINDOW_TYPE,
                    AtomEnum::ATOM,
                    &[a._NET_WM_WINDOW_TYPE_DIALOG],
                )
                .map_err(e)?;
                c.change_property32(
                    PropMode::REPLACE,
                    id,
                    a._NET_WM_STATE,
                    AtomEnum::ATOM,
                    &[a._NET_WM_STATE_ABOVE],
                )
                .map_err(e)?;
                c.change_property32(
                    PropMode::REPLACE,
                    id,
                    a.WM_PROTOCOLS,
                    AtomEnum::ATOM,
                    &[a.WM_DELETE_WINDOW],
                )
                .map_err(e)?;
                // WM_HINTS: InputHint, input = True
                c.change_property32(
                    PropMode::REPLACE,
                    id,
                    AtomEnum::WM_HINTS,
                    AtomEnum::WM_HINTS,
                    &[1, 1, 0, 0, 0, 0, 0, 0, 0],
                )
                .map_err(e)?;
                // WM_NORMAL_HINTS: US/P position+size, min = max = size (i3 floats it)
                let (x, y, w, h) = (geom.x as u32, geom.y as u32, geom.w, geom.h);
                let hints = [
                    1 | 2 | 4 | 8 | 16 | 32,
                    x,
                    y,
                    w,
                    h,
                    w,
                    h,
                    w,
                    h,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ];
                c.change_property32(
                    PropMode::REPLACE,
                    id,
                    AtomEnum::WM_NORMAL_HINTS,
                    AtomEnum::WM_SIZE_HINTS,
                    &hints,
                )
                .map_err(e)?;
            }
            WindowKind::Overlay { .. } => {}
            WindowKind::Normal { .. } => {
                c.change_property32(
                    PropMode::REPLACE,
                    id,
                    a._NET_WM_WINDOW_TYPE,
                    AtomEnum::ATOM,
                    &[a._NET_WM_WINDOW_TYPE_NORMAL],
                )
                .map_err(e)?;
                c.change_property32(
                    PropMode::REPLACE,
                    id,
                    a.WM_PROTOCOLS,
                    AtomEnum::ATOM,
                    &[a.WM_DELETE_WINDOW],
                )
                .map_err(e)?;
                c.change_property32(
                    PropMode::REPLACE,
                    id,
                    AtomEnum::WM_HINTS,
                    AtomEnum::WM_HINTS,
                    &[1, 1, 0, 0, 0, 0, 0, 0, 0],
                )
                .map_err(e)?;
                // WM_NORMAL_HINTS: program size and a minimum size.
                let (min_w, min_h) = (geom.w.min(640), geom.h.min(400));
                let hints = [
                    8 | 16,
                    0,
                    0,
                    geom.w,
                    geom.h,
                    min_w,
                    min_h,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ];
                c.change_property32(
                    PropMode::REPLACE,
                    id,
                    AtomEnum::WM_NORMAL_HINTS,
                    AtomEnum::WM_SIZE_HINTS,
                    &hints,
                )
                .map_err(e)?;
            }
        }
        let gc = c.generate_id().map_err(e)?;
        c.create_gc(gc, id, &CreateGCAux::new().graphics_exposures(0))
            .map_err(e)?;
        let catcher = if matches!(
            spec.kind,
            WindowKind::Dialog { .. }
                | WindowKind::Overlay {
                    close_on_outside: true,
                    ..
                }
        ) {
            let input = c.generate_id().map_err(e)?;
            let m = self.monitor;
            c.create_window(
                0,
                input,
                self.root,
                m.x as i16,
                m.y as i16,
                m.w as u16,
                m.h as u16,
                0,
                WindowClass::INPUT_ONLY,
                0,
                &CreateWindowAux::new()
                    .override_redirect(1)
                    .event_mask(EventMask::BUTTON_PRESS),
            )
            .map_err(e)?;
            Some(input)
        } else {
            None
        };
        Ok(Win {
            spec: spec.clone(),
            id,
            gc,
            geom,
            monitor: self.monitor,
            tree: None,
            node: None,
            vs: ViewState {
                blink_on: true,
                ..Default::default()
            },
            need_view: true,
            need_paint: true,
            reuse_layout: false,
            full_upload: true,
            last_hash: None,
            hash_path: Vec::new(),
            canvas: None,
            buf: None,
            bounding_shape: None,
            input_shape: None,
            pending_input: None,
            press: None,
            seen: None,
            drag: None,
            has_focus: false,
            damage: Default::default(),
            damage_mask: None,
            origin: (0.0, 0.0),
            catcher,
            backdrop: None,
            backdrop_pixel: None,
            mapped: false,
            surface: None,
            previous_focus: None,
            anim: None,
            prev: None,
            released: false,
            pointer: None,
            pointer_hover: None,
            frame_due: false,
            rebuild: Duration::ZERO,
        })
    }

    fn map<M>(&self, w: &mut Win<M>) -> R<()> {
        if !w.mapped {
            if let Some(backdrop) = w.backdrop {
                self.conn.map_window(backdrop).map_err(e)?;
                self.conn
                    .configure_window(
                        backdrop,
                        &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
                    )
                    .map_err(e)?;
            }
            if let Some(catcher) = w.catcher {
                self.conn.map_window(catcher).map_err(e)?;
                self.conn
                    .configure_window(
                        catcher,
                        &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
                    )
                    .map_err(e)?;
            }
            self.conn.map_window(w.id).map_err(e)?;
            if !is_normal(&w.spec.kind) {
                self.conn
                    .configure_window(
                        w.id,
                        &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
                    )
                    .map_err(e)?;
            }
            if matches!(
                w.spec.kind,
                WindowKind::Dialog { .. }
                    | WindowKind::Overlay {
                        close_on_outside: true,
                        ..
                    }
            ) {
                if matches!(w.spec.kind, WindowKind::Dialog { .. }) {
                    w.previous_focus = Some(
                        self.conn
                            .get_input_focus()
                            .map_err(e)?
                            .reply()
                            .map_err(e)?
                            .focus,
                    );
                    self.conn
                        .set_input_focus(InputFocus::PARENT, w.id, x11rb::CURRENT_TIME)
                        .map_err(e)?;
                }
                self.conn
                    .grab_keyboard(
                        false,
                        w.id,
                        x11rb::CURRENT_TIME,
                        GrabMode::ASYNC,
                        GrabMode::ASYNC,
                    )
                    .map_err(e)?
                    .reply()
                    .map_err(e)?;
            }
            w.mapped = true;
        }
        Ok(())
    }

    /// Show the transition frame at `now`: the window covers both the old
    /// and the new area meanwhile. `layout` is the screen position of the
    /// window's layout origin (input keeps hitting the new layout).
    fn present<M>(&mut self, w: &mut Win<M>, layout: (i32, i32), now: Instant) -> R<()> {
        let Some(a) = w.anim.as_mut() else {
            return Ok(());
        };
        let started = Instant::now();
        let area = a.area();
        let Some((frame, fresh)) = a.compose_into(now, w.canvas.take()) else {
            return Ok(());
        };
        let progress = a.progress(now);
        let painted = Instant::now();
        if area != w.geom {
            w.geom = area;
            w.full_upload = true;
            self.conn
                .configure_window(
                    w.id,
                    &ConfigureWindowAux::new()
                        .x(area.x)
                        .y(area.y)
                        .width(area.w)
                        .height(area.h),
                )
                .map_err(e)?;
        }
        w.origin = ((area.x - layout.0) as f32, (area.y - layout.1) as f32);
        w.canvas = Some(frame);
        self.bound(w)?;
        // One rectangle around what changed: a frame changes in many places
        // at once, and many small damage rectangles per frame leave stale
        // patches behind in picom.
        self.upload_with(w, Some(IRect::of(fresh, area)), true)?;
        self.map(w)?;
        if let Some(a) = &w.anim {
            transition::log_line(|| {
                format!(
                    r#"{{"ev":"frame","window":"{}","transition":"{}","t":{:.3},"p":{:.4},"paint_us":{},"present_us":{},"w":{},"h":{}}}"#,
                    w.spec.name,
                    a.label,
                    transition::log_ms(started),
                    progress,
                    (painted - started).as_micros(),
                    painted.elapsed().as_micros(),
                    area.w,
                    area.h
                )
            });
        }
        Ok(())
    }

    fn free_buf(&self, buf: Buf) {
        if let Buf::Shm(s) = buf {
            let _ = self.conn.shm_detach(s.seg);
            // Wait for the server to detach before unmapping our side.
            let _ = self.conn.get_input_focus().map(|c| c.reply());
            // SAFETY: ptr came from shmat and is not used after this.
            unsafe { libc::shmdt(s.ptr as *const libc::c_void) };
        }
    }

    /// Give back what a popup holds (keyboard grab, focus, outside-click
    /// catcher, clicks on itself) while its closing transition still shows.
    fn release<M>(&self, w: &mut Win<M>) {
        if !w.mapped || w.released {
            return;
        }
        self.unmap_parts(w, false);
        if self.shape {
            let _ = self.conn.shape_rectangles(
                shape::SO::SET,
                shape::SK::INPUT,
                ClipOrdering::UNSORTED,
                w.id,
                0,
                0,
                &[],
            );
            w.input_shape = None;
        }
        w.released = true;
    }

    /// Take a released window back (it reopened before its closing
    /// transition ended): grab, catcher and input again.
    fn unrelease<M>(&self, w: &mut Win<M>) -> R<()> {
        if !w.released {
            return Ok(());
        }
        if self.shape {
            self.conn
                .shape_mask(shape::SO::SET, shape::SK::INPUT, w.id, 0, 0, x11rb::NONE)
                .map_err(e)?;
        }
        w.released = false;
        w.mapped = false;
        self.map(w)
    }

    fn unmap<M>(&self, w: &mut Win<M>) {
        if !w.mapped {
            return;
        }
        self.unmap_parts(w, true);
        if w.released && self.shape {
            // `release` emptied its input shape: once reused (the cache), the
            // window has to take clicks again, not pass them to its catcher.
            let _ = self
                .conn
                .shape_mask(shape::SO::SET, shape::SK::INPUT, w.id, 0, 0, x11rb::NONE);
        }
        w.mapped = false;
        w.released = false;
    }

    fn unmap_parts<M>(&self, w: &mut Win<M>, window: bool) {
        if w.released {
            if window {
                let _ = self.conn.unmap_window(w.id);
            }
            return;
        }
        if matches!(
            w.spec.kind,
            WindowKind::Dialog { .. }
                | WindowKind::Overlay {
                    close_on_outside: true,
                    ..
                }
        ) {
            let _ = self.conn.ungrab_keyboard(x11rb::CURRENT_TIME);
        }
        if let Some(focus) = w.previous_focus.take() {
            // The previous client may have closed while the popup was open.
            let valid = focus <= 1
                || self
                    .conn
                    .get_window_attributes(focus)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .is_some_and(|a| a.map_state == MapState::VIEWABLE);
            let _ = self.conn.set_input_focus(
                InputFocus::POINTER_ROOT,
                if valid { focus } else { self.root },
                x11rb::CURRENT_TIME,
            );
        }
        for id in [window.then_some(w.id), w.catcher, w.backdrop].into_iter().flatten() {
            let _ = self.conn.unmap_window(id);
        }
    }

    fn destroy<M>(&self, mut w: Win<M>) {
        self.unmap(&mut w);
        if let Some(b) = w.buf.take() {
            self.free_buf(b);
        }
        if let Some((id, _, _)) = w.surface {
            let _ = self.conn.free_pixmap(id);
        }
        if let Some(catcher) = w.catcher {
            let _ = self.conn.destroy_window(catcher);
        }
        if let Some(backdrop) = w.backdrop {
            let _ = self.conn.destroy_window(backdrop);
        }
        let _ = self.conn.free_gc(w.gc);
        let _ = self.conn.destroy_window(w.id);
    }

    fn reopen<M>(&self, w: &mut Win<M>, spec: WindowSpec) -> R<()> {
        w.spec = spec;
        self.place_on(w, self.monitor)?;
        w.vs = ViewState {
            blink_on: true,
            ..Default::default()
        };
        w.need_view = true;
        w.need_paint = true;
        w.full_upload = true;
        w.last_hash = None;
        w.press = None;
        w.seen = None;
        w.drag = None;
        w.pointer = None;
        w.pending_input = None;
        w.has_focus = false;
        Ok(())
    }

    fn alloc_buf(&mut self, len: usize) -> Buf {
        if self.shm {
            match self.alloc_shm(len) {
                Some(b) => return Buf::Shm(b),
                None => {
                    eprintln!("nosbar: MIT-SHM failed, using plain PutImage");
                    self.shm = false;
                }
            }
        }
        Buf::Plain(vec![0; len])
    }

    fn alloc_shm(&self, len: usize) -> Option<ShmBuf> {
        // SAFETY: plain SysV shm calls; the mapping is owned by the returned ShmBuf.
        unsafe {
            let id = libc::shmget(libc::IPC_PRIVATE, len, libc::IPC_CREAT | 0o600);
            if id < 0 {
                return None;
            }
            let ptr = libc::shmat(id, std::ptr::null(), 0);
            if ptr as isize == -1 {
                libc::shmctl(id, libc::IPC_RMID, std::ptr::null_mut());
                return None;
            }
            let seg = self.conn.generate_id().ok();
            let ok = seg.is_some_and(|seg| {
                self.conn
                    .shm_attach(seg, id as u32, false)
                    .ok()
                    .is_some_and(|c| c.check().is_ok())
            });
            // Marked for deletion now; it lives until both sides detach.
            libc::shmctl(id, libc::IPC_RMID, std::ptr::null_mut());
            if !ok {
                libc::shmdt(ptr);
                return None;
            }
            std::ptr::write_bytes(ptr as *mut u8, 0, len);
            Some(ShmBuf {
                seg: seg?,
                ptr: ptr as *mut u8,
                len,
            })
        }
    }

    /// Convert the canvas to BGRA into the window buffer and upload what
    /// changed inside `region` (the whole window after Expose/resize).
    fn upload<M>(&mut self, w: &mut Win<M>, region: Option<IRect>) -> R<()> {
        self.upload_with(w, region, false)
    }

    /// `bbox`: send the bounding box of the changes as one rectangle.
    fn upload_with<M>(&mut self, w: &mut Win<M>, region: Option<IRect>, bbox: bool) -> R<()> {
        // An unmapped window has no drawable storage. Populate its background
        // pixmap before MapWindow so the server's very first frame is current.
        if w.surface
            .is_none_or(|(_, a, b)| (a, b) != (w.geom.w, w.geom.h))
        {
            let id = self.conn.generate_id().map_err(e)?;
            self.conn
                .create_pixmap(32, id, w.id, w.geom.w as u16, w.geom.h as u16)
                .map_err(e)?;
            self.conn
                .change_window_attributes(
                    w.id,
                    &ChangeWindowAttributesAux::new().background_pixmap(id),
                )
                .map_err(e)?;
            if let Some((old, _, _)) = w.surface.replace((id, w.geom.w, w.geom.h)) {
                self.conn.free_pixmap(old).map_err(e)?;
            }
            w.full_upload = true;
        }
        let (ww, wh) = (w.geom.w as usize, w.geom.h as usize);
        if w.buf.as_ref().is_none_or(|b| match b {
            Buf::Shm(s) => s.len != ww * wh * 4,
            Buf::Plain(v) => v.len() != ww * wh * 4,
        }) {
            if let Some(b) = w.buf.take() {
                self.free_buf(b);
            }
            w.buf = Some(self.alloc_buf(ww * wh * 4));
            w.full_upload = true;
        }
        let Some(canvas) = w.canvas.as_ref() else {
            return Ok(());
        };
        let buf = w.buf.as_mut().expect("buffer allocated");
        let dst = buf.bytes();
        let src = canvas.data();
        let scan = if w.full_upload {
            Some(IRect {
                x0: 0,
                y0: 0,
                x1: ww,
                y1: wh,
            })
        } else {
            region
        };
        let scan = scan.unwrap_or(IRect {
            x0: 0,
            y0: 0,
            x1: 0,
            y1: 0,
        });
        upload_regions(
            src,
            dst,
            ww,
            scan,
            w.full_upload,
            bbox,
            false,
            &mut self.upload_row,
            &mut self.upload_rects,
        );
        if trace_x11() {
            eprintln!(
                "x11 upload-batch {} full={} count={} pixels={} scan={scan:?}",
                w.spec.name,
                w.full_upload,
                self.upload_rects.len(),
                self.upload_rects
                    .iter()
                    .map(|r| (r.x1 - r.x0) * (r.y1 - r.y0))
                    .sum::<usize>()
            );
        }
        w.full_upload = false;
        for i in 0..self.upload_rects.len() {
            let IRect { x0, y0, x1, y1 } = self.upload_rects[i];
            self.put(w, x0, y0, x1 - x0, y1 - y0)?;
        }
        if !self.upload_rects.is_empty() {
            self.finish_put(w)?;
        }
        Ok(())
    }

    // All rectangles refer to the same immutable segment. One barrier after
    // the batch protects it from next frame's writes, including Expose replay.
    fn finish_put<M>(&self, w: &Win<M>) -> R<()> {
        if matches!(w.buf, Some(Buf::Shm(_))) {
            self.conn.get_input_focus().map_err(e)?.reply().map_err(e)?;
        }
        Ok(())
    }

    /// Expose replays the existing server-format pixels; it never invalidates
    /// the tree hash. The background pixmap already contains the first frame.
    fn expose<M>(&mut self, w: &mut Win<M>, ev: &ExposeEvent) -> R<()> {
        let ready = w
            .canvas
            .as_ref()
            .is_some_and(|c| c.width() == w.geom.w && c.height() == w.geom.h);
        if !ready {
            w.need_paint = true;
            return Ok(());
        }
        if w.buf.is_none() || w.full_upload {
            return self.upload(w, None);
        }
        let x = (ev.x as usize).min(w.geom.w as usize);
        let y = (ev.y as usize).min(w.geom.h as usize);
        let width = (ev.width as usize).min(w.geom.w as usize - x);
        let height = (ev.height as usize).min(w.geom.h as usize - y);
        if width != 0 && height != 0 {
            self.put(w, x, y, width, height)?;
            self.finish_put(w)?;
        }
        Ok(())
    }

    fn put<M>(&mut self, w: &mut Win<M>, x: usize, y: usize, sw: usize, sh: usize) -> R<()> {
        if trace_x11() {
            eprintln!(
                "x11 upload {} mode={} rect={x},{y},{sw},{sh} pixels={} window={}x{}",
                w.spec.name,
                if matches!(w.buf, Some(Buf::Shm(_))) {
                    "shm"
                } else {
                    "plain"
                },
                sw * sh,
                w.geom.w,
                w.geom.h
            );
        }
        let c = &self.conn;
        let ww = w.geom.w as usize;
        match w.buf.as_mut() {
            Some(Buf::Shm(s)) => {
                c.shm_put_image(
                    w.surface.expect("surface").0,
                    w.gc,
                    w.geom.w as u16,
                    w.geom.h as u16,
                    x as u16,
                    y as u16,
                    sw as u16,
                    sh as u16,
                    x as i16,
                    y as i16,
                    32,
                    ImageFormat::Z_PIXMAP.into(),
                    false,
                    s.seg,
                    0,
                )
                .map_err(e)?;
            }
            Some(Buf::Plain(v)) => {
                let rows_per = ((self.max_req.saturating_sub(64)) / (sw * 4)).max(1);
                let mut row = y;
                let chunk = &mut self.put_chunk;
                chunk.clear();
                chunk.reserve(rows_per.min(sh) * sw * 4);
                while row < y + sh {
                    let n = rows_per.min(y + sh - row);
                    chunk.clear();
                    for r in row..row + n {
                        let s = (r * ww + x) * 4;
                        chunk.extend_from_slice(&v[s..s + sw * 4]);
                    }
                    c.put_image(
                        ImageFormat::Z_PIXMAP,
                        w.surface.expect("surface").0,
                        w.gc,
                        sw as u16,
                        n as u16,
                        x as i16,
                        row as i16,
                        0,
                        32,
                        chunk,
                    )
                    .map_err(e)?;
                    row += n;
                }
            }
            None => {}
        }
        if w.mapped {
            c.copy_area(
                w.surface.expect("surface").0,
                w.id,
                w.gc,
                x as i16,
                y as i16,
                x as i16,
                y as i16,
                sw as u16,
                sh as u16,
            )
            .map_err(e)?;
        }
        Ok(())
    }
}

/// Run `cmd` through `sh -c`, detached like the launcher's apps. Not with a
/// trailing `&`: sh starts those with SIGINT and SIGQUIT ignored.
pub(super) fn spawn(cmd: &str) {
    if let Err(err) = crate::services::util::spawn("sh", &["-c", cmd]) {
        eprintln!("nosbar: spawn {cmd:?}: {err}");
    }
}

/// xclip keeps serving what is copied (`clipboard` does the same).
fn copy(text: &str) {
    let args = ["-selection", "clipboard", "-t", "UTF8_STRING"];
    if let Err(e) = crate::services::util::spawn_with_stdin("xclip", &args, text.as_bytes().to_vec()) {
        eprintln!("nosbar: copy: {e}");
    }
}

fn paste(id: u32, field: super::element::Key) {
    std::thread::spawn(move || {
        let args = ["-selection", "clipboard", "-t", "UTF8_STRING", "-o"];
        if let Ok(out) = crate::services::util::command("xclip").args(args).output() {
            if out.status.success() && out.stdout.len() <= field::PASTE_MAX {
                field::deliver(id, field, out.stdout);
            }
        }
    });
}

pub(super) fn first_autofocus<M>(el: &Element<M>) -> Option<super::element::Key> {
    if !el.visible {
        return None;
    }
    if let Kind::Input { key, autofocus: true, .. } | Kind::TextArea { key, autofocus: true, .. } = &el.kind {
        return Some(key.clone());
    }
    (0..super::layout::child_count(el))
        .filter_map(|i| super::layout::child_at(el, i))
        .find_map(first_autofocus)
}

pub(super) fn find_input<'a, M>(el: &'a Element<M>, k: &super::element::Key) -> Option<&'a Element<M>> {
    if let Kind::Input { key, .. } | Kind::TextArea { key, .. } = &el.kind {
        if key == k {
            return Some(el);
        }
    }
    (0..super::layout::child_count(el))
        .filter_map(|i| super::layout::child_at(el, i))
        .find_map(|c| find_input(c, k))
}

pub(super) fn path_has_style<M>(root: &Element<M>, path: &[u32], from: usize, pressed: bool) -> bool {
    (from..=path.len()).any(|n| {
        element_at(root, &path[..n]).is_some_and(|el| {
            if pressed {
                el.pressed.is_some()
            } else {
                el.hover.is_some()
            }
        })
    })
}

/// After a shortcut, wait this long before taking the keyboard back: the
/// screenshot it may have started grabs it first (it retries for 1 s).
pub(super) const REGRAB_FIRST: Duration = Duration::from_millis(1500);
pub(super) const REGRAB_RETRY: Duration = Duration::from_millis(400);

/// Windows that hold the keyboard while mapped (see `X::map`).
/// `NOSBAR_KEYS=<dir>`: after each paint, `<dir>/<window>.json` maps
/// the keyed elements to their screen rectangles [x, y, w, h], so
/// `tools/transition_bench.py` can click them. Unset: nothing is done.
pub(super) fn keys_dir() -> Option<&'static std::path::Path> {
    static DIR: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| std::env::var_os("NOSBAR_KEYS").map(Into::into)).as_deref()
}

pub(super) fn dump_keys<M>(dir: &std::path::Path, window: &str, tree: &Element<M>, node: &LNode, origin: (i32, i32)) {
    fn walk<M>(el: &Element<M>, n: &LNode, o: (f32, f32), out: &mut serde_json::Map<String, serde_json::Value>) {
        if !el.visible || !n.visible {
            return;
        }
        if let Some(k) = &el.key {
            let r = n.rect;
            out.insert(k.to_string(), serde_json::json!([r.x + o.0, r.y + o.1, r.w, r.h]));
        }
        for (i, cn) in n.children.iter().enumerate() {
            if let Some(c) = super::layout::child_at(el, i) {
                walk(c, cn, o, out);
            }
        }
    }
    let mut out = serde_json::Map::new();
    walk(tree, node, (origin.0 as f32, origin.1 as f32), &mut out);
    let path = dir.join(format!("{window}.json"));
    let tmp = dir.join(format!(".{window}.json"));
    if std::fs::write(&tmp, serde_json::Value::Object(out).to_string()).is_ok() {
        let _ = std::fs::rename(tmp, path);
    }
}

pub(super) fn log_start(window: &str, a: &Anim, now: Instant) {
    transition::log_line(|| {
        format!(
            r#"{{"ev":"start","window":"{window}","transition":"{}","t":{:.3},"expected_ms":{:.1}}}"#,
            a.label,
            transition::log_ms(now),
            (a.end() - a.start).as_secs_f64() * 1000.0
        )
    });
}

pub(super) fn log_end(window: &str, a: &Anim) {
    transition::log_line(|| {
        let now = Instant::now();
        format!(
            r#"{{"ev":"end","window":"{window}","transition":"{}","t":{:.3},"actual_ms":{:.1},"frames":{}}}"#,
            a.label,
            transition::log_ms(now),
            (now - a.start).as_secs_f64() * 1000.0,
            a.frames
        )
    });
}

/// Part of the layout area a window shows: popups without a fixed rect are
/// cropped to what they paint.
pub(super) fn crop_rect<M>(kind: &WindowKind, tree: &Element<M>, node: &LNode, ww: u32, wh: u32) -> RectF {
    let full = RectF::new(0.0, 0.0, ww as f32, wh as f32);
    if matches!(
        kind,
        WindowKind::Dialog { rect: None } | WindowKind::Overlay { rect: None, .. }
    ) {
        ink_bounds(tree, node)
            .and_then(|r| r.intersect(&full))
            .map(|r| {
                RectF::new(
                    r.x.floor(),
                    r.y.floor(),
                    r.right().ceil() - r.x.floor(),
                    r.bottom().ceil() - r.y.floor(),
                )
            })
            .unwrap_or(RectF::new(0.0, 0.0, 1.0, 1.0))
    } else {
        full
    }
}

pub(super) fn grabs_keyboard(kind: &WindowKind) -> bool {
    matches!(
        kind,
        WindowKind::Dialog { .. }
            | WindowKind::Overlay {
                close_on_outside: true,
                ..
            }
    )
}

struct Engine<A: App> {
    app: A,
    x: X,
    cx: Ctx,
    kb: Keyboard,
    wins: Vec<Win<A::Msg>>,
    cached: Vec<Win<A::Msg>>,
    msgs: Vec<A::Msg>,
    windows_changed: bool,
    /// The monitor a command names (`--output`), while its windows open.
    cmd_monitor: Option<Rect>,
    quit: bool,
    next_blink: Option<Instant>,
    fields: Fields,
    timers: Vec<(&'static str, Instant)>,
    /// Keyboard given back for a shortcut (`App::on_shortcut`): the window
    /// and when to try to grab it again.
    regrab: Option<(Window, Instant)>,
    hovered_window: Option<Window>,
    tooltip: super::tooltip::Hover,
    tooltip_win: Option<Win<()>>,
    tooltip_cached: Option<Win<()>>,
    /// Transitions asked for in this turn of the loop, by window.
    transitions: std::collections::HashMap<String, Transition>,
    /// Windows the app closed that still play their closing transition.
    closing: Vec<Win<A::Msg>>,
    /// When the next transition frame is due (None in idle).
    next_frame: Option<Instant>,
    clock: FrameClock,
}

fn field_win<M>(w: &mut Win<M>) -> field::Win<'_, M> {
    field::Win { id: w.id, tree: w.tree.as_ref(), node: w.node.as_ref(), vs: &mut w.vs, pending: &mut w.pending_input }
}

impl<A: App> Engine<A> {
    fn hide_tooltip(&mut self) {
        if let Some(mut w) = self.tooltip_win.take() {
            self.x.unmap(&mut w);
            if let Some(b) = w.buf.take() {
                self.x.free_buf(b);
            }
            w.canvas = None;
            self.tooltip_cached = Some(w);
        }
    }

    fn refresh_tooltip(&mut self) -> R<()> {
        if self.wins.iter().any(|w| w.press.is_some()) {
            self.tooltip.dismiss();
            return Ok(());
        }
        // Resolve the nearest tooltip ancestor after view rebuilds as well as
        // pointer events, so removed or changed content cannot leave stale tips.
        let target = self.wins.iter().find_map(|w| {
            if self.hovered_window != Some(w.id) {
                return None;
            }
            let (px, py) = self.tooltip.pointer;
            let (x, y) = self.layout_point(w, (px - w.geom.x) as f32, (py - w.geom.y) as f32);
            let path = hit_test(w.node.as_ref()?, x, y)?;
            let tree = w.tree.as_ref()?;
            (0..=path.len()).rev().find_map(|n| {
                let el = element_at(tree, &path[..n])?;
                let text = el.tooltip.as_ref().filter(|t| !t.is_empty())?;
                Some(super::tooltip::Target {
                    window: w.id,
                    path: path[..n].to_vec(),
                    text: text.clone(),
                })
            })
        });
        if self.tooltip.update(target, Instant::now()) {
            self.hide_tooltip();
        }
        let Some(target) = self.tooltip.take_due(Instant::now()).cloned() else {
            return Ok(());
        };
        let mut tree = super::tooltip::element::<()>(&target.text);
        self.cx.scale.element(&mut tree);
        let vs = ViewState::default();
        let mon = self.x.monitor;
        let inherit = self.cx.inherit();
        let max_width = mon.w.min(self.cx.scale.px(480.0) as u32) as f32;
        let (width, height) =
            Layouter::new(&mut self.cx, &vs).measure(&tree, &inherit, max_width, mon.h as f32);
        let (width, height) = (width.ceil().max(1.0) as u32, height.ceil().max(1.0) as u32);
        // Bar tooltips sit just outside the dock, centered on their element,
        // so they never cover the bar; others go around their control, or
        // follow the pointer over something big.
        let anchor = self.wins.iter().find(|w| w.id == target.window).and_then(|w| {
            let node = w.node.as_ref()?;
            let WindowKind::Dock { edge, .. } = w.spec.kind else {
                let shift = (w.geom.x as f32 - w.origin.0, w.geom.y as f32 - w.origin.1);
                return super::tooltip::place(w.tree.as_ref()?, node, &target.path, shift, (width, height), mon);
            };
            let n = node_at(node, &target.path)?;
            let cx = w.geom.x as f32 + n.rect.x - w.origin.0 + n.rect.w / 2.0;
            let cy = w.geom.y as f32 + n.rect.y - w.origin.1 + n.rect.h / 2.0;
            Some(match edge {
                Edge::Left => (
                    w.geom.x + w.geom.w as i32,
                    (cy - height as f32 / 2.0).round() as i32,
                ),
                Edge::Top => (
                    (cx - width as f32 / 2.0).round() as i32,
                    w.geom.y + w.geom.h as i32,
                ),
                Edge::Right => (
                    w.geom.x - width as i32,
                    (cy - height as f32 / 2.0).round() as i32,
                ),
                Edge::Bottom => (
                    (cx - width as f32 / 2.0).round() as i32,
                    w.geom.y - height as i32,
                ),
            })
        });
        let (x, y) = anchor.unwrap_or_else(|| {
            let (px, py) = self.tooltip.pointer;
            let below = py + self.cx.scale.px(20.0) as i32;
            let y = if below + height as i32 <= mon.y + mon.h as i32 {
                below
            } else {
                py - height as i32 - self.cx.scale.px(8.0) as i32
            };
            (px + self.cx.scale.px(12.0) as i32, y)
        });
        let x = x.clamp(mon.x, mon.x + mon.w.saturating_sub(width) as i32);
        let y = y.clamp(mon.y, mon.y + mon.h.saturating_sub(height) as i32);
        let spec = WindowSpec {
            name: "nosbar-tooltip".into(),
            kind: WindowKind::Overlay {
                rect: Some(Rect {
                    x: x - mon.x,
                    y: y - mon.y,
                    w: width,
                    h: height,
                }),
                close_on_outside: false,
                click_through: true,
            },
        };
        let geom = Rect {
            x,
            y,
            w: width,
            h: height,
        };
        let mut w = if let Some(mut w) = self.tooltip_cached.take() {
            self.x.reopen(&mut w, spec)?;
            self.x
                .conn
                .configure_window(
                    w.id,
                    &ConfigureWindowAux::new()
                        .x(x)
                        .y(y)
                        .width(width)
                        .height(height),
                )
                .map_err(e)?;
            w.geom = geom;
            w
        } else {
            self.x.create_at::<()>(&spec, geom)?
        };
        self.x
            .conn
            .change_property32(
                PropMode::REPLACE,
                w.id,
                self.x.atoms._NET_WM_WINDOW_TYPE,
                AtomEnum::ATOM,
                &[self.x.atoms._NET_WM_WINDOW_TYPE_TOOLTIP],
            )
            .map_err(e)?;
        if self.x.shape {
            self.x
                .conn
                .shape_rectangles(
                    shape::SO::SET,
                    shape::SK::INPUT,
                    ClipOrdering::UNSORTED,
                    w.id,
                    0,
                    0,
                    &[],
                )
                .map_err(e)?;
        }
        let node = Layouter::new(&mut self.cx, &vs).layout(&tree, width as f32, height as f32);
        let mut canvas = Pixmap::new(width, height).ok_or("tooltip canvas")?;
        Painter::new(&mut self.cx, &vs)
            .paint_root(&tree, &node, &mut canvas);
        w.canvas = Some(canvas);
        self.x.bound(&mut w)?;
        self.x.upload(&mut w, None)?;
        self.x.map(&mut w)?;
        self.tooltip_win = Some(w);
        Ok(())
    }

    fn effects(&mut self, fx: Vec<Effect>) {
        for f in fx {
            match f {
                Effect::Spawn(cmd) => spawn(&cmd),
                Effect::WindowsChanged => self.windows_changed = true,
                Effect::Repaint | Effect::Recolor => {
                    self.hide_tooltip();
                    for w in &mut self.wins {
                        w.need_view = true;
                        w.need_paint = true;
                        w.full_upload = true;
                        if matches!(f, Effect::Recolor) && transition::motion() != transition::Motion::Off && !is_normal(&w.spec.kind) {
                            transition::ask(&mut self.transitions, w.spec.name.clone(), Transition::fade());
                        }
                    }
                }
                Effect::Timer { id, ms } => {
                    self.timers.retain(|(t, _)| *t != id);
                    self.timers
                        .push((id, Instant::now() + std::time::Duration::from_millis(ms)));
                }
                Effect::Focus { window, field, all } => self.fields.wanted.push((window, field, all)),
                Effect::Reveal { ref window, .. } if self.windows_changed && !self.wins.iter().any(|w| w.spec.name == *window) => self.fields.reveals.push(f),
                Effect::Reveal { window, scroll, from, to, view } => {
                    let scale = self.cx.scale.times(self.app.view_scale(&window));
                    for w in self.wins.iter_mut().filter(|w| w.spec.name == window) {
                        let px = |v| scale.px(v);
                        w.vs.reveal(scroll.clone(), px(from), px(to), px(view));
                        w.need_paint = true;
                    }
                }
                Effect::CancelTimer(id) => self.timers.retain(|(t, _)| *t != id),
                Effect::ReleaseKeyboard | Effect::HoldKeyboard(true) => {
                    for i in 0..self.wins.len() {
                        self.release_keyboard(i);
                    }
                }
                Effect::HoldKeyboard(false) => {}
                Effect::Quit => self.quit = true,
                // Wayland's: X11 windows have the window manager's frame
                // and their own clipboard owner.
                Effect::Window { .. } | Effect::Copy(_) | Effect::Paste { .. } => {}
                // Popups and overlays only: a normal window (the editor)
                // changes at once.
                Effect::Transition { window, transition } => {
                    let normal = self
                        .wins
                        .iter()
                        .any(|w| w.spec.name == window && is_normal(&w.spec.kind));
                    if transition::motion() != transition::Motion::Off && !normal {
                        transition::ask(&mut self.transitions, window, transition);
                    }
                }
            }
        }
    }

    fn sync_windows(&mut self) -> R<()> {
        self.windows_changed = false;
        let specs = self.app.windows();
        for w in &mut self.wins {
            if let Some((s, title)) = specs.iter().find_map(|s| Some((s, w.spec.retitled(s)?))) {
                self.x.set_title(w.id, title)?;
                w.spec = s.clone();
            }
        }
        let mut i = 0;
        let mut closed = false;
        while i < self.wins.len() {
            if specs.iter().any(|s| *s == self.wins[i].spec) {
                i += 1;
            } else {
                let w = self.wins.remove(i);
                if self.hovered_window == Some(w.id) {
                    self.hovered_window = None;
                }
                self.hide_tooltip();
                self.tooltip.dismiss();
                match self.transitions.remove(&w.spec.name) {
                    Some(t) if w.mapped && w.canvas.is_some() && !is_normal(&w.spec.kind) => {
                        self.start_closing(w, t)
                    }
                    _ => self.retire(w),
                }
                closed = true;
            }
        }
        if closed {
            self.cx.trim();
        }
        for s in specs {
            if !self.wins.iter().any(|w| w.spec == s) {
                // Opened again while its closing transition plays: carry on
                // from the frame on screen.
                if let Some(i) = self.closing.iter().position(|w| w.spec == s) {
                    let mut w = self.closing.remove(i);
                    self.x.unrelease(&mut w)?;
                    w.vs = ViewState {
                        blink_on: true,
                        ..Default::default()
                    };
                    w.prev = None;
                    w.pending_input = None;
                    w.has_focus = false;
                    w.need_view = true;
                    w.need_paint = true;
                    w.last_hash = None;
                    self.wins.push(w);
                    continue;
                }
                let mut w = if let Some(i) = self.cached.iter().position(|w| reusable(&w.spec, &s)) {
                    let mut w = self.cached.remove(i);
                    self.x.reopen(&mut w, s)?;
                    w
                } else {
                    self.x.create(&s)?
                };
                // Centered dialogs (launcher, power menu, clipboard...) open
                // where the user is, like on Wayland; popups stay by the bar.
                if self.app.on_pointer_monitor(&w.spec.name) || matches!(w.spec.kind, WindowKind::Dialog { .. }) {
                    let m = self.cmd_monitor.unwrap_or_else(|| self.x.pointer_monitor());
                    if m != w.monitor {
                        self.x.place_on(&mut w, m)?;
                    }
                }
                self.wins.push(w);
            }
        }
        let reveals = std::mem::take(&mut self.fields.reveals);
        self.effects(reveals);
        Ok(())
    }

    /// Unmap a closed window and keep its server surfaces for reuse.
    fn retire(&mut self, mut w: Win<A::Msg>) {
        self.x.unmap(&mut w);
        // Retain only server surfaces, not view trees, raster buffers or SHM.
        if let Some(b) = w.buf.take() {
            self.x.free_buf(b);
        }
        w.canvas = None;
        w.damage_mask = None;
        w.tree = None;
        w.node = None;
        w.prev = None;
        w.anim = None;
        w.damage = Default::default();
        self.cached.push(w);
        while self.cached.len() > 12
            || self
                .cached
                .iter()
                .map(|w| u64::from(w.geom.w) * u64::from(w.geom.h) * 4)
                .sum::<u64>()
                > 32 * 1024 * 1024
        {
            self.x.destroy(self.cached.remove(0));
        }
    }

    /// The app closed a window with a transition: it gives back keyboard
    /// and clicks right away and animates its last frame out.
    fn start_closing(&mut self, mut w: Win<A::Msg>, t: Transition) {
        let now = Instant::now();
        let old = w
            .canvas
            .clone()
            .map(|pm| Snapshot::of(transition::Layer { pm, x: w.geom.x, y: w.geom.y }))
            .unwrap_or_default();
        let scale = self.cx.scale.times(self.app.view_scale(&w.spec.name));
        let mut a = Anim::new(
            &t,
            |d| scale.px(d),
            now,
            old,
            Snapshot::default(),
            w.geom,
            w.geom,
            self.x.composited,
            transition::motion(),
        );
        a.closing = true;
        log_start(&w.spec.name, &a, now);
        w.anim = Some(a);
        w.prev = None;
        w.press = None;
        w.drag = None;
        w.pointer = None;
        self.x.release(&mut w);
        w.need_paint = true;
        self.closing.push(w);
    }

    /// The transition frames that are due, in every window and with what
    /// each transition already has, before anything else this turn: a
    /// change of a view, a transition that starts or ends (painted from
    /// scratch) and a closing window that goes away come after them, so
    /// they don't make a frame late. The changes show in the next frame.
    fn present_due(&mut self) {
        let now = Instant::now();
        for i in 0..self.wins.len() {
            let starting = self.transitions.contains_key(&self.wins[i].spec.name);
            let w = &mut self.wins[i];
            let playing = w.anim.as_ref().is_some_and(|a| !a.closing && !a.done(now));
            // A transition that starts or ends: `render` does it.
            if starting || !playing || !std::mem::take(&mut w.frame_due) {
                continue;
            }
            let layout_geom = super::scale::global().geometry(&w.spec.kind, w.monitor);
            let p0 = Instant::now();
            if let Err(err) = self.x.present(w, (layout_geom.x, layout_geom.y), now) {
                eprintln!("nosbar: frame {}: {err}", w.spec.name);
            }
            step_time("present(due)", &w.spec.name, p0);
        }
        for w in &mut self.closing {
            if w.anim.as_ref().is_some_and(|a| !a.done(now)) && std::mem::take(&mut w.need_paint) {
                let origin = (w.geom.x, w.geom.y);
                if let Err(err) = self.x.present(w, origin, now) {
                    eprintln!("nosbar: closing {}: {err}", w.spec.name);
                }
            }
        }
    }

    /// Frames of the windows that are closing; the finished ones go away.
    fn render_closing(&mut self) {
        let now = Instant::now();
        let mut k = 0;
        while k < self.closing.len() {
            let w = &mut self.closing[k];
            if w.anim.as_ref().is_none_or(|a| a.done(now)) {
                let w = self.closing.remove(k);
                if let Some(a) = &w.anim {
                    log_end(&w.spec.name, a);
                }
                self.retire(w);
                continue;
            }
            if std::mem::take(&mut w.need_paint) {
                let origin = (w.geom.x, w.geom.y);
                if let Err(err) = self.x.present(w, origin, now) {
                    eprintln!("nosbar: closing {}: {err}", w.spec.name);
                }
            }
            k += 1;
        }
    }

    /// Paint the window's transition frame at this moment, starting the
    /// pending transition if there is one. False: nothing to animate (or it
    /// just ended), the normal path paints.
    fn render_anim(&mut self, i: usize, pending: Option<Transition>) -> R<bool> {
        let now = Instant::now();
        let scale = self.cx.scale.times(self.app.view_scale(&self.wins[i].spec.name));
        let w = &mut self.wins[i];
        let Some(tree) = w.tree.as_ref() else {
            return Ok(false);
        };
        // Each step of a list on its way would paint the page that moves again.
        w.vs.arrive();
        let layout_geom = super::scale::global().geometry(&w.spec.kind, w.monitor);
        let (ww, wh) = (layout_geom.w, layout_geom.h);
        let p0 = Instant::now();
        let hash = frame_hash_with_path(tree, &w.vs, ww, wh, &mut w.hash_path);
        step_time("hash", &w.spec.name, p0);
        let changed = w.last_hash != Some(hash);
        let opening = !w.mapped;
        let pending = pending.filter(|t| !w.anim.as_ref().is_some_and(|a| a.outlasts(t, now)));
        let starting = pending.is_some();
        if pending.is_some() && !changed && !opening && w.anim.is_none() {
            // Nothing visible changed: no transition. (It stays for
            // the other windows of the same name, a bar on each output;
            // the map is cleared once every window rendered.)
            w.prev = None;
            return Ok(false);
        }
        // A closing transition with nothing new to go to (the window opened
        // again without one) just stops.
        if pending.is_none() && w.anim.as_ref().is_some_and(|a| a.closing || a.done(now)) {
            if let Some(a) = w.anim.take() {
                log_end(&w.spec.name, &a);
            }
            w.frame_due = false;
            // The normal path paints the final state from scratch and puts
            // the window back to its own size.
            w.full_upload = true;
            w.last_hash = None;
            w.reuse_layout = false;
            w.damage = Default::default();
            return Ok(false);
        }
        if changed || pending.is_some() {
            let work = Instant::now();
            let p0 = Instant::now();
            let node = Layouter::new(&mut self.cx, &w.vs).layout(tree, ww as f32, wh as f32);
            step_time("layout", &w.spec.name, p0);
            let p0 = Instant::now();
            let crop = crop_rect(&w.spec.kind, tree, &node, ww, wh);
            let to = Rect {
                x: layout_geom.x + crop.x as i32,
                y: layout_geom.y + crop.y as i32,
                w: crop.w as u32,
                h: crop.h as u32,
            };
            let offset = (layout_geom.x as f32, layout_geom.y as f32);
            let new = Snapshot::paint(&mut self.cx, &w.vs, tree, &node, offset, to, None);
            step_time(if pending.is_some() { "snap(start)" } else { "snap(change)" }, &w.spec.name, p0);
            if starting {
                // A change to come costs about the same: layout and pictures.
                w.rebuild = work.elapsed();
            }
            let p0 = Instant::now();
            match pending {
                Some(t) => {
                    // Not taken out of the map: every window of this name
                    // (the bar on each output) starts it this turn.
                    let shown = |w: &Win<A::Msg>| {
                        w.canvas
                            .clone()
                            .map(|pm| Snapshot::of(transition::Layer { pm, x: w.geom.x, y: w.geom.y }))
                            .unwrap_or_default()
                    };
                    let interrupted = w.anim.is_some();
                    let mut back = std::time::Duration::ZERO;
                    let (old, from) = if let Some(a) = w.anim.take() {
                        log_end(&w.spec.name, &a);
                        if a.closing {
                            // Opened again while it closed: the opening
                            // from the point that matches what shows (the
                            // closing in reverse), not a second picture.
                            back = a.reverse(now, t.ms);
                            (Snapshot::default(), to)
                        } else {
                            // Interrupted: start from what is on screen,
                            // named elements where they are now.
                            (a.freeze(now), w.geom)
                        }
                    } else if let Some((pt, pn)) = w.prev.take() {
                        let old = Snapshot::paint(&mut self.cx, &w.vs, &pt, &pn, offset, w.geom, w.canvas.as_ref());
                        (old, w.geom)
                    } else if opening {
                        (Snapshot::default(), to)
                    } else {
                        (shown(w), w.geom)
                    };
                    // The clock starts once the pictures are ready: a
                    // slow first frame (a big popup) still shows the whole
                    // way instead of landing near the end.
                    let mut a = Anim::new(
                        &t,
                        |d| scale.px(d),
                        Instant::now() - back,
                        old,
                        new,
                        from,
                        to,
                        self.x.composited,
                        transition::motion(),
                    );
                    a.still_root = interrupted && back.is_zero();
                    step_time(if interrupted { "old+plan(interrupted)" } else { "old+plan" }, &w.spec.name, p0);
                    log_start(&w.spec.name, &a, now);
                    w.anim = Some(a);
                }
                None => {
                    if let Some(a) = w.anim.as_mut() {
                        a.set_new(new, to);
                    }
                    step_time("set_new", &w.spec.name, p0);
                    // Goes up at once, down slowly.
                    w.rebuild = work.elapsed().max(w.rebuild.mul_f32(0.75));
                }
            }
            w.node = Some(node);
            w.last_hash = Some(hash);
            self.cx.end_frame();
        }
        // The first frame of a transition goes out at once; the others when
        // the clock says. A change in between waits for the next one, so
        // frames keep their pace and nothing is drawn twice.
        if starting || std::mem::take(&mut w.frame_due) {
            w.frame_due = false;
            let p0 = Instant::now();
            self.x.present(w, (layout_geom.x, layout_geom.y), now)?;
            step_time("present", &w.spec.name, p0);
        }
        Ok(true)
    }

    /// A transition frame is due: windows that animate paint again, the
    /// ones whose app view moves (`App::animating`) are viewed again.
    fn tick(&mut self) -> Option<Instant> {
        let due = self.next_frame.filter(|t| *t <= Instant::now())?;
        self.next_frame = None;
        let now = Instant::now();
        for w in self.wins.iter_mut() {
            if w.anim.is_some() {
                w.need_paint = true;
                w.frame_due = true;
            }
            // A list on its way to a row, an icon under the pointer.
            if w.vs.roll_on(now) | w.vs.icons.step() {
                w.need_paint = true;
            }
            // Also once right after it stops: the last value.
            if transition::track_view(&w.spec.name, self.app.animating(&w.spec.name), now) {
                w.need_view = true;
            }
        }
        for w in &mut self.closing {
            w.need_paint = true;
        }
        Some(due)
    }

    /// Schedule the next frame while something moves; nothing in idle.
    fn schedule(&mut self, due: Option<Instant>, frame_start: Instant) {
        let moving = !self.closing.is_empty()
            || self
                .wins
                .iter()
                .any(|w| {
                    w.anim.is_some()
                        || (w.mapped
                            && (w.vs.moving.rolling()
                                || w.vs.icons.moving()
                                || self.app.animating(&w.spec.name)
                                || transition::view_tracked(&w.spec.name)))
                });
        if !moving {
            self.next_frame = None;
        } else if self.next_frame.is_none() {
            // Keep a steady cadence from the frame that was due, without
            // trying to catch up after a slow one.
            self.next_frame = self
                .clock
                .next(due.unwrap_or(frame_start), true)
                .map(|t| t.max(frame_start));
        }
    }

    fn win_index(&self, id: Window) -> Option<usize> {
        self.wins.iter().position(|w| w.id == id)
    }

    /// A point of window `w` in its layout. On a bar, the edge of the screen
    /// counts as what is next to it (`reached`).
    fn layout_point(&self, w: &Win<A::Msg>, x: f32, y: f32) -> (f32, f32) {
        let size = (w.geom.w as f32, w.geom.h as f32);
        let (x, y) = super::reached(&w.spec.kind, size, (x, y), self.cx.scale.px(super::EDGE_REACH));
        (x + w.origin.0, y + w.origin.1)
    }
    fn in_layout(&self, i: usize, x: f32, y: f32) -> (f32, f32) {
        self.layout_point(&self.wins[i], x, y)
    }

    fn mark_all_views(&mut self) {
        for w in &mut self.wins {
            w.need_view = true;
        }
    }

    fn outside(&mut self, i: usize) {
        let name = self.wins[i].spec.name.clone();
        let fx = self.app.on_outside_click(&name);
        self.effects(fx);
        self.mark_all_views();
    }

    fn set_hover(&mut self, i: usize, new: Option<Path>) {
        let w = &mut self.wins[i];
        if w.vs.hover == new {
            return;
        }
        let old = w.vs.hover.take();
        w.vs.hover = new.clone();
        let Some(tree) = w.tree.as_ref() else { return };
        w.vs.look_at_icons(tree);
        let common = match (&old, &new) {
            (Some(a), Some(b)) => Some(a.iter().zip(b).take_while(|(x, y)| x == y).count()),
            _ => None,
        };
        let mut visual = false;
        let mut events = Vec::new();
        for (p, entered) in [(&old, false), (&new, true)] {
            let Some(p) = p else { continue };
            // prefixes not shared with the other path (lengths common+1 ..= len)
            let from = common.map_or(0, |c| c + 1);
            visual |= path_has_style(tree, p, from, false);
            for n in from..=p.len() {
                if let Some(f) = element_at(tree, &p[..n]).and_then(|el| el.on_hover.as_ref()) {
                    events.push(f(entered));
                }
            }
        }
        if visual {
            w.need_paint = true;
        }
        self.msgs.extend(events);
    }

    fn slider_value(
        scale: super::scale::Scale,
        n: &LNode,
        el: &Element<A::Msg>,
        px: f32,
        py: f32,
    ) -> Option<f32> {
        let Kind::Slider {
            dir,
            knob,
            grip,
            thickness,
            ..
        } = &el.kind
        else {
            return None;
        };
        let c = n.content;
        let kd = knob_len(knob.is_some(), *grip, *thickness, scale);
        let v = match dir {
            super::element::Direction::Row => (px - (c.x + kd / 2.0)) / (c.w - kd).max(1.0),
            super::element::Direction::Column => {
                ((c.bottom() - kd / 2.0) - py) / (c.h - kd).max(1.0)
            }
        };
        Some(v.clamp(0.0, 1.0))
    }

    /// Pointer position over an `on_drag` element, as fractions of its content box.
    fn drag_at(&self, i: usize, path: &Path, px: f32, py: f32, phase: super::element::DragPhase) -> super::element::Drag {
        let c = self.wins[i].node.as_ref().and_then(|n| node_at(n, path)).map(|n| n.content).unwrap_or_default();
        let k = self.cx.scale.factor();
        super::element::Drag { phase, x: (px - c.x) / c.w.max(1.0), y: (py - c.y) / c.h.max(1.0), at: (px / k, py / k) }
    }

    fn drag_to(&mut self, i: usize, (path, held): &Held<A::Msg>, px: f32, py: f32) {
        match held {
            Some(f) => {
                let d = self.drag_at(i, path, px, py, super::element::DragPhase::Move);
                self.msgs.push(f(d));
            }
            None => self.drag_slider(i, path, px, py),
        }
    }

    /// The button went up, or the pointer went where its release won't be heard.
    fn drag_end(&mut self, i: usize, px: f32, py: f32) {
        if let Some((path, Some(f))) = self.wins[i].drag.take() {
            let d = self.drag_at(i, &path, px, py, super::element::DragPhase::End);
            self.msgs.push(f(d));
        }
    }

    fn drag_slider(&mut self, i: usize, path: &Path, px: f32, py: f32) {
        let w = &self.wins[i];
        let (Some(tree), Some(node)) = (w.tree.as_ref(), w.node.as_ref()) else {
            return;
        };
        let (Some(el), Some(n)) = (element_at(tree, path), node_at(node, path)) else {
            return;
        };
        let Some(v) = Self::slider_value(self.cx.scale, n, el, px, py) else {
            return;
        };
        if let Kind::Slider {
            on_change: Some(f),
            value,
            ..
        } = &el.kind
        {
            if (v - value).abs() > 0.001 {
                self.msgs.push(f(v));
            }
        }
    }

    /// What a text field left to do after a key, a click or a paste.
    fn field_done(&mut self, i: usize, done: Done<A::Msg>) {
        self.msgs.extend(done.msgs);
        if let Some(text) = done.copy {
            copy(&text);
        }
        let w = &mut self.wins[i];
        w.vs.blink_on = true;
        w.need_paint = true;
        self.next_blink = Some(Instant::now() + BLINK);
        if let Some(field) = done.paste {
            paste(w.id, field);
        }
    }

    fn paste_into(&mut self, i: usize, field: &super::element::Key, text: &str) {
        if let Some(done) = field::paste(&mut self.cx.text, field_win(&mut self.wins[i]), field, text) {
            self.field_done(i, done);
        }
    }

    /// Clipboard text that threads finished reading.
    fn take_pasted(&mut self) {
        for (id, field, text) in field::delivered() {
            if let Some(i) = self.win_index(id) {
                self.paste_into(i, &field, &text);
            }
        }
    }

    /// The pointer moved (`Some`), or it is time to scroll again, with the
    /// button down in a text field.
    fn field_drag(&mut self, i: usize, at: Option<(f32, f32)>) {
        if self.fields.drag(&mut self.cx, field_win(&mut self.wins[i]), at) {
            self.wins[i].need_paint = true;
        }
    }

    fn scroll_held(&mut self) {
        if self.fields.next_scroll.is_some_and(|t| t <= Instant::now()) {
            match self.fields.held_window().and_then(|id| self.win_index(id)) {
                Some(i) => self.field_drag(i, None),
                None => self.fields.next_scroll = None,
            }
        }
    }

    /// Innermost prefix of `path` whose element has `on_pointer`.
    fn pointer_target(&self, i: usize, path: &Path) -> Option<Path> {
        let tree = self.wins[i].tree.as_ref()?;
        (0..=path.len())
            .rev()
            .find(|&n| element_at(tree, &path[..n]).is_some_and(|el| el.on_pointer.is_some()))
            .map(|n| path[..n].to_vec())
    }
    /// The same for the wheel: some leave it to the page they are on (`Element::steady`).
    fn wheel_target(&self, i: usize, path: &Path) -> Option<Path> {
        let tree = self.wins[i].tree.as_ref()?;
        self.pointer_target(i, path).filter(|p| element_at(tree, p).is_some_and(|el| !el.steady))
    }

    #[allow(clippy::too_many_arguments)]
    fn pointer_send(
        &mut self,
        i: usize,
        target: &Path,
        phase: PointerPhase,
        button: u8,
        px: f32,
        py: f32,
        mods: u16,
    ) {
        let w = &self.wins[i];
        let (Some(tree), Some(node)) = (w.tree.as_ref(), w.node.as_ref()) else {
            return;
        };
        let (Some(el), Some(n)) = (element_at(tree, target), node_at(node, target)) else {
            return;
        };
        let Some(f) = el.on_pointer.as_ref() else {
            return;
        };
        let c = n.content;
        self.msgs.push(f(Pointer {
            phase,
            x: px - c.x,
            y: py - c.y,
            w: c.w,
            h: c.h,
            button,
            mods,
        }));
    }

    fn pointer_motion(&mut self, i: usize, hit: Option<&Path>, px: f32, py: f32, mods: u16) {
        if let Some((_, target)) = self.wins[i].pointer.clone() {
            self.pointer_send(i, &target, PointerPhase::Move, 0, px, py, mods);
            return;
        }
        let target = hit.and_then(|p| self.pointer_target(i, p));
        let old = self.wins[i].pointer_hover.clone();
        if old.is_some() && old != target {
            self.pointer_leave(i);
        }
        if let Some(t) = target {
            self.pointer_send(i, &t, PointerPhase::Move, 0, px, py, mods);
            self.wins[i].pointer_hover = Some(t);
        }
    }

    fn pointer_leave(&mut self, i: usize) {
        if let Some(t) = self.wins[i].pointer_hover.take() {
            self.pointer_send(i, &t, PointerPhase::Leave, 0, 0.0, 0.0, 0);
        }
    }

    /// A press over an `on_pointer` element: true if it took it.
    fn pointer_press(&mut self, i: usize, button: u8, px: f32, py: f32, mods: u16) -> bool {
        if self.wins[i].pointer.is_some() {
            // Another button while one is held: the holder decides.
            let (_, target) = self.wins[i].pointer.clone().expect("held");
            if let 1..=3 = button {
                self.pointer_send(i, &target, PointerPhase::Down, button, px, py, mods);
            }
            return true;
        }
        let Some(path) = self.wins[i].node.as_ref().and_then(|n| hit_test(n, px, py)) else {
            return false;
        };
        let target = if let 4 | 5 = button { self.wheel_target(i, &path) } else { self.pointer_target(i, &path) };
        let Some(target) = target else {
            return false;
        };
        if is_normal(&self.wins[i].spec.kind) {
            self.wins[i].vs.focus = None;
            self.wins[i].need_paint = true;
        }
        match button {
            4 | 5 => {
                let dir = if button == 4 { ScrollDir::Up } else { ScrollDir::Down };
                self.pointer_send(i, &target, PointerPhase::Scroll(dir), 0, px, py, mods);
            }
            1..=3 => {
                self.pointer_send(i, &target, PointerPhase::Down, button, px, py, mods);
                self.wins[i].pointer = Some((button, target));
            }
            _ => {}
        }
        true
    }

    /// Release of the button an `on_pointer` element holds: true if taken.
    fn pointer_release(&mut self, i: usize, button: u8, px: f32, py: f32, mods: u16) -> bool {
        let Some((held, target)) = self.wins[i].pointer.clone() else {
            return false;
        };
        if held == button {
            self.wins[i].pointer = None;
        }
        if let 1..=3 = button {
            self.pointer_send(i, &target, PointerPhase::Up, button, px, py, mods);
        }
        true
    }

    fn button_press(&mut self, i: usize, button: u8, px: f32, py: f32, mods: u16) {
        let w = &self.wins[i];
        let (Some(tree), Some(node)) = (w.tree.as_ref(), w.node.as_ref()) else {
            return;
        };
        if let WindowKind::Overlay {
            close_on_outside: true,
            ..
        } = w.spec.kind
        {
            let mut rects = Vec::new();
            content_rects(tree, node, &mut rects);
            if !rects.iter().any(|r| r.contains(px, py)) {
                self.outside(i);
                return;
            }
        }
        super::PRESSED.set((px, py));
        super::PRESSED_MODS.set(mods);
        if self.app.on_press(&self.wins[i].spec.name) {
            self.wins[i].need_view = true;
        }
        let w = &self.wins[i];
        let (Some(tree), Some(node)) = (w.tree.as_ref(), w.node.as_ref()) else {
            return;
        };
        if matches!(w.spec.kind, WindowKind::Dialog { .. }) && !w.has_focus {
            let _ = self
                .x
                .conn
                .set_input_focus(InputFocus::PARENT, w.id, x11rb::CURRENT_TIME);
        }
        let on_input = |path: &Path| {
            (0..=path.len()).any(|n| {
                element_at(tree, &path[..n]).is_some_and(|el| matches!(el.kind, Kind::Input { .. } | Kind::TextArea { .. }))
            })
        };
        // A managed window keeps no text focus once something else is clicked.
        let hit = hit_test(node, px, py);
        if is_normal(&w.spec.kind) && button == 1 && !hit.as_ref().is_some_and(on_input) {
            let w = &mut self.wins[i];
            if w.vs.focus.take().is_some() {
                w.need_paint = true;
            }
        }
        let w = &self.wins[i];
        let (Some(tree), Some(node)) = (w.tree.as_ref(), w.node.as_ref()) else {
            return;
        };
        let Some(path) = hit else {
            return;
        };
        if button == 4 || button == 5 {
            let dir = if button == 4 {
                ScrollDir::Up
            } else {
                ScrollDir::Down
            };
            for n in (0..=path.len()).rev() {
                let p = &path[..n];
                let Some(el) = element_at(tree, p) else {
                    continue;
                };
                if let Some(f) = &el.on_scroll {
                    self.msgs.push(f(dir));
                    return;
                }
                if let Kind::TextArea { area, .. } = &el.kind {
                    let step = if dir == ScrollDir::Up { -SCROLL_STEP } else { SCROLL_STEP };
                    area.lock().wheel(&mut self.cx.text, self.cx.scale.px(step));
                    self.wins[i].need_paint = true;
                    return;
                }
                if let Kind::Scroll { key, .. } = &el.kind {
                    let Some(n) = node_at(node, p).filter(|n| n.scroll_max > 0.0) else {
                        continue;
                    };
                    let (key, max, now) = (key.clone(), n.scroll_max, n.scroll_off);
                    let stops = super::rows::stops(el, n, self.cx.scale.px(SCROLL_STEP));
                    let w = &mut self.wins[i];
                    if let Some(stops) = stops {
                        w.vs.turn(key, now, &stops, dir == ScrollDir::Down);
                        w.need_paint = true;
                        return;
                    }
                    let cur = w.vs.scroll_offset(&key);
                    let step = if dir == ScrollDir::Up {
                        -SCROLL_STEP
                    } else {
                        SCROLL_STEP
                    };
                    w.vs.scroll
                        .insert(key, (cur + self.cx.scale.px(step)).clamp(0.0, max));
                    w.need_paint = true;
                    return;
                }
            }
            return;
        }
        // Nothing else while something is dragged.
        if w.drag.is_some() && w.press.as_ref().is_some_and(|p| p.button != button) {
            return;
        }
        // Innermost element that reacts to this button.
        for n in (0..=path.len()).rev() {
            let p: Path = path[..n].to_vec();
            let Some(el) = element_at(tree, &p) else {
                continue;
            };
            let handles = match button {
                1 => {
                    el.on_click.is_some()
                        || el.on_drag.is_some()
                        || matches!(el.kind, Kind::Slider { .. } | Kind::Input { .. } | Kind::TextArea { .. })
                }
                2 => el.on_middle_click.is_some(),
                3 => el.on_right_click.is_some(),
                _ => false,
            };
            if !handles {
                continue;
            }
            let is_slider = matches!(el.kind, Kind::Slider { .. }) || el.on_drag.is_some();
            let drag_start = el.on_drag.clone();
            let field = match &el.kind {
                Kind::Input { key, .. } | Kind::TextArea { key, .. } => Some(key.clone()),
                _ => None,
            };
            let styled = el.pressed.is_some();
            let (press, does) = Press::down(tree, p.clone(), button, Instant::now());
            if does.is_some() {
                let w = &mut self.wins[i];
                w.vs.icons.used(w.tree.as_ref().expect("the tree"), &p);
            }
            self.msgs.extend(does);
            let w = &mut self.wins[i];
            w.press = Some(press);
            if button == 1 {
                w.vs.pressed = Some(p.clone());
                w.vs.icons.drops.press(&p, (px, py));
                w.seen = None;
                if styled {
                    w.need_paint = true;
                }
                if is_slider {
                    w.drag = Some((p.clone(), drag_start.clone()));
                    if let Some(f) = drag_start {
                        let d = self.drag_at(i, &p, px, py, super::element::DragPhase::Start);
                        self.msgs.push(f(d));
                    } else {
                        self.drag_slider(i, &p, px, py);
                    }
                }
                if let Some(k) = field {
                                let shift = mods & 1 != 0;
                    let w = field_win(&mut self.wins[i]);
                    if let Some(done) = self.fields.press(&mut self.cx, w, &k, (px, py), shift) {
                        self.field_done(i, done);
                    }
                }
            }
            return;
        }
    }

    fn button_release(&mut self, i: usize, button: u8, px: f32, py: f32) {
        if button == 1 && self.fields.release(field_win(&mut self.wins[i])) {
            self.wins[i].need_paint = true;
        }
        let w = &mut self.wins[i];
        let Some(press) = w.press.take_if(|p| p.button == button) else {
            return;
        };
        self.drag_end(i, px, py);
        let w = &mut self.wins[i];
        w.seen = press.seen(Instant::now());
        if w.seen.is_none() {
            w.need_paint |= press::look_up(w.tree.as_ref(), &mut w.vs);
        }
        let (Some(tree), Some(node)) = (w.tree.as_ref(), w.node.as_ref()) else {
            return;
        };
        let does = press.up(tree, node, px, py);
        if does.is_some() {
            w.vs.icons.used(tree, &press.path);
        }
        self.msgs.extend(does);
    }

    /// The presses that were seen long enough.
    fn end_presses(&mut self) {
        let now = Instant::now();
        for w in self.wins.iter_mut().filter(|w| w.seen.is_some_and(|t| t <= now)) {
            w.seen = None;
            w.need_paint |= press::look_up(w.tree.as_ref(), &mut w.vs);
        }
    }

    /// The key as a window-manager shortcut: true if the window must not get
    /// it. Once one ran, the keyboard goes back until its program is done.
    fn shortcut(&mut self, i: usize, keycode: u8, mask: u16, release: bool) -> bool {
        let w = &self.wins[i];
        let typing = w
            .vs
            .focus
            .as_ref()
            .is_some_and(|k| w.tree.as_ref().and_then(|t| find_input(t, k)).is_some());
        let key = ShortcutKey {
            sym: self.kb.base_sym(keycode, mask),
            code: keycode,
            mods: mask,
            release,
            typing,
        };
        let name = w.spec.name.clone();
        match self.app.on_shortcut(&name, key) {
            ShortcutStep::Ignore => false,
            ShortcutStep::Pending => true,
            ShortcutStep::Taken(fx) => {
                self.effects(fx);
                self.mark_all_views();
                true
            }
            ShortcutStep::Ran(fx) => {
                self.effects(fx);
                self.mark_all_views();
                self.release_keyboard(i);
                true
            }
        }
    }

    /// Let go of the keyboard of a grabbing popup and try to take it back
    /// later: a screenshot started by the shortcut needs it meanwhile.
    fn release_keyboard(&mut self, i: usize) {
        let w = &self.wins[i];
        if !w.mapped || !grabs_keyboard(&w.spec.kind) {
            return;
        }
        let _ = self.x.conn.ungrab_keyboard(x11rb::CURRENT_TIME);
        self.regrab = Some((w.id, Instant::now() + REGRAB_FIRST));
    }

    fn try_regrab(&mut self) {
        let Some((id, at)) = self.regrab else { return };
        if at > Instant::now() {
            return;
        }
        let Some(w) = self.wins.iter().find(|w| w.id == id && w.mapped) else {
            self.regrab = None;
            return;
        };
        if !grabs_keyboard(&w.spec.kind) {
            self.regrab = None;
            return;
        }
        let ok = self
            .x
            .conn
            .grab_keyboard(false, id, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some_and(|r| r.status == GrabStatus::SUCCESS);
        self.regrab = if ok { None } else { Some((id, Instant::now() + REGRAB_RETRY)) };
    }

    fn key_release(&mut self, i: usize, keycode: u8, mask: u16) {
        if self.kb.is_loaded() {
            self.shortcut(i, keycode, mask, true);
        }
    }

    /// A key the page takes before the focused field (`App::on_chord`).
    fn chord(&mut self, i: usize, key: &Key, mask: u16) -> bool {
        // What was typed before this key goes first.
        if !matches!(key.press, KeyPress::Char(_)) {
            self.process_msgs();
        }
        let w = &self.wins[i];
        let name = w.spec.name.clone();
        let end = field::at_end(w.tree.as_ref(), &w.vs, &w.pending_input);
        let chord = Chord { key: &key.press, sym: key.sym, mods: mask, field: w.vs.focus.as_deref(), end };
        let Some(fx) = self.app.on_chord(&name, chord) else { return false };
        self.effects(fx);
        self.mark_all_views();
        true
    }

    fn key_press(&mut self, i: usize, keycode: u8, mask: u16) {
        if !self.kb.is_loaded() {
            let names = self.x.xkb_names();
            self.kb.load(&names);
        }
        let key = self.kb.translate(keycode, mask);
        // A normal window (the editor) gets Escape as a key like any other.
        if key.press == KeyPress::Escape && !is_normal(&self.wins[i].spec.kind) {
            if self.chord(i, &key, mask) {
                return;
            }
            let name = self.wins[i].spec.name.clone();
            let fx = self.app.on_escape(&name);
            self.effects(fx);
            self.mark_all_views();
            return;
        }
        if self.shortcut(i, keycode, mask, false) {
            return;
        }
        if self.chord(i, &key, mask) {
            return;
        }
        let Some(key) = self.fields.compose(key) else { return };
        let w = &mut self.wins[i];
        let typing = || w.vs.focus.as_ref().zip(w.tree.as_ref()).is_some_and(|(k, t)| find_input(t, k).is_some());
        if key.press == KeyPress::Escape && typing() {
            w.vs.focus = None;
            w.need_paint = true;
            return;
        }
        if let Some(done) = field::key(&mut self.cx.text, field_win(w), &key, mask) {
            self.field_done(i, done);
            return;
        }
        if key.press != KeyPress::Other || key.sym != 0 {
            let name = self.wins[i].spec.name.clone();
            let fx = self.app.on_key(&name, key.press);
            self.effects(fx);
            self.mark_all_views();
        }
    }

    fn screen_changed(&mut self) {
        let screen = self
            .x
            .conn
            .setup()
            .roots
            .iter()
            .find(|s| s.root == self.x.root)
            .cloned();
        let fb = screen.map_or((1920, 1080), |s| (s.width_in_pixels, s.height_in_pixels));
        let mon = monitor_geometry(&self.x.conn, self.x.root, fb);
        let primary_moved = mon != self.x.monitor;
        self.x.monitor = mon;
        // A dialog that opened under the pointer on a monitor that is gone
        // now (the primary unchanged) would sit off screen with the keyboard.
        let live = monitors(&self.x.conn, self.x.root);
        // The primary moved: every window goes back to it, also one that
        // opened under the pointer elsewhere (that monitor may be gone).
        for w in &mut self.wins {
            if is_normal(&w.spec.kind) {
                continue;
            }
            if !primary_moved && (w.monitor == mon || live.contains(&w.monitor)) {
                continue;
            }
            let _ = self.x.place_on(w, mon);
            w.full_upload = true;
            let g = self.x.geometry(&w.spec.kind);
            if g != w.geom {
                w.geom = g;
                let _ = self.x.conn.configure_window(
                    w.id,
                    &ConfigureWindowAux::new()
                        .x(g.x)
                        .y(g.y)
                        .width(g.w)
                        .height(g.h),
                );
            }
            w.need_view = true;
        }
    }

    fn event(&mut self, ev: Event) {
        match ev {
            Event::XfixesSelectionNotify(ev) if ev.selection == self.x.compositor_selection => {
                // Query the current owner, rather than replaying potentially stale queued events.
                if let Ok(Ok(owner)) = self
                    .x
                    .conn
                    .get_selection_owner(ev.selection)
                    .map(|c| c.reply())
                {
                    let composited = owner.owner != x11rb::NONE;
                    if composited != self.x.composited {
                        self.x.composited = composited;
                        super::set_translucent(composited);
                        self.hide_tooltip();
                        for w in &mut self.wins {
                            // Views read `ui::translucent()` (bar opacity).
                            w.need_view = true;
                            w.need_paint = true;
                            w.full_upload = true;
                        }
                    }
                }
            }
            Event::Expose(ev) => {
                if let Some(w) = self.tooltip_win.as_mut().filter(|w| w.id == ev.window) {
                    let _ = self.x.expose(w, &ev);
                }
                if let Some(i) = self.win_index(ev.window) {
                    let _ = self.x.expose(&mut self.wins[i], &ev);
                }
                if let Some(w) = self.closing.iter_mut().find(|w| w.id == ev.window) {
                    let _ = self.x.expose(w, &ev);
                }
            }
            Event::EnterNotify(ev) => {
                self.hovered_window = Some(ev.event);
                if let Some(i) = self.win_index(ev.event) {
                    self.tooltip.pointer = (ev.root_x as i32, ev.root_y as i32);
                    let (px, py) = self.in_layout(i, ev.event_x as f32, ev.event_y as f32);
                    let hit = self.wins[i].node.as_ref().and_then(|n| hit_test(n, px, py));
                    self.set_hover(i, hit);
                }
            }
            Event::MotionNotify(ev) => {
                self.hovered_window = Some(ev.event);
                self.tooltip.pointer = (ev.root_x as i32, ev.root_y as i32);
                if let Some(i) = self.win_index(ev.event) {
                    let (px, py) = self.in_layout(i, ev.event_x as f32, ev.event_y as f32);
                    let hit = self.wins[i].node.as_ref().and_then(|n| hit_test(n, px, py));
                    self.wins[i].need_paint |= self.wins[i].vs.icons.drops.goes((px, py));
                    self.pointer_motion(i, hit.as_ref(), px, py, u16::from(ev.state));
                    self.set_hover(i, hit);
                    if let Some(held) = self.wins[i].drag.clone() {
                        self.drag_to(i, &held, px, py);
                    }
                    if self.fields.held(self.wins[i].id).is_some() {
                        self.field_drag(i, Some((px, py)));
                    }
                }
            }
            Event::LeaveNotify(ev) => {
                if self.hovered_window == Some(ev.event) {
                    self.hovered_window = None;
                    self.hide_tooltip();
                    self.tooltip.update(None, Instant::now());
                }
                if let Some(i) = self.win_index(ev.event) {
                    if ev.mode == NotifyMode::NORMAL && self.wins[i].drag.is_none() {
                        self.set_hover(i, None);
                    }
                    if self.wins[i].pointer.is_none() {
                        self.pointer_leave(i);
                    }
                }
            }
            Event::ButtonPress(ev) => {
                self.hide_tooltip();
                self.tooltip.dismiss();
                if let Some(i) = self.wins.iter().position(|w| w.catcher == Some(ev.event)) {
                    self.outside(i);
                } else if let Some(i) = self.win_index(ev.event) {
                    let (px, py) = self.in_layout(i, ev.event_x as f32, ev.event_y as f32);
                    if !self.pointer_press(i, ev.detail, px, py, u16::from(ev.state)) {
                        self.button_press(i, ev.detail, px, py, u16::from(ev.state));
                    }
                }
            }
            Event::ButtonRelease(ev) => {
                if let Some(i) = self.win_index(ev.event) {
                    let (px, py) = self.in_layout(i, ev.event_x as f32, ev.event_y as f32);
                    if self.pointer_release(i, ev.detail, px, py, u16::from(ev.state)) {
                        return;
                    }
                    self.button_release(i, ev.detail, px, py);
                }
            }
            Event::KeyPress(ev) => {
                if let Some(i) = self.win_index(ev.event) {
                    self.key_press(i, ev.detail, u16::from(ev.state));
                }
            }
            Event::KeyRelease(ev) => {
                if let Some(i) = self.win_index(ev.event) {
                    self.key_release(i, ev.detail, u16::from(ev.state));
                }
            }
            Event::FocusIn(ev) => {
                if let Some(i) = self.win_index(ev.event) {
                    if ev.mode == NotifyMode::NORMAL || ev.mode == NotifyMode::WHILE_GRABBED {
                        self.wins[i].has_focus = true;
                    }
                }
            }
            Event::FocusOut(ev) => {
                if let Some(i) = self.win_index(ev.event) {
                    let real = ev.mode == NotifyMode::NORMAL
                        && ev.detail != NotifyDetail::INFERIOR
                        && ev.detail != NotifyDetail::POINTER;
                    if real && self.wins[i].has_focus {
                        self.wins[i].has_focus = false;
                        if !is_normal(&self.wins[i].spec.kind) {
                            self.outside(i);
                        }
                    }
                }
            }
            Event::ClientMessage(ev) => {
                if let Some(i) = self.win_index(ev.window) {
                    if ev.type_ == self.x.atoms.WM_PROTOCOLS
                        && ev.data.as_data32()[0] == self.x.atoms.WM_DELETE_WINDOW
                    {
                        self.outside(i);
                    }
                }
            }
            Event::ConfigureNotify(ev) => {
                if ev.window == self.x.root {
                    self.screen_changed();
                } else if let Some(i) = self.win_index(ev.window) {
                    let w = &mut self.wins[i];
                    if (ev.width as u32, ev.height as u32) != (w.geom.w, w.geom.h)
                        && ev.width > 0
                        && ev.height > 0
                    {
                        w.geom.w = ev.width as u32;
                        w.geom.h = ev.height as u32;
                        w.need_paint = true;
                        w.full_upload = true;
                        if is_normal(&w.spec.kind) {
                            w.need_view = true;
                        }
                    }
                }
            }
            Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_) => self.screen_changed(),
            Event::MappingNotify(_) => self.kb = Keyboard::new(),
            Event::PropertyNotify(ev) => {
                if ev.window == self.x.root && ev.atom == self.x.atoms._XKB_RULES_NAMES {
                    self.kb = Keyboard::new();
                }
            }
            Event::Error(err) => eprintln!("nosbar: X error: {err:?}"),
            _ => {}
        }
    }

    fn render(&mut self, i: usize) -> R<()> {
        let started = timings().then(Instant::now);
        let w = &mut self.wins[i];
        let now = Instant::now();
        let starting = self.transitions.contains_key(&w.spec.name);
        let playing = !starting && w.anim.as_ref().is_some_and(|a| !a.closing && !a.done(now));
        // A change while the transition plays (hover, a caret, text typed, a
        // list that arrived) that would not be taken in before the next
        // frame waits until right after it (`present_due`). In the turn of a
        // frame `next_frame` is None: it goes in then.
        if playing
            && (w.need_view || w.need_paint)
            && self.next_frame.is_some_and(|t| now + w.rebuild + REBUILD_MARGIN > t)
        {
            return Ok(());
        }
        let normal = is_normal(&w.spec.kind);
        let screen = if normal {
            X::screen_of(Rect { x: 0, y: 0, w: w.geom.w, h: w.geom.h })
        } else {
            X::screen_of(w.monitor)
        };
        let pv = Instant::now();
        let viewed = w.need_view;
        if w.need_view {
            w.reuse_layout = false;
            let mut tree = self.app.view(&w.spec.name, screen);
            self.cx
                .scale
                .times(self.app.view_scale(&w.spec.name))
                .element(&mut tree);
            // A uniform fullscreen dimmer needs no client canvas or SHM. Keep
            // it behind the InputOnly catcher and crop the dialog to its panel.
            if matches!(w.spec.kind, WindowKind::Dialog { rect: None }) {
                if let Some(color) = tree.style.background.take() {
                    let id = match w.backdrop {
                        Some(id) => id,
                        None => {
                            let id = self.x.conn.generate_id().map_err(e)?;
                            let m = w.monitor;
                            self.x
                                .conn
                                .create_window(
                                    32,
                                    id,
                                    self.x.root,
                                    m.x as i16,
                                    m.y as i16,
                                    m.w as u16,
                                    m.h as u16,
                                    0,
                                    WindowClass::INPUT_OUTPUT,
                                    self.x.visual,
                                    &CreateWindowAux::new()
                                        .override_redirect(1)
                                        .colormap(self.x.colormap)
                                        .border_pixel(0),
                                )
                                .map_err(e)?;
                            w.backdrop = Some(id);
                            id
                        }
                    };
                    let a = color.a as u32;
                    let pixel = (a << 24)
                        | ((color.r as u32 * a / 255) << 16)
                        | ((color.g as u32 * a / 255) << 8)
                        | (color.b as u32 * a / 255);
                    if w.backdrop_pixel != Some(pixel) {
                        self.x
                            .conn
                            .change_window_attributes(
                                id,
                                &ChangeWindowAttributesAux::new().background_pixel(pixel),
                            )
                            .map_err(e)?;
                        self.x.conn.clear_area(false, id, 0, 0, 0, 0).map_err(e)?;
                        w.backdrop_pixel = Some(pixel);
                    }
                } else if let Some(id) = w.backdrop.take() {
                    self.x.conn.destroy_window(id).map_err(e)?;
                    w.backdrop_pixel = None;
                }
            }
            let old = w.tree.replace(tree);
            press::look_again(old.as_ref(), w.tree.as_ref().expect("tree"), w.press.as_ref(), &mut w.vs);
            if w.mapped
                && !w.released
                && w.anim.is_none()
                && !is_normal(&w.spec.kind)
                && self.transitions.contains_key(&w.spec.name)
            {
                w.prev = old.zip(w.node.clone());
            }
            w.pending_input = None;
            w.need_view = false;
            w.need_paint = true;
            // Windows that hold the keyboard: dialogs and closable overlays
            // (an Input there takes the keys without a click first).
            if matches!(
                w.spec.kind,
                WindowKind::Dialog { .. }
                    | WindowKind::Overlay {
                        close_on_outside: true,
                        ..
                    }
            ) {
                let tree = w.tree.as_ref().expect("tree");
                self.fields.give_focus(&w.spec.name, tree, &mut w.vs);
                let valid =
                    w.vs.focus
                        .as_ref()
                        .is_some_and(|k| find_input(tree, k).is_some());
                if !valid {
                    w.vs.focus = first_autofocus(tree);
                }
            } else if is_normal(&w.spec.kind) {
                // Only what it asks for.
                self.fields.give_focus(&w.spec.name, w.tree.as_ref().expect("tree"), &mut w.vs);
            }
        }
        if let Some(tree) = w.tree.as_ref().filter(|_| viewed) {
            w.vs.view_icons(tree);
        }
        if viewed && (w.anim.is_some() || self.transitions.contains_key(&w.spec.name)) {
            step_time("view", &w.spec.name, pv);
        }
        if !w.need_paint {
            return Ok(());
        }
        w.need_paint = false;
        let pending = if is_normal(&w.spec.kind) {
            self.transitions.remove(&w.spec.name);
            None
        } else {
            self.transitions.get(&w.spec.name).cloned()
        };
        if (w.anim.is_some() || pending.is_some()) && self.render_anim(i, pending)? {
            return Ok(());
        }
        let w = &mut self.wins[i];
        let Some(tree) = w.tree.as_ref() else {
            return Ok(());
        };
        let layout_geom = if normal {
            w.geom
        } else {
            super::scale::global().geometry(&w.spec.kind, w.monitor)
        };
        let (ww, wh) = (layout_geom.w, layout_geom.h);
        let hash = frame_hash_with_path(tree, &w.vs, ww, wh, &mut w.hash_path);
        if w.last_hash == Some(hash) && !w.full_upload {
            return Ok(());
        }
        let layout_started = started.map(|_| Instant::now());
        let node = if std::mem::take(&mut w.reuse_layout) {
            w.node.take().unwrap_or_else(|| {
                Layouter::new(&mut self.cx, &w.vs).layout(tree, ww as f32, wh as f32)
            })
        } else {
            Layouter::new(&mut self.cx, &w.vs).layout(tree, ww as f32, wh as f32)
        };
        let crop = crop_rect(&w.spec.kind, tree, &node, ww, wh);
        let geom = Rect {
            x: layout_geom.x + crop.x as i32,
            y: layout_geom.y + crop.y as i32,
            w: crop.w as u32,
            h: crop.h as u32,
        };
        if !normal && (geom != w.geom || w.origin != (crop.x, crop.y)) {
            if trace_x11() {
                eprintln!("x11 configure {} {:?} -> {:?}", w.spec.name, w.geom, geom);
            }
            w.geom = geom;
            w.origin = (crop.x, crop.y);
            w.full_upload = true;
            self.x
                .conn
                .configure_window(
                    w.id,
                    &ConfigureWindowAux::new()
                        .x(geom.x)
                        .y(geom.y)
                        .width(geom.w)
                        .height(geom.h),
                )
                .map_err(e)?;
            if matches!(w.spec.kind, WindowKind::Dialog { .. }) {
                let (x, y, a, b) = (geom.x as u32, geom.y as u32, geom.w, geom.h);
                let hints = [
                    1 | 2 | 4 | 8 | 16 | 32,
                    x,
                    y,
                    a,
                    b,
                    a,
                    b,
                    a,
                    b,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ];
                self.x
                    .conn
                    .change_property32(
                        PropMode::REPLACE,
                        w.id,
                        AtomEnum::WM_NORMAL_HINTS,
                        AtomEnum::WM_SIZE_HINTS,
                        &hints,
                    )
                    .map_err(e)?;
            }
        }
        if let WindowKind::Overlay {
            click_through: true,
            ..
        } = w.spec.kind
        {
            if self.x.shape {
                let mut rects = Vec::new();
                content_rects(tree, &node, &mut rects);
                let rects: Vec<Rectangle> = rects
                    .iter()
                    .filter_map(|r| r.intersect(&crop))
                    .map(|r| Rectangle {
                        x: (r.x.floor() - crop.x) as i16,
                        y: (r.y.floor() - crop.y) as i16,
                        width: r.w.ceil() as u16,
                        height: r.h.ceil() as u16,
                    })
                    .collect();
                let sig: Vec<(i16, i16, u16, u16)> = rects
                    .iter()
                    .map(|r| (r.x, r.y, r.width, r.height))
                    .collect();
                if w.input_shape.as_ref() != Some(&sig) {
                    self.x
                        .conn
                        .shape_rectangles(
                            shape::SO::SET,
                            shape::SK::INPUT,
                            ClipOrdering::UNSORTED,
                            w.id,
                            0,
                            0,
                            &rects,
                        )
                        .map_err(e)?;
                    w.input_shape = Some(sig);
                }
            }
        }
        let resized = w
            .canvas
            .as_ref()
            .is_none_or(|c| c.width() != geom.w || c.height() != geom.h);
        if resized {
            w.canvas = Some(Pixmap::new(geom.w, geom.h).ok_or("canvas")?);
            w.full_upload = true;
        }
        w.damage.update(tree, &node, &w.vs, crop, w.full_upload);
        if trace_x11() {
            eprintln!(
                "x11 frame {} full={} blink={} count={} damage={:?} pixels={}",
                w.spec.name,
                w.full_upload,
                w.vs.blink_on,
                w.damage.rects.len(),
                w.damage.rects,
                w.damage.rects.iter().map(|r| r.w * r.h).sum::<f32>()
            );
        }
        if w.damage_mask
            .as_ref()
            .is_none_or(|m| m.width() != geom.w || m.height() != geom.h)
        {
            w.damage_mask = Some(tiny_skia::Mask::new(geom.w, geom.h).ok_or("damage mask")?);
        }
        let paint_started = started.map(|_| Instant::now());
        let mask = w.damage_mask.as_mut().expect("mask");
        let canvas = w.canvas.as_mut().expect("canvas");
        // Masking large vector backgrounds costs more than an unmasked paint.
        // This only chooses the client raster path: upload still diffs the tight
        // damage bounds and sends changed pixels, never the shadow margins.
        let unmasked =
            w.damage.rects.iter().map(|r| r.w * r.h).sum::<f32>() > crop.w * crop.h * 0.4;
        if unmasked {
            canvas.data_mut().fill(0);
            Painter::new(&mut self.cx, &w.vs)
                .paint_region(tree, &node, canvas, w.origin.0, w.origin.1);
        }
        for r in w.damage.rects.iter().filter(|_| !unmasked) {
            let (x, y) = ((r.x - crop.x) as usize, (r.y - crop.y) as usize);
            let (rw, rh) = (r.w as usize, r.h as usize);
            let stride = geom.w as usize;
            for row in y..y + rh {
                canvas.data_mut()[(row * stride + x) * 4..(row * stride + x + rw) * 4].fill(0);
                mask.data_mut()[row * stride + x..row * stride + x + rw].fill(255);
            }
            Painter::new(&mut self.cx, &w.vs)
                .paint_damage(tree, &node, canvas, w.origin, mask, *r);
            for row in y..y + rh {
                mask.data_mut()[row * stride + x..row * stride + x + rw].fill(0);
            }
        }
        self.x.bound(w)?;
        w.node = Some(node);
        w.last_hash = Some(hash);
        if let (Some(dir), Some(tree), Some(node)) = (keys_dir(), w.tree.as_ref(), w.node.as_ref()) {
            dump_keys(dir, &w.spec.name, tree, node, (layout_geom.x, layout_geom.y));
        }
        self.cx.end_frame();
        let upload_started = started.map(|_| Instant::now());
        // Convert/diff the frame before issuing SHM requests. Upload only the
        // changed tiles, then synchronize once for the entire frame.
        let mut scan = None;
        for r in &w.damage.rects {
            scan = IRect::union(
                scan,
                Some(IRect {
                    x0: (r.x - crop.x) as usize,
                    y0: (r.y - crop.y) as usize,
                    x1: (r.right() - crop.x) as usize,
                    y1: (r.bottom() - crop.y) as usize,
                }),
            );
        }
        self.x.upload(w, scan)?;
        self.x.map(w)?;
        if let (Some(a), Some(b), Some(c), Some(d)) =
            (started, layout_started, paint_started, upload_started)
        {
            let pixels: f32 = w.damage.rects.iter().map(|r| r.w * r.h).sum();
            eprintln!("render {} view_hash_us={} layout_damage_us={} paint_us={} upload_us={} rects={} pixels={}/{}",
                w.spec.name,(b-a).as_micros(),(c-b).as_micros(),(d-c).as_micros(),d.elapsed().as_micros(),
                w.damage.rects.len(),pixels as u64,w.geom.w as u64*w.geom.h as u64);
        }
        Ok(())
    }

    fn process_msgs(&mut self) {
        while !self.msgs.is_empty() {
            let msgs = std::mem::take(&mut self.msgs);
            for m in msgs {
                let fx = self.app.update(m);
                self.effects(fx);
            }
            self.mark_all_views();
        }
    }

    fn process_bus(&mut self) {
        self.take_pasted();
        for item in crate::bus::drain() {
            match item {
                crate::bus::Inbound::Topic(t, v) => {
                    step_note(format_args!("topic={t}"));
                    for name in self.app.on_topic(t, &v) {
                        for w in self.wins.iter_mut().filter(|w| w.spec.name == name) {
                            w.need_view = true;
                        }
                    }
                }
                crate::bus::Inbound::Alive => {}
                crate::bus::Inbound::Command(args, at, reply) => {
                    // The output a command names (`--output NAME`): its
                    // windows open there, and a name RandR doesn't know
                    // turns the command down.
                    let at = match at {
                        Some(name) => match self.x.monitor_named(&name) {
                            Some(m) => Some(m),
                            None => {
                                let _ = reply.send(Err(format!("unknown output {name}")));
                                continue;
                            }
                        },
                        None => None,
                    };
                    let (res, fx) = self.app.on_command(&args);
                    let _ = reply.send(res);
                    self.effects(fx);
                    if at.is_some() && self.windows_changed {
                        // Open its windows now, on that monitor, before the
                        // next command is taken.
                        self.cmd_monitor = at;
                        if let Err(e) = self.sync_windows() {
                            // The main loop tries again and reports it.
                            eprintln!("nosbar: windows: {e}");
                            self.windows_changed = true;
                        }
                        self.cmd_monitor = None;
                    }
                    self.mark_all_views();
                }
            }
        }
        let fx = self.app.take_effects();
        self.effects(fx);
    }

    fn fire_timers(&mut self) {
        let now = Instant::now();
        let due: Vec<&'static str> = self
            .timers
            .iter()
            .filter(|(_, t)| *t <= now)
            .map(|(id, _)| *id)
            .collect();
        if due.is_empty() {
            return;
        }
        self.timers.retain(|(_, t)| *t > now);
        for id in due {
            let fx = self.app.on_timer(id);
            self.effects(fx);
        }
        self.mark_all_views();
    }

    fn next_deadline(&self) -> Option<Instant> {
        self.timers
            .iter()
            .map(|(_, t)| *t)
            .chain(self.next_blink)
            .chain(self.fields.next_scroll)
            .chain(self.wins.iter().filter_map(|w| w.seen))
            .chain(self.regrab.map(|(_, t)| t))
            .chain(self.tooltip.deadline)
            .chain(self.next_frame)
            .min()
    }

    fn blink(&mut self) {
        let now = Instant::now();
        let any_focus = self
            .wins
            .iter()
            .any(|w| w.vs.focus.is_some() && w.has_focus);
        if !any_focus {
            self.next_blink = None;
            return;
        }
        match self.next_blink {
            Some(t) if now >= t => {
                // A window in a transition keeps its caret as it is until
                // the transition ends: a blink would take the whole view
                // into the transition again for one caret.
                for w in self
                    .wins
                    .iter_mut()
                    .filter(|w| w.vs.focus.is_some() && w.has_focus && w.anim.is_none())
                {
                    w.reuse_layout = !w.need_paint && !w.need_view;
                    w.vs.blink_on = !w.vs.blink_on;
                    w.need_paint = true;
                }
                self.next_blink = Some(now + BLINK);
            }
            Some(_) => {}
            None => self.next_blink = Some(now + BLINK),
        }
    }
}

pub(super) fn wake_pipe() -> R<(i32, i32)> {
    let mut fds = [0i32; 2];
    // SAFETY: fds is a valid 2-element array.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok((fds[0], fds[1]))
}

pub(super) fn drain_pipe(fd: i32) {
    let mut buf = [0u8; 64];
    // SAFETY: reading into a local buffer from our own non-blocking pipe.
    while unsafe { libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) } > 0 {}
}

pub fn run<A: App>(app: A) -> R<()> {
    let x = X::connect()?;
    let (wake_r, wake_w) = wake_pipe()?;
    crate::bus::set_wake_fd(wake_w);
    let mut en = Engine {
        app,
        x,
        cx: Ctx {
            scale: super::scale::global(),
            ..Ctx::default()
        },
        kb: Keyboard::new(),
        wins: Vec::new(),
        cached: Vec::new(),
        msgs: Vec::new(),
        windows_changed: false,
        cmd_monitor: None,
        quit: false,
        next_blink: None,
        fields: Fields::default(),
        timers: Vec::new(),
        regrab: None,
        hovered_window: None,
        tooltip: super::tooltip::Hover::default(),
        tooltip_win: None,
        tooltip_cached: None,
        transitions: Default::default(),
        closing: Vec::new(),
        next_frame: None,
        clock: FrameClock::from_env(),
    };
    en.sync_windows()?;
    let xfd = en.x.conn.stream().as_raw_fd();
    loop {
        let p0 = Instant::now();
        while let Some(ev) = en.x.conn.poll_for_event().map_err(e)? {
            if timings() {
                let kind = match &ev {
                    Event::MotionNotify(_) => "motion",
                    Event::ButtonPress(_) => "press",
                    Event::ButtonRelease(_) => "release",
                    Event::EnterNotify(_) => "enter",
                    Event::LeaveNotify(_) => "leave",
                    Event::KeyPress(_) => "key",
                    Event::KeyRelease(_) => "keyup",
                    _ => "other",
                };
                step_note(format_args!("input={kind}"));
            }
            en.event(ev);
        }
        step_time("events", "-", p0);
        let p0 = Instant::now();
        en.process_bus();
        step_time("bus", "-", p0);
        let p0 = Instant::now();
        en.fire_timers();
        en.try_regrab();
        step_time("timers", "-", p0);
        let p0 = Instant::now();
        en.process_msgs();
        step_time("msgs", "-", p0);
        if en.quit {
            break;
        }
        if en.windows_changed {
            en.sync_windows()?;
        }
        en.blink();
        en.scroll_held();
        en.end_presses();
        let frame_start = Instant::now();
        let due = en.tick();
        if due.is_some() {
            en.present_due();
        }
        for i in 0..en.wins.len() {
            // A frame of the view alone: a transition logs its own frames.
            let alone = en.wins[i].need_view && en.wins[i].anim.is_none();
            let started = Instant::now();
            let due_now = due.is_some();
            if let Err(err) = en.render(i) {
                eprintln!("nosbar: render {}: {err}", en.wins[i].spec.name);
            }
            let w = &en.wins[i];
            step_time(if due_now { "render(due)" } else { "render" }, &w.spec.name, started);
            if alone && w.anim.is_none() {
                transition::view_frame(&w.spec.name, started, w.geom.w, w.geom.h);
            }
        }
        let p0 = Instant::now();
        en.render_closing();
        en.transitions.clear();
        en.schedule(due, frame_start);
        en.refresh_tooltip()?;
        en.x.conn.flush().map_err(e)?;
        step_time("post", "-", p0);
        // Replies read while rendering may have queued events.
        if let Some(ev) = en.x.conn.poll_for_event().map_err(e)? {
            en.event(ev);
            continue;
        }
        // Rounded up: a frame deadline is met within a millisecond.
        let timeout = en.next_deadline().map_or(-1, |t| {
            t.saturating_duration_since(Instant::now()).as_micros().div_ceil(1000) as i32
        });
        let mut fds = [
            libc::pollfd {
                fd: xfd,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: wake_r,
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let p0 = Instant::now();
        // SAFETY: fds is a valid array of pollfd.
        let r = unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout) };
        if timeout >= 0 && r == 0 && (timings() || en.next_frame.is_some()) {
            // The system woke the loop late: a frame late for no work of
            // this process. In the frame log only while something moves.
            let late = p0.elapsed().as_micros() as i64 - timeout as i64 * 1000;
            if late > 1000 {
                step_note(format_args!("woke late_us={late} after_ms={timeout}"));
                if en.next_frame.is_some() {
                    transition::log_line(|| {
                        format!(
                            r#"{{"ev":"late","window":"-","t":{:.3},"late_us":{late}}}"#,
                            transition::log_ms(Instant::now())
                        )
                    });
                }
            }
        }
        if r < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() != std::io::ErrorKind::Interrupted {
                return Err(err.to_string());
            }
        }
        if fds[1].revents != 0 {
            drain_pipe(wake_r);
        }
        if fds[0].revents & (libc::POLLHUP | libc::POLLERR) != 0 {
            return Err("X connection closed".into());
        }
    }
    en.hide_tooltip();
    if let Some(w) = en.tooltip_cached.take() {
        en.x.destroy(w);
    }
    for w in std::mem::take(&mut en.wins)
        .into_iter()
        .chain(std::mem::take(&mut en.cached))
    {
        en.x.destroy(w);
    }
    let _ = en.x.conn.flush();
    Ok(())
}

#[cfg(test)]
mod upload_tests {
    use super::*;
    use std::hint::black_box;

    fn old(src: &[u8], dst: &mut [u8], width: usize, scan: IRect, full: bool) -> Option<IRect> {
        let mut damage = None;
        for y in scan.y0..scan.y1 {
            for x in scan.x0..scan.x1 {
                let i = (y * width + x) * 4;
                let p = [src[i + 2], src[i + 1], src[i], src[i + 3]];
                if dst[i..i + 4] != p {
                    dst[i..i + 4].copy_from_slice(&p);
                    damage = IRect::union(
                        damage,
                        Some(IRect {
                            x0: x,
                            y0: y,
                            x1: x + 1,
                            y1: y + 1,
                        }),
                    );
                }
            }
        }
        if full {
            Some(scan)
        } else {
            damage
        }
    }

    fn random(len: usize) -> Vec<u8> {
        let mut rng = 0x12345678u32;
        (0..len)
            .map(|_| {
                rng ^= rng << 13;
                rng ^= rng >> 17;
                rng ^= rng << 5;
                rng as u8
            })
            .collect()
    }

    #[test]
    #[ignore = "requires an isolated X server; run with --ignored --test-threads=1"]
    fn a_command_finds_the_monitor_it_names() {
        // `--output NAME` on i3/X11: by the
        // RandR monitor's name or its output's; an unknown name is none.
        let x = X::connect().unwrap();
        let rep = x.conn.randr_get_monitors(x.root, true).unwrap().reply().unwrap();
        let m = rep.monitors.iter().find(|m| m.width > 0 && !m.outputs.is_empty()).unwrap();
        let r = Rect { x: m.x.into(), y: m.y.into(), w: m.width.into(), h: m.height.into() };
        let atom = x.conn.get_atom_name(m.name).unwrap().reply().unwrap();
        assert_eq!(x.monitor_named(&String::from_utf8_lossy(&atom.name)), Some(r));
        let out = x.conn.randr_get_output_info(m.outputs[0], 0).unwrap().reply().unwrap();
        assert_eq!(x.monitor_named(&String::from_utf8_lossy(&out.name)), Some(r));
        assert_eq!(x.monitor_named("no-such-output"), None);
    }

    #[test]
    #[ignore = "requires an isolated X server; run with --ignored --test-threads=1"]
    fn compositor_switch_restores_pixels_and_preserves_input() {
        let mut en = Engine {
            app: crate::views::ShellApp::new(),
            x: X::connect().unwrap(),
            cx: Ctx::default(),
            kb: Keyboard::new(),
            wins: vec![],
            cached: vec![],
            msgs: vec![],
            windows_changed: false,
            cmd_monitor: None,
            quit: false,
            next_blink: None,
        fields: Fields::default(),
            timers: vec![],
            regrab: None,
            hovered_window: None,
            tooltip: super::super::tooltip::Hover::default(),
            tooltip_win: None,
            tooltip_cached: None,
            transitions: Default::default(),
            closing: Vec::new(),
            next_frame: None,
            clock: FrameClock::from_env(),
        };
        let observer = X::connect().unwrap();
        let owner = observer.conn.generate_id().unwrap();
        observer
            .conn
            .create_window(
                0,
                owner,
                observer.root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_ONLY,
                0,
                &CreateWindowAux::new(),
            )
            .unwrap();
        let switch = |en: &mut Engine<crate::views::ShellApp>, composited: bool| {
            observer
                .conn
                .set_selection_owner(
                    if composited { owner } else { x11rb::NONE },
                    en.x.compositor_selection,
                    x11rb::CURRENT_TIME,
                )
                .unwrap();
            observer.conn.get_input_focus().unwrap().reply().unwrap();
            loop {
                let ev = en.x.conn.wait_for_event().unwrap();
                let selection = matches!(ev, Event::XfixesSelectionNotify(_));
                if selection {
                    en.event(ev);
                    break;
                }
                // This test compares an unchanged view. Pointer/focus events
                // caused by mapping another popup belong to the reuse test.
            }
            assert_eq!(en.x.composited, composited);
        };
        assert!(!en.x.composited, "start this test without a compositor");
        for name in [
            "bar",
            "calendar",
            "quicksettings",
            "app_launcher",
            "app_launcher_pa",
            "clipboard",
            "wallpapers",
            "powermenu",
            "display",
            "keyboard",
            "notifications_popup",
            "osd",
        ] {
            en.app.on_command(&["close-all".into()]).0.unwrap();
            if name == "bar" {
                en.app.on_command(&["bar".into(), "default".into(), "left".into()]).0.unwrap();
            } else if name == "notifications_popup" {
                en.app.on_topic(
                    "notifications",
                    &serde_json::json!({"popups": [{"id":1,"summary":"test"}]}),
                );
            } else if name == "osd" {
                en.app
                    .on_topic("osd", &serde_json::json!({"kind":"volume"}));
            } else {
                let view = if name == "app_launcher_pa" { "app_launcher" } else { name };
                en.app.on_command(&["open".into(), view.into()]).0.unwrap();
                if name == "app_launcher_pa" {
                    en.app.update(crate::views::Msg::Input("launcher", "pa".into()));
                }
            }
            en.sync_windows().unwrap();
            switch(&mut en, true);
            for i in 0..en.wins.len() {
                en.render(i).unwrap();
            }
            let frames: Vec<_> = en
                .wins
                .iter()
                .map(|w| w.canvas.as_ref().unwrap().data().to_vec())
                .collect();
            let inputs: Vec<_> = en
                .wins
                .iter()
                .map(|w| {
                    observer
                        .conn
                        .shape_get_rectangles(w.id, shape::SK::INPUT)
                        .unwrap()
                        .reply()
                        .unwrap()
                        .rectangles
                })
                .collect();
            switch(&mut en, false);
            for i in 0..en.wins.len() {
                en.render(i).unwrap();
                let w = &en.wins[i];
                let actual = observer
                    .conn
                    .shape_get_rectangles(w.id, shape::SK::BOUNDING)
                    .unwrap()
                    .reply()
                    .unwrap();
                let canvas = w.canvas.as_ref().unwrap();
                let mut covered = vec![false; (canvas.width() * canvas.height()) as usize];
                for r in actual.rectangles {
                    for y in r.y as usize..r.y as usize + r.height as usize {
                        for x in r.x as usize..r.x as usize + r.width as usize {
                            covered[y * canvas.width() as usize + x] = true;
                        }
                    }
                }
                // Toggling compositor must never change even one client pixel:
                // inset, text and child outer-shadows remain exactly intact.
                assert!(canvas.data() == frames[i], "{} raster changed", w.spec.name);
                for (pixel, covered) in canvas.data().as_chunks::<4>().0.iter().zip(covered) {
                    assert_eq!(
                        pixel[3] == 255,
                        covered,
                        "{} bounding must match fully opaque alpha",
                        w.spec.name
                    );
                }
                assert!(w.bounding_shape.is_some());
                if let Some(id) = w.backdrop {
                    assert!(observer
                        .conn
                        .shape_get_rectangles(id, shape::SK::BOUNDING)
                        .unwrap()
                        .reply()
                        .unwrap()
                        .rectangles
                        .is_empty());
                }
            }
            switch(&mut en, true);
            for i in 0..en.wins.len() {
                en.render(i).unwrap();
                let w = &en.wins[i];
                assert_eq!(w.canvas.as_ref().unwrap().data(), frames[i]);
                assert!(w.bounding_shape.is_none());
                let actual = observer
                    .conn
                    .shape_get_rectangles(w.id, shape::SK::INPUT)
                    .unwrap()
                    .reply()
                    .unwrap()
                    .rectangles;
                let tuples = |rs: &[Rectangle]| {
                    rs.iter()
                        .map(|r| (r.x, r.y, r.width, r.height))
                        .collect::<Vec<_>>()
                };
                assert_eq!(tuples(&actual), tuples(&inputs[i]));
            }
            switch(&mut en, false);
        }
        observer.conn.destroy_window(owner).unwrap();
        for w in en.wins.drain(..).chain(en.cached.drain(..)) {
            en.x.destroy(w);
        }
    }

    #[test]
    fn alpha_region_preserves_opaque_panels_and_excludes_translucent_edges() {
        let mut canvas = Pixmap::new(8, 5).unwrap();
        // Includes disconnected panels and an interior transparent hole.
        for (y, spans) in [
            (0, vec![(2, 6)]),
            (1, vec![(1, 7)]),
            (2, vec![(1, 3), (4, 7)]),
            (3, vec![(1, 7)]),
        ] {
            for (a, b) in spans {
                for x in a..b {
                    canvas.data_mut()[(y * 8 + x) * 4 + 3] = 255;
                }
            }
        }
        // Neither an antialiased edge nor a faint/near-opaque shadow belongs
        // in the uncomposited window's bounding region.
        for (x, alpha) in [(0, 1), (1, 128), (6, 254)] {
            canvas.data_mut()[x * 4 + 3] = alpha;
        }
        let rects = alpha_region(&canvas);
        for y in 0..5 {
            for x in 0..8 {
                let covered = rects.iter().any(|r| {
                    x >= r.x as usize
                        && y >= r.y as usize
                        && x < r.x as usize + r.width as usize
                        && y < r.y as usize + r.height as usize
                });
                assert_eq!(covered, canvas.data()[(y * 8 + x) * 4 + 3] == 255);
            }
        }
        canvas.data_mut().fill(0);
        assert!(alpha_region(&canvas).is_empty());
    }

    #[test]
    fn sparse_uploads_replay_exact_pixels_without_spanning_empty_gaps() {
        let (width, height) = (320, 256);
        let mut src = vec![0u8; width * height * 4];
        let mut retained = src.clone();
        let mut server = src.clone();
        let mut row = Vec::new();
        let mut rects = Vec::new();
        let scan = IRect {
            x0: 0,
            y0: 0,
            x1: width,
            y1: height,
        };
        for value in [255, 37, 0] {
            for (x, y) in [(12, 10), (20, 15), (280, 220)] {
                src[(y * width + x) * 4..(y * width + x + 1) * 4]
                    .copy_from_slice(&[value, 0, 0, value]);
            }
            upload_regions(
                &src,
                &mut retained,
                width,
                scan,
                false,
                false,
                false,
                &mut row,
                &mut rects,
            );
            assert!(
                rects
                    .iter()
                    .map(|r| (r.x1 - r.x0) * (r.y1 - r.y0))
                    .sum::<usize>()
                    < 256
            );
            for r in &rects {
                for y in r.y0..r.y1 {
                    let range = (y * width + r.x0) * 4..(y * width + r.x1) * 4;
                    server[range.clone()].copy_from_slice(&retained[range]);
                }
            }
            let mut expected = vec![0; src.len()];
            upload_rows(&src, &mut expected, width, scan, true, false, &mut row);
            assert_eq!(server, expected);
            assert_eq!(retained, expected);
            let mut plain = vec![0; src.len()];
            upload_rows(&src, &mut plain, width, scan, true, true, &mut row);
            assert_eq!(plain, src);
            upload_regions(
                &src,
                &mut retained,
                width,
                scan,
                false,
                false,
                false,
                &mut row,
                &mut rects,
            );
            assert!(rects.is_empty());
        }
    }

    #[test]
    fn rows_match_pixel_loop_and_damage() {
        let (w, h) = (113, 79);
        let mut src = random(w * h * 4);
        let mut a = vec![0; src.len()];
        let mut b = a.clone();
        let mut row = Vec::new();
        for full in [true, false] {
            let scan = IRect {
                x0: 0,
                y0: 0,
                x1: w,
                y1: h,
            };
            assert_eq!(
                old(&src, &mut a, w, scan, full),
                upload_rows(&src, &mut b, w, scan, full, false, &mut row)
            );
            assert_eq!(a, b);
        }
        for i in 0..40 {
            src[(i * 67) % (w * h) * 4] ^= 127;
            let scan = IRect {
                x0: i,
                y0: i / 2,
                x1: w - i,
                y1: h - i / 2,
            };
            assert_eq!(
                old(&src, &mut a, w, scan, false),
                upload_rows(&src, &mut b, w, scan, false, false, &mut row)
            );
            assert_eq!(a, b);
        }
        let empty = IRect {
            x0: 7,
            y0: 0,
            x1: 7,
            y1: h,
        };
        assert_eq!(upload_rows(&src, &mut b, w, empty, false, false, &mut row), None);
    }

    #[test]
    #[ignore = "microbenchmark: run in release with --ignored --nocapture"]
    fn bench_upload_rows() {
        let (w, h) = (2506, 1370);
        let src = random(w * h * 4);
        let mut dst = vec![0; src.len()];
        let scan = IRect {
            x0: 0,
            y0: 0,
            x1: w,
            y1: h,
        };
        let mut row = Vec::new();
        upload_rows(&src, &mut dst, w, scan, true, false, &mut row);
        for full in [false, true] {
            let t = Instant::now();
            for _ in 0..40 {
                black_box(old(black_box(&src), black_box(&mut dst), w, scan, full));
            }
            let old_time = t.elapsed();
            let t = Instant::now();
            for _ in 0..40 {
                black_box(upload_rows(
                    black_box(&src),
                    black_box(&mut dst),
                    w,
                    scan,
                    full,
                    false,
                    &mut row,
                ));
            }
            println!(
                "upload full={full}: old={old_time:?}, rows={:?}, speedup={:.2}x",
                t.elapsed(),
                old_time.as_secs_f64() / t.elapsed().as_secs_f64()
            );
        }
    }
    #[test]
    #[ignore = "requires an isolated X server; run with --ignored --test-threads=1"]
    fn popup_reuse_preserves_ids_input_and_fresh_first_frame() {
        let mut en = Engine {
            app: crate::views::ShellApp::new(),
            x: X::connect().unwrap(),
            cx: Ctx::default(),
            kb: Keyboard::new(),
            wins: vec![],
            cached: vec![],
            msgs: vec![],
            windows_changed: false,
            cmd_monitor: None,
            quit: false,
            next_blink: None,
        fields: Fields::default(),
            timers: vec![],
            regrab: None,
            hovered_window: None,
            tooltip: super::super::tooltip::Hover::default(),
            tooltip_win: None,
            tooltip_cached: None,
            transitions: Default::default(),
            closing: Vec::new(),
            next_frame: None,
            clock: FrameClock::from_env(),
        };
        let observer = X::connect().unwrap();
        for kind in [
            WindowKind::Overlay {
                rect: None,
                close_on_outside: true,
                click_through: false,
            },
            WindowKind::Overlay {
                rect: None,
                close_on_outside: false,
                click_through: true,
            },
            WindowKind::Dialog { rect: None },
        ] {
            let spec = WindowSpec {
                name: "reuse-test".into(),
                kind,
            };
            let mut w = en.x.create::<crate::views::Msg>(&spec).unwrap();
            let id = w.id;
            let catcher = w.catcher;
            for color in [31, 201] {
                en.x.reopen(&mut w, spec.clone()).unwrap();
                assert_eq!(w.id, id);
                assert_eq!(w.catcher, catcher);
                assert!(w.vs.hover.is_none());
                assert!(w.vs.scroll.is_empty());
                w.geom.w = 64;
                w.geom.h = 48;
                w.canvas = Pixmap::new(64, 48);
                w.canvas
                    .as_mut()
                    .unwrap()
                    .fill(tiny_skia::Color::from_rgba8(color, 113, 71, 255));
                en.x.conn
                    .configure_window(id, &ConfigureWindowAux::new().width(64).height(48))
                    .unwrap();
                en.x.upload(&mut w, None).unwrap();
                let expected = w.buf.as_mut().unwrap().bytes().to_vec();
                let image =
                    en.x.conn
                        .get_image(
                            ImageFormat::Z_PIXMAP,
                            w.surface.unwrap().0,
                            0,
                            0,
                            64,
                            48,
                            u32::MAX,
                        )
                        .unwrap()
                        .reply()
                        .unwrap();
                assert_eq!(image.data, expected);
                en.x.map(&mut w).unwrap();
                let image =
                    en.x.conn
                        .get_image(ImageFormat::Z_PIXMAP, id, 0, 0, 64, 48, u32::MAX)
                        .unwrap()
                        .reply()
                        .unwrap();
                assert_eq!(image.data, expected, "fresh pixels before any Expose");
                assert!(
                    en.x.conn
                        .get_window_attributes(id)
                        .unwrap()
                        .reply()
                        .unwrap()
                        .override_redirect
                );
                if matches!(w.spec.kind, WindowKind::Dialog { .. }) {
                    assert_eq!(
                        en.x.conn.get_input_focus().unwrap().reply().unwrap().focus,
                        id
                    );
                }
                if catcher.is_some() {
                    assert_eq!(
                        observer
                            .conn
                            .grab_keyboard(
                                false,
                                observer.root,
                                x11rb::CURRENT_TIME,
                                GrabMode::ASYNC,
                                GrabMode::ASYNC
                            )
                            .unwrap()
                            .reply()
                            .unwrap()
                            .status,
                        GrabStatus::ALREADY_GRABBED
                    );
                }
                en.x.unmap(&mut w);
                assert_eq!(
                    en.x.conn
                        .get_window_attributes(id)
                        .unwrap()
                        .reply()
                        .unwrap()
                        .map_state,
                    MapState::UNMAPPED
                );
                assert_eq!(
                    observer
                        .conn
                        .grab_keyboard(
                            false,
                            observer.root,
                            x11rb::CURRENT_TIME,
                            GrabMode::ASYNC,
                            GrabMode::ASYNC
                        )
                        .unwrap()
                        .reply()
                        .unwrap()
                        .status,
                    GrabStatus::SUCCESS
                );
                observer.conn.ungrab_keyboard(x11rb::CURRENT_TIME).unwrap();
                observer.conn.get_input_focus().unwrap().reply().unwrap();
                w.vs.hover = Some(vec![1]);
                w.vs.scroll.insert("old".into(), 70.0);
                en.x.monitor = Rect {
                    x: 120,
                    y: 80,
                    w: 700,
                    h: 500,
                };
            }
            if let Some(catcher) = catcher {
                let g = en.x.conn.get_geometry(catcher).unwrap().reply().unwrap();
                assert_eq!((g.x, g.y, g.width, g.height), (120, 80, 700, 500));
            }
            en.x.destroy(w);
        }
        // Exercise the actual cache, including eviction and release of SHM.
        for n in 0..15 {
            let mut w =
                en.x.create::<crate::views::Msg>(&WindowSpec {
                    name: format!("bounded-{n}"),
                    kind: WindowKind::Overlay {
                        rect: None,
                        close_on_outside: false,
                        click_through: true,
                    },
                })
                .unwrap();
            w.canvas = Pixmap::new(1, 1);
            w.buf = Some(en.x.alloc_buf(4));
            en.wins.push(w);
            en.sync_windows().unwrap();
            assert!(en.cached.len() <= 12);
            assert!(en
                .cached
                .iter()
                .all(|w| w.buf.is_none() && w.canvas.is_none()));
        }
        for side in ["left", "top"] {
            let (result, _) = en.app.on_command(&["bar".into(), side.into()]);
            result.unwrap();
            for name in ["calendar", "app_launcher", "tray_menu", "wallpapers"] {
                let mut ids = vec![];
                for _ in 0..2 {
                    let (result, _) = en.app.on_command(&["open".into(), name.into()]);
                    result.unwrap();
                    en.sync_windows().unwrap();
                    let i = en.wins.iter().position(|w| w.spec.name == name).unwrap();
                    en.render(i).unwrap();
                    ids.push(en.wins[i].id);
                    let (result, _) = en.app.on_command(&["close".into(), name.into()]);
                    result.unwrap();
                    en.sync_windows().unwrap();
                }
                assert_eq!(ids[0], ids[1]);
            }
        }
        for topic in ["osd", "lock_osd", "notifications"] {
            let name = if topic == "notifications" {
                "notifications_popup"
            } else {
                topic
            };
            let mut ids = Vec::new();
            for _ in 0..2 {
                en.app.on_topic(
                    topic,
                    &serde_json::json!({"popups": [{"id": 1, "summary": "test"}]}),
                );
                en.sync_windows().unwrap();
                let i = en.wins.iter().position(|w| w.spec.name == name).unwrap();
                en.render(i).unwrap();
                let w = &en.wins[i];
                ids.push(w.id);
                assert!(w.catcher.is_none());
                assert!(w.previous_focus.is_none());
                let shape =
                    en.x.conn
                        .shape_get_rectangles(w.id, shape::SK::INPUT)
                        .unwrap()
                        .reply()
                        .unwrap();
                assert!(!shape.rectangles.is_empty());
                if topic == "notifications" {
                    en.app.on_topic(topic, &serde_json::json!({"popups": []}));
                } else {
                    en.app.on_timer(topic);
                }
                en.sync_windows().unwrap();
            }
            assert_eq!(ids[0], ids[1]);
        }
        for w in en.wins.drain(..).chain(en.cached.drain(..)) {
            en.x.destroy(w);
        }
    }

    #[test]
    #[ignore = "requires an isolated X server; run with --ignored --test-threads=1"]
    fn a_popup_reopened_after_its_closing_transition_takes_clicks() {
        let x = X::connect().unwrap();
        let spec = WindowSpec {
            name: "release-test".into(),
            kind: WindowKind::Overlay {
                rect: None,
                close_on_outside: true,
                click_through: false,
            },
        };
        let input = |id| {
            x.conn
                .shape_get_rectangles(id, shape::SK::INPUT)
                .unwrap()
                .reply()
                .unwrap()
                .rectangles
        };
        let mut w = x.create::<crate::views::Msg>(&spec).unwrap();
        x.map(&mut w).unwrap();
        x.release(&mut w); // closing transition: clicks go through it
        assert!(input(w.id).is_empty());
        x.unmap(&mut w); // the transition ended, the cache keeps it
        x.reopen(&mut w, spec.clone()).unwrap();
        x.map(&mut w).unwrap();
        let g = x.conn.get_geometry(w.id).unwrap().reply().unwrap();
        let rects = input(w.id);
        assert!(
            rects
                .iter()
                .any(|r| r.width >= g.width && r.height >= g.height),
            "a reused popup takes clicks again: {rects:?} in {}x{}",
            g.width,
            g.height
        );
        x.destroy(w);
    }

    #[test]
    #[ignore = "requires an isolated X server; run with --ignored --test-threads=1"]
    fn input_burst_keeps_every_edit_before_a_paint() {
        let x = X::connect().unwrap();
        let spec = WindowSpec {
            name: "input-burst-test".into(),
            kind: WindowKind::Dialog {
                rect: Some(Rect {
                    x: 0,
                    y: 0,
                    w: 128,
                    h: 96,
                }),
            },
        };
        let mut w = x.create(&spec).unwrap();
        w.tree = Some(super::super::input(
            "test",
            "",
            "",
            |s| crate::views::Msg::Input("test", s),
            None,
        ));
        w.vs.focus = Some("test".into());
        let mut en = Engine {
            app: crate::views::ShellApp::new(),
            x,
            cx: Ctx::default(),
            kb: Keyboard::new(),
            wins: vec![w],
            cached: Vec::new(),
            msgs: Vec::new(),
            windows_changed: false,
            cmd_monitor: None,
            quit: false,
            next_blink: None,
        fields: Fields::default(),
            timers: Vec::new(),
            regrab: None,
            hovered_window: None,
            tooltip: super::super::tooltip::Hover::default(),
            tooltip_win: None,
            tooltip_cached: None,
            transitions: Default::default(),
            closing: Vec::new(),
            next_frame: None,
            clock: FrameClock::from_env(),
        };
        let setup = en.x.conn.setup();
        let first = setup.min_keycode;
        let mapping =
            en.x.conn
                .get_keyboard_mapping(first, setup.max_keycode - first + 1)
                .unwrap()
                .reply()
                .unwrap();
        let mut edits = Vec::new();
        for sym in [b'b' as u32, b'u' as u32, b'r' as u32, b'p' as u32, 0xff08] {
            let code = mapping
                .keysyms
                .chunks(mapping.keysyms_per_keycode as usize)
                .position(|syms| syms[0] == sym)
                .unwrap() as u8
                + first;
            en.key_press(0, code, 0);
            match en.msgs.pop().unwrap() {
                crate::views::Msg::Input(_, text) => edits.push(text),
                _ => panic!("expected an input edit"),
            }
        }
        assert_eq!(edits, ["b", "bu", "bur", "burp", "bur"]);
        assert_eq!(en.wins[0].vs.cursor.get("test"), Some(&3));
        en.x.destroy(en.wins.remove(0));
    }

    #[test]
    #[ignore = "requires an isolated X server; run with --ignored --test-threads=1"]
    fn a_change_during_a_transition_waits_for_the_frame_clock() {
        use super::super::element::{row, Color};
        let x = X::connect().unwrap();
        let spec = WindowSpec {
            name: "clock-test".into(),
            kind: WindowKind::Overlay {
                rect: Some(Rect { x: 0, y: 0, w: 160, h: 96 }),
                close_on_outside: false,
                click_through: false,
            },
        };
        let w = x.create(&spec).unwrap();
        let mut en = Engine {
            app: crate::views::ShellApp::new(),
            x,
            cx: Ctx::default(),
            kb: Keyboard::new(),
            wins: vec![w],
            cached: Vec::new(),
            msgs: Vec::new(),
            windows_changed: false,
            cmd_monitor: None,
            quit: false,
            next_blink: None,
        fields: Fields::default(),
            timers: Vec::new(),
            regrab: None,
            hovered_window: None,
            tooltip: super::super::tooltip::Hover::default(),
            tooltip_win: None,
            tooltip_cached: None,
            transitions: Default::default(),
            closing: Vec::new(),
            next_frame: None,
            clock: FrameClock::from_env(),
        };
        let view = |shade: u8| -> Element<crate::views::Msg> {
            row(vec![row(vec![])
                .with(|s| {
                    s.background = Some(Color::rgb(shade, 40, 40));
                    s.min_width = Some(40.0);
                    s.min_height = Some(20.0);
                })
                .transition("part")])
            .with(|s| s.background = Some(Color::rgb(20, 20, 20)))
        };
        let frames = |en: &Engine<crate::views::ShellApp>| en.wins[0].anim.as_ref().map(|a| a.frames);
        // Opens with a transition: its first frame goes out at once.
        en.wins[0].tree = Some(view(10));
        en.wins[0].need_paint = true;
        en.transitions.insert("clock-test".into(), Transition::fade().ms(1000));
        en.render(0).unwrap();
        en.transitions.clear();
        assert_eq!(frames(&en), Some(1));
        let hash = en.wins[0].last_hash;
        // A change between frames is taken in, but drawn by the next frame.
        en.next_frame = Some(Instant::now() + Duration::from_secs(1));
        en.wins[0].tree = Some(view(90));
        en.wins[0].need_paint = true;
        en.render(0).unwrap();
        assert_eq!(frames(&en), Some(1), "no frame off the clock");
        assert_ne!(en.wins[0].last_hash, hash, "the change is in the transition");
        let hash = en.wins[0].last_hash;
        // With the next frame too close, the change waits for it.
        en.wins[0].rebuild = Duration::from_millis(5);
        en.next_frame = Some(Instant::now() + Duration::from_millis(2));
        en.wins[0].tree = Some(view(170));
        en.wins[0].need_paint = true;
        en.render(0).unwrap();
        assert_eq!(frames(&en), Some(1));
        assert_eq!(en.wins[0].last_hash, hash, "waits for the frame");
        assert!(en.wins[0].need_paint);
        // The frame is due: it goes out first, then the change comes in.
        en.next_frame = Some(Instant::now());
        assert!(en.tick().is_some());
        en.present_due();
        assert_eq!(frames(&en), Some(2));
        assert_eq!(en.wins[0].last_hash, hash, "the frame has what the transition had");
        en.render(0).unwrap();
        assert_eq!(frames(&en), Some(2), "one frame, on time");
        assert_ne!(en.wins[0].last_hash, hash, "and then the change");
        assert!(!en.wins[0].need_paint && !en.wins[0].frame_due);
        en.x.destroy(en.wins.remove(0));
    }

    #[test]
    #[ignore = "requires an isolated X server; run with --ignored --test-threads=1"]
    fn expose_replays_pixels_without_invalidating_paint() {
        let mut x = X::connect().unwrap();
        let spec = WindowSpec {
            name: "expose-test".into(),
            kind: WindowKind::Overlay {
                rect: Some(Rect {
                    x: 0,
                    y: 0,
                    w: 128,
                    h: 96,
                }),
                close_on_outside: false,
                click_through: false,
            },
        };
        let mut w = x.create::<()>(&spec).unwrap();
        x.map(&mut w).unwrap();
        w.canvas = Pixmap::new(w.geom.w, w.geom.h);
        w.canvas
            .as_mut()
            .unwrap()
            .fill(tiny_skia::Color::from_rgba8(71, 113, 201, 255));
        w.need_paint = false;
        w.last_hash = Some(123);
        x.upload(&mut w, None).unwrap();
        assert!(
            w.buf.is_some(),
            "the frame is ready before the first Expose"
        );
        let ev = ExposeEvent {
            response_type: EXPOSE_EVENT,
            sequence: 0,
            window: w.id,
            x: 0,
            y: 0,
            width: w.geom.w as u16,
            height: w.geom.h as u16,
            count: 0,
        };
        x.expose(&mut w, &ev).unwrap();
        let expected = w.buf.as_mut().unwrap().bytes().to_vec();
        x.conn.clear_area(false, w.id, 0, 0, 128, 96).unwrap();
        x.expose(&mut w, &ev).unwrap();
        let actual = x
            .conn
            .get_image(ImageFormat::Z_PIXMAP, w.id, 0, 0, 128, 96, u32::MAX)
            .unwrap()
            .reply()
            .unwrap();
        assert_eq!(actual.data, expected);
        // Exercise sparse partial uploads against a real server too, including
        // erasing pixels, so retained SHM and packed PutImage stay equivalent.
        for value in [255, 0] {
            for (px, py) in [(12, 10), (20, 15), (110, 80)] {
                let offset = (py * w.geom.w as usize + px) * 4;
                w.canvas.as_mut().unwrap().data_mut()[offset..offset + 4]
                    .copy_from_slice(&[value, 0, 0, value]);
            }
            x.upload(
                &mut w,
                Some(IRect {
                    x0: 0,
                    y0: 0,
                    x1: 128,
                    y1: 96,
                }),
            )
            .unwrap();
            let actual = x
                .conn
                .get_image(ImageFormat::Z_PIXMAP, w.id, 0, 0, 128, 96, u32::MAX)
                .unwrap()
                .reply()
                .unwrap();
            assert_eq!(actual.data, w.buf.as_mut().unwrap().bytes());
        }
        assert!(!w.need_paint);
        assert_eq!(w.last_hash, Some(123));
        w.geom.w += 1;
        x.expose(&mut w, &ev).unwrap();
        assert!(w.need_paint, "resized canvases must be repainted");
        x.destroy(w);
    }

    #[test]
    #[ignore = "microbenchmark: requires isolated X server and release mode"]
    fn bench_expose() {
        let mut x = X::connect().unwrap();
        let spec = WindowSpec {
            name: "expose-bench".into(),
            kind: WindowKind::Overlay {
                rect: Some(Rect {
                    x: 0,
                    y: 0,
                    w: 640,
                    h: 900,
                }),
                close_on_outside: false,
                click_through: false,
            },
        };
        let mut w = x.create::<()>(&spec).unwrap();
        x.map(&mut w).unwrap();
        let tree = crate::ui::column::<()>(
            (0..30)
                .map(|i| crate::ui::text(format!("Launcher item {i}")))
                .collect(),
        );
        let vs = ViewState::default();
        let mut cx = Ctx::default();
        let node = Layouter::new(&mut cx, &vs).layout(&tree, 640.0, 900.0);
        let mut pm = Pixmap::new(640, 900).unwrap();
        Painter::new(&mut cx, &vs).paint_root(&tree, &node, &mut pm);
        w.canvas = Some(pm);
        x.upload(&mut w, None).unwrap();
        let t = Instant::now();
        for _ in 0..30 {
            let node = Layouter::new(&mut cx, &vs).layout(&tree, 640.0, 900.0);
            let pm = w.canvas.as_mut().unwrap();
            pm.data_mut().fill(0);
            Painter::new(&mut cx, &vs).paint_root(&tree, &node, pm);
            w.full_upload = true;
            x.upload(&mut w, None).unwrap();
        }
        let old = t.elapsed();
        let ev = ExposeEvent {
            response_type: EXPOSE_EVENT,
            sequence: 0,
            window: w.id,
            x: 0,
            y: 0,
            width: 640,
            height: 900,
            count: 0,
        };
        let t = Instant::now();
        for _ in 0..30 {
            x.expose(&mut w, &ev).unwrap();
        }
        let new = t.elapsed();
        println!(
            "Expose 640x900: repaint/upload={old:?}, replay={new:?}, speedup={:.2}x",
            old.as_secs_f64() / new.as_secs_f64()
        );
        x.destroy(w);
    }
}
