//! Normal windows (`WindowKind::Normal`): xdg toplevels the compositor
//! places, that draw their own frame when the app asks for it
//! (`App::decorated`): shadow, round corners, edges that resize and
//! title-bar parts that move the window.
//!
//! They can be as big as the screen and repaint at its rate, so their pixels
//! go from the canvas straight to the buffer: each buffer remembers what
//! changed since it was last shown and only that is converted.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use wayland_client::backend::ObjectId;
use wayland_client::protocol::{wl_seat, wl_subsurface, wl_surface};
use wayland_client::{delegate_noop, Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::wp::pointer_gestures::zv1::client::{
    zwp_pointer_gesture_hold_v1, zwp_pointer_gesture_pinch_v1, zwp_pointer_gesture_swipe_v1, zwp_pointer_gestures_v1,
};
use wayland_protocols::xdg::activation::v1::client::{xdg_activation_token_v1, xdg_activation_v1};
use wayland_protocols::xdg::foreign::zv2::client::{zxdg_exported_v2, zxdg_exporter_v2};
use wayland_protocols::xdg::shell::client::xdg_toplevel::{self, ResizeEdge};

use super::super::element::{Align, Edges, Element, Kind, Radius, Shadow};
use super::super::frames;
use super::super::glass;
use super::super::layout::{element_at, hit_test};
use super::super::scale::Scale;
use super::super::x11::IRect;
use super::super::{App, Color, Incoming, WindowAction, WindowState, WINDOW_RADIUS};
use super::wl::{CursorShape, Ev, Role, ShmBuffer, Surf, Wl, R};
use super::{Engine, Win};
use crate::services::behind::own;

/// Room for the shadow around a floating window. A multiple of 4 and 5: it
/// stays on whole pixels at 1.25 and 1.6.
const SHADOW: u32 = 40;
/// How far outside and inside the edge of a floating window it resizes.
const GRAB_OUT: f32 = 10.0;
const GRAB_IN: f32 = 3.0;
/// The same for the loose edges of a tiled one, which has no outside.
const GRAB_TILED: f32 = 5.0;
/// A corner takes this much of both edges.
const CORNER: f32 = 20.0;
/// The title bar moves the window once the pointer went this far.
const MOVE_AFTER: f32 = 4.0;
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// Tooltips of these windows, and of the notch, look like it. The dock's have
/// the same measures (`.dash-label` in estilo.css).
pub(super) fn dress_tip(tip: &mut Element<()>) {
    super::super::tooltip::condensed(tip);
}

#[derive(Default)]
pub(super) struct Globals {
    pub gestures: Option<zwp_pointer_gestures_v1::ZwpPointerGesturesV1>,
    pinch: Option<zwp_pointer_gesture_pinch_v1::ZwpPointerGesturePinchV1>,
    /// Size of the pinch so far.
    pinched: f64,
    pub activation: Option<xdg_activation_v1::XdgActivationV1>,
    pub exporter: Option<zxdg_exporter_v2::ZxdgExporterV2>,
}

/// What the compositor and the frame of a normal window need to know.
pub(super) struct Frame {
    decorated: bool,
    /// `App::large`.
    large: bool,
    pub state: WindowState,
    /// Logical size of the window, without its shadow.
    size: (u32, u32),
    /// Its size the last time it floated.
    loose: (u32, u32),
    bounds: Option<(u32, u32)>,
    /// Where the title bar was pressed, until it is let go or moves.
    press: Option<(f32, f32)>,
    click: Option<(Instant, (f32, f32))>,
    /// Size and margin the surface last committed.
    shown: Option<((u32, u32), u32)>,
    /// `services::behind::own::turn` when it was looked at last.
    spot: u64,
    /// The app was moving something when it was last viewed
    /// (`App::animating`): the next frame is another view.
    pub moving: bool,
}

/// States of an `xdg_toplevel.configure`.
pub(super) fn state_of(states: &[u8]) -> WindowState {
    let mut s = WindowState::default();
    for v in states.as_chunks::<4>().0 {
        match xdg_toplevel::State::try_from(u32::from_ne_bytes(*v)) {
            Ok(xdg_toplevel::State::Activated) => s.active = true,
            Ok(xdg_toplevel::State::Maximized) => s.maximized = true,
            Ok(xdg_toplevel::State::Fullscreen) => s.fullscreen = true,
            Ok(xdg_toplevel::State::TiledTop) => s.tiled[0] = true,
            Ok(xdg_toplevel::State::TiledRight) => s.tiled[1] = true,
            Ok(xdg_toplevel::State::TiledBottom) => s.tiled[2] = true,
            Ok(xdg_toplevel::State::TiledLeft) => s.tiled[3] = true,
            _ => {}
        }
    }
    s
}

/// What a window opens at, of the `size` it asks for: no more than there is, and
/// a `large` one, most of it, short of the four fifths where Mutter maximizes it.
fn first_size(size: (u32, u32), bounds: Option<(u32, u32)>, large: bool) -> (u32, u32) {
    let Some((bw, bh)) = bounds else { return size };
    let most = |v: u32, of: u32| if large { v.max(of * 22 / 25) } else { v }.min(of);
    (most(size.0, bw), most(size.1, bh))
}

impl Frame {
    pub fn new(decorated: bool, large: bool, size: (u32, u32)) -> Self {
        Self {
            decorated,
            large,
            state: WindowState { active: true, ..Default::default() },
            size,
            loose: size,
            bounds: None,
            press: None,
            click: None,
            shown: None,
            spot: 0,
            moving: false,
        }
    }

    /// The compositor said something else of where it is.
    pub fn moved_on(&mut self) -> bool {
        let now = own::turn();
        std::mem::replace(&mut self.spot, now) != now
    }

    fn margin(&self) -> u32 {
        if self.decorated && self.state.floating() { SHADOW } else { 0 }
    }

    /// Logical size of the surface, shadow included.
    fn surface(&self) -> (u32, u32) {
        let m = 2 * self.margin();
        (self.size.0 + m, self.size.1 + m)
    }

    fn physical(&self, scale: Scale) -> (u32, u32) {
        let (w, h) = self.surface();
        let px = |v: u32| ((v as f32 * scale.surface()).round() as u32).max(1);
        (px(w), px(h))
    }

    /// The size views get: with bigger text there is less of it.
    pub fn screen(&self, scale: Scale) -> super::super::Screen {
        let v = |v: u32| (v as f32 / scale.text()).floor() as u32;
        super::super::Screen { width: v(self.size.0), height: v(self.size.1) }
    }

    /// Put the app's (logical) tree in its frame. The root keeps its
    /// background and lends its border color to the window's outline.
    pub fn dress<M>(&self, mut root: Element<M>, scale: Scale) -> Element<M> {
        if !self.decorated {
            return root;
        }
        root = root.expand(true).halign(Align::Fill).valign(Align::Fill);
        let floating = self.state.floating();
        if floating {
            root.style.radius = Radius::all(WINDOW_RADIUS / scale.text());
            root.style.border_width = 1.0;
            let soft = |y: f32, blur: f32, a: u8| Shadow { x: 0.0, y, blur, spread: 0.0, color: Color::rgba(0, 0, 0, a), inset: false };
            root.style.shadows = if self.state.active {
                vec![soft(1.0, 4.0, 40), soft(8.0, 30.0, 92)]
            } else {
                vec![soft(1.0, 4.0, 30), soft(4.0, 18.0, 56)]
            };
            // The frame is of the window, not of what is read in it.
            for s in &mut root.style.shadows {
                (s.y, s.blur) = (s.y / scale.text(), s.blur / scale.text());
            }
        } else {
            root.style.border_width = 0.0;
        }
        let m = self.margin() as f32 / scale.text();
        super::super::element::row(vec![root]).with(|s| s.padding = Edges::all(m))
    }

    /// The edge at a point of the surface (logical).
    fn edge(&self, x: f32, y: f32) -> Option<ResizeEdge> {
        if !self.decorated || self.state.maximized || self.state.fullscreen {
            return None;
        }
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let m = self.margin() as f32;
        let (x, y) = (x - m, y - m);
        let floating = self.state.floating();
        let (out, inn) = if floating { (GRAB_OUT, GRAB_IN) } else { (0.0, GRAB_TILED) };
        if x < -out || y < -out || x > w + out || y > h + out {
            return None;
        }
        let t = self.state.tiled;
        // On the edge itself; near a corner the other edge counts too.
        let on = [y < inn && !t[0], x > w - inn && !t[1], y > h - inn && !t[2], x < inn && !t[3]];
        if on == [false; 4] {
            return None;
        }
        let near = [y < CORNER && !t[0], x > w - CORNER && !t[1], y > h - CORNER && !t[2], x < CORNER && !t[3]];
        Some(match near {
            [true, _, _, true] => ResizeEdge::TopLeft,
            [true, true, ..] => ResizeEdge::TopRight,
            [_, _, true, true] => ResizeEdge::BottomLeft,
            [_, true, true, _] => ResizeEdge::BottomRight,
            _ if on[0] => ResizeEdge::Top,
            _ if on[1] => ResizeEdge::Right,
            _ if on[2] => ResizeEdge::Bottom,
            _ => ResizeEdge::Left,
        })
    }
}

fn edge_cursor(e: ResizeEdge) -> CursorShape {
    match e {
        ResizeEdge::Top | ResizeEdge::Bottom => CursorShape::Ns,
        ResizeEdge::Left | ResizeEdge::Right => CursorShape::Ew,
        ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorShape::Nwse,
        _ => CursorShape::Nesw,
    }
}

/// Damage rectangles (x, y, width, height) cut to `whole`.
fn inside(rects: &[(usize, usize, usize, usize)], whole: IRect) -> Vec<IRect> {
    rects
        .iter()
        .map(|&(x, y, w, h)| IRect { x0: x, y0: y, x1: (x + w).min(whole.x1), y1: (y + h).min(whole.y1) })
        .filter(|r| r.x0 < r.x1 && r.y0 < r.y1)
        .collect()
}

/// Copy `rects` of the RGBA `src` to `dst` (BGRA unless `rgba`), both `width` pixels
/// wide. Large areas are split over a few threads.
fn convert(src: &[u8], dst: &mut [u8], width: usize, rects: &[IRect], rgba: bool) {
    let rows = |src: &[u8], dst: &mut [u8], width: usize, y0: usize, r: IRect| {
        for y in r.y0..r.y1 {
            let s = &src[(y * width + r.x0) * 4..(y * width + r.x1) * 4];
            let d = &mut dst[((y - y0) * width + r.x0) * 4..((y - y0) * width + r.x1) * 4];
            if rgba {
                d.copy_from_slice(s);
                continue;
            }
            for (d, s) in d.as_chunks_mut::<4>().0.iter_mut().zip(s.as_chunks::<4>().0) {
                let v = u32::from_le_bytes(*s);
                *d = ((v & 0xff00_ff00) | ((v & 0xff) << 16) | ((v >> 16) & 0xff)).to_le_bytes();
            }
        }
    };
    for r in rects {
        let area = (r.x1 - r.x0) * (r.y1 - r.y0);
        let n = (area / 400_000 + 1).min(4);
        let lines = (r.y1 - r.y0).div_ceil(n).max(1);
        let band = &mut dst[r.y0 * width * 4..r.y1 * width * 4];
        if n == 1 {
            rows(src, band, width, r.y0, *r);
            continue;
        }
        std::thread::scope(|sc| {
            for (i, part) in band.chunks_mut(lines * width * 4).enumerate() {
                let y0 = r.y0 + i * lines;
                let r = IRect { y0, y1: (y0 + lines).min(r.y1), ..*r };
                sc.spawn(move || rows(src, part, width, y0, r));
            }
        });
    }
}

/// Where the compositor has it, if it is as big there as it is painted: of another size or
/// scale, it is on its way.
pub(super) fn spot<M>(w: &Win<M>) -> Option<own::Spot> {
    let f = w.frame.as_ref()?;
    // One with a shadow of its own does not start where the compositor says.
    own::spot().filter(|s| f.margin() == 0 && (s.scale - w.scale.surface()).abs() < 0.01)
}
/// What is behind it there. None: it is solid.
pub(super) fn on<M>(w: &Win<M>) -> Option<glass::On> {
    let (s, area) = (spot(w)?, w.pane?);
    let recipe = glass::Recipe::now()?;
    // (Of the light of the theme before, its ink is not read: solid until there is one of this.)
    let behind = glass::behind(&s.output, &w.spec.name, area).filter(|b| b.is_of(&recipe))?;
    Some(glass::On { behind, at: s.at, scale: s.scale, clear: false, ground: None })
}
/// `on`, as what it is painted again for: the same picture seen from another place is another.
pub(super) fn seen(on: &glass::On) -> u64 {
    let at = u64::from(on.at.0 as u32) << 32 | u64::from(on.at.1 as u32);
    (on.behind.id ^ at.wrapping_mul(0x9e37_79b9_7f4a_7c15)).max(1)
}

impl Wl {
    /// The toplevel of a normal window. It is configured before its first
    /// paint, so that is already at the right size and scale.
    pub fn map_normal<M>(&self, w: &mut Win<M>, class: &str, title: &str) -> R<()> {
        let Some(f) = &w.frame else { return Ok(()) };
        let least = |v: u32| (v as f32 * w.scale.text()).round() as u32;
        let min = (f.size.0.min(least(640)), f.size.1.min(least(420)));
        let s = self.toplevel(class, title, min)?;
        // Whoever started us (a click in the file manager) says so: the
        // window gets the focus.
        if let (Some(a), Some(token)) = (&self.normal.activation, std::env::var("XDG_ACTIVATION_TOKEN").ok()) {
            a.activate(token, &s.wl);
        }
        if let Some(x) = &self.normal.exporter {
            x.export_toplevel(&s.wl, &self.qh, ());
        }
        w.surf = Some(s);
        w.mapped = true;
        Ok(())
    }

    /// Follow the window's logical size at its scale.
    fn fit<M>(&self, w: &mut Win<M>) {
        let Some(f) = &w.frame else { return };
        let (pw, ph) = f.physical(w.scale);
        w.geom = super::Rect { x: 0, y: 0, w: pw, h: ph };
        w.need_view = true;
        w.need_paint = true;
        w.full_upload = true;
        w.last_hash = None;
    }

    /// The changed pixels of the canvas to a buffer, and out.
    pub fn commit_normal<M>(&self, w: &mut Win<M>) -> R<()> {
        let (Some(s), Some(f), Some(canvas)) = (w.surf.as_mut(), w.frame.as_mut(), w.canvas.as_ref()) else {
            return Ok(());
        };
        let (cw, ch) = (canvas.width(), canvas.height());
        if !s.configured || s.frame_pending || !w.dirty || (cw, ch) != (w.geom.w, w.geom.h) {
            return Ok(());
        }
        let whole = IRect { x0: 0, y0: 0, x1: cw as usize, y1: ch as usize };
        let changed: Vec<IRect> = if w.full_damage {
            vec![whole]
        } else {
            inside(&w.damage_px, whole)
        };
        s.free_buffer(self, cw, ch)?;
        let i = s.buffers.iter().position(|b| !b.is_busy() && (b.w, b.h) == (cw, ch)).ok_or("no buffer")?;
        for b in &mut s.buffers {
            b.missed((!w.full_damage).then_some(w.damage_px.as_slice()));
        }
        let buf: &mut ShmBuffer = &mut s.buffers[i];
        let stale = buf.take_stale().map_or_else(|| vec![whole], |v| inside(&v, whole));
        // Many small pieces: what they span, once.
        let todo = if stale.len() > 8 { stale.into_iter().map(Some).fold(None, IRect::union).into_iter().collect() } else { stale };
        convert(canvas.data(), buf.bytes(), whole.x1, &todo, self.rgba);
        buf.busy.store(true, Ordering::Release);
        s.wl.attach(Some(&buf.buffer), 0, 0);
        for r in &changed {
            s.wl.damage_buffer(r.x0 as i32, r.y0 as i32, (r.x1 - r.x0) as i32, (r.y1 - r.y0) as i32);
        }
        let shown = (f.size, f.margin());
        if f.shown != Some(shown) {
            f.shown = Some(shown);
            let ((lw, lh), m) = (f.size, f.margin() as i32);
            let (lw, lh) = (lw as i32, lh as i32);
            if let Role::Toplevel(xdg, _) = &s.role {
                xdg.set_window_geometry(m, m, lw, lh);
            }
            if let Some(c) = &self.compositor {
                let input = c.create_region(&self.qh, ());
                let out = if m > 0 { GRAB_OUT as i32 } else { 0 };
                input.add(m - out, m - out, lw + 2 * out, lh + 2 * out);
                s.wl.set_input_region(Some(&input));
                input.destroy();
                let solid = c.create_region(&self.qh, ());
                if w.tree.as_ref().is_some_and(|t| frame_root(t, f).style.background.is_some_and(|c| c.a == 255)) {
                    let r = if m > 0 { WINDOW_RADIUS as i32 } else { 0 };
                    solid.add(m + r, m, lw - 2 * r, lh);
                    solid.add(m, m + r, lw, lh - 2 * r);
                }
                s.wl.set_opaque_region(Some(&solid));
                solid.destroy();
            }
        }
        if let Some(v) = &s.viewport {
            let (sw, sh) = f.surface();
            v.set_destination(sw as i32, sh as i32);
        } else if w.scale.surface().fract() == 0.0 {
            s.wl.set_buffer_scale(w.scale.surface() as i32);
        }
        s.wl.frame(&self.qh, s.wl.id());
        self.ask_shown(&s.wl);
        s.frame_pending = true;
        s.wl.commit();
        frames::committed(&w.spec.name);
        w.damage_px.clear();
        w.full_damage = false;
        w.dirty = false;
        Ok(())
    }

    /// A surface over the normal window `on`, at logical `at`, that takes
    /// no input.
    pub fn tip(&self, on: &Surf, at: (i32, i32)) -> R<Surf> {
        let compositor = self.compositor.as_ref().ok_or("no compositor")?;
        let subs = self.subcompositor.as_ref().ok_or("no wl_subcompositor")?;
        let wl: wl_surface::WlSurface = compositor.create_surface(&self.qh, ());
        let (viewport, frac) = self.surface_extras(&wl);
        let sub: wl_subsurface::WlSubsurface = subs.get_subsurface(&wl, &on.wl, &self.qh, ());
        sub.set_position(at.0, at.1);
        sub.set_desync();
        // Its place counts from the parent's next commit.
        on.wl.commit();
        Ok(Surf {
            wl,
            role: Role::Tip(sub),
            viewport,
            frac,
            configured: true,
            conf_size: (0, 0),
            frame_pending: false,
            buffers: Vec::new(),
            placed: None,
            pad: (0, 0),
            frame: None,
            input: None,
            keyboard: None,
            holes: None,
            up: Default::default(),
        })
    }

    /// Follow pinches with the seat's pointer.
    pub fn watch_pinch(&mut self) {
        if let (Some(g), Some(p)) = (&self.normal.gestures, &self.pointer) {
            if let Some(old) = self.normal.pinch.replace(g.get_pinch_gesture(p, &self.qh, ())) {
                old.destroy();
            }
        }
    }
}

/// The app's own root inside the frame.
fn frame_root<'a, M>(tree: &'a Element<M>, f: &Frame) -> &'a Element<M> {
    match &tree.kind {
        Kind::Box { children, .. } if f.decorated && children.len() == 1 => &children[0],
        _ => tree,
    }
}

impl<A: App> Engine<A> {
    fn toplevel_of(&self, i: usize) -> Option<(&xdg_toplevel::XdgToplevel, &wl_seat::WlSeat)> {
        match (&self.wins[i].surf.as_ref()?.role, &self.wl.seat) {
            (Role::Toplevel(_, t), Some(seat)) => Some((t, seat)),
            _ => None,
        }
    }

    pub(super) fn normal_state(&mut self, i: usize, state: WindowState) {
        let w = &mut self.wins[i];
        let Some(f) = w.frame.as_mut().filter(|f| f.state != state) else { return };
        f.state = state;
        w.need_view = true;
        let name = w.spec.name.clone();
        self.app.window_state(&name, state);
    }

    pub(super) fn normal_bounds(&mut self, i: usize, w: u32, h: u32) {
        if let Some(f) = self.wins[i].frame.as_mut() {
            f.bounds = Some((w, h));
        }
    }

    pub(super) fn normal_configure(&mut self, i: usize, cw: u32, ch: u32) {
        let w = &mut self.wins[i];
        let (Some(s), Some(f)) = (w.surf.as_mut(), w.frame.as_mut()) else { return };
        let first = !std::mem::replace(&mut s.configured, true);
        let before = (f.size, f.margin());
        if cw > 0 && ch > 0 {
            f.size = (cw, ch);
        } else if first {
            f.size = first_size(f.size, f.bounds, f.large);
        } else if f.state.floating() {
            f.size = f.loose;
        }
        if f.state.floating() {
            f.loose = f.size;
        }
        let resized = before != (f.size, f.margin());
        if first || resized || f.shown.is_none_or(|s| s != (f.size, f.margin())) {
            self.wl.fit(w);
        }
        // The pointer has something else under it, and it is told where only
        // when it moves: until then it is over nothing.
        let moved = resized && self.hovered_window == Some(w.id);
        if moved {
            self.hovered_window = None;
            self.hide_tooltip();
            self.tooltip.update(None, Instant::now());
            self.set_hover(i, None);
        }
    }

    pub(super) fn normal_scale(&mut self, i: usize, new: Scale) {
        let w = &mut self.wins[i];
        w.scale = new;
        self.wl.fit(w);
    }

    /// The pointer over the window, logical.
    fn logical(&self, i: usize, px: f32, py: f32) -> (f32, f32) {
        let k = self.wins[i].scale.surface();
        (px / k, py / k)
    }

    fn edge_at(&self, i: usize, px: f32, py: f32) -> Option<ResizeEdge> {
        let (x, y) = self.logical(i, px, py);
        self.wins[i].frame.as_ref()?.edge(x, y)
    }

    /// The cursor of the frame's edges.
    pub(super) fn frame_cursor(&self, i: usize) -> Option<CursorShape> {
        // Holding something (a stroke that goes over the edge) keeps its own.
        let w = &self.wins[i];
        if w.pointer.is_some() || w.press.is_some() || w.frame.is_none() {
            return None;
        }
        let (px, py) = w.in_layout(self.ptr_pos);
        self.edge_at(i, px, py).map(edge_cursor)
    }

    /// Whether the title bar (and nothing that reacts to a click on it) is
    /// at the point.
    fn on_titlebar(&self, i: usize, px: f32, py: f32) -> bool {
        let w = &self.wins[i];
        let (Some(tree), Some(node)) = (w.tree.as_ref(), w.node.as_ref()) else { return false };
        let Some(path) = hit_test(node, px, py) else { return false };
        for n in (0..=path.len()).rev() {
            let Some(el) = element_at(tree, &path[..n]) else { continue };
            if el.on_click.is_some()
                || el.on_right_click.is_some()
                || el.on_drag.is_some()
                || el.on_pointer.is_some()
                || matches!(el.kind, Kind::Input { .. } | Kind::Slider { .. })
            {
                return false;
            }
            if el.titlebar {
                return true;
            }
        }
        false
    }

    /// A press the frame takes: resizing, moving, the window's menu.
    pub(super) fn frame_press(&mut self, i: usize, button: u8, px: f32, py: f32) -> bool {
        if self.wins[i].frame.as_ref().is_none_or(|f| !f.decorated) || self.wins[i].pointer.is_some() {
            return false;
        }
        let serial = self.wl.input_serial;
        if button == 1 {
            if let Some(edge) = self.edge_at(i, px, py) {
                if let Some((t, seat)) = self.toplevel_of(i) {
                    t.resize(seat, serial, edge);
                }
                return true;
            }
        }
        if !matches!(button, 1 | 3) || !self.on_titlebar(i, px, py) {
            return false;
        }
        let at = self.logical(i, px, py);
        if button == 3 {
            if let Some((t, seat)) = self.toplevel_of(i) {
                let m = self.wins[i].frame.as_ref().map_or(0, Frame::margin) as f32;
                t.show_window_menu(seat, serial, (at.0 - m) as i32, (at.1 - m) as i32);
            }
            return true;
        }
        self.wins[i].vs.focus = None;
        let now = Instant::now();
        let Some(f) = self.wins[i].frame.as_mut() else { return true };
        let twice = f.click.take().is_some_and(|(t, p)| {
            now - t < DOUBLE_CLICK && (p.0 - at.0).abs() < MOVE_AFTER && (p.1 - at.1).abs() < MOVE_AFTER
        });
        if twice {
            f.press = None;
            self.window_action(i, WindowAction::Maximize);
        } else {
            f.click = Some((now, at));
            f.press = Some(at);
        }
        true
    }

    /// The title bar held and dragged: the compositor takes over from here.
    pub(super) fn frame_motion(&mut self, i: usize, px: f32, py: f32) {
        let at = self.logical(i, px, py);
        let Some(f) = self.wins[i].frame.as_mut() else { return };
        if f.press.is_some_and(|p| (p.0 - at.0).hypot(p.1 - at.1) > MOVE_AFTER) {
            f.press = None;
            f.click = None;
            let serial = self.wl.input_serial;
            if let Some((t, seat)) = self.toplevel_of(i) {
                t._move(seat, serial);
            }
        }
    }

    pub(super) fn frame_release(&mut self, i: usize) {
        if let Some(f) = self.wins[i].frame.as_mut() {
            f.press = None;
        }
    }

    pub(super) fn window_action(&mut self, i: usize, action: WindowAction) {
        let state = self.wins[i].frame.as_ref().map(|f| f.state).unwrap_or_default();
        let Some((t, _)) = self.toplevel_of(i) else { return };
        match action {
            WindowAction::Minimize => t.set_minimized(),
            WindowAction::Maximize | WindowAction::Fullscreen if state.fullscreen => t.unset_fullscreen(),
            WindowAction::Maximize if state.maximized => t.unset_maximized(),
            WindowAction::Maximize => t.set_maximized(),
            WindowAction::Fullscreen => t.set_fullscreen(None),
        }
    }

    pub(super) fn normal_named(&self, name: &str) -> Option<usize> {
        self.wins.iter().position(|w| w.spec.name == name && w.frame.is_some())
    }

    /// Hand over what was pasted or dropped.
    pub(super) fn deliver_data(&mut self) {
        let got: Vec<(ObjectId, Option<Incoming>)> =
            std::mem::take(&mut *self.wl.data.inbox.lock().unwrap_or_else(|e| e.into_inner()));
        for (surface, data) in got {
            let Some(i) = self.wins.iter().position(|w| w.has_surface(&surface)) else { continue };
            let name = self.wins[i].spec.name.clone();
            let fx = self.app.on_data(&name, data);
            self.effects(fx);
            self.mark_all_views();
        }
    }

    pub(super) fn drag_over(&mut self, i: usize, over: bool) {
        let name = self.wins[i].spec.name.clone();
        let taken = over && self.wl.drag_accept(self.app.accepts(&name));
        self.app.on_drag_over(&name, taken);
        self.wins[i].need_view = true;
    }

    /// What we copied outlives the window: the process stays until another
    /// program copies something, or GNOME's clipboard manager has its own.
    pub(super) fn serve_clipboard(&mut self) {
        let gnome = crate::session::is_gnome();
        let started = Instant::now();
        while self.wl.data.owns_clipboard() {
            if gnome && (self.wl.data.handed_over() || started.elapsed() > Duration::from_secs(30)) {
                break;
            }
            let _ = self.wl.flush();
            let Some(guard) = self.queue.prepare_read() else {
                if self.queue.dispatch_pending(&mut self.wl).is_err() {
                    break;
                }
                continue;
            };
            let mut p = libc::pollfd { fd: self.wl.fd(), events: libc::POLLIN, revents: 0 };
            // Only GNOME has something to look at besides the socket.
            // SAFETY: one valid pollfd.
            let r = unsafe { libc::poll(&mut p, 1, if gnome { 50 } else { -1 }) };
            if r > 0 && (p.revents & (libc::POLLHUP | libc::POLLERR) != 0 || guard.read().is_err()) {
                break;
            }
            if self.queue.dispatch_pending(&mut self.wl).is_err() {
                break;
            }
            self.wl.events.clear();
        }
    }
}

impl Dispatch<zwp_pointer_gesture_pinch_v1::ZwpPointerGesturePinchV1, ()> for Wl {
    fn event(
        st: &mut Self,
        _: &zwp_pointer_gesture_pinch_v1::ZwpPointerGesturePinchV1,
        event: zwp_pointer_gesture_pinch_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_pointer_gesture_pinch_v1::Event as P;
        match event {
            P::Begin { .. } => st.normal.pinched = 1.0,
            P::Update { dx, dy, scale, .. } if scale > 0.0 => {
                let factor = scale / st.normal.pinched.max(0.01);
                st.normal.pinched = scale;
                st.events.push(Ev::Pan { dx: -dx, dy: -dy });
                st.events.push(Ev::Pinch { factor });
            }
            _ => {}
        }
    }
}

impl Dispatch<zxdg_exported_v2::ZxdgExportedV2, ()> for Wl {
    fn event(
        _: &mut Self,
        _: &zxdg_exported_v2::ZxdgExportedV2,
        event: zxdg_exported_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_exported_v2::Event::Handle { handle } = event {
            super::super::set_window_handle(format!("wayland:{handle}"));
        }
    }
}

delegate_noop!(Wl: ignore zwp_pointer_gestures_v1::ZwpPointerGesturesV1);
delegate_noop!(Wl: ignore zwp_pointer_gesture_swipe_v1::ZwpPointerGestureSwipeV1);
delegate_noop!(Wl: ignore zwp_pointer_gesture_hold_v1::ZwpPointerGestureHoldV1);
delegate_noop!(Wl: ignore xdg_activation_v1::XdgActivationV1);
delegate_noop!(Wl: ignore xdg_activation_token_v1::XdgActivationTokenV1);
delegate_noop!(Wl: ignore zxdg_exporter_v2::ZxdgExporterV2);

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> Frame {
        Frame::new(true, false, (1000, 600))
    }

    #[test]
    fn a_large_window_opens_over_most_of_the_monitor() {
        let of = |bounds, large| first_size((1280, 820), bounds, large);
        assert_eq!((of(Some((1920, 1150)), false), of(Some((1920, 1150)), true)), ((1280, 820), (1689, 1012)));
        // No more than there is, and as it asks where that is most of it.
        assert_eq!((of(Some((1000, 700)), true), of(Some((1366, 730)), true)), ((1000, 700), (1280, 730)));
        assert_eq!(of(None, true), (1280, 820));
    }

    #[test]
    fn edges_and_corners_of_a_floating_window() {
        let f = frame();
        let m = SHADOW as f32;
        assert_eq!(f.edge(m + 500.0, m - 5.0), Some(ResizeEdge::Top));
        assert_eq!(f.edge(m + 500.0, m + 1.0), Some(ResizeEdge::Top));
        assert_eq!(f.edge(m + 500.0, m + 10.0), None);
        assert_eq!(f.edge(m - 5.0, m + 10.0), Some(ResizeEdge::TopLeft));
        assert_eq!(f.edge(m + 10.0, m - 5.0), Some(ResizeEdge::TopLeft));
        assert_eq!(f.edge(m + 1005.0, m + 595.0), Some(ResizeEdge::BottomRight));
        assert_eq!(f.edge(m + 1002.0, m + 300.0), Some(ResizeEdge::Right));
        // The rest of the shadow is nobody's.
        assert_eq!(f.edge(m - 20.0, m + 300.0), None);
    }

    #[test]
    fn a_tiled_window_resizes_from_its_loose_edges_only() {
        let mut f = frame();
        f.state.tiled = [true, false, true, true];
        assert_eq!(f.surface(), (1000, 600));
        assert_eq!(f.edge(998.0, 300.0), Some(ResizeEdge::Right));
        assert_eq!(f.edge(998.0, 2.0), Some(ResizeEdge::Right));
        assert_eq!(f.edge(2.0, 300.0), None);
        f.state = WindowState { maximized: true, ..Default::default() };
        assert_eq!(f.edge(998.0, 300.0), None);
    }

    #[test]
    fn shadow_stays_on_whole_pixels() {
        for s in [1.0, 1.25, 1.6, 2.0] {
            assert_eq!((SHADOW as f32 * s).fract(), 0.0, "{s}");
        }
        assert_eq!(frame().physical(Scale::output(1.25)), (1350, 850));
    }

    #[test]
    fn states_from_the_wire() {
        let bytes: Vec<u8> = [4u32, 5, 8].iter().flat_map(|v| v.to_ne_bytes()).collect();
        let s = state_of(&bytes);
        assert_eq!((s.active, s.maximized, s.tiled), (true, false, [false, false, true, true]));
        assert!(!s.floating());
    }

    #[test]
    fn converts_only_the_given_rects() {
        let src: Vec<u8> = (0..64).flat_map(|i| [i as u8, 1, 2, 255]).collect();
        let mut dst = vec![0u8; 256];
        convert(&src, &mut dst, 8, &[IRect { x0: 2, y0: 1, x1: 4, y1: 3 }], false);
        assert_eq!(&dst[(8 + 2) * 4..(8 + 3) * 4], &[2, 1, 10, 255]);
        assert_eq!(&dst[(8 + 4) * 4..(8 + 5) * 4], &[0; 4]);
        assert_eq!(dst.iter().filter(|b| **b != 0).count(), 16);
        // Split over threads: the same as in one go.
        let n = 1024 * 1100;
        let src: Vec<u8> = (0..n * 4).map(|i| (i * 7 % 251) as u8).collect();
        let mut dst = vec![0u8; n * 4];
        convert(&src, &mut dst, 1024, &[IRect { x0: 0, y0: 0, x1: 1024, y1: 1100 }], false);
        assert!(src.as_chunks::<4>().0.iter().zip(dst.as_chunks::<4>().0).all(|(s, d)| *d == [s[2], s[1], s[0], s[3]]));
    }
}
